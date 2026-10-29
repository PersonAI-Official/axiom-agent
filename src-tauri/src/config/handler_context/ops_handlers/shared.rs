//! 运维模式 6 个 Handler 的 src-tauri 侧实现（阶段 4b1）
//!
//! 对应设计文档: `docs/2026-07-29-服务器运维模式实施方案.md` §4.4 / §4.5 / §4.6 / §5.2
//!
//! 实现 crab-chatagent `handler::ops` 的六个 trait：
//! - [`TauriOpsServerHandler`]    服务器资产（直读 mapper + 凭证加密存 ops_server.credential + 审计）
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

use serde_json::Value;

use crab_storage::{
    EventRecordMapper, EventRecordPo, OpsAlertMapper, OpsAuditLogMapper, OpsAuditLogPo,
    OpsAuditQueryFilter, OpsDatasourceMapper, OpsDatasourceMetricMapper, OpsServerMapper,
    OpsServerMetricMapper, OpsServerPo, OpsSqlExecRecordMapper, OpsSqlExecRecordPo,
    SystemConfigMapper,
};

use super::block_on_async;
use super::utils::{truncate_chars, truncate_output};
use crate::commands::chat::stream_chat::{build_chat_ai_model_config, get_config_value, resolve_model_mode, ModelMode, ModelTier};
use crate::config::datasource_pool::DatasourceConnectionPool;
use crate::config::db_adapter::AdapterRegistry;
use crate::config::db_confirm::DbConfirmManager;
use crate::config::db_sql_risk_judge::{
    DbSqlRiskJudge, CONFIRM_LEVEL_CONFIG_KEY, DEFAULT_CONFIRM_LEVEL,
};
use crate::config::ops_command_risk_judge::{
    exceeds_level, fallback_verdict, needs_confirmation, OpsCommandRiskJudge, OpsRiskHistoryItem,
    OpsRiskVerdict,
};
use crate::config::ops_command_risk_judge::{LEVEL_AUTO, LEVEL_CRITICAL, LEVEL_MEDIUM, LEVEL_SAFE};
pub use crate::config::ops_command_risk_judge::{LEVEL_HIGH, LEVEL_LOW};
use crate::config::ops_purge::OpsAssetPurge;
use crate::config::ops_scan_engine::OpsScanEngine;
use crate::config::ssh_connection_pool::SshConnectionPool;

// ─── 常量 ────────────────────────────────────────────────────

/// 远程返回内容 / 审计 output 截断上限（64KB）
pub const OUTPUT_MAX_BYTES: usize = 64 * 1024;
/// remoteWriteFile 单次内容上限（64KB）
pub const REMOTE_WRITE_MAX_BYTES: usize = 64 * 1024;
/// 单文件自动备份内容上限（1MB），超限不允许走文件工具
pub const REMOTE_BACKUP_MAX_BYTES: usize = 1024 * 1024;
/// remoteDownloadFile 单文件下载上限（100MB），超限提示改用 remoteRunCommand
pub const DOWNLOAD_MAX_BYTES: u64 = 100 * 1024 * 1024;
/// remoteUploadFile 单文件上传上限（100MB），超限提示改用 remoteRunCommand
pub const UPLOAD_MAX_BYTES: u64 = 100 * 1024 * 1024;
/// remoteRunCommand 默认单台超时（秒）
pub const DEFAULT_EXEC_TIMEOUT_SEC: u64 = 120;

// 无人值守告警分析处理流程的脚本/命令执行等级限制配置键（§3.5，
// 配置值为允许自动执行的最高等级，超过该等级直接拒绝执行）
/// 服务器告警处理 · 开启自动修复（缺省 high：允许高及以下，仅非常危险拒绝）
pub const REJECT_LEVEL_FIX_KEY: &str = "opsAlertFixRejectLevel";
/// 服务器告警处理 · 关闭自动修复仅分析（缺省 medium：允许中及以下，高危及以上拒绝）
pub const REJECT_LEVEL_ANALYZE_KEY: &str = "opsAlertAnalyzeRejectLevel";
/// 数据库告警处理 · 开启自动修复（缺省 high：允许高及以下，仅非常危险拒绝）
pub const REJECT_LEVEL_DB_FIX_KEY: &str = "opsDbFixRejectLevel";
/// 数据库告警处理 · 关闭自动修复仅分析（缺省 medium：允许中及以下，高危及以上拒绝）
pub const REJECT_LEVEL_DB_ANALYZE_KEY: &str = "opsDbAnalyzeRejectLevel";

/// 远程备份索引的固定 questId / conversationId（运维备份统一归档到 back/ops/）
pub const OPS_BACKUP_QUEST_ID: &str = "ops";
pub const OPS_BACKUP_CONVERSATION_ID: &str = "ops-remote";

// AGUI 事件名（4b2 注入 sink 后生效）
pub const OPS_EVENT_FINISHED: &str = "ops_command_finished";

// 审计状态
pub const AUDIT_SUCCESS: &str = "success";
pub const AUDIT_FAILED: &str = "failed";
pub const AUDIT_BLOCKED: &str = "blocked";
pub const AUDIT_CANCELLED: &str = "cancelled";

/// 交互式 agent 下按「脚本执行工具语义」判定的内部确认工具
/// （execSql 走 db_needs_confirm，不在列；localCopyFile 无确认门，不在列）：
/// 「直接执行」= 自动执行；「每次询问」= 风险 ≥ 该工具确认等级才确认。
/// 须与 stream_chat::read_tool_confirm_levels 展开的工具清单保持一致（扣除 execSql）。
pub(crate) const AGENT_GATE_TOOLS: &[&str] = &[
    "remoteRunCommand",
    "localRunCommand",
    "remoteWriteFile",
    "remoteCreateFile",
    "remoteEditFileByReplace",
    "remoteDeleteFile",
    "remoteRegexReplaceFile",
    "remoteUploadFile",
    "remoteRestoreBackup",
    "localSetFileContent",
    "localCreateFile",
    "localEditFileByReplace",
    "localRegexReplace",
    "localDeleteFile",
    "localDeleteDirectory",
    "localMoveFile",
];

