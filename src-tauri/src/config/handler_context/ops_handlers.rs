//! 运维模式 6 个 Handler 的 src-tauri 侧实现（阶段 4b1）
//!
//! 对应设计文档: `docs/2026-07-29-服务器运维模式实施方案.md` §4.4 / §4.5 / §4.6 / §5.2
//!
//! 实现 crab-chatagent `handler::ops` 的六个 trait：
//! - [`TauriOpsServerHandler`]    服务器资产（直读 mapper + 凭证直存 ops_server.credential + 审计）
//! - [`TauriOpsMonitorHandler`]   监控告警（查询只读；reportAlert 落库告警并触发联动排查）
//! - [`TauriOpsExecHandler`]      远程执行（风险分级 → 人工确认 → SSH 执行 → 审计）
//! - [`TauriOpsFileHandler`]      远程文件（写/删前自动备份 → 确认流 → SSH → 审计）
//! - [`TauriOpsBackupHandler`]    备份管理（本地索引查询 + 确认流恢复）
//!
//! 所有方法为 sync 签名，内部经 `super::block_on_async` 桥接 async mapper 与 SSH 层。
//! AGUI 事件经 [`OpsEventSink`] 抽象推送，4b2 注入真正的 app.emit 闭包；为 None 时跳过。

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use serde_json::{json, Value};

use crab_chatagent::handler::{
    LocalDirEntryVo, LocalExecAcceptedVo, LocalExecHandler, LocalExecOutputVo,
    LocalExecRequestDto, LocalFileHandler, LocalGrepMatchVo, OpsAlertVo, OpsAuditBriefVo,
    OpsBackupHandler, OpsClusterOverviewVo, OpsExecAcceptedVo, OpsExecHandler, OpsExecOutputVo,
    OpsExecRequestDto, OpsFileHandler, OpsMetricSampleVo, OpsMonitorHandler,
    OpsRemoteBackupEntryVo, OpsRemoteDirEntryVo, OpsServerAddDto, OpsServerDetailVo,
    OpsServerHandler, OpsServerVo, OpsTestConnectionVo, OpsTopConsumerVo,
};

use crab_chatmodel::ToolOutputEmitter;

use crab_storage::{
    EventRecordMapper, EventRecordPo, OpsAlertMapper, OpsAlertPo, OpsAuditLogMapper,
    OpsAuditLogPo, OpsAuditQueryFilter, OpsServerMapper, OpsServerMetricMapper, OpsServerMetricPo,
    OpsServerPo, SystemConfigMapper,
};

use super::block_on_async;
use crate::commands::chat::stream_chat::{build_chat_ai_model_config, get_config_value};
use crate::config::file_backup::{
    FileBackupManager, BackupIndexEntry, BackupIndexReader, CHANGE_ADDED, CHANGE_DELETED,
    CHANGE_MODIFIED,
};
use crate::config::ops_alert_analyzer::OpsAlertAnalyzer;
use crate::config::ops_command_risk_judge::{
    blacklist_verdict, fallback_verdict, needs_confirmation, OpsCommandRiskJudge, OpsRiskVerdict,
    LEVEL_HIGH, LEVEL_LOW,
};
use crate::config::ops_confirm::{ConfirmOutcome, OpsConfirmManager};
use crate::config::ssh_connection_pool::{SshConnectionPool, TestConnectionResult};
use crate::constants::{OPS_AGENT_ID, OPS_WORKSPACE_ID};

// ─── 常量 ────────────────────────────────────────────────────

/// 远程返回内容 / 审计 output 截断上限（64KB）
const OUTPUT_MAX_BYTES: usize = 64 * 1024;
/// writeRemoteFile 单次内容上限（64KB）
const REMOTE_WRITE_MAX_BYTES: usize = 64 * 1024;
/// 单文件自动备份内容上限（1MB），超限不允许走文件工具
const REMOTE_BACKUP_MAX_BYTES: usize = 1024 * 1024;
/// execCommand 默认单台超时（秒）
const DEFAULT_EXEC_TIMEOUT_SEC: u64 = 120;

/// 远程备份索引的固定 questId / conversationId（运维备份统一归档到 back/ops/）
const OPS_BACKUP_QUEST_ID: &str = "ops";
const OPS_BACKUP_CONVERSATION_ID: &str = "ops-remote";

// AGUI 事件名（4b2 注入 sink 后生效）
pub const OPS_EVENT_PENDING: &str = "ops_command_pending";
pub const OPS_EVENT_CONFIRMED: &str = "ops_command_confirmed";
pub const OPS_EVENT_CANCELLED: &str = "ops_command_cancelled";
#[allow(dead_code)]
pub const OPS_EVENT_BLOCKED: &str = "ops_command_blocked";
pub const OPS_EVENT_FINISHED: &str = "ops_command_finished";
pub const OPS_EVENT_PROGRESS: &str = "ops_command_progress";
pub const OPS_EVENT_RISK: &str = "ops_command_risk";

// 审计状态
const AUDIT_SUCCESS: &str = "success";
const AUDIT_FAILED: &str = "failed";
const AUDIT_BLOCKED: &str = "blocked";

/// AGUI 事件发射器抽象：参数为 (事件名, payload)；4b2 注入 app.emit 闭包
pub type OpsEventSink = Arc<dyn Fn(&str, Value) + Send + Sync>;

// ─── 后台执行注册表 ──────────────────────────────────────────

/// 单个后台/前台执行的持有状态
pub struct ExecHolder {
    pub status: String,
    pub output: String,
    pub exit_code: Option<i32>,
    pub stop_flag: Arc<AtomicBool>,
    /// 涉及的服务器（stopExec 尽力 SIGTERM 用）
    pub server_ids: Vec<String>,
    pub command: String,
}

/// executor 注册表（executorId -> ExecHolder）
pub struct OpsExecutorRegistry {
    executors: Mutex<HashMap<String, Arc<Mutex<ExecHolder>>>>,
}

impl OpsExecutorRegistry {
    pub fn new() -> Self {
        Self {
            executors: Mutex::new(HashMap::new()),
        }
    }

    pub fn register(&self, executor_id: &str, server_ids: Vec<String>, command: &str) -> Arc<Mutex<ExecHolder>> {
        let holder = Arc::new(Mutex::new(ExecHolder {
            status: "pending".to_string(),
            output: String::new(),
            exit_code: None,
            stop_flag: Arc::new(AtomicBool::new(false)),
            server_ids,
            command: command.to_string(),
        }));
        self.executors
            .lock()
            .unwrap()
            .insert(executor_id.to_string(), holder.clone());
        holder
    }

    pub fn get(&self, executor_id: &str) -> Option<Arc<Mutex<ExecHolder>>> {
        self.executors.lock().unwrap().get(executor_id).cloned()
    }
}

// ─── 审计 ────────────────────────────────────────────────────

/// 审计写入入参（统一助手，见 write_audit）
pub struct OpsAuditEntry {
    pub session_id: Option<String>,
    pub server_id: String,
    pub server_name: String,
    /// 操作人：对话操作 'agent'，自动流程 'agent-auto'/'agent-cron'
    pub operator: String,
    pub intent: String,
    pub explanation: Option<String>,
    pub command: String,
    /// safe / low / medium / high / critical
    pub risk: String,
    /// success / failed / blocked / pending
    pub status: String,
    pub output: Option<String>,
    pub exit_code: Option<i64>,
    pub duration_ms: i64,
    /// 命令确认人（暂无用户体系，确认执行固定 'user'，未确认/自动流程 None）
    pub confirmed_by: Option<String>,
}

// ─── 共享依赖 ────────────────────────────────────────────────

/// 当前驱动上下文：由 ops 对话命令（4b2）在驱动智能体前设置，审计写入时取用
struct OpsDriveContext {
    /// 当前运维会话 ID（ops_chat_session.id）
    session_id: Option<String>,
    /// 审计操作人：对话 'agent'，自动排查 'agent-auto'，定时巡检 'agent-cron'
    operator: String,
    /// 当前 quest 绑定的服务器 ID 白名单：
    /// - `None`：不启用绑定校验（auto/cron、页面直连、未设置上下文）
    /// - `Some(set)`：仅允许操作集合内的服务器；`Some(空)` 表示会话未绑定任何服务器，拒绝全部
    ///   仅交互式会话（operator='agent'）注入；由 `authorize_server_id` 在工具执行前校验。
    allowed_server_ids: Option<HashSet<String>>,
}

/// 六个 handler 共享的依赖集合
pub struct OpsSharedDeps {
    pub ssh_pool: Arc<SshConnectionPool>,
    pub ops_server_mapper: Arc<dyn OpsServerMapper>,
    pub ops_server_metric_mapper: Arc<dyn OpsServerMetricMapper>,
    pub ops_alert_mapper: Arc<dyn OpsAlertMapper>,
    pub ops_audit_log_mapper: Arc<dyn OpsAuditLogMapper>,
    pub system_config_mapper: Arc<dyn SystemConfigMapper>,
    pub confirm_manager: Arc<OpsConfirmManager>,
    pub executor_registry: Arc<OpsExecutorRegistry>,
    event_sink: RwLock<Option<OpsEventSink>>,
    drive_context: Mutex<OpsDriveContext>,
    /// 告警联动排查器（§4.3），app_state 构建后注入；reportAlert 插告警后触发
    alert_analyzer: RwLock<Option<Arc<OpsAlertAnalyzer>>>,
    pub data_dir: PathBuf,
    pub resource_dir: PathBuf,
    risk_judge: tokio::sync::OnceCell<Option<Arc<OpsCommandRiskJudge>>>,
    /// 事件记录 Mapper（ops_command_* 事件持久化，历史回放用）
    event_record_mapper: Arc<dyn EventRecordMapper>,
    /// ops_command_* 事件持久化序号（与 AGUI 事件 sequence_no 独立计数）
    event_seq: AtomicI64,
}

impl OpsSharedDeps {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        ssh_pool: Arc<SshConnectionPool>,
        ops_server_mapper: Arc<dyn OpsServerMapper>,
        ops_server_metric_mapper: Arc<dyn OpsServerMetricMapper>,
        ops_alert_mapper: Arc<dyn OpsAlertMapper>,
        ops_audit_log_mapper: Arc<dyn OpsAuditLogMapper>,
        system_config_mapper: Arc<dyn SystemConfigMapper>,
        confirm_manager: Arc<OpsConfirmManager>,
        executor_registry: Arc<OpsExecutorRegistry>,
        data_dir: PathBuf,
        resource_dir: PathBuf,
        event_record_mapper: Arc<dyn EventRecordMapper>,
    ) -> Self {
        Self {
            ssh_pool,
            ops_server_mapper,
            ops_server_metric_mapper,
            ops_alert_mapper,
            ops_audit_log_mapper,
            system_config_mapper,
            confirm_manager,
            executor_registry,
            event_sink: RwLock::new(None),
            drive_context: Mutex::new(OpsDriveContext {
                session_id: None,
                operator: "agent".to_string(),
                allowed_server_ids: None,
            }),
            alert_analyzer: RwLock::new(None),
            data_dir,
            resource_dir,
            risk_judge: tokio::sync::OnceCell::new(),
            event_record_mapper,
            event_seq: AtomicI64::new(0),
        }
    }

    /// 推送 AGUI 事件并持久化到 event_record（历史回放用）；未注入 sink 时仅持久化
    pub fn emit(&self, event: &str, payload: Value) {
        self.persist_event(event, &payload);
        if let Some(sink) = self.event_sink.read().unwrap().as_ref() {
            sink(event, payload);
        }
    }

    /// 将 ops_command_* 事件持久化到 event_record 表，供历史回放重放命令审查卡片。
    ///
    /// payload 原始字段不含 `type`/`timestamp`，此处补充后存入 event_record.payload，
    /// 前端 replayHistory 据此重放命令卡片。无会话上下文（自动流程）时跳过。
    fn persist_event(&self, event: &str, payload: &Value) {
        let session_id = self.drive_context.lock().unwrap().session_id.clone();
        let Some(session_id) = session_id else {
            return;
        };
        let seq = self.event_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let mut enriched = match payload {
            Value::Object(ref map) => map.clone(),
            _ => serde_json::Map::new(),
        };
        enriched.insert("type".to_string(), Value::String(event.to_string()));
        enriched.insert(
            "timestamp".to_string(),
            Value::String(chrono::Utc::now().to_rfc3339()),
        );
        let now = chrono::Utc::now().to_rfc3339();
        let po = EventRecordPo {
            id: uuid::Uuid::new_v4().to_string(),
            agent_id: OPS_AGENT_ID.to_string(),
            event_type: event.to_string(),
            agent_type: "main".to_string(),
            conversation_id: Some(session_id.clone()),
            agent_phase: None,
            visibility: Some("SHOW".to_string()),
            payload: serde_json::to_string(&Value::Object(enriched)).ok(),
            sequence_no: seq,
            workspace_id: Some(OPS_WORKSPACE_ID.to_string()),
            quest_id: Some(session_id),
            create_time: Some(now),
        };
        let mapper = self.event_record_mapper.clone();
        if let Err(e) = block_on_async(mapper.insert(&po)) {
            tracing::warn!(event = event, error = %e, "[ops] ops_command 事件持久化失败");
        }
    }

    pub fn set_event_sink(&self, sink: Option<OpsEventSink>) {
        *self.event_sink.write().unwrap() = sink;
    }

    /// 注入告警联动排查器（app_state 构建 OpsAlertAnalyzer 后调用）
    pub fn set_alert_analyzer(&self, analyzer: Arc<OpsAlertAnalyzer>) {
        *self.alert_analyzer.write().unwrap() = Some(analyzer);
    }

    /// 取告警联动排查器（未注入时为 None，reportAlert 跳过自动排查触发）
    fn alert_analyzer(&self) -> Option<Arc<OpsAlertAnalyzer>> {
        self.alert_analyzer.read().unwrap().clone()
    }

    /// 设置当前驱动上下文（4b2 ops_chat_send / run_ops_agent_quest 驱动智能体前调用）
    ///
    /// `allowed_server_ids`：当前 quest 绑定的服务器白名单。
    /// - `None`：不启用绑定校验（自动排查 / 定时巡检）
    /// - `Some(set)`：仅允许操作集合内服务器（交互式会话注入；`Some(空)` 拒绝全部）
    pub fn set_context(
        &self,
        session_id: Option<String>,
        operator: &str,
        allowed_server_ids: Option<HashSet<String>>,
    ) {
        let mut ctx = self.drive_context.lock().unwrap();
        ctx.session_id = session_id;
        ctx.operator = operator.to_string();
        ctx.allowed_server_ids = allowed_server_ids;
    }

    /// 清理驱动上下文（仅当当前上下文仍属于该会话时；运行结束的守护任务调用）
    pub fn clear_context_if(&self, session_id: &str) {
        let mut ctx = self.drive_context.lock().unwrap();
        if ctx.session_id.as_deref() == Some(session_id) {
            ctx.session_id = None;
            ctx.operator = "agent".to_string();
            ctx.allowed_server_ids = None;
        }
    }

    /// 校验单个目标服务器是否在当前 quest 绑定的白名单内。
    ///
    /// - 上下文未设置白名单（`None`，如 auto/cron、页面直连、未驱动）-> 放行
    /// - 白名单为空集（会话未绑定任何服务器）-> 拒绝，提示先绑定服务器
    /// - 不在白名单内 -> 拒绝，提示仅能操作已绑定服务器
    ///
    /// 在 exec_command / 文件类工具 / 备份恢复执行前调用，与命令空值校验同级，
    /// 失败直接返回 Err，不进入风险判定 / 确认流 / 审计。
    pub fn authorize_server_id(&self, server_id: &str) -> Result<(), String> {
        let ctx = self.drive_context.lock().unwrap();
        match &ctx.allowed_server_ids {
            None => Ok(()),
            Some(set) if set.is_empty() => Err(
                "当前会话未绑定任何服务器，请先在会话右上角绑定目标服务器后再执行操作".to_string(),
            ),
            Some(set) if set.contains(server_id) => Ok(()),
            Some(_) => Err(format!(
                "服务器 {server_id} 未绑定到当前会话，仅能操作会话已绑定的服务器"
            )),
        }
    }

    /// 批量校验目标服务器（首个失败即返回）
    pub fn authorize_server_ids(&self, server_ids: &[String]) -> Result<(), String> {
        for id in server_ids {
            self.authorize_server_id(id)?;
        }
        Ok(())
    }

    /// 查询服务器资产，不存在返回 Err
    fn server_po(&self, server_id: &str) -> Result<OpsServerPo, String> {
        block_on_async(self.ops_server_mapper.get_by_id(server_id))
            .map_err(|e| format!("查询服务器失败: {e}"))?
            .ok_or_else(|| format!("服务器不存在: {server_id}"))
    }

    /// 统一审计写入（失败只告警不阻断主流程）；
    /// session_id / operator 以当前驱动上下文为准（entry 中的对应字段被覆盖，默认为 None/'agent'）
    fn write_audit(&self, entry: OpsAuditEntry) {
        let entry = {
            let ctx = self.drive_context.lock().unwrap();
            OpsAuditEntry {
                session_id: ctx.session_id.clone(),
                operator: ctx.operator.clone(),
                ..entry
            }
        };
        let po = OpsAuditLogPo {
            id: uuid::Uuid::new_v4().to_string(),
            session_id: entry.session_id,
            server_id: entry.server_id,
            server_name: entry.server_name,
            operator: entry.operator,
            intent: truncate_chars(&entry.intent, 300),
            explanation: entry.explanation,
            command: entry.command,
            risk: entry.risk,
            status: entry.status,
            output: entry.output.map(|o| truncate_output(&o)),
            exit_code: entry.exit_code,
            duration: entry.duration_ms,
            confirmed_by: entry.confirmed_by,
            create_time: None,
            update_time: None,
        };
        if let Err(e) = block_on_async(self.ops_audit_log_mapper.insert(&po)) {
            tracing::warn!(error = %e, "[ops] 审计写入失败");
        }
    }

    /// 懒构建风险判定器（try_new 模式，模型配置不完整返回 None 并缓存）
    fn risk_judge(&self) -> Option<Arc<OpsCommandRiskJudge>> {
        block_on_async(self.risk_judge.get_or_init(|| async {
            let mapper = self.system_config_mapper.clone();
            let vendor = get_config_value(&mapper, "modelVendor").await.unwrap_or_default();
            let name = get_config_value(&mapper, "modelName").await.unwrap_or_default();
            let url = get_config_value(&mapper, "modelUrl").await.unwrap_or_default();
            let api_key = get_config_value(&mapper, "apiKey").await.unwrap_or_default();
            if name.is_empty() {
                tracing::warn!("[ops] AI 模型未配置，风险判定回退本地规则");
                return None;
            }
            let config =
                build_chat_ai_model_config(&vendor, &name, &url, &api_key, &mapper).await;
            let chat_log_dir = if cfg!(debug_assertions) {
                Some(format!("{}/chatLog/ops-risk-judge", self.data_dir.to_string_lossy()))
            } else {
                None
            };
            OpsCommandRiskJudge::try_new(config, chat_log_dir)
        }))
        .clone()
    }

    /// 五级风险判定：本地黑名单先行（不依赖模型）→ 模型判定 → 本地规则回退
    pub fn judge_risk(&self, command: &str, intent: &str) -> OpsRiskVerdict {
        if let Some(v) = blacklist_verdict(command, intent) {
            return v;
        }
        match self.risk_judge() {
            Some(judge) => block_on_async(judge.judge(command, intent)),
            None => fallback_verdict(command, intent),
        }
    }

    /// 读取脚本确认执行等级配置（默认 low：低及其以上需要确认）
    pub fn get_confirm_level(&self) -> String {
        block_on_async(async {
            get_config_value(&self.system_config_mapper, "opsScriptConfirmLevel")
                .await
                .unwrap_or_else(|| "low".to_string())
        })
    }

    /// 人工确认流：推送「待确认」事件 → 等待确认（5 分钟超时自动取消）。
    /// 落库事件统一携带 risk（风险等级）+ execStrategy（confirm/cancel）+ cancelReason（取消原因）。
    fn await_confirmation(&self, message_id: &str, pending_payload: Value) -> ConfirmOutcome {
        let risk = pending_payload
            .get("risk")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown")
            .to_string();
        self.emit(
            OPS_EVENT_PENDING,
            command_event_payload(pending_payload, &risk, "confirm", None),
        );
        let session_id = self.drive_context.lock().unwrap().session_id.clone();
        let rx = self.confirm_manager.register(message_id, session_id);
        let outcome = block_on_async(OpsConfirmManager::wait(rx));
        match outcome {
            ConfirmOutcome::Confirmed => {
                self.emit(
                    OPS_EVENT_CONFIRMED,
                    command_event_payload(
                        json!({ "messageId": message_id }),
                        &risk,
                        "confirm",
                        None,
                    ),
                );
            }
            ConfirmOutcome::Cancelled { ref reason } => {
                let reason_text = reason
                    .clone()
                    .unwrap_or_else(|| "用户取消".to_string());
                self.emit(
                    OPS_EVENT_CANCELLED,
                    command_event_payload(
                        json!({
                            "messageId": message_id,
                            "reason": reason_text.clone(),
                        }),
                        &risk,
                        "cancel",
                        Some(&reason_text),
                    ),
                );
            }
            ConfirmOutcome::Timeout => {
                self.emit(
                    OPS_EVENT_CANCELLED,
                    command_event_payload(
                        json!({
                            "messageId": message_id,
                            "reason": "确认超时（5 分钟）自动取消"
                        }),
                        &risk,
                        "cancel",
                        Some("确认超时（5 分钟）自动取消"),
                    ),
                );
            }
        }
        outcome
    }
}

