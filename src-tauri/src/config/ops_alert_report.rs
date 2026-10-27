//! 告警分析报告引擎
//!
//! 报告由告警联动排查器 OpsAlertAnalyzer 在**每条告警排查成功（analyze_status=done）**后
//! 即时触发：把智能体输出的最终回答（`ops_alert.analysis`）作为该告警的报告正文，单独落库一份
//! ops_report（type='alert'）。报告份数不固定——每条成功排查的告警生成一份，一天内可有多份。
//!
//! 生成逻辑：排查成功（done）且存在非空最终回答 → 每次生成全新 report id（不按日聚合/覆盖）→
//! 正文 = 智能体最终回答原文 → 把报告与来源告警的关联（report_id ↔ alert_id）写入
//! ops_alert_report 关系表，便于从报告反查来源告警 → 推送 `ops_alert_report_generated`
//! 事件通知前端刷新报表列表。
//!
//! 触发时机：OpsAlertAnalyzer 每完成一条排查成功（done）即时触发；failed / skipped（智能体未产出
//! 最终回答）不生成报告。

use std::sync::{Arc, Mutex as StdMutex};

use crab_storage::{
    OpsAlertMapper, OpsAlertPo, OpsAlertReportMapper, OpsReportMapper, OpsReportPo,
};
use tauri::{AppHandle, Emitter};

/// 报表类型：告警分析报告
pub const TYPE_ALERT: &str = "alert";
/// 报表类型：数据源告警分析报告（§5.3b，与服务器 type='alert' 分开存储、分开展示）
pub const TYPE_DB_ALERT: &str = "db_alert";
/// 告警分析处理 quest 类型标识：写入 quest_info.quest_type。
///
/// 告警联动排查处理（operator='agent-auto'）创建 quest 时标记该类型；
/// 该类型 quest 执行时工具权限写死为全部直接执行（不读用户 toolPermissions 配置），
/// 仅危险等级超过执行等级限制的操作被直接拒绝（限制值随自动修复开关分别读
/// `opsAlertFixRejectLevel` / `opsDbFixRejectLevel` 等配置，见
/// `should_reject_in_auto_flow` / `should_reject_in_db_auto_flow`）。
pub const QUEST_TYPE_ALERT_ANALYSIS: &str = "告警分析处理";

/// 允许自动修复的场景说明默认值
/// （系统配置 opsAlertAutoFixScope 为空时的运行时回退默认值，与 init.sql 种子保持一致；
/// 由 OpsAlertAnalyzer 注入排查处理提示词）
pub(crate) const DEFAULT_AUTO_FIX_SCOPE: &str = "以下是可以自动修复的场景：\n\
     磁盘空间不足：自动清理过期日志、临时文件、回收站或缓存目录，必要时对增长过快的日志执行 logrotate 强制轮转或压缩归档。\n\
     文件句柄/inode耗尽：自动清理无用句柄，重启或隔离句柄泄漏的进程，释放文件描述符与 inode 资源。\n\
     CPU/内存资源耗尽：自动杀掉消耗 CPU/内存最高的进程，重启“僵尸”进程，或对异常占用资源的进程进行隔离与限制；杀进程前可先尝试回收页缓存、整理 swap 等温和手段。\n\
     服务/进程未响应：自动重启因OOM（内存溢出）或被系统终止的关键服务进程；若服务因近期配置变更导致启动失败，自动回滚到上一个可用配置后重启。\n\
     节点故障：配合容器编排平台，自动将故障节点上的业务实例迁移至健康节点。\n\
     异常流量/攻击：自动触发防火墙策略，封锁恶意IP，或对异常来源执行限流。\n\
     系统时间漂移：自动重启校时服务（chronyd/ntpd）并强制同步系统时间。\n\
     DNS解析故障：自动刷新 DNS 缓存，必要时切换备用 DNS 服务器。\n\
     端口/连接耗尽（如TIME_WAIT堆积）：自动调整内核连接复用参数，或重启泄漏连接的应用进程。\n\
     证书即将过期：自动执行证书续期并重载依赖该证书的服务。\n\
     修复完成后需重新检查相关指标确认告警已恢复，未恢复时停止重复修复并给出人工处理建议。\n\
     其他情况的问题或故障，只需要分析原因即可。";

/// 数据源告警允许自动修复的场景说明默认值（§5.3b）
/// （系统配置 opsDbAutoFixScope 为空时的运行时回退默认值，与 lib.rs 种子保持一致；
/// 由 OpsAlertAnalyzer 注入数据源排查处理提示词）
pub(crate) const DEFAULT_DB_AUTO_FIX_SCOPE: &str = "以下是可以自动修复的场景：\n\
     连接数耗尽：自动终止（killSession）空闲或长时间无活动的会话，释放连接资源。\n\
     慢查询/长查询堆积：自动终止执行时间过长的查询会话，恢复实例响应能力。\n\
     长事务/死锁：自动终止阻塞其他会话的长事务或死锁会话。\n\
     Redis 缓存异常：自动清理过期 key 或执行低危清理命令。\n\
     其他情况的问题或故障，只需要分析原因即可。";

/// 告警分析报告引擎
pub struct OpsAlertReportEngine {
    ops_alert_mapper: Arc<dyn OpsAlertMapper>,
    ops_report_mapper: Arc<dyn OpsReportMapper>,
    /// 告警分析报告与来源告警关联（一份报告对应一条告警）
    ops_alert_report_mapper: Arc<dyn OpsAlertReportMapper>,
    /// setup 时注入，报告生成事件推送需要 AppHandle
    app_handle: StdMutex<Option<AppHandle>>,
}

