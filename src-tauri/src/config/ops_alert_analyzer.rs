//! 超阈值告警联动智能体排查处理（服务器运维模式 §4.3）
//!
//! 后台轮询驱动：`run` 每 5 分钟扫描一次 analyze_status='pending' 的告警（写入不再即时触发，
//! touch 刷新旧告警天然不触发），有则**串行**逐条排查——一条跑完（含超时置 failed）再取下一条，
//! 一轮未跑完下一轮自然顺延，全程不并行。
//! 单条告警流程：置 analyzing → 防抖（同服务器同指标 30 分钟内已有排查记录则置 skipped）→
//! 按文档模板组装排查处理消息 → `run_ops_agent_quest`
//! 驱动运维智能体（operator='agent-auto'）→ 轮询 quest 运行结束（超时置 failed）
//! → 取最后一条 agent 文本消息回写 `ops_alert.analysis`（analyze_status=done）。
//! 告警 handle_status 保持 pending，由告警分析汇总报表引擎（ops_alert_report）复用
//! analysis 结论汇总当日报告（每条排查完成即时触发刷新，原每日 00:20 定时已移除），
//! 不另行驱动智能体会话（一条告警只产生一个会话）。
//!
//! 修复能力：`opsAlertAutoHandle=true` 时允许在 `opsAlertAutoFixScope` 场景范围内执行
//! 修复性命令——agent-auto 会话无人值守（确认等级固定 critical：未开启自动修复时高危及以上
//! 由 `should_reject_in_auto_flow` 直接拒绝、开启自动修复时仅非常危险直接拒绝，均写 blocked 审计，
//! 不进人工确认流），
//! 且仅能操作告警所属服务器（会话 server_ids 白名单，`commands/ops/mod.rs`）；
//! `false` 时只读排查，变更类操作不执行。失联告警始终只读（目标主机不可达，修复无意义）。
//!
//! 应用启动恢复：`recover_on_startup` 扫描 pending/analyzing 告警，
//! analyzing 补录「排查被应用重启中断」置 failed（pending 由轮询循环拾取，不再即时重跑）。

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use crab_storage::{
    EventRecordMapper, EventRecordPo, OpsAlertMapper, OpsAlertPo, OpsServerMapper,
    OpsServerMetricMapper, OpsServerMetricPo, OpsServerPo, SystemConfigMapper,
};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::{Mutex, Semaphore};

use super::app_state::AppState;
use super::chat_agent_registry::ChatAgentRegistry;
use super::ops_alert_report::{DEFAULT_AUTO_FIX_SCOPE, OpsAlertReportEngine};
use crate::commands::chat::stream_chat::get_config_value;
use crate::commands::ops::run_ops_agent_quest;

/// 单会话排查超时（秒，仅分析模式）
const ANALYZE_TIMEOUT_SECS: u64 = 300;
/// 单会话排查处理超时（秒，自动处理模式：修复命令耗时更长）
const AUTO_HANDLE_TIMEOUT_SECS: u64 = 600;
/// 待排查告警轮询间隔（秒）
const POLL_INTERVAL_SECS: u64 = 300;
/// 排查消息携带的指标序列条数（最近 30 分钟）
const METRIC_SERIES_LIMIT: usize = 6;
/// 失联告警指标关键字
pub const LOST_KEYWORD: &str = "主机失联";
/// 已知指标告警关键字（message 前缀 / 防抖 LIKE 匹配键）
const KNOWN_KEYWORDS: [&str; 8] = [
    "CPU 使用率",
    "内存使用率",
    "磁盘使用率",
    "网络下载速率",
    "网络上传速率",
    "磁盘读取速率",
    "磁盘写入速率",
    LOST_KEYWORD,
];