// ─── 工具函数 ────────────────────────────────────────────────

/// 输出截断（64KB，超出标注 ...[truncated]）
fn truncate_output(s: &str) -> String {
    if s.len() <= OUTPUT_MAX_BYTES {
        return s.to_string();
    }
    let mut end = OUTPUT_MAX_BYTES;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...[truncated]", &s[..end])
}

/// 按字符数截断（审计 intent 等定长字段）
fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        s.chars().take(max).collect()
    }
}

/// 执行策略：auto 自动执行 / confirm 确认执行 / cancel 取消执行。
/// confirmed_by == "user" 表示经过人工确认后执行；status == "cancelled" 表示中途取消。
fn exec_strategy(confirmed_by: &str, status: &str) -> &'static str {
    if status == "cancelled" {
        "cancel"
    } else if confirmed_by == "user" {
        "confirm"
    } else {
        "auto"
    }
}

/// 为命令事件 payload 补充公共字段并返回新 payload：
/// - `risk`：风险等级（safe / low / medium / high / critical）
/// - `execStrategy`：执行策略（auto 自动执行 / confirm 确认执行 / cancel 取消执行）
/// - `cancelReason`：取消原因（仅取消事件携带）
fn command_event_payload(
    base: Value,
    risk: &str,
    strategy: &str,
    cancel_reason: Option<&str>,
) -> Value {
    let mut map = match base {
        Value::Object(m) => m,
        _ => serde_json::Map::new(),
    };
    map.insert("risk".to_string(), Value::String(risk.to_string()));
    map.insert(
        "execStrategy".to_string(),
        Value::String(strategy.to_string()),
    );
    if let Some(r) = cancel_reason {
        map.insert("cancelReason".to_string(), Value::String(r.to_string()));
    }
    Value::Object(map)
}

/// 前端 authType 归一化：privateKey → private_key（与 commands/ops.rs 一致）
fn normalize_auth_type(auth_type: &str) -> String {
    match auth_type {
        "privateKey" => "private_key".to_string(),
        other => other.to_string(),
    }
}

fn now_string() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

/// 数据库 status → VO status：warning → alerting
fn map_server_status(status: &str) -> String {
    match status {
        "warning" => "alerting".to_string(),
        other => other.to_string(),
    }
}

fn server_po_to_vo(po: &OpsServerPo, latest: Option<&OpsServerMetricPo>) -> OpsServerVo {
    OpsServerVo {
        id: po.id.clone(),
        name: po.name.clone(),
        host: po.host.clone(),
        port: po.port as u16,
        username: po.username.clone(),
        os: if po.distro.is_empty() {
            None
        } else {
            Some(po.distro.clone())
        },
        tags: po
            .tags
            .split(',')
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect(),
        location: if po.location.is_empty() {
            None
        } else {
            Some(po.location.clone())
        },
        status: map_server_status(&po.status),
        cpu_percent: latest.map(|m| m.cpu),
        memory_percent: latest.map(|m| m.memory),
        disk_percent: latest.map(|m| m.disk),
    }
}

fn metric_po_to_vo(po: &OpsServerMetricPo) -> OpsMetricSampleVo {
    OpsMetricSampleVo {
        server_id: po.server_id.clone(),
        timestamp: po.create_time.clone().unwrap_or_default(),
        cpu_percent: Some(po.cpu),
        memory_percent: Some(po.memory),
        disk_percent: Some(po.disk),
        load_avg: if po.load_avg.is_empty() {
            None
        } else {
            Some(po.load_avg.clone())
        },
        net_in_kbps: Some(po.net_in),
        net_out_kbps: Some(po.net_out),
    }
}

/// 连接测试结果回写（与 commands/ops.rs write_back_test_result 同逻辑）
async fn write_back_test_result(
    ops_server_mapper: &Arc<dyn OpsServerMapper>,
    server_id: &str,
    result: &TestConnectionResult,
) {
    if result.ok {
        if let Ok(Some(mut po)) = ops_server_mapper.get_by_id(server_id).await {
            po.distro = result.distro.clone();
            po.status = "online".to_string();
            po.last_connected_at = Some(now_string());
            if let Err(e) = ops_server_mapper.update(&po).await {
                tracing::warn!(server_id, error = %e, "[ops] 回写服务器发行版失败");
            }
        }
    } else if let Err(e) = ops_server_mapper
        .update_status(server_id, "offline", None)
        .await
    {
        tracing::warn!(server_id, error = %e, "[ops] 回写服务器离线状态失败");
    }
}

/// 路径/参数注入校验：禁 `;` `|` `` ` `` `$()` `>` `<` `"` 换行
fn validate_no_injection(s: &str) -> Result<(), String> {
    for bad in [";", "|", "`", "$(", ">", "<", "\"", "\n", "\r"] {
        if s.contains(bad) {
            return Err(format!("参数含非法字符 {:?}（禁止 ; | ` $() > < \" 换行）", bad));
        }
    }
    Ok(())
}

/// 远程路径校验：必须绝对路径 + 注入校验
fn validate_remote_path(path: &str) -> Result<(), String> {
    if !path.starts_with('/') {
        return Err(format!("路径必须为绝对路径: {path}"));
    }
    validate_no_injection(path)
}

/// 远程文件本地备份（§4.6 写前快照；备份失败中止操作）
fn backup_remote(
    deps: &OpsSharedDeps,
    path: &str,
    server_id: &str,
    old: Option<&[u8]>,
    new: Option<&[u8]>,
    change_type: &str,
) -> Result<(), String> {
    let mgr = FileBackupManager::new(
        &deps.data_dir.to_string_lossy(),
        OPS_BACKUP_QUEST_ID,
        OPS_BACKUP_CONVERSATION_ID,
    )
    .ok_or_else(|| "备份管理器初始化失败".to_string())?;
    mgr.backup_change_remote(path, server_id, old, new, change_type)
        .map_err(|e| format!("远程文件备份失败，操作已中止: {e}"))
}

/// SSH 执行 + 审计（confirmed_remote_mutation 的执行段；页面直连恢复复用）
fn exec_remote_and_audit(
    deps: &Arc<OpsSharedDeps>,
    po: &OpsServerPo,
    tool_command: &str,
    intent: &str,
    verdict: &OpsRiskVerdict,
    remote_cmd: &str,
    confirmed_by: Option<&str>,
) -> Result<(), String> {
    let started = std::time::Instant::now();
    let audit = |status: &str, output: Option<String>, exit_code: Option<i64>, duration: i64| {
        deps.write_audit(OpsAuditEntry {
            session_id: None,
            server_id: po.id.clone(),
            server_name: po.name.clone(),
            operator: "agent".to_string(),
            intent: intent.to_string(),
            explanation: Some(verdict.explanation.clone()),
            command: tool_command.to_string(),
            risk: verdict.level.clone(),
            status: status.to_string(),
            output,
            exit_code,
            duration_ms: duration,
            confirmed_by: confirmed_by.map(|s| s.to_string()),
        });
    };

    match block_on_async(deps.ssh_pool.exec(&po.id, remote_cmd, None)) {
        Ok(result) => {
            let output = format!("{}{}", result.stdout, result.stderr);
            let status = if result.exit_code == 0 {
                AUDIT_SUCCESS
            } else {
                AUDIT_FAILED
            };
            audit(status, Some(output), Some(result.exit_code as i64), result.duration_ms as i64);
            if result.exit_code == 0 {
                Ok(())
            } else {
                Err(format!(
                    "远程执行失败 (exit={}): {}",
                    result.exit_code,
                    truncate_chars(result.stderr.trim(), 300)
                ))
            }
        }
        Err(e) => {
            audit(AUDIT_FAILED, Some(e.clone()), None, started.elapsed().as_millis() as i64);
            Err(format!("SSH 执行失败: {e}"))
        }
    }
}

/// 文件类变更的确认流 + 审计公共骨架
///
/// 读取 `opsScriptConfirmLevel` 配置，根据 `verdict.level` 与阈值比较：
/// - 无需确认 → 直接 SSH 执行 + 审计（confirmed_by = auto）
/// - 需要确认 → 推送「待确认」事件 → 等待人工确认 → SSH 执行 + 审计（confirmed_by = user）
///
/// 任何阶段失败/取消均写好审计后返回 Err。
#[allow(clippy::too_many_arguments)]
fn confirmed_remote_mutation(
    deps: &Arc<OpsSharedDeps>,
    po: &OpsServerPo,
    tool_command: &str,
    intent: &str,
    verdict: &OpsRiskVerdict,
    remote_cmd: &str,
) -> Result<(), String> {
    // 读取脚本确认执行等级配置，根据阈值判断是否需要人工确认
    let confirm_level = deps.get_confirm_level();
    if !needs_confirmation(&verdict.level, &confirm_level) {
        return exec_remote_and_audit(
            deps,
            po,
            tool_command,
            intent,
            verdict,
            remote_cmd,
            Some("auto"),
        );
    }

    // 需要确认：推送「待确认」事件，等待人工确认
    let message_id = uuid::Uuid::new_v4().to_string();
    let payload = json!({
        "messageId": message_id,
        "serverIds": [po.id],
        "serverNames": [po.name],
        "command": tool_command,
        "intent": intent,
        "risk": verdict.level,
        "explanation": verdict.explanation,
        "impact": verdict.impact,
    });

    match deps.await_confirmation(&message_id, payload) {
        ConfirmOutcome::Confirmed => {}
        outcome => {
            let reason = match outcome {
                ConfirmOutcome::Cancelled { reason } => match reason {
                    Some(r) if !r.trim().is_empty() => {
                        format!("操作失败，原因：{}", r.trim())
                    }
                    _ => "用户取消，操作未执行".to_string(),
                },
                _ => "确认超时自动取消，操作未执行".to_string(),
            };
            deps.write_audit(OpsAuditEntry {
                session_id: None,
                server_id: po.id.clone(),
                server_name: po.name.clone(),
                operator: "agent".to_string(),
                intent: intent.to_string(),
                explanation: Some(verdict.explanation.clone()),
                command: tool_command.to_string(),
                risk: verdict.level.clone(),
                status: AUDIT_BLOCKED.to_string(),
                output: Some(reason.clone()),
                exit_code: None,
                duration_ms: 0,
                confirmed_by: None,
            });
            return Err(reason);
        }
    }

    exec_remote_and_audit(deps, po, tool_command, intent, verdict, remote_cmd, Some("user"))
}