/// 工具权限配置（system_config.toolPermissions）的旧 key 迁移映射（读取层兼容，无数据库 migration）。
///
/// 返回 `Some(新工具名)` 表示旧 key 改写为新 key；返回 `None` 表示该 key 对应的工具已删除，
/// 残留条目直接丢弃。未在映射中的 key 原样保留。
pub(crate) fn migrate_tool_permission_key(key: &str) -> Option<Option<&'static str>> {
    match key {
        // ── 工具名加 local*/remote* 前缀（避免本机/远程混淆）后的旧 key 迁移 ──
        // 本机命令
        "runCommand" => Some(Some("localRunCommand")),
        "waitCurrentCommand" => Some(Some("localWaitCommand")),
        "getCurrentConsoleOutput" => Some(Some("localGetConsoleOutput")),
        "stopCurrentCommand" => Some(Some("localStopCommand")),
        // 远程命令
        "execCommand" => Some(Some("remoteRunCommand")),
        "getExecOutput" => Some(Some("remoteGetExecOutput")),
        "stopExec" => Some(Some("remoteStopExec")),
        // 本机文件
        "readFileRange" => Some(Some("localReadFileRange")),
        "createFile" => Some(Some("localCreateFile")),
        "setFileContent" => Some(Some("localSetFileContent")),
        "editFileByReplace" => Some(Some("localEditFileByReplace")),
        "regexReplace" => Some(Some("localRegexReplace")),
        "moveFile" => Some(Some("localMoveFile")),
        "copyFile" => Some(Some("localCopyFile")),
        "deleteFile" => Some(Some("localDeleteFile")),
        "deleteDirectory" => Some(Some("localDeleteDirectory")),
        "getContentTree" => Some(Some("localGetContentTree")),
        "getDirectoryTree" => Some(Some("localGetDirectoryTree")),
        "getFileStat" => Some(Some("localGetFileStat")),
        "glob" => Some(Some("localGlob")),
        "grep" => Some(Some("localGrep")),
        "searchCode" => Some(Some("localSearchCode")),
        "readPicture" => Some(Some("localReadPicture")),
        "recognizeImage" => Some(Some("localRecognizeImage")),
        // 远程文件 / 备份
        "readRemoteFile" => Some(Some("remoteReadFile")),
        "writeRemoteFile" => Some(Some("remoteWriteFile")),
        "createRemoteFile" => Some(Some("remoteCreateFile")),
        "editRemoteFileByReplace" => Some(Some("remoteEditFileByReplace")),
        "deleteRemoteFile" => Some(Some("remoteDeleteFile")),
        "regexReplaceRemoteFile" => Some(Some("remoteRegexReplaceFile")),
        "listRemoteDir" => Some(Some("remoteListDir")),
        "findRemoteFiles" => Some(Some("remoteFindFiles")),
        "grepRemoteFile" => Some(Some("remoteGrepFile")),
        "queryLogs" => Some(Some("remoteQueryLogs")),
        "uploadRemoteFile" => Some(Some("remoteUploadFile")),
        "downloadRemoteFile" => Some(Some("remoteDownloadFile")),
        "listRemoteBackups" => Some(Some("remoteListBackups")),
        "getRemoteBackupContent" => Some(Some("remoteGetBackupContent")),
        "restoreRemoteBackup" => Some(Some("remoteRestoreBackup")),
        // ── 更早的历史遗留 key ──
        // replaceFileContent 重写并更名 localEditFileByReplace：配置随名迁移
        "replaceFileContent" => Some(Some("localEditFileByReplace")),
        // writeFileRange 是幽灵工具名（行范围写入已随 localSetFileContent 收窄而移除）：残留条目删除
        "writeFileRange" => Some(None),
        // testConnection 合并为批量工具 testServersConnection（单台测试能力保留）：配置随名迁移
        "testConnection" => Some(Some("testServersConnection")),
        _ => None,
    }
}

/// 迁移工具权限 JSON 对象的 key（旧工具名改写/删除），各读取点统一在解析后调用
pub(crate) fn migrate_tool_permissions_value(v: serde_json::Value) -> serde_json::Value {
    let serde_json::Value::Object(map) = v else {
        return v;
    };
    let mut out = serde_json::Map::with_capacity(map.len());
    for (k, val) in map {
        match migrate_tool_permission_key(&k) {
            Some(Some(new_key)) => {
                out.insert(new_key.to_string(), val);
            }
            Some(None) => {}
            None => {
                out.insert(k, val);
            }
        }
    }
    serde_json::Value::Object(out)
}

/// AGUI 事件发射器抽象：参数为 (事件名, payload)；4b2 注入 app.emit 闭包
pub type OpsEventSink = Arc<dyn Fn(&str, Value) + Send + Sync>;

/// 白名单集合转排序后逗号分隔串（用于报错文案，排序保证输出稳定）
fn sorted_ids(set: &HashSet<String>) -> String {
    let mut ids: Vec<&str> = set.iter().map(String::as_str).collect();
    ids.sort_unstable();
    ids.join(", ")
}

// ─── 后台执行注册表 ──────────────────────────────────────────

/// 单个后台/前台执行的持有状态
pub struct ExecHolder {
    pub status: String,
    pub output: String,
    /// stderr 流内容（按台顺序拼接、不含台标，与 output 的合并视图互补）
    pub stderr: String,
    pub exit_code: Option<i32>,
    pub stop_flag: Arc<AtomicBool>,
    /// 涉及的服务器（remoteStopExec 尽力 SIGTERM 用）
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

