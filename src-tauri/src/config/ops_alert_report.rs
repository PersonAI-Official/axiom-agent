//! 定时告警分析汇总 + 报告引擎
//!
//! 定时任务（每日 00:20）汇总未处理告警生成运维报表：
//! 查询所有未处理告警（ops_alert.handle_status='pending'，单批上限 20 条）→
//! 批内 + 最近 2 小时双重去重（同服务器同告警内容最近 2 小时内已出现过的置 duplicate_skipped）→
//! 逐条复用联动排查（OpsAlertAnalyzer）已回写的 `ops_alert.analysis` 作为结论，
//! 不另行驱动智能体会话（排查未完成 analyze_status=pending/analyzing 的告警留待下一批）→
//! 汇总 markdown 报告存入 ops_report（type='alert'，当日幂等覆盖）→
//! 推送 `ops_alert_report_generated` 事件通知前端刷新报表列表。
//!
//! 启动时先崩溃恢复（历史遗留 handling 记录重置回 pending），存在未处理告警则补跑一批。

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use crab_storage::{OpsAlertMapper, OpsAlertPo, OpsReportMapper, OpsReportPo, OpsServerMapper};
use tauri::{AppHandle, Emitter};

/// 报表类型：告警分析报告
pub const TYPE_ALERT: &str = "alert";
/// 单批处理告警上限
const BATCH_LIMIT: i64 = 20;
/// 重复跳过判定窗口（分钟）：同服务器同告警内容窗口内已出现则跳过
const DUPLICATE_WINDOW_MINUTES: i64 = 120;
/// 后台循环检查间隔（秒）
const CHECK_INTERVAL_SECS: u64 = 600;

/// 允许自动修复的场景说明默认值
/// （已废弃：报表引擎不再驱动智能体处理会话；仅为 system_config 种子/增量迁移保留，
/// 与 init.sql 种子、lib.rs 增量迁移、前端表单默认值保持一致）
pub(crate) const DEFAULT_AUTO_FIX_SCOPE: &str = "以下是可以自动修复的场景：\n\
     磁盘空间不足：自动清理过期日志、临时文件或回收站。\n\
     CPU/内存资源耗尽：自动重启“僵尸”进程，或对异常占用资源的进程进行隔离与限制。\n\
     服务/进程未响应：自动重启因OOM（内存溢出）或被系统终止的关键服务进程。\n\
     节点故障：配合容器编排平台，自动将故障节点上的业务实例迁移至健康节点。\n\
     异常流量/攻击：自动触发防火墙策略，封锁恶意IP。\n\
     其他情况的问题或故障，只需要分析原因即可。";

/// 报告明细项（单条告警的汇总结果）
struct AlertHandleItem {
    level: String,
    server_name: String,
    message: String,
    /// handled / duplicate_skipped / failed
    status: String,
    /// 排查结论，或跳过 / 失败原因
    conclusion: String,
}

/// 定时告警分析汇总引擎
pub struct OpsAlertReportEngine {
    ops_alert_mapper: Arc<dyn OpsAlertMapper>,
    ops_server_mapper: Arc<dyn OpsServerMapper>,
    ops_report_mapper: Arc<dyn OpsReportMapper>,
    /// setup 时注入，报告生成事件推送需要 AppHandle
    app_handle: StdMutex<Option<AppHandle>>,
    /// 防重入：定时触发与手动触发互斥
    running: Arc<AtomicBool>,
}