// ─── server（服务器资产） ────────────────────────────────────

pub struct TauriOpsServerHandler {
    deps: Arc<OpsSharedDeps>,
}

impl TauriOpsServerHandler {
    pub fn new(deps: Arc<OpsSharedDeps>) -> Self {
        Self { deps }
    }
}

impl OpsServerHandler for TauriOpsServerHandler {
    fn list_servers(
        &self,
        keyword: Option<&str>,
        tag: Option<&str>,
    ) -> Result<Vec<OpsServerVo>, String> {
        let servers = block_on_async(async {
            match keyword {
                Some(kw) if !kw.trim().is_empty() => {
                    self.deps.ops_server_mapper.select_by_keyword(kw.trim()).await
                }
                _ => self.deps.ops_server_mapper.select_all().await,
            }
        })
        .map_err(|e| format!("查询服务器列表失败: {e}"))?;

        let latest = block_on_async(self.deps.ops_server_metric_mapper.select_latest_all())
            .unwrap_or_default();
        let latest_map: HashMap<&str, &OpsServerMetricPo> =
            latest.iter().map(|m| (m.server_id.as_str(), m)).collect();

        let tag = tag.map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
        Ok(servers
            .iter()
            .filter(|po| {
                tag.as_ref().map_or(true, |t| {
                    po.tags
                        .split(',')
                        .map(|x| x.trim())
                        .any(|x| !x.is_empty() && x == t)
                })
            })
            .map(|po| server_po_to_vo(po, latest_map.get(po.id.as_str()).copied()))
            .collect())
    }

    fn get_server(&self, server_id: &str) -> Result<Option<OpsServerDetailVo>, String> {
        let po = match block_on_async(self.deps.ops_server_mapper.get_by_id(server_id))
            .map_err(|e| format!("查询服务器失败: {e}"))?
        {
            Some(po) => po,
            None => return Ok(None),
        };

        let latest = block_on_async(self.deps.ops_server_metric_mapper.select_latest_all())
            .unwrap_or_default();
        let latest_metric = latest
            .iter()
            .find(|m| m.server_id == po.id)
            .map(metric_po_to_vo);

        let page = block_on_async(self.deps.ops_audit_log_mapper.select_page(
            &OpsAuditQueryFilter {
                server_id: Some(server_id.to_string()),
                page: 1,
                size: 5,
                ..Default::default()
            },
        ))
        .map_err(|e| format!("查询审计日志失败: {e}"))?;

        let recent_operations = page
            .records
            .iter()
            .map(|r| OpsAuditBriefVo {
                time: r.create_time.clone().unwrap_or_default(),
                tool: r
                    .command
                    .split(' ')
                    .next()
                    .filter(|t| t.ends_with("File") || t.ends_with("Backup") || *t == "execCommand")
                    .unwrap_or("execCommand")
                    .to_string(),
                intent: r.intent.clone(),
                result: r.status.clone(),
            })
            .collect();

        Ok(Some(OpsServerDetailVo {
            server: server_po_to_vo(&po, None),
            latest_metric,
            recent_operations,
        }))
    }

    fn add_server(&self, request: OpsServerAddDto) -> Result<String, String> {
        if request.name.trim().is_empty() || request.host.trim().is_empty() {
            return Err("主机名与地址不能为空".to_string());
        }
        if request.credential.is_empty() {
            return Err("凭证不能为空".to_string());
        }

        let server_id = uuid::Uuid::new_v4().to_string();
        let now = now_string();

        let port = request.port.unwrap_or(22) as i64;
        // 凭证直存 ops_server.credential（同 commands/ops.rs ops_server_add）
        let po = OpsServerPo {
            id: server_id.clone(),
            name: request.name.trim().to_string(),
            host: request.host.trim().to_string(),
            port,
            username: request.username.trim().to_string(),
            auth_type: normalize_auth_type(&request.auth_type),
            credential: Some(request.credential),
            distro: String::new(),
            tags: request.tags.unwrap_or_default(),
            location: request.location.unwrap_or_default(),
            status: "offline".to_string(),
            last_connected_at: None,
            create_time: Some(now.clone()),
            update_time: Some(now),
            notify_channel_ids: String::new(),
            group_id: String::new(),
            env: "unknown".to_string(),
        };
        block_on_async(self.deps.ops_server_mapper.insert(&po))
            .map_err(|e| format!("写入服务器资产失败: {e}"))?;

        // 后台自动连接测试并回写 distro/status
        {
            let pool = self.deps.ssh_pool.clone();
            let mapper = self.deps.ops_server_mapper.clone();
            let sid = server_id.clone();
            block_on_async(async move {
                tokio::spawn(async move {
                    match pool.test_connection(&sid).await {
                        Ok(result) => write_back_test_result(&mapper, &sid, &result).await,
                        Err(e) => {
                            tracing::warn!(server_id = sid, error = %e, "[ops] 自动连接测试失败")
                        }
                    }
                });
            });
        }

        self.deps.write_audit(OpsAuditEntry {
            session_id: None,
            server_id: server_id.clone(),
            server_name: po.name.clone(),
            operator: "agent".to_string(),
            intent: format!("新增服务器资产 {}({}:{})", po.name, po.host, po.port),
            explanation: None,
            command: format!("addServer {} {}:{}", po.name, po.host, po.port),
            risk: LEVEL_LOW.to_string(),
            status: AUDIT_SUCCESS.to_string(),
            output: None,
            exit_code: None,
            duration_ms: 0,
            confirmed_by: Some("user".to_string()),
        });

        Ok(server_id)
    }

    fn update_server(&self, server_id: &str, fields: Value) -> Result<(), String> {
        let mut po = self.deps.server_po(server_id)?;

        let obj = fields
            .as_object()
            .ok_or_else(|| "fields 必须为 JSON 对象".to_string())?;
        let get_str = |key: &str| -> Option<String> {
            obj.get(key).and_then(|v| match v {
                Value::String(s) => Some(s.clone()),
                Value::Array(arr) => Some(
                    arr.iter()
                        .filter_map(|x| x.as_str())
                        .collect::<Vec<_>>()
                        .join(","),
                ),
                _ => None,
            })
        };

        if let Some(v) = get_str("name") {
            po.name = v;
        }
        if let Some(v) = get_str("tags") {
            po.tags = v;
        }
        if let Some(v) = get_str("location") {
            po.location = v;
        }
        if let Some(v) = get_str("username") {
            po.username = v;
        }
        if let Some(v) = obj.get("port").and_then(|v| v.as_u64()) {
            po.port = v as i64;
        }

        block_on_async(self.deps.ops_server_mapper.update(&po))
            .map_err(|e| format!("更新服务器失败: {e}"))?;
        // 连接信息可能已变更，断开缓存会话强制重连
        block_on_async(self.deps.ssh_pool.disconnect(server_id));

        self.deps.write_audit(OpsAuditEntry {
            session_id: None,
            server_id: po.id.clone(),
            server_name: po.name.clone(),
            operator: "agent".to_string(),
            intent: format!("修改服务器资产信息：{}", fields),
            explanation: None,
            command: format!("updateServer {}", po.id),
            risk: LEVEL_LOW.to_string(),
            status: AUDIT_SUCCESS.to_string(),
            output: None,
            exit_code: None,
            duration_ms: 0,
            confirmed_by: Some("user".to_string()),
        });
        Ok(())
    }

    fn remove_server(&self, server_id: &str) -> Result<(), String> {
        let po = self.deps.server_po(server_id)?;

        block_on_async(self.deps.ssh_pool.disconnect(server_id));
        block_on_async(self.deps.ops_server_mapper.delete(server_id))
            .map_err(|e| format!("删除服务器失败: {e}"))?;
        // 凭证随 ops_server 行一并删除；关联指标、告警清理（审计保留）
        let _ = block_on_async(self.deps.ops_server_metric_mapper.delete_by_server(server_id));
        let _ = block_on_async(self.deps.ops_alert_mapper.delete_by_server(server_id));

        self.deps.write_audit(OpsAuditEntry {
            session_id: None,
            server_id: po.id.clone(),
            server_name: po.name.clone(),
            operator: "agent".to_string(),
            intent: format!("删除服务器资产 {}({}:{})", po.name, po.host, po.port),
            explanation: None,
            command: format!("removeServer {}", po.id),
            risk: LEVEL_HIGH.to_string(),
            status: AUDIT_SUCCESS.to_string(),
            output: None,
            exit_code: None,
            duration_ms: 0,
            confirmed_by: Some("user".to_string()),
        });
        Ok(())
    }

    fn test_connection(&self, server_id: &str) -> Result<OpsTestConnectionVo, String> {
        self.deps.server_po(server_id)?;
        // 强制新建连接做测试
        block_on_async(self.deps.ssh_pool.disconnect(server_id));
        let result = block_on_async(self.deps.ssh_pool.test_connection(server_id))?;
        block_on_async(write_back_test_result(
            &self.deps.ops_server_mapper,
            server_id,
            &result,
        ));
        Ok(OpsTestConnectionVo {
            success: result.ok,
            latency_ms: Some(result.latency_ms),
            os_release: if result.distro.is_empty() {
                None
            } else {
                Some(result.distro)
            },
            error: result.error,
        })
    }
}

// ─── monitor（监控告警；reportAlert 是唯一写操作，仅落库告警） ──

pub struct TauriOpsMonitorHandler {
    deps: Arc<OpsSharedDeps>,
}

impl TauriOpsMonitorHandler {
    pub fn new(deps: Arc<OpsSharedDeps>) -> Self {
        Self { deps }
    }
}

impl OpsMonitorHandler for TauriOpsMonitorHandler {
    fn query_metrics(
        &self,
        server_id: &str,
        minutes: u32,
    ) -> Result<Vec<OpsMetricSampleVo>, String> {
        let minutes = minutes.clamp(1, 1440) as i64;
        let end = chrono::Utc::now();
        let start = end - chrono::Duration::minutes(minutes);
        let fmt = "%Y-%m-%d %H:%M:%S";
        let rows = block_on_async(
            self.deps.ops_server_metric_mapper.select_by_server_time_range(
                server_id,
                &start.format(fmt).to_string(),
                &end.format(fmt).to_string(),
            ),
        )
        .map_err(|e| format!("查询指标失败: {e}"))?;
        Ok(rows.iter().map(metric_po_to_vo).collect())
    }