/// 告警联动排查器
pub struct OpsAlertAnalyzer {
    ops_alert_mapper: Arc<dyn OpsAlertMapper>,
    ops_server_mapper: Arc<dyn OpsServerMapper>,
    ops_server_metric_mapper: Arc<dyn OpsServerMetricMapper>,
    event_record_mapper: Arc<dyn EventRecordMapper>,
    system_config_mapper: Arc<dyn SystemConfigMapper>,
    chat_stop_flags: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    chat_agent_registry: Arc<ChatAgentRegistry>,
    /// 同服务器同指标防抖窗口（分钟）
    debounce_minutes: i64,
    /// 并发信号量
    semaphore: Arc<Semaphore>,
    /// setup 时注入，驱动运维智能体需要 AppHandle
    app_handle: StdMutex<Option<AppHandle>>,
    /// setup 时注入：排查完成（终态）即时触发告警分析报告刷新（当日累计）
    ops_alert_report_engine: StdMutex<Option<Arc<OpsAlertReportEngine>>>,
}

impl OpsAlertAnalyzer {
    pub fn new(
        ops_alert_mapper: Arc<dyn OpsAlertMapper>,
        ops_server_mapper: Arc<dyn OpsServerMapper>,
        ops_server_metric_mapper: Arc<dyn OpsServerMetricMapper>,
        event_record_mapper: Arc<dyn EventRecordMapper>,
        system_config_mapper: Arc<dyn SystemConfigMapper>,
        chat_stop_flags: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
        chat_agent_registry: Arc<ChatAgentRegistry>,
        max_concurrent: usize,
        debounce_minutes: i64,
    ) -> Self {
        Self {
            ops_alert_mapper,
            ops_server_mapper,
            ops_server_metric_mapper,
            event_record_mapper,
            system_config_mapper,
            chat_stop_flags,
            chat_agent_registry,
            debounce_minutes,
            semaphore: Arc::new(Semaphore::new(max_concurrent.max(1))),
            app_handle: StdMutex::new(None),
            ops_alert_report_engine: StdMutex::new(None),
        }
    }

    /// lib.rs setup 注入 AppHandle（驱动运维智能体 / AGUI 事件推送）
    pub fn set_app_handle(&self, app: AppHandle) {
        let mut guard = self.app_handle.lock().unwrap();
        *guard = Some(app);
    }

    /// lib.rs setup 注入告警分析报告引擎（每条排查完成即时刷新当日报告）
    pub fn set_report_engine(&self, engine: Arc<OpsAlertReportEngine>) {
        let mut guard = self.ops_alert_report_engine.lock().unwrap();
        *guard = Some(engine);
    }

    fn app_handle(&self) -> Option<AppHandle> {
        self.app_handle.lock().unwrap().clone()
    }

    /// 排查完成（终态 done / failed / skipped）即时触发告警分析报告刷新。
    /// 后台执行不阻塞排查队列，防重入由报表引擎 run_job 保证。
    fn trigger_report(&self) {
        let engine = self.ops_alert_report_engine.lock().unwrap().clone();
        if let Some(engine) = engine {
            tauri::async_runtime::spawn(async move {
                match engine.run_job().await {
                    Ok(Some(po)) => {
                        tracing::info!(report_id = %po.id, "[ops] 告警分析完成，当日报告已刷新")
                    }
                    Ok(None) => tracing::debug!("[ops] 告警分析完成，当日无待收录告警"),
                    Err(e) => tracing::warn!(error = %e, "[ops] 告警分析完成触发报告刷新失败"),
                }
            });
        }
    }

    /// 后台轮询循环：每 5 分钟扫描 pending 告警，有则串行逐条排查
    /// （一轮未跑完下一轮自然顺延——循环体本身在 await 排查，不会并行重叠）
    pub async fn run(self: &Arc<Self>) {
        loop {
            self.poll_pending().await;
            tokio::time::sleep(Duration::from_secs(POLL_INTERVAL_SECS)).await;
        }
    }

