//! 定时告警分析处理 + 分析报告引擎
//!
//! 定时任务（每日 00:20）生成运维报表时联动告警分析处理：
//! 查询所有未处理告警（ops_alert.handle_status='pending'，单批上限 20 条）→
//! 批内 + 最近 2 小时双重去重（同服务器同告警内容最近 2 小时内已出现过的置 duplicate_skipped，
//! 不再调用智能体）→
//! 逐条驱动运维智能体分析并处理（operator='agent-report'，高危及以下命令自动执行，
//! 非常危险命令直接拒绝并写 blocked 审计，不进人工确认流）→ 取最后一条主智能体文本作为处理结论 →
//! 汇总 markdown 报告存入 ops_report（type='alert'，当日幂等覆盖）→
//! 推送 `ops_alert_report_generated` 事件通知前端刷新报表列表。
//!
//! 配置 opsAlertAutoHandle=false 时只分析不处理（prompt 禁止变更类操作）。
//! 启动时先崩溃恢复（handling 重置回 pending），存在未处理告警则补跑一批。

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use crab_storage::{
    EventRecordMapper, OpsAlertMapper, OpsAlertPo, OpsReportMapper, OpsReportPo, OpsServerMapper,
    OpsServerPo, SystemConfigMapper,
};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::Mutex;

use super::app_state::AppState;
use super::chat_agent_registry::ChatAgentRegistry;
use super::ops_alert_analyzer::{extract_keyword, extract_last_assistant_text};
use crate::commands::chat::stream_chat::get_config_value;
use crate::commands::ops::run_ops_agent_quest;

/// 报表类型：告警分析处理报告
pub const TYPE_ALERT: &str = "alert";
/// 单会话处理超时（秒）
const HANDLE_TIMEOUT_SECS: u64 = 600;
/// 单批处理告警上限
const BATCH_LIMIT: i64 = 20;
/// 重复跳过判定窗口（分钟）：同服务器同告警内容窗口内已出现则跳过
const DUPLICATE_WINDOW_MINUTES: i64 = 120;
/// 后台循环检查间隔（秒）
const CHECK_INTERVAL_SECS: u64 = 600;
/// 告警处理流程的操作人（审计落库 + 确认等级覆盖判定）
const OPERATOR: &str = "agent-report";

/// 允许自动修复的场景说明默认值（system_config.opsAlertAutoFixScope 为空时回退；
/// 与 init.sql 种子、lib.rs 增量迁移、前端表单默认值保持一致）
pub(crate) const DEFAULT_AUTO_FIX_SCOPE: &str = "以下是可以自动修复的场景：\n\
     磁盘空间不足：自动清理过期日志、临时文件或回收站。\n\
     CPU/内存资源耗尽：自动重启“僵尸”进程，或对异常占用资源的进程进行隔离与限制。\n\
     服务/进程未响应：自动重启因OOM（内存溢出）或被系统终止的关键服务进程。\n\
     节点故障：配合容器编排平台，自动将故障节点上的业务实例迁移至健康节点。\n\
     异常流量/攻击：自动触发防火墙策略，封锁恶意IP。\n\
     其他情况的问题或故障，只需要分析原因即可。";

/// 报告明细项（单条告警的处理结果）
struct AlertHandleItem {
    level: String,
    server_name: String,
    message: String,
    /// handled / duplicate_skipped / failed
    status: String,
    /// 处理结论，或跳过 / 失败原因
    conclusion: String,
}

/// 定时告警分析处理引擎
pub struct OpsAlertReportEngine {
    ops_alert_mapper: Arc<dyn OpsAlertMapper>,
    ops_server_mapper: Arc<dyn OpsServerMapper>,
    event_record_mapper: Arc<dyn EventRecordMapper>,
    ops_report_mapper: Arc<dyn OpsReportMapper>,
    system_config_mapper: Arc<dyn SystemConfigMapper>,
    chat_stop_flags: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    chat_agent_registry: Arc<ChatAgentRegistry>,
    /// setup 时注入，驱动运维智能体需要 AppHandle
    app_handle: StdMutex<Option<AppHandle>>,
    /// 防重入：定时触发与手动触发互斥
    running: Arc<AtomicBool>,
}