    fn cluster_overview(&self) -> Result<OpsClusterOverviewVo, String> {
        let counts = block_on_async(self.deps.ops_server_mapper.count_group_by_status())
            .map_err(|e| format!("统计服务器状态失败: {e}"))?;
        let count_of = |status: &str| {
            counts
                .iter()
                .find(|(s, _)| s == status)
                .map(|(_, c)| *c as u32)
                .unwrap_or(0)
        };
        let online = count_of("online");
        let alerting = count_of("warning");
        let offline = count_of("offline");

        let latest = block_on_async(self.deps.ops_server_metric_mapper.select_latest_all())
            .unwrap_or_default();
        let avg = |f: fn(&OpsServerMetricPo) -> f64| {
            if latest.is_empty() {
                None
            } else {
                Some(latest.iter().map(f).sum::<f64>() / latest.len() as f64)
            }
        };

        let servers = block_on_async(self.deps.ops_server_mapper.select_all()).unwrap_or_default();
        let name_map: HashMap<&str, &str> =
            servers.iter().map(|s| (s.id.as_str(), s.name.as_str())).collect();

        // TOP 占用：每台取 CPU/内存/磁盘中的最高值，降序取前 5
        let mut tops: Vec<OpsTopConsumerVo> = latest
            .iter()
            .map(|m| {
                let (metric, value) = if m.cpu >= m.memory && m.cpu >= m.disk {
                    ("cpu", m.cpu)
                } else if m.memory >= m.disk {
                    ("memory", m.memory)
                } else {
                    ("disk", m.disk)
                };
                OpsTopConsumerVo {
                    server_id: m.server_id.clone(),
                    server_name: name_map
                        .get(m.server_id.as_str())
                        .map(|s| s.to_string())
                        .unwrap_or_default(),
                    metric: metric.to_string(),
                    value_percent: value,
                }
            })
            .collect();
        tops.sort_by(|a, b| {
            b.value_percent
                .partial_cmp(&a.value_percent)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        tops.truncate(5);

        Ok(OpsClusterOverviewVo {
            total: online + alerting + offline,
            online,
            alerting,
            offline,
            avg_cpu_percent: avg(|m| m.cpu),
            avg_memory_percent: avg(|m| m.memory),
            avg_disk_percent: avg(|m| m.disk),
            top_consumers: tops,
        })
    }

    fn list_alerts(
        &self,
        server_id: Option<&str>,
        level: Option<&str>,
        include_resolved: bool,
    ) -> Result<Vec<OpsAlertVo>, String> {
        let mut alerts = block_on_async(self.deps.ops_alert_mapper.select_unresolved(server_id))
            .map_err(|e| format!("查询告警失败: {e}"))?;
        if include_resolved {
            let mut resolved =
                block_on_async(self.deps.ops_alert_mapper.select_resolved(server_id, 50))
                    .map_err(|e| format!("查询告警失败: {e}"))?;
            alerts.append(&mut resolved);
        }

        let servers = block_on_async(self.deps.ops_server_mapper.select_all()).unwrap_or_default();
        let name_map: HashMap<&str, &str> =
            servers.iter().map(|s| (s.id.as_str(), s.name.as_str())).collect();

        Ok(alerts
            .iter()
            .filter(|a| level.map_or(true, |l| a.level == l))
            .map(|a| OpsAlertVo {
                id: a.id.clone(),
                server_id: a.server_id.clone(),
                server_name: name_map.get(a.server_id.as_str()).map(|s| s.to_string()),
                level: a.level.clone(),
                metric: None,
                message: a.message.clone(),
                analysis: a.analysis.clone(),
                resolved: a.resolved != 0,
                create_time: a.create_time.clone().unwrap_or_default(),
                resolve_time: if a.resolved != 0 {
                    a.update_time.clone()
                } else {
                    None
                },
            })
            .collect())
    }

    fn report_alert(&self, server_id: &str, level: &str, message: &str) -> Result<String, String> {
        if !matches!(level, "critical" | "warning" | "info") {
            return Err(format!(
                "level 参数非法，仅支持 critical / warning / info: {level}"
            ));
        }
        self.deps.server_po(server_id)?;

        let alert = OpsAlertPo {
            id: uuid::Uuid::new_v4().to_string(),
            server_id: server_id.to_string(),
            level: level.to_string(),
            message: message.to_string(),
            resolved: 0,
            analyze_status: "pending".to_string(),
            analysis: None,
            create_time: None,
            update_time: None,
            resolved_at: None,
        };
        block_on_async(self.deps.ops_alert_mapper.insert(&alert))
            .map_err(|e| format!("插入告警失败: {e}"))?;

        // 走 §4.3 联动排查（防抖天然生效）；未注入排查器时跳过
        if let Some(analyzer) = self.deps.alert_analyzer() {
            let alert_id = alert.id.clone();
            tokio::spawn(async move {
                analyzer.on_alert_created(alert_id).await;
            });
        }
        Ok(alert.id)
    }
}

// ─── exec（远程执行） ────────────────────────────────────────

pub struct TauriOpsExecHandler {
    deps: Arc<OpsSharedDeps>,
}

impl TauriOpsExecHandler {
    pub fn new(deps: Arc<OpsSharedDeps>) -> Self {
        Self { deps }
    }
}

/// 逐台串行执行（前后台共用），结束后更新注册表并推送完成事件
#[allow(clippy::too_many_arguments)]
async fn run_exec_all(
    deps: Arc<OpsSharedDeps>,
    executor_id: String,
    holder: Arc<Mutex<ExecHolder>>,
    servers: Vec<OpsServerPo>,
    command: String,
    intent: String,
    verdict: OpsRiskVerdict,
    per_server_timeout: u64,
    confirmed_by: String,
    output_emitter: Option<ToolOutputEmitter>,
) -> (String, String, Option<i32>) {
    let mut agg = String::new();
    let mut last_exit: Option<i32> = None;
    let mut overall_ok = true;
    let mut stopped = false;

    for po in &servers {
        if holder.lock().unwrap().stop_flag.load(Ordering::Relaxed) {
            agg.push_str("\n===== 已手动停止，剩余服务器未执行 =====\n");
            overall_ok = false;
            stopped = true;
            break;
        }

        let header = format!("\n===== {} ({}) =====\n", po.name, po.id);
        agg.push_str(&header);
        // 实时上报服务器分隔头（TOOL_CALL_CHUNK），便于前端区分多台输出
        if let Some(em) = &output_emitter {
            em(&header, "system");
        }

        let exec_result = tokio::time::timeout(
            std::time::Duration::from_secs(per_server_timeout),
            deps.ssh_pool.exec(&po.id, &command, output_emitter.clone()),
        )
        .await;

        match exec_result {
            Ok(Ok(result)) => {
                let output = format!("{}{}", result.stdout, result.stderr);
                agg.push_str(&output);
                if !output.ends_with('\n') {
                    agg.push('\n');
                }
                last_exit = Some(result.exit_code);
                if result.exit_code != 0 {
                    overall_ok = false;
                }
                deps.write_audit(OpsAuditEntry {
                    session_id: None,
                    server_id: po.id.clone(),
                    server_name: po.name.clone(),
                    operator: "agent".to_string(),
                    intent: intent.clone(),
                    explanation: Some(verdict.explanation.clone()),
                    command: command.clone(),
                    risk: verdict.level.clone(),
                    status: if result.exit_code == 0 {
                        AUDIT_SUCCESS.to_string()
                    } else {
                        AUDIT_FAILED.to_string()
                    },
                    output: Some(output),
                    exit_code: Some(result.exit_code as i64),
                    duration_ms: result.duration_ms as i64,
                    confirmed_by: Some(confirmed_by.clone()),
                });
            }
            Ok(Err(e)) => {
                overall_ok = false;
                agg.push_str(&format!("[SSH 执行失败: {}]\n", e));
                deps.write_audit(OpsAuditEntry {
                    session_id: None,
                    server_id: po.id.clone(),
                    server_name: po.name.clone(),
                    operator: "agent".to_string(),
                    intent: intent.clone(),
                    explanation: Some(verdict.explanation.clone()),
                    command: command.clone(),
                    risk: verdict.level.clone(),
                    status: AUDIT_FAILED.to_string(),
                    output: Some(e),
                    exit_code: None,
                    duration_ms: 0,
                    confirmed_by: Some(confirmed_by.clone()),
                });
            }
            Err(_) => {
                overall_ok = false;
                let msg = format!("单台执行超过 {} 秒超时", per_server_timeout);
                agg.push_str(&format!("[{}]\n", msg));
                deps.write_audit(OpsAuditEntry {
                    session_id: None,
                    server_id: po.id.clone(),
                    server_name: po.name.clone(),
                    operator: "agent".to_string(),
                    intent: intent.clone(),
                    explanation: Some(verdict.explanation.clone()),
                    command: command.clone(),
                    risk: verdict.level.clone(),
                    status: AUDIT_FAILED.to_string(),
                    output: Some(msg),
                    exit_code: None,
                    duration_ms: per_server_timeout as i64 * 1000,
                    confirmed_by: Some(confirmed_by.clone()),
                });
            }
        }

        // 中间输出同步到注册表，供 getExecOutput 轮询
        holder.lock().unwrap().output = truncate_output(&agg);
    }

    let status = if stopped {
        "cancelled"
    } else if overall_ok {
        "completed"
    } else {
        "failed"
    };
    let output = truncate_output(&agg);
    {
        let mut h = holder.lock().unwrap();
        h.status = status.to_string();
        h.output = output.clone();
        h.exit_code = last_exit;
    }
    let strategy = exec_strategy(&confirmed_by, &status);
    deps.emit(
        OPS_EVENT_FINISHED,
        command_event_payload(
            json!({ "executorId": executor_id, "status": status, "output": output }),
            &verdict.level,
            strategy,
            None,
        ),
    );
    (status.to_string(), output, last_exit)
}

impl OpsExecHandler for TauriOpsExecHandler {
    fn exec_command(&self, request: OpsExecRequestDto) -> Result<OpsExecAcceptedVo, String> {
        if request.command.trim().is_empty() {
            return Err("命令不能为空".to_string());
        }
        if request.server_ids.is_empty() {
            return Err("目标服务器不能为空".to_string());
        }
        let timeout_sec = request
            .timeout_sec
            .unwrap_or(DEFAULT_EXEC_TIMEOUT_SEC)
            .max(1);

        // 绑定校验：目标服务器必须全部在当前 quest 绑定的白名单内（未启用校验时放行）
        self.deps.authorize_server_ids(&request.server_ids)?;

        // 目标服务器逐台校验（serverId 必须为库中存在的资产）
        let mut servers = Vec::with_capacity(request.server_ids.len());
        for id in &request.server_ids {
            servers.push(self.deps.server_po(id)?);
        }

        let executor_id = uuid::Uuid::new_v4().to_string();
        let holder = self.deps.executor_registry.register(
            &executor_id,
            request.server_ids.clone(),
            &request.command,
        );

        // 工具执行期间由 ReAct 引擎注入的实时输出发射器（TOOL_CALL_CHUNK 通道）；
        // 经 block_on_async / spawn 后 task_local 不可见，故在此同步上下文提前取出显式传递。
        let output_emitter = crab_chatmodel::current_tool_output_emitter();

        // 五级风险判定（本地黑名单先行，不依赖模型可用性）
        let verdict = self.deps.judge_risk(&request.command, &request.intent);

        // 读取脚本确认执行等级配置，根据阈值判断是否需要人工确认
        let confirm_level = self.deps.get_confirm_level();
        let mut confirmed_by = "auto".to_string();

        if needs_confirmation(&verdict.level, &confirm_level) {
            // 需要确认：推送「待确认」事件，等待人工确认
            let message_id = uuid::Uuid::new_v4().to_string();
            let payload = json!({
                "messageId": message_id,
                "executorId": executor_id,
                "serverIds": request.server_ids,
                "serverNames": servers.iter().map(|p| p.name.clone()).collect::<Vec<_>>(),
                "command": request.command,
                "intent": request.intent,
                "risk": verdict.level,
                "explanation": verdict.explanation,
                "impact": verdict.impact,
            });
            match self.deps.await_confirmation(&message_id, payload) {
                ConfirmOutcome::Confirmed => {
                    confirmed_by = "user".to_string();
                }
                outcome => {
                    let reason = match outcome {
                        ConfirmOutcome::Cancelled { reason } => match reason {
                            Some(r) if !r.trim().is_empty() => {
                                format!("执行失败，原因：{}", r.trim())
                            }
                            _ => "执行失败，原因：用户取消执行".to_string(),
                        },
                        _ => "确认超时（5 分钟）自动取消，命令未执行".to_string(),
                    };
                    for po in &servers {
                        self.deps.write_audit(OpsAuditEntry {
                            session_id: None,
                            server_id: po.id.clone(),
                            server_name: po.name.clone(),
                            operator: "agent".to_string(),
                            intent: request.intent.clone(),
                            explanation: Some(verdict.explanation.clone()),
                            command: request.command.clone(),
                            risk: verdict.level.clone(),
                            status: AUDIT_BLOCKED.to_string(),
                            output: Some(reason.clone()),
                            exit_code: None,
                            duration_ms: 0,
                            confirmed_by: None,
                        });
                    }
                    let mut h = holder.lock().unwrap();
                    h.status = "cancelled".to_string();
                    h.output = reason.clone();
                    return Ok(OpsExecAcceptedVo {
                        executor_id,
                        status: "cancelled".to_string(),
                        message: Some(reason),
                        output: None,
                    });
                }
            }
        }

        // 确认后（或无需确认）逐台串行执行；同步等待预算 timeout_sec，超过转后台
        holder.lock().unwrap().status = "running".to_string();
        // Box::pin：超时后整个 future 移入后台 spawn 继续执行（SSH 调用不中断）
        let mut fut = Box::pin(run_exec_all(
            self.deps.clone(),
            executor_id.clone(),
            holder,
            servers,
            request.command.clone(),
            request.intent.clone(),
            verdict,
            timeout_sec,
            confirmed_by,
            output_emitter,
        ));
        let budget = std::time::Duration::from_secs(timeout_sec);
        let outcome = block_on_async(async move {
            match tokio::time::timeout(budget, &mut fut).await {
                Ok(done) => Some(done),
                Err(_) => {
                    // 转后台：spawn 继续执行，审计照常写入
                    tokio::spawn(async move {
                        fut.await;
                    });
                    None
                }
            }
        });

        match outcome {
            Some((status, output, _exit_code)) => Ok(OpsExecAcceptedVo {
                executor_id,
                status,
                message: None,
                output: Some(output),
            }),
            None => Ok(OpsExecAcceptedVo {
                executor_id: executor_id.clone(),
                status: "running".to_string(),
                message: Some(format!(
                    "执行超过 {} 秒，已转入后台，可通过 getExecOutput 查询进度",
                    timeout_sec
                )),
                output: None,
            }),
        }
    }

    fn get_exec_output(&self, executor_id: &str) -> Result<OpsExecOutputVo, String> {
        let holder = self
            .deps
            .executor_registry
            .get(executor_id)
            .ok_or_else(|| format!("执行不存在: {executor_id}"))?;
        let h = holder.lock().unwrap();
        Ok(OpsExecOutputVo {
            executor_id: executor_id.to_string(),
            status: h.status.clone(),
            output: truncate_output(&h.output),
            exit_code: h.exit_code,
        })
    }

    fn stop_exec(&self, executor_id: &str) -> Result<(), String> {
        let holder = self
            .deps
            .executor_registry
            .get(executor_id)
            .ok_or_else(|| format!("执行不存在: {executor_id}"))?;

        let (server_ids, command) = {
            let h = holder.lock().unwrap();
            match h.status.as_str() {
                "pending" | "running" => {}
                terminal => return Err(format!("执行已结束（{}），无需停止", terminal)),
            }
            h.stop_flag.store(true, Ordering::Relaxed);
            (h.server_ids.clone(), h.command.clone())
        };

        // 尽力而为：向目标服务器发送 SIGTERM（单台失败不影响其余）
        let pool = self.deps.ssh_pool.clone();
        block_on_async(async move {
            let quoted = command.replace('\'', r"'\''");
            for sid in server_ids {
                let cmd = format!("pkill -TERM -f '{}'", truncate_chars(&quoted, 200));
                if let Err(e) = pool.exec(&sid, &cmd, None).await {
                    tracing::warn!(server_id = %sid, error = %e, "[ops] stopExec 远程 SIGTERM 失败");
                }
            }
        });
        Ok(())
    }
}

// ─── file（远程文件） ────────────────────────────────────────

pub struct TauriOpsFileHandler {
    deps: Arc<OpsSharedDeps>,
}

impl TauriOpsFileHandler {
    pub fn new(deps: Arc<OpsSharedDeps>) -> Self {
        Self { deps }
    }

    /// 只读命令执行 + 输出截断
    fn exec_readonly(&self, server_id: &str, command: &str) -> Result<String, String> {
        let result = block_on_async(self.deps.ssh_pool.exec(server_id, command, None))?;
        if result.exit_code != 0 {
            return Err(format!(
                "远程命令执行失败 (exit={}): {}",
                result.exit_code,
                truncate_chars(result.stderr.trim(), 300)
            ));
        }
        Ok(truncate_output(&result.stdout))
    }

    /// 拉取远程文件原文（备份用）；SSH 层失败返回 Err
    fn fetch_remote(&self, server_id: &str, path: &str) -> Result<(bool, String), String> {
        let result = block_on_async(
            self.deps
                .ssh_pool
                .exec(server_id, &format!("cat -- \"{}\"", path), None),
        )?;
        // exit != 0 视为文件不存在（远程新建）；exit == 0 为覆盖写
        Ok((result.exit_code == 0, result.stdout))
    }
}

impl OpsFileHandler for TauriOpsFileHandler {
    fn read_remote_file(&self, server_id: &str, path: &str) -> Result<String, String> {
        validate_remote_path(path)?;
        self.deps.authorize_server_id(server_id)?;
        self.deps.server_po(server_id)?;
        self.exec_readonly(server_id, &format!("cat -- \"{}\"", path))
    }

    fn query_logs(
        &self,
        server_id: &str,
        path: &str,
        lines: Option<u32>,
        grep: Option<&str>,
    ) -> Result<String, String> {
        validate_remote_path(path)?;
        self.deps.server_po(server_id)?;
        let lines = lines.unwrap_or(100).clamp(1, 1000);
        let command = match grep {
            Some(kw) if !kw.trim().is_empty() => {
                validate_no_injection(kw)?;
                format!("grep -- \"{}\" \"{}\" | tail -n {}", kw.trim(), path, lines)
            }
            _ => format!("tail -n {} -- \"{}\"", lines, path),
        };
        self.exec_readonly(server_id, &command)
    }

    fn list_remote_dir(
        &self,
        server_id: &str,
        path: &str,
    ) -> Result<Vec<OpsRemoteDirEntryVo>, String> {
        validate_remote_path(path)?;
        self.deps.authorize_server_id(server_id)?;
        self.deps.server_po(server_id)?;
        let output = self.exec_readonly(
            server_id,
            &format!("ls -la --time-style=long-iso -- \"{}\"", path),
        )?;

        let mut entries = Vec::new();
        for line in output.lines() {
            if line.is_empty() || line.starts_with("total") {
                continue;
            }
            let fields: Vec<&str> = line.split_whitespace().collect();
            // perms links owner group size date time name...
            if fields.len() < 8 {
                continue;
            }
            let name = fields[7..].join(" ");
            if name == "." || name == ".." {
                continue;
            }
            let perms = fields[0];
            let entry_type = match perms.chars().next() {
                Some('d') => "dir",
                Some('l') => "link",
                _ => "file",
            };
            entries.push(OpsRemoteDirEntryVo {
                // 符号链接展示为 link -> target 中的 link 名
                name: name.split(" -> ").next().unwrap_or(&name).to_string(),
                entry_type: entry_type.to_string(),
                size: if entry_type == "dir" {
                    None
                } else {
                    fields[4].parse::<u64>().ok()
                },
                modify_time: Some(format!("{} {}", fields[5], fields[6])),
            });
        }
        Ok(entries)
    }

    fn write_remote_file(
        &self,
        server_id: &str,
        path: &str,
        content: &str,
        intent: &str,
    ) -> Result<(), String> {
        validate_remote_path(path)?;
        if content.len() > REMOTE_WRITE_MAX_BYTES {
            return Err(format!(
                "写入内容超过 {}KB 上限，请改用 execCommand",
                REMOTE_WRITE_MAX_BYTES / 1024
            ));
        }
        let po = self.deps.server_po(server_id)?;

        // 0. 绑定校验：目标服务器必须在当前 quest 绑定的白名单内
        self.deps.authorize_server_id(server_id)?;

        // 1. 拉取原文件（§4.6 写前快照；拉取失败中止）
        let (exists, old) = self.fetch_remote(server_id, path)?;
        if exists && old.len() > REMOTE_BACKUP_MAX_BYTES {
            return Err("原文件超过 1MB 备份上限，不允许走 writeRemoteFile，请改用 execCommand".to_string());
        }

        // 2. 本地备份（备份失败中止写入）
        let change_type = if exists { CHANGE_MODIFIED } else { CHANGE_ADDED };
        backup_remote(
            &self.deps,
            path,
            server_id,
            if exists { Some(old.as_bytes()) } else { None },
            Some(content.as_bytes()),
            change_type,
        )?;

        // 3. 风险判定 + 确认流（根据模型判定等级 + 系统配置阈值决定是否需要确认）
        let b64 = base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            content.as_bytes(),
        );
        let remote_cmd = format!("echo '{}' | base64 -d > \"{}\"", b64, path);
        let judged = self.deps.judge_risk(&remote_cmd, intent);
        let verdict = OpsRiskVerdict {
            level: judged.level.clone(),
            explanation: if intent.is_empty() {
                judged.explanation.clone()
            } else {
                intent.to_string()
            },
            impact: judged.impact.clone(),
        };
        let tool_command = format!("writeRemoteFile {}", path);

        // 4. 确认 + SSH 写入 + 审计
        confirmed_remote_mutation(&self.deps, &po, &tool_command, intent, &verdict, &remote_cmd)
    }

    fn delete_remote_file(&self, server_id: &str, path: &str, intent: &str) -> Result<(), String> {
        validate_remote_path(path)?;
        self.deps.authorize_server_id(server_id)?;
        let po = self.deps.server_po(server_id)?;

        // 1. 拉取原文件（必须存在；§4.6 删除前快照）
        let (exists, old) = self.fetch_remote(server_id, path)?;
        if !exists {
            return Err(format!("远程文件不存在或不可读: {path}"));
        }
        if old.len() > REMOTE_BACKUP_MAX_BYTES {
            return Err("原文件超过 1MB 备份上限，不允许走 deleteRemoteFile，请改用 execCommand".to_string());
        }

        // 2. 本地备份（备份失败中止删除）
        backup_remote(
            &self.deps,
            path,
            server_id,
            Some(old.as_bytes()),
            None,
            CHANGE_DELETED,
        )?;

        // 3. 风险判定 + 确认流（根据模型判定等级 + 系统配置阈值决定是否需要确认）
        let remote_cmd = format!("rm -f -- \"{}\"", path);
        let judged = self.deps.judge_risk(&remote_cmd, intent);
        let verdict = OpsRiskVerdict {
            level: judged.level.clone(),
            explanation: if intent.is_empty() {
                judged.explanation.clone()
            } else {
                intent.to_string()
            },
            impact: judged.impact.clone(),
        };
        let tool_command = format!("deleteRemoteFile {}", path);

        // 4. 确认 + SSH 删除 + 审计
        confirmed_remote_mutation(&self.deps, &po, &tool_command, intent, &verdict, &remote_cmd)
    }
}

// ─── backup（备份管理） ──────────────────────────────────────

pub struct TauriOpsBackupHandler {
    deps: Arc<OpsSharedDeps>,
}

impl TauriOpsBackupHandler {
    pub fn new(deps: Arc<OpsSharedDeps>) -> Self {
        Self { deps }
    }