    /// 扫描 analyze_status='pending' 的告警（按触发时间正序），串行逐条排查：
    /// 一条跑完（含防抖 skip / 超时 failed）再取下一条，全程不并行
    async fn poll_pending(self: &Arc<Self>) {
        let alerts = match self.ops_alert_mapper.select_pending().await {
            Ok(list) => list,
            Err(e) => {
                tracing::warn!(error = %e, "[ops] 轮询扫描 pending 告警失败");
                return;
            }
        };
        if alerts.is_empty() {
            return;
        }
        tracing::info!(count = alerts.len(), "[ops] 轮询扫描到待排查告警");
        for alert in alerts {
            self.on_alert_created(alert.id).await;
        }
    }

    /// 单条告警排查入口：读告警 → analyzing → 防抖 → 排队 → 排查 → 回写
    pub async fn on_alert_created(self: &Arc<Self>, alert_id: String) {
        let alert = match self.ops_alert_mapper.get_by_id(&alert_id).await {
            Ok(Some(a)) => a,
            Ok(None) => return,
            Err(e) => {
                tracing::warn!(alert_id, error = %e, "[ops] 读取告警失败，取消自动排查");
                return;
            }
        };
        if alert.analyze_status != "pending" {
            return;
        }
        if let Err(e) = self
            .ops_alert_mapper
            .update_analyze(&alert.id, "analyzing", None)
            .await
        {
            tracing::warn!(alert_id = %alert.id, error = %e, "[ops] 置告警 analyzing 失败");
            return;
        }

        let keyword = extract_keyword(&alert.message).to_string();
        let recent = self
            .ops_alert_mapper
            .count_recent_by_message(&alert.server_id, &keyword, self.debounce_minutes)
            .await
            .unwrap_or(0);
        if debounce_should_skip(recent) {
            tracing::info!(alert_id = %alert.id, keyword, recent, "[ops] 防抖跳过自动排查");
            let _ = self
                .ops_alert_mapper
                .update_analyze(&alert.id, "skipped", None)
                .await;
            // skipped 属终态，即时刷新当日报告收录
            self.trigger_report();
            return;
        }

        let analyzer = self.clone();
        let permit = analyzer.semaphore.clone().acquire_owned().await;
        let permit = match permit {
            Ok(p) => p,
            Err(_) => return,
        };
        analyzer.analyze(alert, &keyword).await;
        drop(permit);
    }

    /// 应用启动恢复（§4.3）：analyzing 补录「排查被应用重启中断」置 failed；
    /// pending 告警由轮询循环（run）拾取，这里不再即时重跑
    pub async fn recover_on_startup(self: &Arc<Self>) {
        let alerts = match self.ops_alert_mapper.select_analyzing().await {
            Ok(list) => list,
            Err(e) => {
                tracing::warn!(error = %e, "[ops] 启动恢复扫描告警失败");
                return;
            }
        };
        let interrupted: Vec<_> = alerts
            .into_iter()
            .filter(|a| a.analyze_status == "analyzing")
            .collect();
        if interrupted.is_empty() {
            return;
        }
        tracing::info!(count = interrupted.len(), "[ops] 启动恢复扫描到被中断排查的告警");
        for alert in interrupted {
            let _ = self
                .ops_alert_mapper
                .update_analyze(
                    &alert.id,
                    "failed",
                    Some("排查被应用重启中断，可重新触发".to_string()),
                )
                .await;
        }
        // 被中断排查已置 failed（update_time=今日），即时刷新当日报告收录
        self.trigger_report();
    }

    async fn analyze(self: &Arc<Self>, alert: OpsAlertPo, keyword: &str) {
        let result = self.do_analyze(&alert, keyword).await;
        let (status, analysis) = match result {
            Ok(text) => ("done", Some(text)),
            Err(e) => ("failed", Some(e)),
        };
        if let Err(e) = self
            .ops_alert_mapper
            .update_analyze(&alert.id, status, analysis)
            .await
        {
            tracing::warn!(alert_id = %alert.id, error = %e, "[ops] 回写排查结论失败");
            return;
        }
        if let Some(app) = self.app_handle() {
            if let Err(e) = app.emit(
                "ops_alert_analyzed",
                serde_json::json!({"alertId": alert.id, "analyzeStatus": status}),
            ) {
                tracing::warn!(alert_id = %alert.id, error = %e, "[ops] 排查完成事件推送失败");
            }
        }
        // done / failed 属终态，即时刷新当日告警分析报告
        self.trigger_report();
    }