impl OpsAlertReportEngine {
    pub fn new(
        ops_alert_mapper: Arc<dyn OpsAlertMapper>,
        ops_server_mapper: Arc<dyn OpsServerMapper>,
        event_record_mapper: Arc<dyn EventRecordMapper>,
        ops_report_mapper: Arc<dyn OpsReportMapper>,
        system_config_mapper: Arc<dyn SystemConfigMapper>,
        chat_stop_flags: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
        chat_agent_registry: Arc<ChatAgentRegistry>,
    ) -> Self {
        Self {
            ops_alert_mapper,
            ops_server_mapper,
            event_record_mapper,
            ops_report_mapper,
            system_config_mapper,
            chat_stop_flags,
            chat_agent_registry,
            app_handle: StdMutex::new(None),
            running: Arc::new(AtomicBool::new(false)),
        }
    }

    /// lib.rs setup 注入 AppHandle（驱动运维智能体 / AGUI 事件推送）
    pub fn set_app_handle(&self, app: AppHandle) {
        let mut guard = self.app_handle.lock().unwrap();
        *guard = Some(app);
    }

    fn app_handle(&self) -> Option<AppHandle> {
        self.app_handle.lock().unwrap().clone()
    }

    /// 后台周期运行：每 10 分钟检查一次，00:20 执行告警分析处理
    pub async fn run(self: &Arc<Self>) {
        tracing::info!("[ops] 告警分析处理报表引擎已启动");
        // 崩溃恢复：上次运行中断的 handling 记录重置回 pending
        match self.ops_alert_mapper.reset_handling().await {
            Ok(n) if n > 0 => {
                tracing::info!(count = n, "[ops] 告警处理状态崩溃恢复：handling 重置回 pending")
            }
            Err(e) => tracing::warn!(error = %e, "[ops] 告警处理状态崩溃恢复失败"),
            _ => {}
        }
        // 启动补跑：存在未处理告警则立即处理一批
        match self.ops_alert_mapper.select_unhandled(1).await {
            Ok(list) if !list.is_empty() => {
                let engine = self.clone();
                tokio::spawn(async move {
                    if let Err(e) = engine.run_job().await {
                        tracing::warn!(error = %e, "[ops] 启动补跑告警分析处理失败");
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
                        tracing::info!(report_id = %po.id, "[ops] 定时告警分析处理报告生成完成")
                    }
                    Ok(None) => tracing::info!("[ops] 定时告警分析处理：无待处理告警"),
                    Err(e) => tracing::warn!(error = %e, "[ops] 定时告警分析处理失败"),
                }
            }
        }
    }

    /// 执行一批告警分析处理并生成报告（防重入；无待处理告警返回 Ok(None)）
    pub async fn run_job(self: &Arc<Self>) -> Result<Option<OpsReportPo>, String> {
        if self.running.swap(true, Ordering::SeqCst) {
            return Err("告警分析处理任务进行中".to_string());
        }
        let result = self.do_run_job().await;
        self.running.store(false, Ordering::SeqCst);
        result
    }

    async fn do_run_job(self: &Arc<Self>) -> Result<Option<OpsReportPo>, String> {
        // opsAlertAutoHandle=false 时仅分析不处理（缺省 / 其他值均视为自动处理）
        let auto_handle = get_config_value(&self.system_config_mapper, "opsAlertAutoHandle")
            .await
            .map(|v| v.trim() != "false")
            .unwrap_or(true);
        // 允许自动修复的场景说明（注入处理提示词；空值回退默认文案）
        let auto_fix_scope = get_config_value(&self.system_config_mapper, "opsAlertAutoFixScope")
            .await
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| DEFAULT_AUTO_FIX_SCOPE.to_string());

        let alerts = self
            .ops_alert_mapper
            .select_unhandled(BATCH_LIMIT)
            .await
            .map_err(|e| format!("查询未处理告警失败: {e}"))?;
        if alerts.is_empty() {
            return Ok(None);
        }
        tracing::info!(count = alerts.len(), auto_handle, "[ops] 开始告警分析处理批");

        // 批内去重键：(server_id, message)
        let mut seen: HashSet<(String, String)> = HashSet::new();
        let mut items: Vec<AlertHandleItem> = Vec::new();
        for alert in &alerts {
            let server = self
                .ops_server_mapper
                .get_by_id(&alert.server_id)
                .await
                .ok()
                .flatten();
            let server_name = server
                .as_ref()
                .map(|s| s.name.clone())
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
                // 相同告警内容最近 2 小时内已出现过：直接标记重复跳过，不再调用智能体
                let _ = self
                    .ops_alert_mapper
                    .update_handle_status(&alert.id, "duplicate_skipped")
                    .await;
                (
                    "duplicate_skipped".to_string(),
                    "重复跳过：相同告警内容最近 2 小时内已出现过".to_string(),
                )
            } else {
                seen.insert((alert.server_id.clone(), alert.message.clone()));
                let _ = self
                    .ops_alert_mapper
                    .update_handle_status(&alert.id, "handling")
                    .await;
                let (status, conclusion) =
                    self.handle_one(alert, server.as_ref(), &server_name, auto_handle, &auto_fix_scope).await;
                let _ = self
                    .ops_alert_mapper
                    .update_handle_status(&alert.id, &status)
                    .await;
                (status, conclusion)
            };
            items.push(AlertHandleItem {
                level: alert.level.clone(),
                server_name,
                message: alert.message.clone(),
                status,
                conclusion,
            });
        }