    /// 扫描 {data_dir}/back/*/backup-index.json，收集全部远程备份条目
    fn scan_remote_entries(&self) -> Vec<(String, BackupIndexEntry)> {
        let back_root = self.deps.data_dir.join("back");
        let mut out = Vec::new();
        let dirs = match std::fs::read_dir(&back_root) {
            Ok(d) => d,
            Err(_) => return out,
        };
        for dir in dirs.flatten() {
            let path = dir.path();
            if !path.is_dir() {
                continue;
            }
            let quest_id = dir.file_name().to_string_lossy().to_string();
            let reader = BackupIndexReader::new(&self.deps.data_dir.to_string_lossy(), &quest_id);
            for entry in reader.read_index() {
                if entry.server_id.is_some() {
                    out.push((quest_id.clone(), entry));
                }
            }
        }
        out
    }

    fn find_remote_entry(&self, file_uuid: &str) -> Result<(String, BackupIndexEntry), String> {
        self.scan_remote_entries()
            .into_iter()
            .find(|(_, e)| e.file_uuid == file_uuid)
            .ok_or_else(|| format!("备份条目不存在: {file_uuid}"))
    }

    /// 恢复前置：版本校验 + 读取备份内容 + 恢复前再备份远程当前内容（保证可逆）。
    /// 返回 (服务器, 远程写回命令, 工具命令名)
    fn prepare_restore(&self, file_uuid: &str, version: &str) -> Result<(OpsServerPo, String, String), String> {
        if version != "old" && version != "new" {
            return Err(format!("version 只能为 old / new: {version}"));
        }
        let (quest_id, entry) = self.find_remote_entry(file_uuid)?;
        let server_id = entry
            .server_id
            .clone()
            .ok_or_else(|| "该备份条目为本地备份，请走本地恢复流程".to_string())?;
        let po = self.deps.server_po(&server_id)?;

        let reader = BackupIndexReader::new(&self.deps.data_dir.to_string_lossy(), &quest_id);
        let content = reader
            .read_content(&entry.conversation_id, file_uuid, version)
            .ok_or_else(|| format!("备份版本内容不存在（变更类型 {} 无 {} 版本）", entry.change_type, version))?;
        if content.len() > REMOTE_BACKUP_MAX_BYTES {
            return Err("备份内容超过 1MB，不允许自动恢复".to_string());
        }
        let path = entry.original_file_path.clone();
        validate_remote_path(&path)?;

        // 恢复前先把远程当前内容再备份一次（拉取失败中止）
        let fetch = block_on_async(
            self.deps
                .ssh_pool
                .exec(&server_id, &format!("cat -- \"{}\"", path), None),
        )?;
        let exists = fetch.exit_code == 0;
        if exists && fetch.stdout.len() > REMOTE_BACKUP_MAX_BYTES {
            return Err("远程当前文件超过 1MB 备份上限，已中止恢复".to_string());
        }
        backup_remote(
            &self.deps,
            &path,
            &server_id,
            if exists {
                Some(fetch.stdout.as_bytes())
            } else {
                None
            },
            Some(&content),
            CHANGE_MODIFIED,
        )?;

        let b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &content);
        let remote_cmd = format!("echo '{}' | base64 -d > \"{}\"", b64, path);
        let tool_command = format!("restoreRemoteBackup {} ({})", path, version);
        Ok((po, remote_cmd, tool_command))
    }

    /// 恢复操作的风险裁定（explanation 优先取 intent）
    fn restore_verdict(&self, remote_cmd: &str, intent: &str) -> OpsRiskVerdict {
        let judged = self.deps.judge_risk(remote_cmd, intent);
        OpsRiskVerdict {
            level: judged.level.clone(),
            explanation: if intent.is_empty() {
                judged.explanation.clone()
            } else {
                intent.to_string()
            },
            impact: judged.impact.clone(),
        }
    }

    /// 页面直连恢复（阶段 7 `ops_backup_restore` 命令）：跳过对话确认流
    /// （页面按钮发起的恢复无人确认会 5 分钟超时失败），仍保留恢复前再备份与审计，
    /// 审计 confirmed_by 记 'user'
    pub fn restore_remote_backup_direct(
        &self,
        file_uuid: &str,
        version: &str,
        intent: &str,
    ) -> Result<(), String> {
        let (po, remote_cmd, tool_command) = self.prepare_restore(file_uuid, version)?;
        let verdict = self.restore_verdict(&remote_cmd, intent);
        exec_remote_and_audit(
            &self.deps,
            &po,
            &tool_command,
            intent,
            &verdict,
            &remote_cmd,
            Some("user"),
        )
    }
}

impl OpsBackupHandler for TauriOpsBackupHandler {
    fn list_remote_backups(
        &self,
        server_id: Option<&str>,
        file_path: Option<&str>,
    ) -> Result<Vec<OpsRemoteBackupEntryVo>, String> {
        let servers = block_on_async(self.deps.ops_server_mapper.select_all()).unwrap_or_default();
        let name_map: HashMap<&str, &str> =
            servers.iter().map(|s| (s.id.as_str(), s.name.as_str())).collect();

        let file_path = file_path.map(|p| p.to_string()).filter(|p| !p.is_empty());
        let mut entries: Vec<OpsRemoteBackupEntryVo> = self
            .scan_remote_entries()
            .into_iter()
            .filter(|(_, e)| server_id.map_or(true, |s| e.server_id.as_deref() == Some(s)))
            .filter(|(_, e)| {
                file_path
                    .as_ref()
                    .map_or(true, |p| e.original_file_path.contains(p))
            })
            .map(|(_, e)| {
                let sid = e.server_id.clone().unwrap_or_default();
                OpsRemoteBackupEntryVo {
                    file_uuid: e.file_uuid,
                    server_id: sid.clone(),
                    server_name: name_map.get(sid.as_str()).map(|s| s.to_string()),
                    file_path: e.original_file_path,
                    change_type: e.change_type,
                    modify_count: e.modify_count,
                    first_backup_time: e.first_backup_time,
                    last_backup_time: e.last_backup_time,
                }
            })
            .collect();
        entries.sort_by(|a, b| b.last_backup_time.cmp(&a.last_backup_time));
        entries.truncate(crate::config::file_backup::MAX_LIST_ENTRIES);
        Ok(entries)
    }

    fn get_remote_backup_content(&self, file_uuid: &str, version: &str) -> Result<String, String> {
        if version != "old" && version != "new" {
            return Err(format!("version 只能为 old / new: {version}"));
        }
        let (quest_id, entry) = self.find_remote_entry(file_uuid)?;
        let reader = BackupIndexReader::new(&self.deps.data_dir.to_string_lossy(), &quest_id);
        let content = reader
            .read_content(&entry.conversation_id, file_uuid, version)
            .ok_or_else(|| format!("备份版本内容不存在（变更类型 {} 无 {} 版本）", entry.change_type, version))?;
        let text = String::from_utf8_lossy(&content);
        // 超过 200 行截断
        let lines: Vec<&str> = text.lines().collect();
        if lines.len() > 200 {
            Ok(format!("{}\n...[truncated]", lines[..200].join("\n")))
        } else {
            Ok(text.to_string())
        }
    }

    fn restore_remote_backup(
        &self,
        file_uuid: &str,
        version: &str,
        intent: &str,
    ) -> Result<(), String> {
        let (po, remote_cmd, tool_command) = self.prepare_restore(file_uuid, version)?;
        // 绑定校验：恢复目标服务器必须在当前 quest 绑定的白名单内
        self.deps.authorize_server_id(&po.id)?;
        let verdict = self.restore_verdict(&remote_cmd, intent);
        // 风险判定 + 确认流（根据配置阈值决定是否需要确认）-> SSH 写回 + 审计
        confirmed_remote_mutation(&self.deps, &po, &tool_command, intent, &verdict, &remote_cmd)
    }
}

// ─── local exec（本地执行） ──────────────────────────────────

pub struct TauriLocalExecHandler {
    deps: Arc<OpsSharedDeps>,
}

impl TauriLocalExecHandler {
    pub fn new(deps: Arc<OpsSharedDeps>) -> Self {
        Self { deps }
    }
}

/// 本地命令后台/前台执行，结束后更新注册表并推送完成事件；
/// 同步执行时每 3s 推送进度输出（OPS_EVENT_PROGRESS）。
/// 有 ToolOutputEmitter 注入时，stdout/stderr 增量实时上报（TOOL_CALL_CHUNK）。
#[allow(clippy::too_many_arguments)]
async fn run_local_exec(
    deps: Arc<OpsSharedDeps>,
    executor_id: String,
    holder: Arc<Mutex<ExecHolder>>,
    command: String,
    intent: String,
    working_dir: Option<PathBuf>,
    verdict: OpsRiskVerdict,
    confirmed_by: String,
    output_emitter: Option<ToolOutputEmitter>,
) -> (String, String, Option<i32>) {
    use tokio::io::AsyncReadExt;

    let started = std::time::Instant::now();

    // 构建跨平台 shell 命令（与 CommandExecutor::execute_shell 一致）
    let shell_cmd: Vec<String> = if cfg!(target_os = "windows") {
        let utf8_prefix = "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; $OutputEncoding = [System.Text.Encoding]::UTF8; ";
        vec![
            "powershell.exe".to_string(),
            "-NoLogo".to_string(),
            "-NoProfile".to_string(),
            "-NonInteractive".to_string(),
            "-ExecutionPolicy".to_string(),
            "Bypass".to_string(),
            "-Command".to_string(),
            format!("{}{}", utf8_prefix, command),
        ]
    } else {
        vec!["sh".to_string(), "-c".to_string(), command.clone()]
    };

    let mut cmd = tokio::process::Command::new(&shell_cmd[0]);
    if shell_cmd.len() > 1 {
        cmd.args(&shell_cmd[1..]);
    }
    if let Some(wd) = &working_dir {
        cmd.current_dir(wd);
    }
    cmd.stdout(std::process::Stdio::piped());
    cmd.stderr(std::process::Stdio::piped());
    cmd.kill_on_drop(true);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let msg = format!("命令启动失败: {e}");
            let output_truncated = truncate_output(&msg);
            finalize_local_exec(
                &deps,
                &executor_id,
                &holder,
                &command,
                &intent,
                &verdict,
                &confirmed_by,
                "failed",
                &msg,
                None,
                started,
            );
            return ("failed".to_string(), output_truncated, None);
        }
    };

    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let output_buf: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));

    // 启动两个任务读取 stdout / stderr 到共享缓冲区，并实时上报增量输出
    let buf1 = output_buf.clone();
    let emitter1 = output_emitter.clone();
    let stdout_task = tokio::spawn(async move {
        let mut reader = stdout;
        let mut buf = [0u8; 4096];
        loop {
            match reader.read(&mut buf).await {
                Ok(0) => break,
                Ok(n) => {
                    let text = String::from_utf8_lossy(&buf[..n]).to_string();
                    if let Some(em) = &emitter1 {
                        em(&text, "stdout");
                    }
                    buf1.lock().unwrap().push_str(&text);
                }
                Err(_) => break,
            }
        }
    });

    let buf2 = output_buf.clone();
    let emitter2 = output_emitter;
    let stderr_task = tokio::spawn(async move {
        let mut reader = stderr;
        let mut buf = [0u8; 4096];
        loop {
            match reader.read(&mut buf).await {
                Ok(0) => break,
                Ok(n) => {
                    let text = String::from_utf8_lossy(&buf[..n]).to_string();
                    if let Some(em) = &emitter2 {
                        em(&text, "stderr");
                    }
                    buf2.lock().unwrap().push_str(&text);
                }
                Err(_) => break,
            }
        }
    });

    // 等待进程结束，每 3s 推送进度
    let mut progress_timer = tokio::time::interval(std::time::Duration::from_secs(3));
    progress_timer.tick().await; // 跳过首次立即触发

    let exit_status;
    loop {
        tokio::select! {
            status = child.wait() => {
                exit_status = status;
                break;
            }
            _ = progress_timer.tick() => {
                let snapshot = output_buf.lock().unwrap().clone();
                {
                    let mut h = holder.lock().unwrap();
                    h.output = snapshot.clone();
                }
                deps.emit(
                    OPS_EVENT_PROGRESS,
                    json!({ "executorId": &executor_id, "output": truncate_output(&snapshot) }),
                );
            }
        }
    }

    // 等待读取任务完成
    let _ = stdout_task.await;
    let _ = stderr_task.await;

    let output = output_buf.lock().unwrap().clone();
    let (status, exit_code) = match exit_status {
        Ok(s) => {
            let code = s.code().unwrap_or(-1);
            let st = if code == 0 { "completed" } else { "failed" };
            (st.to_string(), Some(code))
        }
        Err(e) => {
            let combined = format!("{}命令执行异常: {e}", output);
            let output_truncated = truncate_output(&combined);
            finalize_local_exec(
                &deps,
                &executor_id,
                &holder,
                &command,
                &intent,
                &verdict,
                &confirmed_by,
                "failed",
                &combined,
                None,
                started,
            );
            return ("failed".to_string(), output_truncated, None);
        }
    };

    let output_truncated = truncate_output(&output);
    finalize_local_exec(
        &deps,
        &executor_id,
        &holder,
        &command,
        &intent,
        &verdict,
        &confirmed_by,
        &status,
        &output,
        exit_code,
        started,
    );
    (status, output_truncated, exit_code)
}