impl OpsAlertReportEngine {
    pub fn new(
        ops_alert_mapper: Arc<dyn OpsAlertMapper>,
        ops_report_mapper: Arc<dyn OpsReportMapper>,
        ops_alert_report_mapper: Arc<dyn OpsAlertReportMapper>,
    ) -> Self {
        Self {
            ops_alert_mapper,
            ops_report_mapper,
            ops_alert_report_mapper,
            app_handle: StdMutex::new(None),
        }
    }

    /// lib.rs setup 注入 AppHandle（AGUI 事件推送）
    pub fn set_app_handle(&self, app: AppHandle) {
        let mut guard = self.app_handle.lock().unwrap();
        *guard = Some(app);
    }

    fn app_handle(&self) -> Option<AppHandle> {
        self.app_handle.lock().unwrap().clone()
    }

    /// 为单条排查成功的告警生成一份报告（正文 = 智能体最终回答）。
    /// 非 done 或最终回答为空时不生成，返回 Ok(None)。
    pub async fn generate_for_alert(&self, alert_id: &str) -> Result<Option<OpsReportPo>, String> {
        self.generate_for_alert_typed(alert_id, TYPE_ALERT).await
    }

    /// 按报告类型生成（§5.3b：服务器告警 type='alert'，数据源告警 type='db_alert'，
    /// 分开存储、分开展示；事件 payload 携带 type，前端按类型刷新对应列表）
    pub async fn generate_for_alert_typed(
        &self,
        alert_id: &str,
        report_type: &str,
    ) -> Result<Option<OpsReportPo>, String> {
        let alert = self
            .ops_alert_mapper
            .get_by_id(alert_id)
            .await
            .map_err(|e| format!("查询告警失败: {e}"))?
            .ok_or_else(|| format!("告警不存在: {alert_id}"))?;
        let Some(content) = extract_answer(&alert) else {
            tracing::info!(alert_id = %alert.id, "[ops] 告警未产出最终回答，跳过生成报告");
            return Ok(None);
        };

        // 每次生成全新 report id（一天可有多份，不按日聚合/覆盖）
        let now = chrono::Local::now();
        let today = now.format("%Y-%m-%d").to_string();
        let data_json = serde_json::json!({
            "content": content,
        })
        .to_string();
        let po = OpsReportPo {
            id: uuid::Uuid::new_v4().to_string(),
            r#type: report_type.to_string(),
            period_start: today.clone(),
            period_end: today,
            data_json: Some(data_json),
            created_at: None,
        };
        self.ops_report_mapper
            .insert(&po)
            .await
            .map_err(|e| format!("写入告警分析报告失败: {e}"))?;
        // 记录报告与来源告警的关联（一份报告对应一条告警）
        self.ops_alert_report_mapper
            .replace_for_report(&po.id, std::slice::from_ref(&alert.id))
            .await
            .map_err(|e| format!("写入告警报告关联失败: {e}"))?;
        tracing::info!(
            report_id = %po.id,
            alert_id = %alert.id,
            report_type,
            "[ops] 告警分析报告已生成"
        );

        if let Some(app) = self.app_handle() {
            if let Err(e) = app.emit(
                "ops_alert_report_generated",
                serde_json::json!({"reportId": po.id, "type": report_type}),
            ) {
                tracing::warn!(report_id = %po.id, error = %e, "[ops] 报告生成事件推送失败");
            }
        }
        Ok(Some(po))
    }
}

/// 从告警推导报告正文：仅 analyze_status=done 且存在非空 analysis（智能体最终回答）时返回，
/// 其余（failed / skipped / pending / analyzing / 空回答）返回 None 不生成报告。
fn extract_answer(alert: &OpsAlertPo) -> Option<String> {
    if alert.analyze_status != "done" {
        return None;
    }
    alert
        .analysis
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alert_po(analyze_status: &str, analysis: Option<&str>) -> OpsAlertPo {
        OpsAlertPo {
            id: "a1".to_string(),
            server_id: "srv-1".to_string(),
            entity_type: "server".to_string(),
            entity_id: String::new(),
            rule_key: String::new(),
            level: "critical".to_string(),
            message: "CPU 使用率 96% 超过阈值 90%".to_string(),
            resolved: 0,
            analyze_status: analyze_status.to_string(),
            analysis: analysis.map(str::to_string),
            analyze_quest_id: None,
            create_time: Some("2026-08-14 00:10:00".to_string()),
            update_time: None,
            resolved_at: None,
        }
    }

    #[test]
    fn test_extract_answer() {
        // done + 有最终回答 -> 报告正文取最终回答（去首尾空白）
        let alert = alert_po("done", Some("  原因：内存泄漏；建议重启服务  "));
        assert_eq!(
            extract_answer(&alert),
            Some("原因：内存泄漏；建议重启服务".to_string())
        );

        // done + 空回答 -> 不生成
        assert_eq!(extract_answer(&alert_po("done", None)), None);
        assert_eq!(extract_answer(&alert_po("done", Some("  "))), None);

        // 非 done（failed / skipped / pending / analyzing）-> 不生成
        assert_eq!(extract_answer(&alert_po("failed", Some("排查超时"))), None);
        assert_eq!(extract_answer(&alert_po("skipped", None)), None);
        assert_eq!(extract_answer(&alert_po("pending", None)), None);
        assert_eq!(extract_answer(&alert_po("analyzing", None)), None);
    }
}