    async fn do_analyze(&self, alert: &OpsAlertPo, keyword: &str) -> Result<String, String> {
        let server = self
            .ops_server_mapper
            .get_by_id(&alert.server_id)
            .await
            .map_err(|e| format!("查询服务器失败: {e}"))?;
        let server_name = server
            .as_ref()
            .map(|s| s.name.clone())
            .unwrap_or_else(|| alert.server_id.clone());

        let metrics = if keyword == LOST_KEYWORD {
            Vec::new()
        } else {
            let end = chrono::Utc::now();
            let start = end - chrono::Duration::minutes(30);
            let mut list = self
                .ops_server_metric_mapper
                .select_by_server_time_range(
                    &alert.server_id,
                    &start.format("%Y-%m-%d %H:%M:%S").to_string(),
                    &end.format("%Y-%m-%d %H:%M:%S").to_string(),
                )
                .await
                .map_err(|e| format!("查询指标序列失败: {e}"))?;
            if list.len() > METRIC_SERIES_LIMIT {
                list = list.split_off(list.len() - METRIC_SERIES_LIMIT);
            }
            list
        };

        // opsAlertAutoHandle=false 时仅只读排查（缺省 / 其他值均视为自动处理）；
        // opsAlertAutoFixScope 注入允许自动修复的场景范围（空值回退默认文案）
        let auto_handle = get_config_value(&self.system_config_mapper, "opsAlertAutoHandle")
            .await
            .map(|v| v.trim() != "false")
            .unwrap_or(true);
        let auto_fix_scope = get_config_value(&self.system_config_mapper, "opsAlertAutoFixScope")
            .await
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| DEFAULT_AUTO_FIX_SCOPE.to_string());
        // 失联告警始终只读：目标主机不可达，修复无意义
        let auto_handle = auto_handle && keyword != LOST_KEYWORD;

        let content = build_analysis_content(alert, server.as_ref(), &metrics, auto_handle, &auto_fix_scope);
        let title = build_quest_title(&server_name, keyword);
        let quest_id = uuid::Uuid::new_v4().to_string();

        let app = self
            .app_handle()
            .ok_or_else(|| "AppHandle 未注入，无法驱动运维智能体".to_string())?;
        let state = app.state::<AppState>();
        run_ops_agent_quest(
            app.clone(),
            state.inner(),
            quest_id.clone(),
            title,
            content,
            "agent-auto",
            alert.server_id.clone(),
        )
        .await?;

        let timeout_secs = if auto_handle {
            AUTO_HANDLE_TIMEOUT_SECS
        } else {
            ANALYZE_TIMEOUT_SECS
        };
        if !self.wait_quest_finished(&quest_id, timeout_secs).await {
            self.stop_quest(&quest_id).await;
            return Err(format!("排查超时（{} 分钟），已终止", timeout_secs / 60));
        }