/// 本地执行完成后的统一收尾：更新 holder + 审计 + 推送完成事件
#[allow(clippy::too_many_arguments)]
fn finalize_local_exec(
    deps: &OpsSharedDeps,
    executor_id: &str,
    holder: &Arc<Mutex<ExecHolder>>,
    command: &str,
    intent: &str,
    verdict: &OpsRiskVerdict,
    confirmed_by: &str,
    status: &str,
    output: &str,
    exit_code: Option<i32>,
    started: std::time::Instant,
) {
    let output_truncated = truncate_output(output);
    {
        let mut h = holder.lock().unwrap();
        h.status = status.to_string();
        h.output = output_truncated.clone();
        h.exit_code = exit_code;
    }
    deps.write_audit(OpsAuditEntry {
        session_id: None,
        server_id: "local".to_string(),
        server_name: "本机".to_string(),
        operator: "agent".to_string(),
        intent: intent.to_string(),
        explanation: Some(verdict.explanation.clone()),
        command: command.to_string(),
        risk: verdict.level.clone(),
        status: status.to_string(),
        output: Some(output.to_string()),
        exit_code: exit_code.map(|c| c as i64),
        duration_ms: started.elapsed().as_millis() as i64,
        confirmed_by: Some(confirmed_by.to_string()),
    });
    deps.emit(
        OPS_EVENT_FINISHED,
        command_event_payload(
            json!({ "executorId": executor_id, "status": status, "output": output_truncated }),
            &verdict.level,
            exec_strategy(confirmed_by, status),
            None,
        ),
    );
}

/// 推送风险判定结果到页面（无论是否需要确认都推送，让用户始终看到风险等级）
fn emit_risk(
    deps: &OpsSharedDeps,
    executor_id: &str,
    command: &str,
    intent: &str,
    verdict: &OpsRiskVerdict,
    strategy: &str,
) {
    deps.emit(
        OPS_EVENT_RISK,
        command_event_payload(
            json!({
                "executorId": executor_id,
                "command": command,
                "intent": intent,
                "explanation": verdict.explanation,
                "impact": verdict.impact,
            }),
            &verdict.level,
            strategy,
            None,
        ),
    );
}

impl LocalExecHandler for TauriLocalExecHandler {
    fn exec_local_command(
        &self,
        request: LocalExecRequestDto,
    ) -> Result<LocalExecAcceptedVo, String> {
        if request.command.trim().is_empty() {
            return Err("命令不能为空".to_string());
        }
        let timeout_sec = request
            .timeout_sec
            .unwrap_or(DEFAULT_EXEC_TIMEOUT_SEC)
            .max(1);

        let working_dir = request
            .working_dir
            .as_ref()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from);

        let executor_id = uuid::Uuid::new_v4().to_string();
        let holder = self
            .deps
            .executor_registry
            .register(&executor_id, vec!["local".to_string()], &request.command);

        // 工具执行期间由 ReAct 引擎注入的实时输出发射器（TOOL_CALL_CHUNK 通道）；
        // 经 block_on_async / spawn 后 task_local 不可见，故在此同步上下文提前取出显式传递。
        let output_emitter = crab_chatmodel::current_tool_output_emitter();

        // 五级风险判定
        let verdict = self.deps.judge_risk(&request.command, &request.intent);

        // 确认流
        let confirm_level = self.deps.get_confirm_level();
        let mut confirmed_by = "auto".to_string();
        let needs_confirm = needs_confirmation(&verdict.level, &confirm_level);

        // 推送风险判定结果到页面（无论是否需要确认），附执行策略
        emit_risk(
            &self.deps,
            &executor_id,
            &request.command,
            &request.intent,
            &verdict,
            if needs_confirm { "confirm" } else { "auto" },
        );

        if needs_confirm {
            let message_id = uuid::Uuid::new_v4().to_string();
            let payload = json!({
                "messageId": message_id,
                "executorId": executor_id,
                "command": request.command,
                "intent": request.intent,
                "risk": verdict.level,
                "explanation": verdict.explanation,
                "impact": verdict.impact,
            });
            match self.deps.await_confirmation(&message_id, payload) {
                ConfirmOutcome::Confirmed => {
                    confirmed_by = "user".to_string();
                }
                outcome => {
                    let reason = match outcome {
                        ConfirmOutcome::Cancelled { reason } => match reason {
                            Some(r) if !r.trim().is_empty() => {
                                format!("执行失败，原因：{}", r.trim())
                            }
                            _ => "执行失败，原因：用户取消执行".to_string(),
                        },
                        _ => "确认超时（5 分钟）自动取消，命令未执行".to_string(),
                    };
                    self.deps.write_audit(OpsAuditEntry {
                        session_id: None,
                        server_id: "local".to_string(),
                        server_name: "本机".to_string(),
                        operator: "agent".to_string(),
                        intent: request.intent.clone(),
                        explanation: Some(verdict.explanation.clone()),
                        command: request.command.clone(),
                        risk: verdict.level.clone(),
                        status: AUDIT_BLOCKED.to_string(),
                        output: Some(reason.clone()),
                        exit_code: None,
                        duration_ms: 0,
                        confirmed_by: None,
                    });
                    let mut h = holder.lock().unwrap();
                    h.status = "cancelled".to_string();
                    h.output = reason.clone();
                    return Ok(LocalExecAcceptedVo {
                        executor_id,
                        status: "cancelled".to_string(),
                        message: Some(reason),
                        output: None,
                    });
                }
            }
        }

        // 确认后执行
        holder.lock().unwrap().status = "running".to_string();

        // 异步模式：立即转入后台，返回 executorId
        if request.async_mode == Some(true) {
            let deps = self.deps.clone();
            let cmd = request.command.clone();
            let intent = request.intent.clone();
            let eid = executor_id.clone();
            let emitter_for_task = output_emitter.clone();
            block_on_async(async {
                tokio::spawn(async move {
                    run_local_exec(
                        deps, eid, holder, cmd, intent, working_dir, verdict, confirmed_by,
                        emitter_for_task,
                    )
                    .await;
                });
            });
            return Ok(LocalExecAcceptedVo {
                executor_id,
                status: "running".to_string(),
                message: Some("异步执行已提交，可通过 getLocalExecOutput 查询进度".to_string()),
                output: None,
            });
        }

        // 同步模式：等待完成（超时转入后台），每 3s 推送进度
        let mut fut = Box::pin(run_local_exec(
            self.deps.clone(),
            executor_id.clone(),
            holder,
            request.command.clone(),
            request.intent.clone(),
            working_dir,
            verdict,
            confirmed_by,
            output_emitter,
        ));
        let budget = std::time::Duration::from_secs(timeout_sec);
        let outcome = block_on_async(async move {
            match tokio::time::timeout(budget, &mut fut).await {
                Ok(done) => Some(done),
                Err(_) => {
                    tokio::spawn(async move {
                        fut.await;
                    });
                    None
                }
            }
        });

        match outcome {
            Some((status, output, _exit_code)) => Ok(LocalExecAcceptedVo {
                executor_id,
                status,
                message: None,
                output: Some(output),
            }),
            None => Ok(LocalExecAcceptedVo {
                executor_id: executor_id.clone(),
                status: "running".to_string(),
                message: Some(format!(
                    "执行超过 {} 秒，已转入后台，可通过 getLocalExecOutput 查询进度",
                    timeout_sec
                )),
                output: None,
            }),
        }
    }

    fn get_local_exec_output(&self, executor_id: &str) -> Result<LocalExecOutputVo, String> {
        let holder = self
            .deps
            .executor_registry
            .get(executor_id)
            .ok_or_else(|| format!("执行不存在: {executor_id}"))?;
        let h = holder.lock().unwrap();
        Ok(LocalExecOutputVo {
            executor_id: executor_id.to_string(),
            status: h.status.clone(),
            output: truncate_output(&h.output),
            exit_code: h.exit_code,
        })
    }

    fn stop_local_exec(&self, executor_id: &str) -> Result<(), String> {
        let holder = self
            .deps
            .executor_registry
            .get(executor_id)
            .ok_or_else(|| format!("执行不存在: {executor_id}"))?;
        let h = holder.lock().unwrap();
        match h.status.as_str() {
            "pending" | "running" => {}
            terminal => return Err(format!("执行已结束（{}），无需停止", terminal)),
        }
        h.stop_flag.store(true, Ordering::Relaxed);
        Ok(())
    }
}

// ─── local file（本地文件） ──────────────────────────────────

/// 本地备份 quest / conversation 标识
const LOCAL_BACKUP_CONVERSATION_ID: &str = "ops-local";

pub struct TauriLocalFileHandler {
    deps: Arc<OpsSharedDeps>,
}

impl TauriLocalFileHandler {
    pub fn new(deps: Arc<OpsSharedDeps>) -> Self {
        Self { deps }
    }

    /// 本地文件备份（写/删前快照；备份失败中止操作）
    fn backup_local(&self, path: &str, old: Option<&[u8]>, new: Option<&[u8]>, change_type: &str) -> Result<(), String> {
        let mgr = FileBackupManager::new(
            &self.deps.data_dir.to_string_lossy(),
            OPS_BACKUP_QUEST_ID,
            LOCAL_BACKUP_CONVERSATION_ID,
        )
        .ok_or_else(|| "备份管理器初始化失败".to_string())?;
        mgr.backup_change(std::path::Path::new(path), old, new, change_type)
            .map_err(|e| format!("本地文件备份失败，操作已中止: {e}"))
    }

    /// 风险判定（explanation 优先取 intent）
    fn local_verdict(&self, tool_command: &str, intent: &str) -> OpsRiskVerdict {
        let judged = self.deps.judge_risk(tool_command, intent);
        OpsRiskVerdict {
            level: judged.level.clone(),
            explanation: if intent.is_empty() {
                judged.explanation.clone()
            } else {
                intent.to_string()
            },
            impact: judged.impact.clone(),
        }
    }

    /// 本地文件变更的确认流 + 审计 + 执行公共骨架
    fn confirmed_local_mutation(
        &self,
        executor_id: &str,
        path: &str,
        intent: &str,
        verdict: &OpsRiskVerdict,
        tool_command: &str,
        action: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let confirm_level = self.deps.get_confirm_level();
        let confirmed_by;

        if !needs_confirmation(&verdict.level, &confirm_level) {
            confirmed_by = "auto".to_string();
        } else {
            let message_id = uuid::Uuid::new_v4().to_string();
            let payload = json!({
                "messageId": message_id,
                "executorId": executor_id,
                "command": tool_command,
                "path": path,
                "intent": intent,
                "risk": verdict.level,
                "explanation": verdict.explanation,
                "impact": verdict.impact,
            });
            match self.deps.await_confirmation(&message_id, payload) {
                ConfirmOutcome::Confirmed => {
                    confirmed_by = "user".to_string();
                }
                outcome => {
                    let reason = match outcome {
                        ConfirmOutcome::Cancelled { reason } => match reason {
                            Some(r) if !r.trim().is_empty() => {
                                format!("操作失败，原因：{}", r.trim())
                            }
                            _ => "用户取消，操作未执行".to_string(),
                        },
                        _ => "确认超时自动取消，操作未执行".to_string(),
                    };
                    self.deps.write_audit(OpsAuditEntry {
                        session_id: None,
                        server_id: "local".to_string(),
                        server_name: "本机".to_string(),
                        operator: "agent".to_string(),
                        intent: intent.to_string(),
                        explanation: Some(verdict.explanation.clone()),
                        command: tool_command.to_string(),
                        risk: verdict.level.clone(),
                        status: AUDIT_BLOCKED.to_string(),
                        output: Some(reason.clone()),
                        exit_code: None,
                        duration_ms: 0,
                        confirmed_by: None,
                    });
                    return Err(reason);
                }
            }
        }

        let started = std::time::Instant::now();
        match action() {
            Ok(()) => {
                self.deps.write_audit(OpsAuditEntry {
                    session_id: None,
                    server_id: "local".to_string(),
                    server_name: "本机".to_string(),
                    operator: "agent".to_string(),
                    intent: intent.to_string(),
                    explanation: Some(verdict.explanation.clone()),
                    command: tool_command.to_string(),
                    risk: verdict.level.clone(),
                    status: AUDIT_SUCCESS.to_string(),
                    output: None,
                    exit_code: None,
                    duration_ms: started.elapsed().as_millis() as i64,
                    confirmed_by: Some(confirmed_by),
                });
                Ok(())
            }
            Err(e) => {
                self.deps.write_audit(OpsAuditEntry {
                    session_id: None,
                    server_id: "local".to_string(),
                    server_name: "本机".to_string(),
                    operator: "agent".to_string(),
                    intent: intent.to_string(),
                    explanation: Some(verdict.explanation.clone()),
                    command: tool_command.to_string(),
                    risk: verdict.level.clone(),
                    status: AUDIT_FAILED.to_string(),
                    output: Some(e.clone()),
                    exit_code: None,
                    duration_ms: started.elapsed().as_millis() as i64,
                    confirmed_by: Some(confirmed_by),
                });
                Err(e)
            }
        }
    }
}

impl LocalFileHandler for TauriLocalFileHandler {
    fn read_local_file(&self, path: &str) -> Result<String, String> {
        if path.trim().is_empty() {
            return Err("路径不能为空".to_string());
        }
        let content = std::fs::read_to_string(path)
            .map_err(|e| format!("读取本地文件失败: {e}"))?;
        Ok(truncate_output(&content))
    }