    pub fn register(
        &self,
        executor_id: &str,
        server_ids: Vec<String>,
        command: &str,
    ) -> Arc<Mutex<ExecHolder>> {
        let holder = Arc::new(Mutex::new(ExecHolder {
            status: "pending".to_string(),
            output: String::new(),
            stderr: String::new(),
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
    /// success / failed / blocked（系统拦截） / cancelled（用户取消或确认超时）
    pub status: String,
    pub output: Option<String>,
    pub exit_code: Option<i64>,
    pub duration_ms: i64,
    /// 命令确认人（暂无用户体系，确认执行固定 'user'，未确认/自动流程 None）
    pub confirmed_by: Option<String>,
}

// ─── 共享依赖 ────────────────────────────────────────────────

/// 数据库工具链共享依赖（04-运维智能体设计 §5.2.5b）
///
/// 由 app_state 在数据源相关组件构建完成后经 `set_datasource_deps` 晚绑定注入
/// （仿 `set_scan_engine`：OpsSharedDeps 构造早于 datasource_pool 等组件）。
pub struct OpsDatasourceDeps {
    /// 数据源连接池（凭证建连瞬间解密）
    pub datasource_pool: Arc<DatasourceConnectionPool>,
    /// 数据库适配器注册表（按 db_type 取能力 / 方言）
    pub db_adapter_registry: Arc<AdapterRegistry>,
    pub ops_datasource_mapper: Arc<dyn OpsDatasourceMapper>,
    pub ops_datasource_metric_mapper: Arc<dyn OpsDatasourceMetricMapper>,
    pub ops_sql_exec_record_mapper: Arc<dyn OpsSqlExecRecordMapper>,
    /// 数据库 SQL 人工确认管理器（ops_db_command_* 事件经其自带 sink 推送前端）
    pub db_confirm_manager: Arc<DbConfirmManager>,
}

/// SQL 执行记录写入入参（ops_sql_exec_record，统一助手见 write_sql_exec_record）
pub struct OpsSqlExecEntry {
    pub datasource_id: String,
    pub datasource_name: String,
    /// 目标库名
    pub database: String,
    /// 执行 SQL / Redis 命令文本（截断存储）
    pub sql_text: String,
    /// select / insert / update / delete / ddl / other / redis_command
    pub sql_type: String,
    /// safe / low / medium / high / critical
    pub risk: String,
    /// success / failed / blocked / cancelled
    pub status: String,
    pub rows_affected: Option<i64>,
    pub output: Option<String>,
    pub duration_ms: i64,
    /// 确认执行人（经确认流执行为 Some("user")，直跑/拦截/取消 None）
    pub confirmed_by: Option<String>,
}

/// 当前驱动上下文：每个 ops 运行实例各持一份（见 [`OpsSharedDeps::fork_with_context`]），
/// 审计写入 / 白名单校验 / 事件持久化都从本实例读取，并发运行之间互不影响。
struct OpsDriveContext {
    /// 当前运维会话 ID（ops_chat_session.id）
    session_id: Option<String>,
    /// 审计操作人：对话 'agent'，自动排查 'agent-auto'，定时巡检 'agent-cron'
    operator: String,
    /// 当前 quest 绑定的服务器 ID 白名单：
    /// - `None`：不启用绑定校验（页面直连、未设置上下文）
    /// - `Some(set)`：仅允许操作集合内的服务器；`Some(空)` 表示会话未绑定任何服务器，拒绝全部
    ///   交互式会话（'agent'）、告警会话（'agent-auto'/'agent-report'）与定时巡检（'agent-cron'）注入；
    ///   由 `authorize_server_id` 在工具执行前校验。
    allowed_server_ids: Option<HashSet<String>>,
    /// 当前 quest 绑定的数据源 ID 白名单（§10.6），语义同 `allowed_server_ids`：
    /// `None` 不启用校验；`Some(空)` 表示会话未绑定任何数据源，拒绝全部。
    /// 由 `authorize_datasource_id`（db_handler）在数据源工具执行前校验。
    allowed_datasource_ids: Option<HashSet<String>>,
}

impl Default for OpsDriveContext {
    fn default() -> Self {
        Self {
            session_id: None,
            operator: "agent".to_string(),
            allowed_server_ids: None,
            allowed_datasource_ids: None,
        }
    }
}

/// 六个 handler 共享的依赖集合
pub struct OpsSharedDeps {
    pub ssh_pool: Arc<SshConnectionPool>,
    pub ops_server_mapper: Arc<dyn OpsServerMapper>,
    pub ops_server_metric_mapper: Arc<dyn OpsServerMetricMapper>,
    pub ops_alert_mapper: Arc<dyn OpsAlertMapper>,
    pub ops_audit_log_mapper: Arc<dyn OpsAuditLogMapper>,
    pub system_config_mapper: Arc<dyn SystemConfigMapper>,
    /// 可观测数据源清单（指标源 / 链路源；工具与看板按 code 指定源查询）
    pub obs_source_mapper: Arc<dyn crab_storage::ObsSourceMapper>,
    /// 密钥管理（`mutil_work_secret_key`）：可观测源 token 里的 `${name}` 占位符在
    /// **发请求前**即时解析（与看板 http 桥接同一份密钥数据、同一套语法；明文 token 不查此库）
    pub secret_key_mapper: Arc<dyn crab_storage::SecretKeyMapper>,
    pub executor_registry: Arc<OpsExecutorRegistry>,
    /// 事件推送 sink（app 启动后注入一次；fork 出的运行实例共享同一份，晚绑定也能生效）
    event_sink: Arc<RwLock<Option<OpsEventSink>>>,
    /// 当前实例的驱动上下文。**每个运行实例各持一份**：ops 运行启动时经
    /// [`Self::fork_with_context`] 派生独立实例，并发运行（交互会话 / 告警自动排查 /
    /// 定时巡检 / 重启续跑）各自读写自己的副本，不会互相覆盖白名单与审计归属。
    drive_context: Mutex<OpsDriveContext>,
    /// 自动扫描引擎（§3.2），app_state 构建后注入；addServer 后触发接入危险扫描
    scan_engine: Arc<RwLock<Option<Arc<OpsScanEngine>>>>,
    /// 数据库工具链依赖（§10.4），app_state 构建数据源组件后注入；未注入时数据库工具报错提示
    datasource_deps: Arc<RwLock<Option<Arc<OpsDatasourceDeps>>>>,
    /// 运维资产删除清理器（app_state 构建 OpsAssetPurge 后注入）：
    /// removeServer / removeResource 用它统一清理派生数据（指标、告警、承载资源、记忆、拓扑），
    /// SQLite 侧在单个事务内完成
    asset_purge: Arc<RwLock<Option<Arc<OpsAssetPurge>>>>,
    pub data_dir: PathBuf,
    pub resource_dir: PathBuf,
    /// 风险判定器懒构建缓存（跨运行实例共享，避免每次运行重复创建模型客户端）
    risk_judge: Arc<tokio::sync::OnceCell<Option<Arc<OpsCommandRiskJudge>>>>,
    /// 事件记录 Mapper（ops_command_* 事件持久化，历史回放用）
    event_record_mapper: Arc<dyn EventRecordMapper>,
    /// ops_command_* 事件持久化序号（与 AGUI 事件 sequence_no 独立计数；跨运行实例共享）
    event_seq: Arc<AtomicI64>,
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
        obs_source_mapper: Arc<dyn crab_storage::ObsSourceMapper>,
        secret_key_mapper: Arc<dyn crab_storage::SecretKeyMapper>,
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
            obs_source_mapper,
            secret_key_mapper,
            executor_registry,
            event_sink: Arc::new(RwLock::new(None)),
            drive_context: Mutex::new(OpsDriveContext::default()),
            scan_engine: Arc::new(RwLock::new(None)),
            datasource_deps: Arc::new(RwLock::new(None)),
            asset_purge: Arc::new(RwLock::new(None)),
            data_dir,
            resource_dir,
            risk_judge: Arc::new(tokio::sync::OnceCell::new()),
            event_record_mapper,
            event_seq: Arc::new(AtomicI64::new(0)),
        }
    }

    /// 派生一个**带独立驱动上下文**的共享依赖实例（供单次 ops 运行使用）。
    ///
    /// 所有 mapper / 连接池 / 共享缓存（事件序号、风险判定器、事件 sink、扫描引擎、
    /// 数据源工具链）沿用父实例的 `Arc`，只有 `drive_context` 是本次运行专属快照：
    /// - 并发运行各自持有自己的白名单 / 审计 session_id / operator，互不覆盖；
    /// - 运行结束也没有全局清理动作，其他运行不会误清本运行的上下文；
    /// - 工具实例被确认流/askUser 续跑复用时，上下文仍然有效。
    ///
    /// `allowed_*` 语义同 [`Self::set_context`]：`None` 不启用校验、`Some(空)` 拒绝全部。
    pub fn fork_with_context(
        &self,
        session_id: Option<String>,
        operator: &str,
        allowed_server_ids: Option<HashSet<String>>,
        allowed_datasource_ids: Option<HashSet<String>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            ssh_pool: self.ssh_pool.clone(),
            ops_server_mapper: self.ops_server_mapper.clone(),
            ops_server_metric_mapper: self.ops_server_metric_mapper.clone(),
            ops_alert_mapper: self.ops_alert_mapper.clone(),
            ops_audit_log_mapper: self.ops_audit_log_mapper.clone(),
            system_config_mapper: self.system_config_mapper.clone(),
            obs_source_mapper: self.obs_source_mapper.clone(),
            secret_key_mapper: self.secret_key_mapper.clone(),
            executor_registry: self.executor_registry.clone(),
            event_sink: self.event_sink.clone(),
            drive_context: Mutex::new(OpsDriveContext {
                session_id,
                operator: operator.to_string(),
                allowed_server_ids,
                allowed_datasource_ids,
            }),
            scan_engine: self.scan_engine.clone(),
            datasource_deps: self.datasource_deps.clone(),
            asset_purge: self.asset_purge.clone(),
            data_dir: self.data_dir.clone(),
            resource_dir: self.resource_dir.clone(),
            risk_judge: self.risk_judge.clone(),
            event_record_mapper: self.event_record_mapper.clone(),
            event_seq: self.event_seq.clone(),
        })
    }