        // 汇总 markdown 报告落库（type='alert'，当日重复生成覆盖）
        let now = chrono::Local::now();
        let report_time = now.format("%Y-%m-%d %H:%M:%S").to_string();
        let today = now.format("%Y-%m-%d").to_string();
        let content = build_report_markdown(&items, auto_handle, &report_time);
        let total = items.len();
        let handled = items.iter().filter(|i| i.status == "handled").count();
        let skipped = items.iter().filter(|i| i.status == "duplicate_skipped").count();
        let failed = items.iter().filter(|i| i.status == "failed").count();
        let data_json = serde_json::json!({
            "content": content,
            "mode": if auto_handle { "auto" } else { "analyze" },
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
            .map_err(|e| format!("写入告警分析处理报告失败: {e}"))?;
        tracing::info!(
            report_id = %po.id,
            total, handled, skipped, failed,
            "[ops] 告警分析处理报告已生成"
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

    /// 单条告警：驱动运维智能体分析处理 → 轮询结束 → 提取结论
    async fn handle_one(
        self: &Arc<Self>,
        alert: &OpsAlertPo,
        server: Option<&OpsServerPo>,
        server_name: &str,
        auto_handle: bool,
        auto_fix_scope: &str,
    ) -> (String, String) {
        let keyword = extract_keyword(&alert.message);
        let title = format!("[告警处理] {server_name} {keyword}");
        let content = build_handle_content(alert, server, auto_handle, auto_fix_scope);
        let quest_id = uuid::Uuid::new_v4().to_string();

        let Some(app) = self.app_handle() else {
            return (
                "failed".to_string(),
                "AppHandle 未注入，无法驱动运维智能体".to_string(),
            );
        };
        let state = app.state::<AppState>();
        // server_ids 传入告警所属服务器：创建会话时即绑定，
        // agent-report 白名单从会话 server_ids 读取，智能体仅能操作/看到该服务器
        if let Err(e) = run_ops_agent_quest(
            app.clone(),
            state.inner(),
            quest_id.clone(),
            title,
            content,
            OPERATOR,
            alert.server_id.clone(),
        )
        .await
        {
            return ("failed".to_string(), format!("驱动运维智能体失败: {e}"));
        }

        if !self.wait_quest_finished(&quest_id).await {
            self.stop_quest(&quest_id).await;
            return (
                "failed".to_string(),
                format!("处理超时（{} 分钟），已终止", HANDLE_TIMEOUT_SECS / 60),
            );
        }

        let events = match self
            .event_record_mapper
            .select_by_quest_id(&quest_id, 500)
            .await
        {
            Ok(events) => events,
            Err(e) => {
                return ("failed".to_string(), format!("查询处理会话事件失败: {e}"));
            }
        };
        match extract_last_assistant_text(&events) {
            Some(text) => ("handled".to_string(), text),
            None => (
                "failed".to_string(),
                "处理会话未产出文本结论".to_string(),
            ),
        }
    }

    /// 轮询 quest 运行结束（stop_flag 移除 + registry 不再运行），超时返回 false
    async fn wait_quest_finished(&self, quest_id: &str) -> bool {
        for _ in 0..HANDLE_TIMEOUT_SECS {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let running = {
                let flags = self.chat_stop_flags.lock().await;
                flags.contains_key(quest_id)
            } || self.chat_agent_registry.is_running(quest_id).await;
            if !running {
                return true;
            }
        }
        false
    }

    async fn stop_quest(&self, quest_id: &str) {
        let flag = {
            let flags = self.chat_stop_flags.lock().await;
            flags.get(quest_id).cloned()
        };
        if let Some(flag) = flag {
            flag.store(true, Ordering::Relaxed);
        }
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

/// 组装告警处理消息：auto_handle=true 允许执行修复性命令（范围限定为 auto_fix_scope 说明的场景），
/// false 仅分析禁止变更
fn build_handle_content(
    alert: &OpsAlertPo,
    server: Option<&OpsServerPo>,
    auto_handle: bool,
    auto_fix_scope: &str,
) -> String {
    let server_name = server.map(|s| s.name.as_str()).unwrap_or(alert.server_id.as_str());
    let host_line = match server {
        Some(s) => format!(
            "- 主机：{}（{}:{}，{}，标签：{}）",
            s.name, s.host, s.port, s.distro, s.tags
        ),
        None => format!("- 主机：{}（服务器记录不存在）", alert.server_id),
    };

    let requirements = if auto_handle {
        format!(
            "1. 分析告警原因并尝试处理，可执行修复性命令\n\
             2. 自动修复仅限以下场景范围，范围外的问题或故障只需分析原因并给出建议：\n\
             {auto_fix_scope}\n\
             3. 非常危险（critical）的操作会被直接拒绝执行，此时请在结论中给出手动处理建议\n\
             4. 全程自动化处理，无人工参与：不得向用户提问，信息不足时基于现有数据给出最可能结论\n\
             5. 输出三部分：① 原因分析（最可能的原因与推断依据）② 关键证据（命令输出摘要）③ 处理动作与结果\n\
             6. 10 分钟内给出结论\n"
        )
    } else {
        "1. 仅分析告警原因，禁止执行任何变更类操作\n\
         2. 全程自动化处理，无人工参与：不得向用户提问，信息不足时基于现有数据给出最可能结论\n\
         3. 输出三部分：① 原因分析（最可能的原因与推断依据）② 关键证据（命令输出摘要）③ 处理建议\n\
         4. 10 分钟内给出结论\n"
            .to_string()
    };

    format!(
        "[告警处理] 服务器 {}({}) 存在未处理告警，请{}。\n\n\
         ## 告警信息\n\
         - 级别：{}\n\
         - 内容：{}\n\
         - 首次触发：{}\n\
         {}\n\
         \n## 处理要求\n\
         0. 只能查询和操作本告警所属服务器（{}），其他服务器已被隔离，对你不可见也不可操作\n\
         {}",
        server_name,
        alert.server_id,
        if auto_handle { "分析原因并处理" } else { "分析原因" },
        alert.level,
        alert.message,
        alert.create_time.as_deref().unwrap_or(""),
        host_line,
        server_name,
        requirements,
    )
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

/// 汇总 markdown 报告：标题 / 报告时间 / 处理模式 / 统计行 / 逐条明细
fn build_report_markdown(items: &[AlertHandleItem], auto_handle: bool, report_time: &str) -> String {
    let total = items.len();
    let handled = items.iter().filter(|i| i.status == "handled").count();
    let skipped = items.iter().filter(|i| i.status == "duplicate_skipped").count();
    let failed = items.iter().filter(|i| i.status == "failed").count();
    let mut md = format!(
        "# 告警分析处理报告\n\n\
         - 报告时间：{}\n\
         - 处理模式：{}\n\
         - 统计：共 {} 条，已处理 {} / 重复跳过 {} / 失败 {}\n\n\
         ## 处理明细\n",
        report_time,
        if auto_handle { "自动处理" } else { "仅分析" },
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

    fn server_po() -> OpsServerPo {
        OpsServerPo {
            id: "srv-1".to_string(),
            name: "prod-web-01".to_string(),
            host: "10.0.0.1".to_string(),
            port: 22,
            username: "root".to_string(),
            auth_type: "password".to_string(),
            credential: None,
            distro: "Ubuntu 22.04".to_string(),
            tags: "web,prod".to_string(),
            location: String::new(),
            status: "warning".to_string(),
            last_connected_at: None,
            create_time: None,
            update_time: None,
            notify_channel_ids: String::new(),
            group_id: String::new(),
            env: "unknown".to_string(),
        }
    }

    #[test]
    fn test_build_handle_content_auto() {
        let content = build_handle_content(
            &alert_po("CPU 使用率 96% 超过阈值 90%"),
            Some(&server_po()),
            true,
            DEFAULT_AUTO_FIX_SCOPE,
        );
        assert!(content.starts_with("[告警处理] 服务器 prod-web-01(srv-1) 存在未处理告警，请分析原因并处理。"));
        assert!(content.contains("- 级别：critical"));
        assert!(content.contains("- 内容：CPU 使用率 96% 超过阈值 90%"));
        assert!(content.contains("- 首次触发：2026-08-14 00:10:00"));
        assert!(content.contains("- 主机：prod-web-01（10.0.0.1:22，Ubuntu 22.04，标签：web,prod）"));
        assert!(content.contains("可执行修复性命令"));
        assert!(content.contains("自动修复仅限以下场景范围"));
        assert!(content.contains("以下是可以自动修复的场景："));
        assert!(content.contains("磁盘空间不足：自动清理过期日志、临时文件或回收站。"));
        assert!(content.contains("非常危险（critical）的操作会被直接拒绝执行"));
        assert!(content.contains("③ 处理动作与结果"));
        assert!(content.contains("10 分钟内给出结论"));
    }

    #[test]
    fn test_build_handle_content_analyze_only() {
        let content = build_handle_content(
            &alert_po("内存使用率 91% 超过阈值 85%"),
            Some(&server_po()),
            false,
            DEFAULT_AUTO_FIX_SCOPE,
        );
        assert!(content.contains("请分析原因。"));
        assert!(content.contains("仅分析告警原因，禁止执行任何变更类操作"));
        assert!(content.contains("③ 处理建议"));
        assert!(!content.contains("可执行修复性命令"));
        assert!(!content.contains("以下是可以自动修复的场景"));
    }

    #[test]
    fn test_build_handle_content_no_server() {
        let content = build_handle_content(
            &alert_po("主机失联，健康检查连续失败 3 次"),
            None,
            true,
            DEFAULT_AUTO_FIX_SCOPE,
        );
        assert!(content.contains("- 主机：srv-1（服务器记录不存在）"));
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
            item("critical", "prod-web-01", "handled", "原因：内存泄漏；已重启服务"),
            item("warning", "prod-web-02", "duplicate_skipped", "重复跳过：相同告警内容最近 2 小时内已出现过"),
            item("critical", "prod-db-01", "failed", "处理超时（10 分钟），已终止"),
        ];
        let md = build_report_markdown(&items, true, "2026-08-14 00:20:00");
        assert!(md.starts_with("# 告警分析处理报告"));
        assert!(md.contains("- 报告时间：2026-08-14 00:20:00"));
        assert!(md.contains("- 处理模式：自动处理"));
        assert!(md.contains("- 统计：共 3 条，已处理 1 / 重复跳过 1 / 失败 1"));
        assert!(md.contains("### 1. [critical] prod-web-01"));
        assert!(md.contains("- 处理状态：已处理"));
        assert!(md.contains("- 结论：原因：内存泄漏；已重启服务"));
        assert!(md.contains("- 处理状态：重复跳过"));
        assert!(md.contains("- 跳过原因：重复跳过：相同告警内容最近 2 小时内已出现过"));
        assert!(md.contains("- 处理状态：失败"));
        assert!(md.contains("- 结论：处理超时（10 分钟），已终止"));
    }

    #[test]
    fn test_build_report_markdown_analyze_mode() {
        let items = vec![item("info", "prod-web-01", "handled", "无异常")];
        let md = build_report_markdown(&items, false, "2026-08-14 00:20:00");
        assert!(md.contains("- 处理模式：仅分析"));
        assert!(md.contains("- 统计：共 1 条，已处理 1 / 重复跳过 0 / 失败 0"));
    }
}