    fn list_local_dir(&self, path: &str) -> Result<Vec<LocalDirEntryVo>, String> {
        if path.trim().is_empty() {
            return Err("路径不能为空".to_string());
        }
        let entries = std::fs::read_dir(path)
            .map_err(|e| format!("读取目录失败: {e}"))?;

        let mut result = Vec::new();
        for entry in entries.flatten() {
            let meta = entry.metadata().map_err(|e| format!("读取元数据失败: {e}"))?;
            let name = entry.file_name().to_string_lossy().to_string();
            let entry_type = if meta.is_dir() {
                "dir"
            } else if meta.is_symlink() {
                "link"
            } else {
                "file"
            };
            let modify_time = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| {
                    chrono::DateTime::from_timestamp(d.as_secs() as i64, 0)
                        .map(|dt| dt.format("%Y-%m-%d %H:%M:%S").to_string())
                        .unwrap_or_default()
                });
            result.push(LocalDirEntryVo {
                name,
                entry_type: entry_type.to_string(),
                size: if meta.is_dir() { None } else { Some(meta.len()) },
                modify_time,
            });
        }
        result.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        Ok(result)
    }

    fn write_local_file(&self, path: &str, content: &str, intent: &str) -> Result<(), String> {
        if path.trim().is_empty() {
            return Err("路径不能为空".to_string());
        }
        if content.len() > REMOTE_WRITE_MAX_BYTES {
            return Err(format!(
                "写入内容超过 {}KB 上限，请改用 localExecCommand",
                REMOTE_WRITE_MAX_BYTES / 1024
            ));
        }

        // 1. 读取原文件（写前快照）
        let (exists, old) = match std::fs::read(path) {
            Ok(bytes) => {
                if bytes.len() > REMOTE_BACKUP_MAX_BYTES {
                    return Err("原文件超过 1MB 备份上限，不允许走 writeLocalFile，请改用 localExecCommand".to_string());
                }
                (true, bytes)
            }
            Err(_) => (false, Vec::new()),
        };

        // 2. 本地备份（备份失败中止写入）
        let change_type = if exists { CHANGE_MODIFIED } else { CHANGE_ADDED };
        self.backup_local(
            path,
            if exists { Some(&old) } else { None },
            Some(content.as_bytes()),
            change_type,
        )?;

        // 3. 风险判定
        let tool_command = format!("writeLocalFile {}", path);
        let verdict = self.local_verdict(&tool_command, intent);
        let executor_id = uuid::Uuid::new_v4().to_string();

        // 推送风险判定结果到页面（附执行策略）
        emit_risk(
            &self.deps,
            &executor_id,
            &tool_command,
            intent,
            &verdict,
            if needs_confirmation(&verdict.level, &self.deps.get_confirm_level()) {
                "confirm"
            } else {
                "auto"
            },
        );

        // 4. 确认流 + 写入 + 审计
        let path_owned = path.to_string();
        let content_owned = content.to_string();
        self.confirmed_local_mutation(&executor_id, path, intent, &verdict, &tool_command, move || {
            // 确保父目录存在
            if let Some(parent) = std::path::Path::new(&path_owned).parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("创建父目录失败: {e}"))?;
            }
            std::fs::write(&path_owned, &content_owned)
                .map_err(|e| format!("写入本地文件失败: {e}"))?;
            Ok(())
        })
    }

    fn delete_local_file(&self, path: &str, intent: &str) -> Result<(), String> {
        if path.trim().is_empty() {
            return Err("路径不能为空".to_string());
        }

        // 1. 读取原文件（必须存在；删前快照）
        let old = std::fs::read(path)
            .map_err(|e| format!("本地文件不存在或不可读: {path} ({e})"))?;
        if old.len() > REMOTE_BACKUP_MAX_BYTES {
            return Err("原文件超过 1MB 备份上限，不允许走 deleteLocalFile，请改用 localExecCommand".to_string());
        }

        // 2. 本地备份（备份失败中止删除）
        self.backup_local(path, Some(&old), None, CHANGE_DELETED)?;

        // 3. 风险判定
        let tool_command = format!("deleteLocalFile {}", path);
        let verdict = self.local_verdict(&tool_command, intent);
        let executor_id = uuid::Uuid::new_v4().to_string();

        // 推送风险判定结果到页面（附执行策略）
        emit_risk(
            &self.deps,
            &executor_id,
            &tool_command,
            intent,
            &verdict,
            if needs_confirmation(&verdict.level, &self.deps.get_confirm_level()) {
                "confirm"
            } else {
                "auto"
            },
        );

        // 4. 确认流 + 删除 + 审计
        let path_owned = path.to_string();
        self.confirmed_local_mutation(&executor_id, path, intent, &verdict, &tool_command, move || {
            std::fs::remove_file(&path_owned)
                .map_err(|e| format!("删除本地文件失败: {e}"))?;
            Ok(())
        })
    }

    fn grep_local_files(
        &self,
        pattern: &str,
        path: &str,
        include: Option<&str>,
        max_results: Option<u32>,
    ) -> Result<Vec<LocalGrepMatchVo>, String> {
        if pattern.trim().is_empty() {
            return Err("搜索关键字不能为空".to_string());
        }
        if path.trim().is_empty() {
            return Err("搜索路径不能为空".to_string());
        }
        let root = std::path::Path::new(path);
        if !root.is_dir() {
            return Err(format!("路径不是目录: {path}"));
        }

        let limit = max_results.unwrap_or(50).min(200) as usize;
        let pattern_lower = pattern.to_lowercase();
        let include_ext = include.filter(|s| !s.trim().is_empty()).map(|s| {
            let trimmed = s.trim();
            if let Some(ext) = trimmed.strip_prefix("*.") {
                ext.to_lowercase()
            } else if let Some(ext) = trimmed.strip_prefix('.') {
                ext.to_lowercase()
            } else {
                trimmed.to_lowercase()
            }
        });

        let mut results: Vec<LocalGrepMatchVo> = Vec::new();
        let mut queue: Vec<std::path::PathBuf> = vec![root.to_path_buf()];

        while let Some(dir) = queue.pop() {
            if results.len() >= limit {
                break;
            }
            let entries = match std::fs::read_dir(&dir) {
                Ok(e) => e,
                Err(_) => continue,
            };
            for entry in entries.flatten() {
                if results.len() >= limit {
                    break;
                }
                let entry_path = entry.path();
                match entry.file_type() {
                    Ok(t) if t.is_dir() => continue,
                    Ok(t) if t.is_file() => {}
                    _ => continue,
                }

                // 扩展名过滤
                if let Some(ref ext) = include_ext {
                    let matches = entry_path
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.to_lowercase() == *ext)
                        .unwrap_or(false);
                    if !matches {
                        continue;
                    }
                }

                // 读取文件内容（跳过非 UTF-8 / 过大文件）
                let content = match std::fs::read_to_string(&entry_path) {
                    Ok(c) => c,
                    Err(_) => continue,
                };
                if content.len() > OUTPUT_MAX_BYTES {
                    continue;
                }

                for (i, line) in content.lines().enumerate() {
                    if results.len() >= limit {
                        break;
                    }
                    if line.to_lowercase().contains(&pattern_lower) {
                        results.push(LocalGrepMatchVo {
                            file: entry_path.to_string_lossy().to_string(),
                            line_number: (i + 1) as u32,
                            line: line.to_string(),
                        });
                    }
                }
            }

            // 收集子目录
            if let Ok(entries) = std::fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    if let Ok(t) = entry.file_type() {
                        if t.is_dir() {
                            queue.push(entry.path());
                        }
                    }
                }
            }
        }

        Ok(results)
    }

    fn upload_local_file(
        &self,
        local_path: &str,
        server_id: &str,
        remote_path: &str,
        intent: &str,
    ) -> Result<(), String> {
        if local_path.trim().is_empty() {
            return Err("本地文件路径不能为空".to_string());
        }
        if server_id.trim().is_empty() {
            return Err("服务器 ID 不能为空".to_string());
        }
        if remote_path.trim().is_empty() {
            return Err("远程文件路径不能为空".to_string());
        }

        // 1. 校验本地文件存在
        let meta = std::fs::metadata(local_path)
            .map_err(|e| format!("本地文件不存在或不可读: {local_path} ({e})"))?;
        if !meta.is_file() {
            return Err(format!("路径不是文件: {local_path}"));
        }
        let file_size = meta.len();

        // 2. 绑定校验：目标服务器必须在白名单内
        self.deps.authorize_server_id(server_id)?;
        let po = self.deps.server_po(server_id)?;

        // 3. 风险判定
        let tool_command = format!("uploadLocalFile {} -> {}@{}", local_path, server_id, remote_path);
        let verdict = self.local_verdict(&tool_command, intent);
        let executor_id = uuid::Uuid::new_v4().to_string();

        // 确认流
        let confirm_level = self.deps.get_confirm_level();
        let needs_confirm = needs_confirmation(&verdict.level, &confirm_level);

        // 推送风险判定结果到页面（附执行策略）
        emit_risk(
            &self.deps,
            &executor_id,
            &tool_command,
            intent,
            &verdict,
            if needs_confirm { "confirm" } else { "auto" },
        );

        // 4. 确认流
        let mut confirmed_by = "auto".to_string();

        if needs_confirm {
            let message_id = uuid::Uuid::new_v4().to_string();
            let payload = json!({
                "messageId": message_id,
                "executorId": executor_id,
                "command": tool_command,
                "path": local_path,
                "intent": intent,
                "risk": verdict.level,
                "explanation": verdict.explanation,
                "impact": verdict.impact,
            });
            match self.deps.await_confirmation(&message_id, payload) {
                ConfirmOutcome::Confirmed => {
                    confirmed_by = "user".to_string();
                }
                outcome => {
                    let reason = match outcome {
                        ConfirmOutcome::Cancelled { reason } => match reason {
                            Some(r) if !r.trim().is_empty() => {
                                format!("上传失败，原因：{}", r.trim())
                            }
                            _ => "上传失败，原因：用户取消".to_string(),
                        },
                        _ => "确认超时（5 分钟）自动取消，上传未执行".to_string(),
                    };
                    self.deps.write_audit(OpsAuditEntry {
                        session_id: None,
                        server_id: server_id.to_string(),
                        server_name: po.name.clone(),
                        operator: "agent".to_string(),
                        intent: intent.to_string(),
                        explanation: Some(verdict.explanation.clone()),
                        command: tool_command.clone(),
                        risk: verdict.level.clone(),
                        status: AUDIT_BLOCKED.to_string(),
                        output: Some(reason.clone()),
                        exit_code: None,
                        duration_ms: 0,
                        confirmed_by: None,
                    });
                    return Err(reason);
                }
            }
        }

        // 5. SFTP 上传（每 3s 推送进度）
        let started = std::time::Instant::now();
        let upload_id = uuid::Uuid::new_v4().to_string();
        let last_emit = Arc::new(Mutex::new(std::time::Instant::now()));
        let deps_for_cb = self.deps.clone();
        let uid_for_cb = upload_id.clone();
        let progress_cb: Arc<dyn Fn(u64, u64) + Send + Sync> = Arc::new(move |sent, total| {
            let mut last = last_emit.lock().unwrap();
            if last.elapsed() >= std::time::Duration::from_secs(3) || sent == total {
                let percent = if total > 0 { (sent * 100 / total) as u32 } else { 100 };
                deps_for_cb.emit(
                    OPS_EVENT_PROGRESS,
                    json!({
                        "executorId": &uid_for_cb,
                        "bytesUploaded": sent,
                        "totalBytes": total,
                        "percent": percent,
                    }),
                );
                *last = std::time::Instant::now();
            }
        });

        let result = block_on_async(self.deps.ssh_pool.upload_file(
            server_id,
            local_path,
            remote_path,
            Some(progress_cb),
        ));

        let (status, output) = match result {
            Ok(()) => ("success".to_string(), format!("上传成功: {} ({} bytes) -> {}:{}", local_path, file_size, server_id, remote_path)),
            Err(e) => ("failed".to_string(), format!("上传失败: {e}")),
        };

        // 6. 审计
        self.deps.write_audit(OpsAuditEntry {
            session_id: None,
            server_id: server_id.to_string(),
            server_name: po.name.clone(),
            operator: "agent".to_string(),
            intent: intent.to_string(),
            explanation: Some(verdict.explanation.clone()),
            command: tool_command.clone(),
            risk: verdict.level.clone(),
            status: status.clone(),
            output: Some(output.clone()),
            exit_code: None,
            duration_ms: started.elapsed().as_millis() as i64,
            confirmed_by: Some(confirmed_by),
        });

        if status == "success" {
            Ok(())
        } else {
            Err(output)
        }
    }
}

// ─── 集合体（挂 AppState，供 4b2 注入 ToolBuildContext） ─────

pub struct OpsHandlers {
    pub deps: Arc<OpsSharedDeps>,
    server: Arc<TauriOpsServerHandler>,
    monitor: Arc<TauriOpsMonitorHandler>,
    exec: Arc<TauriOpsExecHandler>,
    file: Arc<TauriOpsFileHandler>,
    backup: Arc<TauriOpsBackupHandler>,
    local_exec: Arc<TauriLocalExecHandler>,
    local_file: Arc<TauriLocalFileHandler>,
}

impl OpsHandlers {
    pub fn new(deps: Arc<OpsSharedDeps>) -> Self {
        Self {
            server: Arc::new(TauriOpsServerHandler::new(deps.clone())),
            monitor: Arc::new(TauriOpsMonitorHandler::new(deps.clone())),
            exec: Arc::new(TauriOpsExecHandler::new(deps.clone())),
            file: Arc::new(TauriOpsFileHandler::new(deps.clone())),
            backup: Arc::new(TauriOpsBackupHandler::new(deps.clone())),
            local_exec: Arc::new(TauriLocalExecHandler::new(deps.clone())),
            local_file: Arc::new(TauriLocalFileHandler::new(deps.clone())),
            deps,
        }
    }

    /// 4b2 注入真正的 app.emit 闭包
    pub fn set_event_sink(&self, sink: Option<OpsEventSink>) {
        self.deps.set_event_sink(sink);
    }

    /// 设置当前驱动上下文（ops_chat_send / run_ops_agent_quest 驱动智能体前调用）
    ///
    /// `allowed_server_ids`：当前 quest 绑定的服务器白名单（`None` 不启用校验，
    /// 仅交互式会话传 `Some(set)`）。
    pub fn set_context(
        &self,
        session_id: Option<String>,
        operator: &str,
        allowed_server_ids: Option<HashSet<String>>,
    ) {
        self.deps
            .set_context(session_id, operator, allowed_server_ids);
    }

    /// 清理驱动上下文（仅当当前上下文仍属于该会话时）
    pub fn clear_context_if(&self, session_id: &str) {
        self.deps.clear_context_if(session_id);
    }

    pub fn server_handler(&self) -> Arc<dyn OpsServerHandler> {
        self.server.clone()
    }

    pub fn monitor_handler(&self) -> Arc<dyn OpsMonitorHandler> {
        self.monitor.clone()
    }

    pub fn exec_handler(&self) -> Arc<dyn OpsExecHandler> {
        self.exec.clone()
    }

    pub fn file_handler(&self) -> Arc<dyn OpsFileHandler> {
        self.file.clone()
    }

    pub fn backup_handler(&self) -> Arc<dyn OpsBackupHandler> {
        self.backup.clone()
    }

    pub fn local_exec_handler(&self) -> Arc<dyn LocalExecHandler> {
        self.local_exec.clone()
    }

    pub fn local_file_handler(&self) -> Arc<dyn LocalFileHandler> {
        self.local_file.clone()
    }

    /// 页面直连恢复（阶段 7 `ops_backup_restore` 命令）：跳过确认流，仍保留再备份与审计
    pub fn restore_remote_backup_direct(
        &self,
        file_uuid: &str,
        version: &str,
        intent: &str,
    ) -> Result<(), String> {
        self.backup.restore_remote_backup_direct(file_uuid, version, intent)
    }

}