    /// 推送 AGUI 事件并持久化到 event_record（历史回放用）；未注入 sink 时仅持久化
    pub fn emit(&self, event: &str, payload: Value) {
        self.persist_event(event, &payload);
        if let Some(sink) = self.event_sink.read().unwrap().as_ref() {
            sink(event, payload);
        }
    }

    /// 将 ops_command_* / ops_db_command_* 事件持久化到 event_record 表，供历史回放重放确认卡片。
    ///
    /// payload 原始字段不含 `type`/`timestamp`，此处补充后存入 event_record.payload，
    /// 前端 replayHistory 据此重放命令卡片。无会话上下文（自动流程）时跳过。
    /// db_handler 对 ops_db_command_* 事件直接调用本方法（前端推送由 DbConfirmManager
    /// 自带 sink 完成，避免经 OpsEventSink 重复推送）。
    pub(crate) fn persist_event(&self, event: &str, payload: &Value) {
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
            event_type: event.to_string(),
            agent_type: "main".to_string(),
            conversation_id: Some(session_id.clone()),
            agent_phase: None,
            visibility: Some("SHOW".to_string()),
            payload: serde_json::to_string(&Value::Object(enriched)).ok(),
            sequence_no: seq,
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

    /// 注入自动扫描引擎（app_state 构建 OpsScanEngine 后调用）
    pub fn set_scan_engine(&self, engine: Arc<OpsScanEngine>) {
        *self.scan_engine.write().unwrap() = Some(engine);
    }

    /// 取自动扫描引擎（未注入时为 None，addServer 跳过接入危险扫描）
    pub(crate) fn scan_engine(&self) -> Option<Arc<OpsScanEngine>> {
        self.scan_engine.read().unwrap().clone()
    }

    /// 注入数据库工具链依赖（app_state 构建 datasource_pool / db_confirm_manager 等后调用）
    pub fn set_datasource_deps(&self, deps: Arc<OpsDatasourceDeps>) {
        *self.datasource_deps.write().unwrap() = Some(deps);
    }

    /// 注入运维资产删除清理器（app_state 构建 OpsAssetPurge 后调用）
    pub fn set_asset_purge(&self, purge: Arc<OpsAssetPurge>) {
        *self.asset_purge.write().unwrap() = Some(purge);
    }

    /// 取运维资产删除清理器；未注入时返回 None（handler 回退到各入口自己的基础清理）
    pub(crate) fn asset_purge(&self) -> Option<Arc<OpsAssetPurge>> {
        self.asset_purge.read().unwrap().clone()
    }

    /// 取数据库工具链依赖；未注入时返回 Err（数据库工具直接报错提示）
    pub(crate) fn datasource_deps(&self) -> Result<Arc<OpsDatasourceDeps>, String> {
        self.datasource_deps
            .read()
            .unwrap()
            .clone()
            .ok_or_else(|| "数据源功能未初始化（datasource_deps 未注入）".to_string())
    }

    /// 设置当前驱动上下文（4b2 ops_chat_send / run_ops_agent_quest_full 驱动智能体前调用）
    ///
    /// `allowed_server_ids`：当前 quest 绑定的服务器白名单。
    /// `allowed_datasource_ids`：当前 quest 绑定的数据源白名单（§10.6）。
    /// - `None`：不启用绑定校验（未注入白名单的入口）
    /// - `Some(set)`：仅允许操作集合内目标（`Some(空)` 拒绝全部）
    pub fn set_context(
        &self,
        session_id: Option<String>,
        operator: &str,
        allowed_server_ids: Option<HashSet<String>>,
        allowed_datasource_ids: Option<HashSet<String>>,
    ) {
        let mut ctx = self.drive_context.lock().unwrap();
        ctx.session_id = session_id;
        ctx.operator = operator.to_string();
        ctx.allowed_server_ids = allowed_server_ids;
        ctx.allowed_datasource_ids = allowed_datasource_ids;
    }

    /// 清理驱动上下文（仅当当前上下文仍属于该会话时；运行结束的守护任务调用）
    pub fn clear_context_if(&self, session_id: &str) {
        let mut ctx = self.drive_context.lock().unwrap();
        if ctx.session_id.as_deref() == Some(session_id) {
            ctx.session_id = None;
            ctx.operator = "agent".to_string();
            ctx.allowed_server_ids = None;
            ctx.allowed_datasource_ids = None;
        }
    }

    /// 当前驱动上下文的操作人（'agent' / 'agent-auto' / 'agent-cron' / 'agent-report'）；
    /// 驱动智能体前由 set_context 设置，stream_chat 构建工具分类时据此判断是否为定时巡检会话
    pub fn current_operator(&self) -> String {
        self.drive_context.lock().unwrap().operator.clone()
    }

    /// 当前驱动上下文的服务器白名单（listAlerts / clusterOverview 等
    /// 清单/总览查询据此过滤结果，使智能体只能看到白名单内的服务器）：
    /// - `None`：未启用绑定校验（自动排查 / 定时巡检），不过滤
    /// - `Some(set)`：仅保留集合内服务器（空集 = 全部不可见）
    /// 注：pageServer/searchServer 为资产检索工具，清单查询不按白名单过滤。
    pub fn allowed_servers(&self) -> Option<HashSet<String>> {
        self.drive_context
            .lock()
            .unwrap()
            .allowed_server_ids
            .clone()
    }

    /// 当前驱动上下文的数据源白名单（§10.6，供 db_handler 的 `authorize_datasource_id`
    /// 与 listAlerts 按来源过滤使用），语义同 [`Self::allowed_servers`]
    /// 注：listDatasources 不按白名单过滤（数据源清单对全部会话可见）。
    pub fn allowed_datasources(&self) -> Option<HashSet<String>> {
        self.drive_context
            .lock()
            .unwrap()
            .allowed_datasource_ids
            .clone()
    }

    /// 校验单个目标服务器是否在当前 quest 绑定的白名单内。
    ///
    /// - 上下文未设置白名单（`None`，如 auto/cron、页面直连、未驱动）-> 放行
    /// - 白名单为空集（会话未绑定任何服务器）-> 拒绝，提示先绑定服务器
    /// - 不在白名单内 -> 拒绝，提示仅能操作已绑定服务器
    ///
    /// 在所有带 serverId 参数的变更/执行类工具执行前调用（remoteRunCommand、远程文件读/写/删、
    /// 日志查询、备份恢复、服务器资产变更/删除、指标/告警查询与上报），与命令空值校验同级，
    /// 失败直接返回 Err，不进入风险判定 / 确认流 / 审计。
    /// pageServer / searchServer / getServer / testServersConnection / getClusterOverview / listAlerts(无 serverId)
    /// 等清单/详情/连接测试查询不校验（服务器资产查询不受白名单限制）。
    pub fn authorize_server_id(&self, server_id: &str) -> Result<(), String> {
        let ctx = self.drive_context.lock().unwrap();
        match &ctx.allowed_server_ids {
            None => Ok(()),
            Some(set) if set.is_empty() => Err(
                "当前会话未绑定任何服务器，请先在会话右上角绑定目标服务器后再执行操作".to_string(),
            ),
            Some(set) if set.contains(server_id) => Ok(()),
            // 报错中列出已绑定的服务器 ID，便于模型在误传名称/旧 ID 时直接用正确 ID 重试
            Some(set) => Err(format!(
                "服务器 {server_id} 未绑定到当前会话，仅能操作会话已绑定的服务器\
                 （serverId 必须传服务器ID而非名称，当前已绑定的服务器ID：{}）",
                sorted_ids(set)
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

    /// 校验单个目标数据源是否在当前 quest 绑定的数据源白名单内（§10.6，仿 authorize_server_id）。
    ///
    /// - 上下文未设置白名单（`None`，如 auto/cron、页面直连、未驱动）-> 放行
    /// - 白名单为空集（会话未绑定任何数据源）-> 拒绝，提示先绑定数据源
    /// - 不在白名单内 -> 拒绝，提示仅能操作已绑定数据源
    ///
    /// 在带 datasourceId 参数的变更/执行类工具执行前调用（execSql / killSession / setMaxConnections /
    /// 表结构 / 会话 / 死锁 / 慢 SQL / 指标查询），失败直接返回 Err，
    /// 不进入风险判定 / 确认流 / 审计。
    /// listDatasources / getDatasource / testDatasource 等清单/详情/连接测试查询不校验
    /// （数据源资产查询不受白名单限制）。
    pub fn authorize_datasource_id(&self, datasource_id: &str) -> Result<(), String> {
        let ctx = self.drive_context.lock().unwrap();
        match &ctx.allowed_datasource_ids {
            None => Ok(()),
            Some(set) if set.is_empty() => Err(
                "当前会话未绑定任何数据源，请先在会话右上角绑定目标数据源后再执行操作".to_string(),
            ),
            Some(set) if set.contains(datasource_id) => Ok(()),
            // 报错中列出已绑定的数据源 ID，便于模型在误传名称/旧 ID 时直接用正确 ID 重试
            Some(set) => Err(format!(
                "数据源 {datasource_id} 未绑定到当前会话，仅能操作会话已绑定的数据源\
                 （datasourceId 必须传数据源ID而非名称，当前已绑定的数据源ID：{}）",
                sorted_ids(set)
            )),
        }
    }

    /// 查询服务器资产，不存在返回 Err
    pub(crate) fn server_po(&self, server_id: &str) -> Result<OpsServerPo, String> {
        block_on_async(self.ops_server_mapper.get_by_id(server_id))
            .map_err(|e| format!("查询服务器失败: {e}"))?
            .ok_or_else(|| format!("服务器不存在: {server_id}"))
    }

    /// 统一审计写入（失败只告警不阻断主流程）；
    /// session_id / operator 以当前驱动上下文为准（entry 中的对应字段被覆盖，默认为 None/'agent'）
    pub(crate) fn write_audit(&self, entry: OpsAuditEntry) {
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

    /// 统一 SQL 执行记录写入（ops_sql_exec_record，§7.5；失败只告警不阻断主流程）；
    /// session_id / operator 以当前驱动上下文为准（同 write_audit 语义）。
    /// 依赖未注入（datasource_deps 为空）时跳过。
    pub(crate) fn write_sql_exec_record(&self, entry: OpsSqlExecEntry) {
        let (session_id, operator) = {
            let ctx = self.drive_context.lock().unwrap();
            (ctx.session_id.clone(), ctx.operator.clone())
        };
        let Ok(ddeps) = self.datasource_deps() else {
            return;
        };
        let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
        let po = OpsSqlExecRecordPo {
            id: uuid::Uuid::new_v4().to_string(),
            session_id,
            datasource_id: entry.datasource_id,
            datasource_name: entry.datasource_name,
            database: entry.database,
            operator,
            sql_text: truncate_chars(&entry.sql_text, 64 * 1024),
            sql_type: entry.sql_type,
            risk: entry.risk,
            status: entry.status,
            rows_affected: entry.rows_affected,
            output: entry.output.map(|o| truncate_chars(&o, 2000)),
            duration: entry.duration_ms,
            confirmed_by: entry.confirmed_by,
            create_time: Some(now.clone()),
            update_time: Some(now),
        };
        if let Err(e) = block_on_async(ddeps.ops_sql_exec_record_mapper.insert(&po)) {
            tracing::warn!(error = %e, "[ops-db] SQL 执行记录写入失败");
        }
    }

    /// 懒构建风险判定器（try_new 模式，模型配置不完整返回 None 并缓存）
    fn risk_judge(&self) -> Option<Arc<OpsCommandRiskJudge>> {
        block_on_async(self.risk_judge.get_or_init(|| async {
            let mapper = self.system_config_mapper.clone();
            let vendor = get_config_value(&mapper, "modelVendor")
                .await
                .unwrap_or_default();
            let name = get_config_value(&mapper, "modelName")
                .await
                .unwrap_or_default();
            let url = get_config_value(&mapper, "modelUrl")
                .await
                .unwrap_or_default();
            let api_key = get_config_value(&mapper, "apiKey")
                .await
                .unwrap_or_default();
            // 模型是否已配置：远程模式看服务端标识，本地模式看本地模型目录，直连看 modelName
            let configured = match resolve_model_mode(&mapper, &vendor).await {
                ModelMode::Remote => !vendor.is_empty(),
                ModelMode::Local => {
                    !crate::commands::model_config::read_local_models(&mapper)
                        .await
                        .is_empty()
                }
                ModelMode::Direct => !name.is_empty(),
            };
            if !configured {
                tracing::warn!("[ops] AI 模型未配置，风险判定回退保守默认（需人工确认）");
                return None;
            }
            let config =
                build_chat_ai_model_config(&vendor, &name, &url, &api_key, &mapper, ModelTier::Low, None).await;
            let chat_log_dir = if cfg!(debug_assertions) {
                Some(format!(
                    "{}/chatLog/ops-risk-judge",
                    self.data_dir.to_string_lossy()
                ))
            } else {
                None
            };
            OpsCommandRiskJudge::try_new(config, chat_log_dir)
        }))
        .clone()
    }

    /// 五级风险判定：完全依赖 low 档模型判定；模型不可用时回退保守默认（需人工确认）。
    ///
    /// `server_ids` 为目标服务器 ID（本地操作为 `["local"]`，空列表则不带历史上下文），
    /// 用于从审计日志按服务器查询最近的历史命令与判定结果（最多 10 条），
    /// 与当前命令一并提供给模型，避免「先写入危险脚本再执行」被误判为低风险。
    pub fn judge_risk(&self, server_ids: &[String], command: &str, intent: &str) -> OpsRiskVerdict {
        match self.risk_judge() {
            Some(judge) => {
                let history = self.load_risk_history(server_ids);
                block_on_async(judge.judge(command, intent, &history))
            }
            None => fallback_verdict(command, intent),
        }
    }

    /// 从审计日志按服务器 ID 查询最近的历史命令与判定结果（最多 10 条）。
    /// 多台服务器时逐台查询合并、按命令去重，超出上限即截断。
    fn load_risk_history(&self, server_ids: &[String]) -> Vec<OpsRiskHistoryItem> {
        const MAX_HISTORY: usize = 10;
        if server_ids.is_empty() {
            return Vec::new();
        }
        let mut items: Vec<OpsRiskHistoryItem> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for sid in server_ids {
            let filter = OpsAuditQueryFilter {
                server_id: Some(sid.clone()),
                page: 1,
                size: MAX_HISTORY as i64,
                ..Default::default()
            };
            let page = block_on_async(self.ops_audit_log_mapper.select_page(&filter));
            let Ok(page) = page else {
                continue;
            };
            for rec in page.records {
                if items.len() >= MAX_HISTORY {
                    return items;
                }
                if !seen.insert(rec.command.clone()) {
                    continue;
                }
                items.push(OpsRiskHistoryItem {
                    command: rec.command,
                    risk: rec.risk,
                });
            }
        }
        items
    }

    /// 读取脚本确认执行等级配置。
    ///
    /// - 优先从 toolPermissions 中读取该工具的 confirmLevel
    ///   （用户可在工具权限页为每个内部确认工具配置确认等级），未配置时回退：
    /// - execSql 回退数据库专用 opsDbConfirmLevel（而非全局 opsScriptConfirmLevel）；
    /// - 其他工具回退全局 opsScriptConfirmLevel，默认 "low"
    ///
    /// 无人值守自动化流程（agent-auto / agent-report）固定 critical
    pub fn get_confirm_level(&self, tool_name: &str) -> String {
        if matches!(
            self.current_operator().as_str(),
            "agent-report" | "agent-auto"
        ) {
            return LEVEL_CRITICAL.to_string();
        }
        // 所有内部确认工具优先从 toolPermissions 中读取 per-tool 确认等级
        if let Some(level) = self.read_tool_confirm_level(tool_name) {
            return level;
        }
        if tool_name == "execSql" {
            return self.get_db_confirm_level();
        }
        self.global_confirm_level()
    }

    /// 读取数据库 SQL 确认等级阈值（opsDbConfirmLevel，默认 medium，§10.4 第 2 步）；
    /// 无人值守流程（agent-auto / agent-cron / agent-report）固定 critical
    pub fn get_db_confirm_level(&self) -> String {
        if matches!(
            self.current_operator().as_str(),
            "agent-auto" | "agent-cron" | "agent-report"
        ) {
            return LEVEL_CRITICAL.to_string();
        }
        block_on_async(async {
            get_config_value(&self.system_config_mapper, CONFIRM_LEVEL_CONFIG_KEY)
                .await
                .filter(|v| !v.trim().is_empty())
                .unwrap_or_else(|| DEFAULT_CONFIRM_LEVEL.to_string())
        })
    }

    /// 数据库 SQL 是否需要人工确认（§10.4 第 2 步，LLM 工具路径）：
    /// 仅按确认等级阈值判定（toolPermissions.execSql.confirmLevel 优先，回退 opsDbConfirmLevel）。
    /// 「每次询问」不再叠加本道门（与 remoteRunCommand/localRunCommand 的 agent 语义一致）：
    /// 交互式 agent 下引擎级权限卡（TOOL_PERMISSION_REQUEST）已完成逐次确认，
    /// 此处再确认会阻塞在聊天页不可见的二次确认卡上（DbConfirmManager 空等至超时）。
    /// 注：只读模式 `opsDbReadOnlyEnabled` 只管前端 SQL 控制台手动执行（`commands/datasource.rs`），
    /// 不参与 LLM 工具路径的确认判定（职责拆分：LLM 侧由确认等级体系管控）
    pub(crate) fn db_needs_confirm(&self, sql_type: &str, risk: &str) -> bool {
        let confirm_level = self
            .read_tool_confirm_level("execSql")
            .unwrap_or_else(|| self.get_db_confirm_level());
        DbSqlRiskJudge::needs_confirmation(sql_type, risk, &confirm_level, false)
    }

    /// 读取结果集行数上限（opsDbQueryMaxRows，默认 1000，clamp 1..=100000）
    pub(crate) fn db_query_max_rows(&self) -> usize {
        block_on_async(async {
            get_config_value(&self.system_config_mapper, "opsDbQueryMaxRows")
                .await
                .and_then(|v| v.trim().parse::<usize>().ok())
                .unwrap_or(1000)
                .clamp(1, 100000)
        })
    }

    /// 读取全局确认执行等级（opsScriptConfirmLevel，默认 low）
    fn global_confirm_level(&self) -> String {
        block_on_async(async {
            get_config_value(&self.system_config_mapper, "opsScriptConfirmLevel")
                .await
                .unwrap_or_else(|| "low".to_string())
        })
    }

    /// 判断工具是否需要人工确认（仅对非交互流程有意义）。
    ///
    /// - **内部确认工具（见 [`AGENT_GATE_TOOLS`]，交互式 agent）**：恒 false——
    ///   确认已由引擎权限层承担（Ask 时按「预评估风险 ≥ confirmLevel 门槛」挂起权限卡，
    ///   见 HashMapPermissionChecker::decide_with_params），handler 不再二次确认。
    /// - **其他工具 / 非交互流程（agent-cron 等）**：保持「阈值确认 + 每次询问（或）」原语义；
    ///   命中时调用方直接拒绝执行（写 blocked 审计），不再阻塞等待人工确认。
    ///   execSql 走 [`db_needs_confirm`]，不经本函数。
    pub(crate) fn needs_confirm(&self, tool_name: &str, risk_level: &str) -> bool {
        if AGENT_GATE_TOOLS.contains(&tool_name) && self.current_operator() == "agent" {
            // 交互式 agent：确认已由引擎权限卡承担
            return false;
        }
        // 其他工具 / 非交互流程（agent-cron 等）：阈值确认 + 「每次询问」（或）
        let confirm_level = self.get_confirm_level(tool_name);
        needs_confirmation(risk_level, &confirm_level) || self.tool_ask_confirmed(tool_name)
    }

    /// 从 toolPermissions 中读取指定工具的 confirmLevel（所有内部确认工具通用）。
    /// `auto` 不在工具级可选范围（自动执行请用「直接执行」权限），遇到则视为未配置、回退全局。
    fn read_tool_confirm_level(&self, tool_name: &str) -> Option<String> {
        let perms = block_on_async(async {
            get_config_value(&self.system_config_mapper, "toolPermissions")
                .await
                .unwrap_or_else(|| "{}".to_string())
        });
        let v: serde_json::Value = serde_json::from_str(&perms).ok()?;
        // 旧工具名 key 迁移（replaceFileContent→localEditFileByReplace，writeFileRange 删除）
        let v = migrate_tool_permissions_value(v);
        let tool_val = v.get(tool_name)?;
        // 复合格式：{"permission": "ask", "confirmLevel": "high"}
        if let Some(obj) = tool_val.as_object() {
            let level = obj.get("confirmLevel").and_then(|v| v.as_str())?;
            if level == LEVEL_AUTO {
                return None;
            }
            return Some(level.to_string());
        }
        None
    }

    /// 告警分析处理流程（operator='agent-auto' / 'agent-report'）对超过执行等级限制的命令直接拒绝执行：
    /// 这些流程全程无人工参与，进确认流只会空等 5 分钟超时，阻塞后续告警处理与报告生成。
    ///
    /// 执行等级限制随运维配置是否开启自动修复（`opsAlertAutoHandle`，缺省视为开启）分别读取：
    /// - 开启自动修复：读 `opsAlertFixRejectLevel`（缺省 high，即允许高及以下、仅非常危险拒绝）
    /// - 未开启自动修复（仅分析不处理）：读 `opsAlertAnalyzeRejectLevel`（缺省 medium，即允许中及以下、高危及以上拒绝）
    /// 配置值为允许自动执行的最高等级，风险等级超过该值即直接拒绝执行；配置非法时回退对应缺省值。
    pub(crate) fn should_reject_in_auto_flow(&self, level: &str) -> bool {
        if !matches!(
            self.current_operator().as_str(),
            "agent-report" | "agent-auto"
        ) {
            return false;
        }
        let auto_handle = block_on_async(async {
            get_config_value(&self.system_config_mapper, "opsAlertAutoHandle")
                .await
                .map(|v| v.trim() != "false")
                .unwrap_or(true)
        });
        if auto_handle {
            self.auto_flow_level_reached(level, REJECT_LEVEL_FIX_KEY, LEVEL_HIGH)
        } else {
            self.auto_flow_level_reached(level, REJECT_LEVEL_ANALYZE_KEY, LEVEL_MEDIUM)
        }
    }

    /// 数据源告警分析处理流程的拒绝阈值：与 [`should_reject_in_auto_flow`] 同款语义，
    /// 但开关读独立的 `opsDbAutoHandle`（缺省/非 true 视为关闭，数据库修复默认仅分析）：
    /// - 开启自动修复：读 `opsDbFixRejectLevel`（缺省 high，即允许高及以下、仅非常危险拒绝）
    /// - 未开启自动修复（仅分析不处理）：读 `opsDbAnalyzeRejectLevel`（缺省 medium，即允许中及以下、高危及以上拒绝）
    pub(crate) fn should_reject_in_db_auto_flow(&self, level: &str) -> bool {
        if !matches!(
            self.current_operator().as_str(),
            "agent-report" | "agent-auto"
        ) {
            return false;
        }
        let auto_handle = block_on_async(async {
            get_config_value(&self.system_config_mapper, "opsDbAutoHandle")
                .await
                .map(|v| v.trim() == "true")
                .unwrap_or(false)
        });
        if auto_handle {
            self.auto_flow_level_reached(level, REJECT_LEVEL_DB_FIX_KEY, LEVEL_HIGH)
        } else {
            self.auto_flow_level_reached(level, REJECT_LEVEL_DB_ANALYZE_KEY, LEVEL_MEDIUM)
        }
    }

    /// 无人值守流程拒绝判定：读等级限制配置键（非法值回退 default），
    /// 配置值为允许自动执行的最高等级，风险等级超过该值即拒绝
    fn auto_flow_level_reached(&self, level: &str, config_key: &str, default: &str) -> bool {
        let threshold = block_on_async(async {
            get_config_value(&self.system_config_mapper, config_key).await
        })
        .map(|v| v.trim().to_ascii_lowercase())
        .filter(|v| {
            matches!(
                v.as_str(),
                LEVEL_SAFE | LEVEL_LOW | LEVEL_MEDIUM | LEVEL_HIGH | LEVEL_CRITICAL
            )
        })
        .unwrap_or_else(|| default.to_string());
        exceeds_level(level, &threshold)
    }

    /// 当前会话中该工具是否被用户配置为「每次询问」（ask）。
    ///
    /// 交互式 agent 下，内部确认工具（AGENT_GATE_TOOLS）以此作为确认开关：
    /// ask → 按该工具确认等级门槛判定，非 ask → 自动执行（见 [`needs_confirm`]）；
    /// 其余场景与阈值确认是「或」关系，任一命中即需人工确认一次，
    /// 保证「权限询问 + 阈值确认」两个逻辑不会叠加成两次确认。
    /// 引擎层对「每次询问」的门槛工具按预评估风险挂起权限卡
    /// （见 stream_chat::read_tool_confirm_levels 与 HashMapPermissionChecker::decide_with_params），
    /// 此处读取用户原始配置（system_config.toolPermissions）以吸收「每次询问」语义。
    ///
    /// 非交互式自动化流程（agent-auto / agent-report / agent-cron）无人工参与，ask 不生效
    /// （阈值逻辑由 get_confirm_level / should_reject_in_auto_flow 处理）。
    pub(crate) fn tool_ask_confirmed(&self, tool_name: &str) -> bool {
        if self.current_operator() != "agent" {
            return false;
        }
        let perms = block_on_async(async {
            get_config_value(&self.system_config_mapper, "toolPermissions")
                .await
                .unwrap_or_else(|| "{}".to_string())
        });
        match serde_json::from_str::<serde_json::Value>(&perms) {
            // 旧工具名 key 迁移（replaceFileContent→localEditFileByReplace，writeFileRange 删除）
            Ok(v) => {
                let v = migrate_tool_permissions_value(v);
                let tool_val = match v.get(tool_name) {
                    Some(val) => val,
                    None => return false,
                };
                // 复合格式：{"permission": "ask", "confirmLevel": "high"}
                if let Some(obj) = tool_val.as_object() {
                    return obj
                        .get("permission")
                        .and_then(|v| v.as_str())
                        .map(|s| s.eq_ignore_ascii_case("ASK"))
                        .unwrap_or(false);
                }
                // 简单字符串格式："ask"
                tool_val
                    .as_str()
                    .map(|s| s.eq_ignore_ascii_case("ASK"))
                    .unwrap_or(false)
            }
            Err(_) => false,
        }
    }
}