impl OpsAlertReportEngine {
    pub fn new(
        ops_alert_mapper: Arc<dyn OpsAlertMapper>,
        ops_server_mapper: Arc<dyn OpsServerMapper>,
        ops_report_mapper: Arc<dyn OpsReportMapper>,
    ) -> Self {
        Self {
            ops_alert_mapper,
            ops_server_mapper,
            ops_report_mapper,
            app_handle: StdMutex::new(None),
            running: Arc::new(AtomicBool::new(false)),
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

    /// 后台周期运行：每 10 分钟检查一次，00:20 执行告警分析汇总
    pub async fn run(self: &Arc<Self>) {
        tracing::info!("[ops] 告警分析汇总报表引擎已启动");
        // 崩溃恢复：历史版本运行中断遗留的 handling 记录重置回 pending（现行流程不再置 handling）
        match self.ops_alert_mapper.reset_handling().await {
            Ok(n) if n > 0 => {
                tracing::info!(count = n, "[ops] 告警处理状态崩溃恢复：handling 重置回 pending")
            }
            Err(e) => tracing::warn!(error = %e, "[ops] 告警处理状态崩溃恢复失败"),
            _ => {}
        }
        // 启动补跑：存在未处理告警则立即汇总一批
        match self.ops_alert_mapper.select_unhandled(1).await {
            Ok(list) if !list.is_empty() => {
                let engine = self.clone();
                tokio::spawn(async move {
                    if let Err(e) = engine.run_job().await {
                        tracing::warn!(error = %e, "[ops] 启动补跑告警分析汇总失败");
                    }
                });
            }
            Err(e) => tracing::warn!(error = %e, "[ops] 启动扫描未处理告警失败"),
            _ => {}
        }
        loop {
            tokio::time::sleep(Duration::from_secs(CHECK_INTERVAL_SECS)).await;
            let hhmm = chrono::Local::now().format("%H:%M").to_string();
            if hhmm == "00:20" {
                match self.run_job().await {
                    Ok(Some(po)) => {
                        tracing::info!(report_id = %po.id, "[ops] 定时告警分析报告生成完成")
                    }
                    Ok(None) => tracing::info!("[ops] 定时告警分析汇总：无待收录告警"),
                    Err(e) => tracing::warn!(error = %e, "[ops] 定时告警分析汇总失败"),
                }
            }
        }
    }

    /// 执行一批告警分析汇总并生成报告（防重入；无待收录告警返回 Ok(None)）
    pub async fn run_job(self: &Arc<Self>) -> Result<Option<OpsReportPo>, String> {
        if self.running.swap(true, Ordering::SeqCst) {
            return Err("告警分析处理任务进行中".to_string());
        }
        let result = self.do_run_job().await;
        self.running.store(false, Ordering::SeqCst);
        result
    }

    async fn do_run_job(self: &Arc<Self>) -> Result<Option<OpsReportPo>, String> {
        let alerts = self
            .ops_alert_mapper
            .select_unhandled(BATCH_LIMIT)
            .await
            .map_err(|e| format!("查询未处理告警失败: {e}"))?;
        if alerts.is_empty() {
            return Ok(None);
        }
        tracing::info!(count = alerts.len(), "[ops] 开始告警分析汇总批");

        // 批内去重键：(server_id, message)
        let mut seen: HashSet<(String, String)> = HashSet::new();
        let mut items: Vec<AlertHandleItem> = Vec::new();
        for alert in &alerts {
            let server_name = self
                .ops_server_mapper
                .get_by_id(&alert.server_id)
                .await
                .ok()
                .flatten()
                .map(|s| s.name)
                .unwrap_or_else(|| alert.server_id.clone());

            let recent_same = self
                .ops_alert_mapper
                .count_recent_same_message(
                    &alert.server_id,
                    &alert.message,
                    &alert.id,
                    DUPLICATE_WINDOW_MINUTES,
                )
                .await
                .unwrap_or(0);
            let (status, conclusion) = if is_duplicate_alert(&seen, alert, recent_same) {
                // 相同告警内容最近 2 小时内已出现过：直接标记重复跳过
                (
                    "duplicate_skipped".to_string(),
                    "重复跳过：相同告警内容最近 2 小时内已出现过".to_string(),
                )
            } else {
                seen.insert((alert.server_id.clone(), alert.message.clone()));
                // 复用联动排查（OpsAlertAnalyzer）结论，不另行驱动智能体会话；
                // 排查未完成（pending/analyzing）的告警保持 handle_status=pending，留待下一批收录
                match conclusion_from_analysis(alert) {
                    Some(sc) => sc,
                    None => continue,
                }
            };
            let _ = self
                .ops_alert_mapper
                .update_handle_status(&alert.id, &status)
                .await;
            items.push(AlertHandleItem {
                level: alert.level.clone(),
                server_name,
                message: alert.message.clone(),
                status,
                conclusion,
            });
        }
        if items.is_empty() {
            // 批内告警排查均未完成，等下一批收录
            return Ok(None);
        }

        // 汇总 markdown 报告落库（type='alert'，当日重复生成覆盖）
        let now = chrono::Local::now();
        let report_time = now.format("%Y-%m-%d %H:%M:%S").to_string();
        let today = now.format("%Y-%m-%d").to_string();
        let content = build_report_markdown(&items, &report_time);
        let total = items.len();
        let handled = items.iter().filter(|i| i.status == "handled").count();
        let skipped = items.iter().filter(|i| i.status == "duplicate_skipped").count();
        let failed = items.iter().filter(|i| i.status == "failed").count();
        let data_json = serde_json::json!({
            "content": content,
            "mode": "analyze",
            "summary": {"total": total, "handled": handled, "skipped": skipped, "failed": failed},
        })
        .to_string();
        let po = OpsReportPo {
            id: uuid::Uuid::new_v4().to_string(),
            r#type: TYPE_ALERT.to_string(),
            period_start: today.clone(),
            period_end: today,
            data_json: Some(data_json),
            created_at: None,
        };
        self.ops_report_mapper
            .insert(&po)
            .await
            .map_err(|e| format!("写入告警分析报告失败: {e}"))?;
        tracing::info!(
            report_id = %po.id,
            total, handled, skipped, failed,
            "[ops] 告警分析报告已生成"
        );

        if let Some(app) = self.app_handle() {
            if let Err(e) = app.emit(
                "ops_alert_report_generated",
                serde_json::json!({"reportId": po.id}),
            ) {
                tracing::warn!(report_id = %po.id, error = %e, "[ops] 报告生成事件推送失败");
            }
        }
        Ok(Some(po))
    }
}

/// 重复跳过判定：本批已处理过同内容告警，或同服务器同内容告警最近 2 小时内已出现过
fn is_duplicate_alert(
    seen: &HashSet<(String, String)>,
    alert: &OpsAlertPo,
    recent_same_count: i64,
) -> bool {
    recent_same_count > 0 || seen.contains(&(alert.server_id.clone(), alert.message.clone()))
}

/// 从联动排查（OpsAlertAnalyzer）结果推导报告结论：
/// done 取 `analysis` 为结论；failed / skipped 归档为失败 / 重复跳过；
/// pending / analyzing（排查未完成）返回 None，告警保持 handle_status=pending 留待下一批
fn conclusion_from_analysis(alert: &OpsAlertPo) -> Option<(String, String)> {
    let analysis = alert
        .analysis
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    match alert.analyze_status.as_str() {
        "done" => Some(match analysis {
            Some(text) => ("handled".to_string(), text.to_string()),
            None => (
                "failed".to_string(),
                "联动排查完成但未产出文本结论".to_string(),
            ),
        }),
        "failed" => Some((
            "failed".to_string(),
            analysis.unwrap_or("联动排查失败").to_string(),
        )),
        "skipped" => Some((
            "duplicate_skipped".to_string(),
            "同服务器同指标告警近期已排查（联动排查防抖跳过）".to_string(),
        )),
        _ => None,
    }
}

/// 处理状态中文标签
fn status_label(status: &str) -> &str {
    match status {
        "handled" => "已处理",
        "duplicate_skipped" => "重复跳过",
        "failed" => "失败",
        _ => status,
    }
}

/// 汇总 markdown 报告：标题 / 报告时间 / 统计行 / 逐条明细
fn build_report_markdown(items: &[AlertHandleItem], report_time: &str) -> String {
    let total = items.len();
    let handled = items.iter().filter(|i| i.status == "handled").count();
    let skipped = items.iter().filter(|i| i.status == "duplicate_skipped").count();
    let failed = items.iter().filter(|i| i.status == "failed").count();
    let mut md = format!(
        "# 告警分析报告\n\n\
         - 报告时间：{}\n\
         - 统计：共 {} 条，已处理 {} / 重复跳过 {} / 失败 {}\n\n\
         ## 分析明细\n",
        report_time,
        total,
        handled,
        skipped,
        failed,
    );
    for (idx, item) in items.iter().enumerate() {
        md.push_str(&format!(
            "\n### {}. [{}] {}\n\
             - 告警内容：{}\n\
             - 处理状态：{}\n\
             - {}：{}\n",
            idx + 1,
            item.level,
            item.server_name,
            item.message,
            status_label(&item.status),
            if item.status == "duplicate_skipped" { "跳过原因" } else { "结论" },
            item.conclusion,
        ));
    }
    md
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alert_po(message: &str) -> OpsAlertPo {
        OpsAlertPo {
            id: "a1".to_string(),
            server_id: "srv-1".to_string(),
            level: "critical".to_string(),
            message: message.to_string(),
            resolved: 0,
            analyze_status: "pending".to_string(),
            handle_status: "pending".to_string(),
            analysis: None,
            create_time: Some("2026-08-14 00:10:00".to_string()),
            update_time: None,
            resolved_at: None,
        }
    }

    #[test]
    fn test_conclusion_from_analysis() {
        // done + 有结论 -> handled，取排查结论
        let mut alert = alert_po("CPU 使用率 96% 超过阈值 90%");
        alert.analyze_status = "done".to_string();
        alert.analysis = Some("原因：内存泄漏；建议重启服务".to_string());
        assert_eq!(
            conclusion_from_analysis(&alert),
            Some(("handled".to_string(), "原因：内存泄漏；建议重启服务".to_string()))
        );

        // done + 无结论 -> failed
        alert.analysis = None;
        assert_eq!(
            conclusion_from_analysis(&alert),
            Some(("failed".to_string(), "联动排查完成但未产出文本结论".to_string()))
        );

        // failed -> failed，结论取排查失败原因
        alert.analyze_status = "failed".to_string();
        alert.analysis = Some("排查超时（5 分钟），已终止".to_string());
        assert_eq!(
            conclusion_from_analysis(&alert),
            Some(("failed".to_string(), "排查超时（5 分钟），已终止".to_string()))
        );
        alert.analysis = None;
        assert_eq!(
            conclusion_from_analysis(&alert),
            Some(("failed".to_string(), "联动排查失败".to_string()))
        );

        // skipped -> duplicate_skipped
        alert.analyze_status = "skipped".to_string();
        let (status, _) = conclusion_from_analysis(&alert).unwrap();
        assert_eq!(status, "duplicate_skipped");

        // pending / analyzing -> None（留待下一批）
        alert.analyze_status = "pending".to_string();
        assert_eq!(conclusion_from_analysis(&alert), None);
        alert.analyze_status = "analyzing".to_string();
        assert_eq!(conclusion_from_analysis(&alert), None);
    }

    #[test]
    fn test_is_duplicate_alert() {
        let alert = alert_po("CPU 使用率 96% 超过阈值 90%");
        let mut seen: HashSet<(String, String)> = HashSet::new();

        // 批内未见 + 最近 2 小时未出现 -> 不重复
        assert!(!is_duplicate_alert(&seen, &alert, 0));
        // 最近 2 小时内已出现同内容告警 -> 重复
        assert!(is_duplicate_alert(&seen, &alert, 1));
        // 批内已见 -> 重复
        seen.insert(("srv-1".to_string(), "CPU 使用率 96% 超过阈值 90%".to_string()));
        assert!(is_duplicate_alert(&seen, &alert, 0));
        // 批内同内容但不同服务器 -> 不重复
        let mut other = alert_po("CPU 使用率 96% 超过阈值 90%");
        other.server_id = "srv-2".to_string();
        assert!(!is_duplicate_alert(&seen, &other, 0));
    }

    fn item(level: &str, server_name: &str, status: &str, conclusion: &str) -> AlertHandleItem {
        AlertHandleItem {
            level: level.to_string(),
            server_name: server_name.to_string(),
            message: "CPU 使用率 96% 超过阈值 90%".to_string(),
            status: status.to_string(),
            conclusion: conclusion.to_string(),
        }
    }

    #[test]
    fn test_build_report_markdown() {
        let items = vec![
            item("critical", "prod-web-01", "handled", "原因：内存泄漏；建议重启服务"),
            item("warning", "prod-web-02", "duplicate_skipped", "重复跳过：相同告警内容最近 2 小时内已出现过"),
            item("critical", "prod-db-01", "failed", "排查超时（5 分钟），已终止"),
        ];
        let md = build_report_markdown(&items, "2026-08-14 00:20:00");
        assert!(md.starts_with("# 告警分析报告"));
        assert!(md.contains("- 报告时间：2026-08-14 00:20:00"));
        assert!(md.contains("- 统计：共 3 条，已处理 1 / 重复跳过 1 / 失败 1"));
        assert!(md.contains("### 1. [critical] prod-web-01"));
        assert!(md.contains("- 处理状态：已处理"));
        assert!(md.contains("- 结论：原因：内存泄漏；建议重启服务"));
        assert!(md.contains("- 处理状态：重复跳过"));
        assert!(md.contains("- 跳过原因：重复跳过：相同告警内容最近 2 小时内已出现过"));
        assert!(md.contains("- 处理状态：失败"));
        assert!(md.contains("- 结论：排查超时（5 分钟），已终止"));
    }
}