// ─── 测试 ────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use crab_storage::{
        DbPool, EventRecordMapperImpl, OpsAlertMapperImpl, OpsAuditLogMapperImpl,
        OpsServerMapperImpl, OpsServerMetricMapperImpl, SystemConfigMapperImpl,
    };

    const OPS_DDL: &str = r#"
        CREATE TABLE IF NOT EXISTS `ops_server` (
            `id` VARCHAR(60) PRIMARY KEY,
            `name` VARCHAR(300) NOT NULL,
            `host` VARCHAR(300) NOT NULL,
            `port` INTEGER NOT NULL DEFAULT 22,
            `username` VARCHAR(100) NOT NULL,
            `auth_type` VARCHAR(20) NOT NULL DEFAULT 'password',
            `credential` TEXT,
            `distro` VARCHAR(200) NOT NULL DEFAULT '',
            `tags` VARCHAR(500) NOT NULL DEFAULT '',
            `location` VARCHAR(200) NOT NULL DEFAULT '',
            `status` VARCHAR(20) NOT NULL DEFAULT 'offline',
            `last_connected_at` DATETIME,
            `notify_channel_ids` VARCHAR(500) NOT NULL DEFAULT '',
            `group_id` VARCHAR(60) NOT NULL DEFAULT '',
            `env` VARCHAR(50) NOT NULL DEFAULT 'unknown',
            `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
            `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
        );
        CREATE TABLE IF NOT EXISTS `ops_server_metric` (
            `id` VARCHAR(60) PRIMARY KEY,
            `server_id` VARCHAR(60) NOT NULL,
            `cpu` REAL NOT NULL DEFAULT 0,
            `memory` REAL NOT NULL DEFAULT 0,
            `disk` REAL NOT NULL DEFAULT 0,
            `net_in` REAL NOT NULL DEFAULT 0,
            `net_out` REAL NOT NULL DEFAULT 0,
            `load_avg` VARCHAR(50) NOT NULL DEFAULT '',
            `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP
        );
        CREATE TABLE IF NOT EXISTS `ops_audit_log` (
            `id` VARCHAR(60) PRIMARY KEY,
            `session_id` VARCHAR(60),
            `server_id` VARCHAR(60) NOT NULL,
            `server_name` VARCHAR(300) NOT NULL DEFAULT '',
            `operator` VARCHAR(100) NOT NULL DEFAULT '',
            `intent` VARCHAR(300) NOT NULL DEFAULT '',
            `explanation` TEXT,
            `command` TEXT NOT NULL,
            `risk` VARCHAR(20) NOT NULL,
            `status` VARCHAR(20) NOT NULL,
            `output` TEXT,
            `exit_code` INTEGER,
            `duration` INTEGER NOT NULL DEFAULT 0,
            `confirmed_by` VARCHAR(100),
            `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
            `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
        );
        CREATE TABLE IF NOT EXISTS `system_config` (
            `id` VARCHAR(60) PRIMARY KEY,
            `config_key` VARCHAR(200) NOT NULL UNIQUE,
            `config_value` TEXT,
            `config_desc` VARCHAR(500),
            `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
            `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
        );
        CREATE TABLE IF NOT EXISTS `event_record` (
            `id` VARCHAR(60) PRIMARY KEY,
            `agent_id` VARCHAR(60) NOT NULL DEFAULT 'default',
            `event_type` VARCHAR(60) NOT NULL,
            `agent_type` VARCHAR(30) NOT NULL DEFAULT 'main',
            `conversation_id` VARCHAR(60),
            `agent_phase` VARCHAR(30),
            `visibility` VARCHAR(30),
            `payload` TEXT,
            `sequence_no` INTEGER DEFAULT 0,
            `workspace_id` VARCHAR(60),
            `quest_id` VARCHAR(60),
            `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP
        );
    "#;

    async fn test_deps(
        data_dir: &Path,
        resource_dir: &Path,
        event_sink: Option<OpsEventSink>,
    ) -> (Arc<OpsSharedDeps>, Arc<dyn crab_storage::OpsServerMapper>, Arc<dyn crab_storage::OpsAuditLogMapper>) {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            conn.execute_batch(OPS_DDL)?;
            Ok(())
        })
        .await
        .unwrap();

        let ops_server_mapper: Arc<dyn crab_storage::OpsServerMapper> =
            Arc::new(OpsServerMapperImpl::new(db.clone()));
        let ops_server_metric_mapper: Arc<dyn crab_storage::OpsServerMetricMapper> =
            Arc::new(OpsServerMetricMapperImpl::new(db.clone()));
        let ops_alert_mapper: Arc<dyn crab_storage::OpsAlertMapper> =
            Arc::new(OpsAlertMapperImpl::new(db.clone()));
        let ops_audit_log_mapper: Arc<dyn crab_storage::OpsAuditLogMapper> =
            Arc::new(OpsAuditLogMapperImpl::new(db.clone()));
        let system_config_mapper: Arc<dyn crab_storage::SystemConfigMapper> =
            Arc::new(SystemConfigMapperImpl::new(db.clone()));
        let event_record_mapper: Arc<dyn crab_storage::EventRecordMapper> =
            Arc::new(EventRecordMapperImpl::new(db.clone()));

        let ssh_pool = Arc::new(SshConnectionPool::new(
            ops_server_mapper.clone(),
            std::env::temp_dir().join("ops-test-known_hosts"),
        ));
        let deps = Arc::new(OpsSharedDeps::new(
            ssh_pool,
            ops_server_mapper.clone(),
            ops_server_metric_mapper,
            ops_alert_mapper,
            ops_audit_log_mapper.clone(),
            system_config_mapper,
            Arc::new(OpsConfirmManager::new()),
            Arc::new(OpsExecutorRegistry::new()),
            data_dir.to_path_buf(),
            resource_dir.to_path_buf(),
            event_record_mapper,
        ));
        deps.set_event_sink(event_sink);
        (deps, ops_server_mapper, ops_audit_log_mapper)
    }

    fn server_po(id: &str, name: &str, status: &str, tags: &str) -> OpsServerPo {
        OpsServerPo {
            id: id.to_string(),
            name: name.to_string(),
            host: "192.168.1.10".to_string(),
            port: 22,
            username: "root".to_string(),
            auth_type: "password".to_string(),
            credential: None,
            distro: "Ubuntu 22.04".to_string(),
            tags: tags.to_string(),
            location: String::new(),
            status: status.to_string(),
            last_connected_at: None,
            create_time: None,
            update_time: None,
            notify_channel_ids: String::new(),
            group_id: String::new(),
            env: "unknown".to_string(),
        }
    }

    // ─── server handler ─────────────────────────────────────

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn list_servers_maps_vo_and_filters_tag() {
        let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
        let (deps, server_mapper, _) = test_deps(&dir, &dir, None).await;
        server_mapper.insert(&server_po("srv-1", "web-01", "online", "prod,web")).await.unwrap();
        server_mapper.insert(&server_po("srv-2", "db-01", "warning", "prod,db")).await.unwrap();

        let handler = TauriOpsServerHandler::new(deps);
        let all = handler.list_servers(None, None).unwrap();
        assert_eq!(all.len(), 2);
        // warning → alerting
        let db01 = all.iter().find(|s| s.id == "srv-2").unwrap();
        assert_eq!(db01.status, "alerting");
        assert_eq!(db01.os.as_deref(), Some("Ubuntu 22.04"));
        assert_eq!(db01.tags, vec!["prod".to_string(), "db".to_string()]);

        let web = handler.list_servers(None, Some("web")).unwrap();
        assert_eq!(web.len(), 1);
        assert_eq!(web[0].id, "srv-1");

        let kw = handler.list_servers(Some("db-01"), None).unwrap();
        assert_eq!(kw.len(), 1);

        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn get_server_returns_none_when_missing() {
        let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
        let (deps, _, _) = test_deps(&dir, &dir, None).await;
        let handler = TauriOpsServerHandler::new(deps);
        assert!(handler.get_server("missing").unwrap().is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    // ─── exec handler：confirm_level=auto 时黑名单命令自动执行 ───

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn exec_command_blacklisted_auto_executes_when_confirm_level_auto() {
        let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
        let events: Arc<Mutex<Vec<(String, Value)>>> = Arc::new(Mutex::new(Vec::new()));
        let events_clone = events.clone();
        let sink: OpsEventSink = Arc::new(move |name, payload| {
            events_clone.lock().unwrap().push((name.to_string(), payload));
        });
        let (deps, server_mapper, audit_mapper) = test_deps(&dir, &dir, Some(sink)).await;

        // 设置确认执行等级为 auto（所有等级自动执行）
        deps.system_config_mapper
            .insert(&crab_storage::SystemConfigPo {
                id: "test-cfg-1".to_string(),
                config_key: "opsScriptConfirmLevel".to_string(),
                config_value: Some("auto".to_string()),
                config_desc: Some("脚本确认执行等级".to_string()),
                create_time: Some("2026-01-01 00:00:00".to_string()),
                update_time: Some("2026-01-01 00:00:00".to_string()),
            })
            .await
            .unwrap();

        // 使用不可达服务器（127.0.0.1:1），SSH 连接会立即失败
        let mut srv = server_po("srv-1", "web-01", "online", "");
        srv.host = "127.0.0.1".to_string();
        srv.port = 1;
        server_mapper.insert(&srv).await.unwrap();

        let handler = TauriOpsExecHandler::new(deps.clone());
        let vo = handler
            .exec_command(OpsExecRequestDto {
                server_ids: vec!["srv-1".to_string()],
                command: "rm -rf /var/lib/mysql".to_string(),
                intent: "清理数据库目录".to_string(),
                timeout_sec: Some(10),
            })
            .unwrap();

        // 自动执行（无需确认），SSH 失败
        assert_eq!(vo.status, "failed");

        // 审计写入 failed / critical
        let page = audit_mapper
            .select_page(&OpsAuditQueryFilter { page: 1, size: 10, ..Default::default() })
            .await
            .unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.records[0].status, "failed");
        assert_eq!(page.records[0].risk, "critical");

        // 未推送 blocked / pending 事件
        let events = events.lock().unwrap();
        assert!(!events.iter().any(|(n, _)| n == OPS_EVENT_BLOCKED));
        assert!(!events.iter().any(|(n, _)| n == OPS_EVENT_PENDING));

        // 注册表状态 failed
        let holder = deps.executor_registry.get(&vo.executor_id).unwrap();
        assert_eq!(holder.lock().unwrap().status, "failed");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn exec_command_unknown_server_rejected() {
        let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
        let (deps, _, _) = test_deps(&dir, &dir, None).await;
        let handler = TauriOpsExecHandler::new(deps);
        let err = handler
            .exec_command(OpsExecRequestDto {
                server_ids: vec!["no-such".to_string()],
                command: "df -h".to_string(),
                intent: "查看磁盘".to_string(),
                timeout_sec: None,
            })
            .unwrap_err();
        assert!(err.contains("服务器不存在"));
        std::fs::remove_dir_all(&dir).ok();
    }

    // ─── exec handler：quest 绑定服务器白名单授权 ─────────────

    fn allowed_set(ids: &[&str]) -> HashSet<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn exec_command_rejects_unbound_server() {
        let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
        let (deps, server_mapper, _) = test_deps(&dir, &dir, None).await;
        server_mapper.insert(&server_po("srv-1", "web-01", "online", "")).await.unwrap();
        server_mapper.insert(&server_po("srv-2", "db-01", "online", "")).await.unwrap();
        deps.set_context(Some("q1".to_string()), "agent", Some(allowed_set(&["srv-1"])));

        let handler = TauriOpsExecHandler::new(deps.clone());
        let err = handler
            .exec_command(OpsExecRequestDto {
                server_ids: vec!["srv-2".to_string()],
                command: "df -h".to_string(),
                intent: "查看磁盘".to_string(),
                timeout_sec: None,
            })
            .unwrap_err();
        assert!(err.contains("未绑定到当前会话"));
        deps.clear_context_if("q1");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn exec_command_blocks_all_when_quest_unbound() {
        let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
        let (deps, server_mapper, _) = test_deps(&dir, &dir, None).await;
        server_mapper.insert(&server_po("srv-1", "web-01", "online", "")).await.unwrap();
        deps.set_context(Some("q1".to_string()), "agent", Some(HashSet::new()));

        let handler = TauriOpsExecHandler::new(deps.clone());
        let err = handler
            .exec_command(OpsExecRequestDto {
                server_ids: vec!["srv-1".to_string()],
                command: "df -h".to_string(),
                intent: "查看磁盘".to_string(),
                timeout_sec: None,
            })
            .unwrap_err();
        assert!(err.contains("未绑定任何服务器"));
        deps.clear_context_if("q1");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn authorize_allows_bound_and_unset_context() {
        let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
        let (deps, _, _) = test_deps(&dir, &dir, None).await;
        assert!(deps.authorize_server_id("any").is_ok());
        assert!(deps.authorize_server_ids(&["a".to_string(), "b".to_string()]).is_ok());
        deps.set_context(Some("q1".to_string()), "agent", Some(allowed_set(&["srv-1"])));
        assert!(deps.authorize_server_id("srv-1").is_ok());
        assert!(deps.authorize_server_id("srv-2").is_err());
        deps.clear_context_if("q1");
        assert!(deps.authorize_server_id("srv-2").is_ok());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn file_handler_rejects_unbound_server() {
        let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
        let (deps, server_mapper, _) = test_deps(&dir, &dir, None).await;
        server_mapper.insert(&server_po("srv-1", "web-01", "online", "")).await.unwrap();
        server_mapper.insert(&server_po("srv-2", "db-01", "online", "")).await.unwrap();
        deps.set_context(Some("q1".to_string()), "agent", Some(allowed_set(&["srv-1"])));

        let handler = TauriOpsFileHandler::new(deps.clone());
        let err = handler.read_remote_file("srv-2", "/etc/hosts").unwrap_err();
        assert!(err.contains("未绑定到当前会话"));
        deps.clear_context_if("q1");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn auto_cron_operator_exempts_restriction() {
        let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
        let (deps, _, _) = test_deps(&dir, &dir, None).await;
        deps.set_context(Some("q1".to_string()), "agent-auto", None);
        assert!(deps.authorize_server_id("srv-1").is_ok());
        assert!(deps.authorize_server_id("any-other").is_ok());
        deps.clear_context_if("q1");
        deps.set_context(Some("q2".to_string()), "agent-cron", None);
        assert!(deps.authorize_server_id("srv-1").is_ok());
        deps.clear_context_if("q2");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn get_exec_output_and_stop_exec_validate_executor() {
        let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
        let (deps, _, _) = test_deps(&dir, &dir, None).await;
        let handler = TauriOpsExecHandler::new(deps.clone());

        assert!(handler.get_exec_output("no-such").is_err());
        assert!(handler.stop_exec("no-such").is_err());

        // 注册一个执行中 holder，stop 置停止标志
        let holder = deps
            .executor_registry
            .register("exec-1", vec![], "sleep 100");
        holder.lock().unwrap().status = "running".to_string();
        handler.stop_exec("exec-1").unwrap();
        assert!(holder.lock().unwrap().stop_flag.load(Ordering::Relaxed));

        // 已结束的执行不可停止
        holder.lock().unwrap().status = "completed".to_string();
        assert!(handler.stop_exec("exec-1").is_err());

        let out = handler.get_exec_output("exec-1").unwrap();
        assert_eq!(out.status, "completed");
        std::fs::remove_dir_all(&dir).ok();
    }

    // ─── file handler：参数注入校验 ──────────────────────────

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn file_handler_rejects_injection_and_relative_path() {
        let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
        let (deps, server_mapper, _) = test_deps(&dir, &dir, None).await;
        server_mapper.insert(&server_po("srv-1", "web-01", "online", "")).await.unwrap();
        let handler = TauriOpsFileHandler::new(deps);

        assert!(handler.read_remote_file("srv-1", "etc/passwd").is_err());
        assert!(handler.read_remote_file("srv-1", "/etc/passwd; rm x").is_err());
        assert!(handler.read_remote_file("srv-1", "/etc/$(whoami)").is_err());
        assert!(handler.read_remote_file("srv-1", "/etc/a`id`").is_err());
        assert!(handler.query_logs("srv-1", "/var/log/a.log", None, Some("x | ls")).is_err());
        assert!(handler.list_remote_dir("srv-1", "/var/log > /tmp/x").is_err());
        assert!(handler.read_remote_file("no-such", "/etc/passwd").is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    // ─── 输出截断 ────────────────────────────────────────────

    #[test]
    fn truncate_output_marks_truncation() {
        let small = "hello";
        assert_eq!(truncate_output(small), "hello");
        let big = "x".repeat(OUTPUT_MAX_BYTES + 100);
        let truncated = truncate_output(&big);
        assert!(truncated.ends_with("...[truncated]"));
        assert!(truncated.len() <= OUTPUT_MAX_BYTES + 20);
    }

    #[test]
    fn validate_remote_path_rules() {
        assert!(validate_remote_path("/etc/nginx/nginx.conf").is_ok());
        assert!(validate_remote_path("etc/passwd").is_err());
        assert!(validate_remote_path("/etc/a;b").is_err());
        assert!(validate_remote_path("/etc/a|b").is_err());
        assert!(validate_remote_path("/etc/a>b").is_err());
        assert!(validate_remote_path("/etc/a\"b").is_err());
        assert!(validate_remote_path("/etc/a\nb").is_err());
    }
}