        let events = self
            .event_record_mapper
            .select_by_quest_id(&quest_id, 500)
            .await
            .map_err(|e| format!("查询排查会话事件失败: {e}"))?;
        extract_last_assistant_text(&events)
            .ok_or_else(|| "排查会话未产出文本结论".to_string())
    }

    /// 轮询 quest 运行结束（stop_flag 移除 + registry 不再运行），超时返回 false
    async fn wait_quest_finished(&self, quest_id: &str, timeout_secs: u64) -> bool {
        for _ in 0..timeout_secs {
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
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

/// 从告警文案提取指标关键字（防抖 LIKE 匹配键），未知类型回退整条文案；
/// 服务/容器告警文案形如「服务 {name} ……」「容器 {name} ……」，提取「服务 {name}」/「容器 {name}」作为关键字
/// （pub(crate)：定时告警分析处理报表 ops_alert_report 复用）
pub(crate) fn extract_keyword(message: &str) -> &str {
    for keyword in KNOWN_KEYWORDS {
        if message.contains(keyword) {
            return keyword;
        }
    }
    if let Some(rest) = message
        .strip_prefix("服务 ")
        .or_else(|| message.strip_prefix("容器 "))
    {
        if let Some(end) = rest.find(char::is_whitespace) {
            return &message[..message.len() - rest.len() + end];
        }
    }
    message.trim()
}

/// 防抖判定：count_recent_by_message 含本次告警，>1 说明 30 分钟内已有排查记录
fn debounce_should_skip(recent_count: i64) -> bool {
    recent_count > 1
}

/// 排查会话标题：失联走独立文案，服务告警走「{keyword}告警」，速率类走「突增」，
/// 其余「[自动排查] {server} {指标}超阈值」
fn build_quest_title(server_name: &str, keyword: &str) -> String {
    if keyword == LOST_KEYWORD {
        format!("[自动排查] {server_name} 主机失联")
    } else if keyword.starts_with("服务 ") || keyword.starts_with("容器 ") {
        format!("[自动排查] {server_name} {keyword}告警")
    } else if keyword.ends_with("速率") {
        format!("[自动排查] {server_name} {keyword}突增")
    } else {
        format!("[自动排查] {server_name} {keyword}超阈值")
    }
}

fn short_time(create_time: Option<&str>) -> &str {
    let s = create_time.unwrap_or("");
    if s.len() > 16 {
        &s[..16]
    } else {
        s
    }
}

fn format_metric_line(metric: &OpsServerMetricPo) -> String {
    format!(
        "{}  cpu={:.0}%  mem={:.0}%  disk={:.0}%  load={}",
        short_time(metric.create_time.as_deref()),
        metric.cpu,
        metric.memory,
        metric.disk,
        metric.load_avg,
    )
}

/// 按 §4.3 模板组装排查消息；失联告警省略指标序列段，排查要求改连通性推断（始终只读）。
/// auto_handle=true 时要求条款允许在 auto_fix_scope 场景范围内执行修复性命令
fn build_analysis_content(
    alert: &OpsAlertPo,
    server: Option<&OpsServerPo>,
    metrics: &[OpsServerMetricPo],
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

    let mut content = format!(
        "[自动排查] 服务器 {}({}) 触发告警，请排查原因。\n\n\
         ## 告警信息\n\
         - 级别：{}\n\
         - 内容：{}\n\
         - 首次触发：{}\n\
         {}\n",
        server_name,
        alert.server_id,
        alert.level,
        alert.message,
        alert.create_time.as_deref().unwrap_or(""),
        host_line,
    );

    if alert.message.contains(LOST_KEYWORD) {
        content.push_str(
            "\n## 排查要求\n\
             1. 只允许使用只读工具与只读命令排查（queryMetrics / queryLogs / readRemoteFile / execCommand 只读命令）\n\
             2. 先用 execCommand 只读命令（如 uptime）验证连通性（预期失败），再结合最近审计与历史指标推断失联原因\n\
             3. 输出三部分：① 原因分析（最可能的原因与推断依据）② 关键证据（命令输出摘要）③ 处理建议\n\
             4. 变更类操作一律不执行，只在建议中给出，由用户手动发起\n\
             5. 全程自动化处理，无人工参与：不得向用户提问或等待确认，信息不足时基于现有数据给出最可能结论\n\
             6. 5 分钟内给出结论\n",
        );
    } else {
        content.push_str("\n## 最近 30 分钟指标序列（每 5 分钟一条）\n");
        if metrics.is_empty() {
            content.push_str("（近 30 分钟无采样数据）\n");
        } else {
            for metric in metrics {
                content.push_str(&format_metric_line(metric));
                content.push('\n');
            }
        }
        if auto_handle {
            content.push_str(&format!(
                "\n## 排查与处理要求\n\
                 1. 先分析告警原因，再在范围内尝试修复（可执行修复性命令）\n\
                 2. 自动修复仅限以下场景范围，范围外的问题或故障只需分析原因并给出建议：\n\
                 {auto_fix_scope}\n\
                 3. 只能查询和操作本告警所属服务器（{server_name}），其他服务器对你不可见也不可操作\n\
                 4. 非常危险（critical）的操作会被直接拒绝执行，此时请在结论中给出手动处理建议\n\
                 5. 全程自动化处理，无人工参与：不得向用户提问或等待确认，信息不足时基于现有数据给出最可能结论\n\
                 6. 输出三部分：① 原因分析（最可能的原因与推断依据）② 关键证据（命令输出摘要）③ 处理动作与结果\n\
                 7. 10 分钟内给出结论\n",
            ));
        } else {
            content.push_str(
                "\n## 排查要求\n\
                 1. 只允许使用只读工具与只读命令排查（queryMetrics / queryLogs / readRemoteFile / execCommand 只读命令）\n\
                 2. 输出三部分：① 原因分析（最可能的原因与推断依据）② 关键证据（命令输出摘要）③ 处理建议\n\
                 3. 变更类操作一律不执行，只在建议中给出，由用户手动发起\n\
                 4. 全程自动化处理，无人工参与：不得向用户提问或等待确认，信息不足时基于现有数据给出最可能结论\n\
                 5. 5 分钟内给出结论\n",
            );
        }
    }
    content
}

/// 从 quest 事件记录（create_time DESC）提取最后一条主智能体文本消息的完整内容
/// （pub(crate)：定时告警分析处理报表 ops_alert_report 复用）
pub(crate) fn extract_last_assistant_text(events: &[EventRecordPo]) -> Option<String> {
    let mut target_message_id: Option<String> = None;
    let mut chunks: Vec<String> = Vec::new();
    for record in events {
        let Some(payload) = record.payload.as_ref() else {
            continue;
        };
        let Ok(event) = serde_json::from_str::<serde_json::Value>(payload) else {
            continue;
        };
        if event.get("subAgent").is_some() {
            continue;
        }
        let event_type = event.get("type").and_then(|t| t.as_str()).unwrap_or("");
        if !matches!(event_type, "TEXT_MESSAGE_CONTENT" | "TEXT_MESSAGE_END") {
            continue;
        }
        let message_id = event
            .get("messageId")
            .and_then(|m| m.as_str())
            .unwrap_or("")
            .to_string();
        match &target_message_id {
            None => target_message_id = Some(message_id),
            Some(id) if *id != message_id => break,
            _ => {}
        }
        if event_type == "TEXT_MESSAGE_CONTENT" {
            if let Some(text) = event.get("content").and_then(|c| c.as_str()) {
                chunks.push(text.to_string());
            }
        }
    }
    chunks.reverse();
    let text = chunks.concat();
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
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
            create_time: Some("2026-07-29 10:30:00".to_string()),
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
        }
    }

    fn metric_po(time: &str, cpu: f64, memory: f64, disk: f64) -> OpsServerMetricPo {
        OpsServerMetricPo {
            id: uuid::Uuid::new_v4().to_string(),
            server_id: "srv-1".to_string(),
            cpu,
            memory,
            disk,
            net_in: 0.0,
            net_out: 0.0,
            disk_read: 0.0,
            disk_write: 0.0,
            net_latency: 0.0,
            net_loss: 0.0,
            load_avg: "0.42, 0.58, 0.71".to_string(),
            uptime_seconds: 0,
            cpu_cores: 0,
            memory_total_mb: 0.0,
            connections: 0,
            tcp_time_wait: 0,
            max_conns: 0,
            max_bandwidth: 0.0,
            create_time: Some(time.to_string()),
        }
    }

    #[test]
    fn test_extract_keyword() {
        assert_eq!(extract_keyword("CPU 使用率 96% 超过阈值 90%"), "CPU 使用率");
        assert_eq!(extract_keyword("内存使用率 91% 超过阈值 85%"), "内存使用率");
        assert_eq!(extract_keyword("磁盘使用率 88% 超过阈值 85%"), "磁盘使用率");
        assert_eq!(
            extract_keyword("网络下载速率 12345 KB/s 突增（基线 2469 KB/s，涨幅阈值 300%）"),
            "网络下载速率"
        );
        assert_eq!(
            extract_keyword("磁盘写入速率 20480 KB/s 突增（基线 4096 KB/s，涨幅阈值 300%）"),
            "磁盘写入速率"
        );
        assert_eq!(extract_keyword("主机失联，健康检查连续失败 3 次"), LOST_KEYWORD);
        assert_eq!(
            extract_keyword("服务 nginx.service 已停止（此前为 running，当前进程已消失）"),
            "服务 nginx.service"
        );
        assert_eq!(extract_keyword("  未知告警类型 "), "未知告警类型");
    }

    #[test]
    fn test_debounce_should_skip() {
        // count 含本次告警：仅自己 1 条 → 不跳过；已有历史记录（>1）→ 跳过
        assert!(!debounce_should_skip(1));
        assert!(!debounce_should_skip(0));
        assert!(debounce_should_skip(2));
        assert!(debounce_should_skip(5));
    }

    #[test]
    fn test_build_quest_title() {
        assert_eq!(
            build_quest_title("prod-web-01", "CPU 使用率"),
            "[自动排查] prod-web-01 CPU 使用率超阈值"
        );
        assert_eq!(
            build_quest_title("prod-web-01", LOST_KEYWORD),
            "[自动排查] prod-web-01 主机失联"
        );
        assert_eq!(
            build_quest_title("prod-web-01", "服务 nginx.service"),
            "[自动排查] prod-web-01 服务 nginx.service告警"
        );
        assert_eq!(
            build_quest_title("prod-web-01", "网络下载速率"),
            "[自动排查] prod-web-01 网络下载速率突增"
        );
    }

    #[test]
    fn test_build_analysis_content_with_metrics() {
        let metrics = vec![
            metric_po("2026-07-29 10:00:00", 70.0, 60.0, 50.0),
            metric_po("2026-07-29 10:05:00", 96.0, 62.0, 51.0),
        ];
        let content = build_analysis_content(
            &alert_po("CPU 使用率 96% 超过阈值 90%"),
            Some(&server_po()),
            &metrics,
            false,
            DEFAULT_AUTO_FIX_SCOPE,
        );
        assert!(content.starts_with("[自动排查] 服务器 prod-web-01(srv-1) 触发告警"));
        assert!(content.contains("- 级别：critical"));
        assert!(content.contains("- 内容：CPU 使用率 96% 超过阈值 90%"));
        assert!(content.contains("- 首次触发：2026-07-29 10:30:00"));
        assert!(content.contains("- 主机：prod-web-01（10.0.0.1:22，Ubuntu 22.04，标签：web,prod）"));
        assert!(content.contains("## 最近 30 分钟指标序列（每 5 分钟一条）"));
        assert!(content.contains("2026-07-29 10:00  cpu=70%  mem=60%  disk=50%  load=0.42, 0.58, 0.71"));
        assert!(content.contains("2026-07-29 10:05  cpu=96%  mem=62%  disk=51%  load=0.42, 0.58, 0.71"));
        assert!(content.contains("4. 全程自动化处理，无人工参与"));
        assert!(content.contains("5. 5 分钟内给出结论"));
    }

    #[test]
    fn test_build_analysis_content_auto_handle() {
        let content = build_analysis_content(
            &alert_po("磁盘使用率 88% 超过阈值 85%"),
            Some(&server_po()),
            &[],
            true,
            DEFAULT_AUTO_FIX_SCOPE,
        );
        assert!(content.contains("## 排查与处理要求"));
        assert!(content.contains("可执行修复性命令"));
        assert!(content.contains("自动修复仅限以下场景范围"));
        assert!(content.contains("磁盘空间不足：自动清理过期日志、临时文件或回收站。"));
        assert!(content.contains("只能查询和操作本告警所属服务器（prod-web-01）"));
        assert!(content.contains("非常危险（critical）的操作会被直接拒绝执行"));
        assert!(content.contains("③ 处理动作与结果"));
        assert!(content.contains("7. 10 分钟内给出结论"));
        assert!(!content.contains("只允许使用只读工具"));
    }

    #[test]
    fn test_build_analysis_content_lost_variant() {
        let content = build_analysis_content(
            &alert_po("主机失联，健康检查连续失败 3 次"),
            Some(&server_po()),
            &[],
            false,
            DEFAULT_AUTO_FIX_SCOPE,
        );
        assert!(!content.contains("最近 30 分钟指标序列"));
        assert!(content.contains("验证连通性（预期失败）"));
        assert!(content.contains("推断失联原因"));
    }

    #[test]
    fn test_build_analysis_content_no_metrics_and_no_server() {
        let content = build_analysis_content(
            &alert_po("磁盘使用率 88% 超过阈值 85%"),
            None,
            &[],
            false,
            DEFAULT_AUTO_FIX_SCOPE,
        );
        assert!(content.contains("（近 30 分钟无采样数据）"));
        assert!(content.contains("- 主机：srv-1（服务器记录不存在）"));
    }

    fn event_po(seq: i64, payload: &str) -> EventRecordPo {
        EventRecordPo {
            id: uuid::Uuid::new_v4().to_string(),
            event_type: "TEXT".to_string(),
            agent_type: "main".to_string(),
            conversation_id: Some("conv-1".to_string()),
            agent_phase: None,
            visibility: None,
            payload: Some(payload.to_string()),
            sequence_no: seq,
            quest_id: Some("q1".to_string()),
            create_time: None,
        }
    }

    #[test]
    fn test_extract_last_assistant_text() {
        // create_time DESC（最新在前）：最后一条消息 m2 分两段，前面是旧消息 m1
        let events = vec![
            event_po(5, r#"{"type":"TEXT_MESSAGE_END","messageId":"m2"}"#),
            event_po(4, r#"{"type":"TEXT_MESSAGE_CONTENT","messageId":"m2","content":"建议重启服务"}"#),
            event_po(3, r#"{"type":"TEXT_MESSAGE_CONTENT","messageId":"m2","content":"原因：内存泄漏；"}"#),
            event_po(2, r#"{"type":"TEXT_MESSAGE_CONTENT","messageId":"m1","content":"旧消息"}"#),
            event_po(1, r#"{"type":"TEXT_MESSAGE_CONTENT","messageId":"m1","content":"更旧"}"#),
        ];
        assert_eq!(
            extract_last_assistant_text(&events).as_deref(),
            Some("原因：内存泄漏；建议重启服务")
        );
    }

    #[test]
    fn test_extract_last_assistant_text_skips_sub_agent() {
        let events = vec![
            event_po(3, r#"{"type":"TEXT_MESSAGE_CONTENT","messageId":"sub","content":"子智能体","subAgent":{"id":"s1"}}"#),
            event_po(2, r#"{"type":"TEXT_MESSAGE_CONTENT","messageId":"m1","content":"主智能体结论"}"#),
        ];
        assert_eq!(
            extract_last_assistant_text(&events).as_deref(),
            Some("主智能体结论")
        );
    }

    #[test]
    fn test_extract_last_assistant_text_empty() {
        assert_eq!(extract_last_assistant_text(&[]), None);
        let events = vec![event_po(1, r#"{"type":"RUN_STARTED"}"#)];
        assert_eq!(extract_last_assistant_text(&events), None);
    }
}
