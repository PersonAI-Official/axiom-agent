//! 应用状态（依赖注入容器）
//!
//! 对应 Java Spring Boot 的 IoC 容器，集中管理所有 Mapper 实例和运行时状态。
//! 通过 `app.manage(app_state)` 托管到 Tauri，command 中通过 `State<'_, AppState>` 获取。

use crab_storage::*;
use crab_chatagent::handler::BrowserHandler;
use crab_chatagent::handler::ComputerUseHandler;
use crab_chatagent::schedule::ScheduleEngine;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::Mutex;

use super::chat_agent_registry::ChatAgentRegistry;
use super::code_graph_service::CodeGraphService;
use super::ops_alert_analyzer::OpsAlertAnalyzer;
use super::ops_metric_collector::OpsMetricCollector;
use super::relay_runtime::RelayRuntime;
use super::shell_session_pool::ShellSessionPool;
use super::ssh_connection_pool::SshConnectionPool;
use super::weixin_qr_login::WeixinQrLoginManager;

/// 从 AppState 中提取的运行时数据
///
/// 用于在 `tokio::spawn` 后台任务中持有所有需要的 mapper 和运行时引用，
/// 避免在异步任务中借用 `State<'_, AppState>`。
#[derive(Clone)]
pub struct AgentRunData {
    pub ai_agent_config_mapper: Arc<dyn AiAgentConfigMapper>,
    pub ai_agent_relation_mapper: Arc<dyn AiAgentRelationMapper>,
    pub app_metadata_mapper: Arc<dyn AppMetadataMapper>,
    pub system_config_mapper: Arc<dyn SystemConfigMapper>,
    pub kg_entities_mapper: Arc<dyn KgEntitiesMapper>,
    pub kg_entity_content_mapper: Arc<dyn KgEntityContentMapper>,
    pub kg_relations_mapper: Arc<dyn KgRelationsMapper>,
    pub entities_vec_mapper: Arc<dyn EntitiesVecMapper>,
    pub raw_memory_mapper: Arc<dyn RawMemoryMapper>,
    pub event_record_mapper: Arc<dyn EventRecordMapper>,
    pub short_term_memory_mapper: Arc<dyn ShortTermMemoryMapper>,
    pub schedule_task_mapper: Arc<dyn ScheduleTaskMapper>,
    pub todo_item_mapper: Arc<dyn TodoItemMapper>,
    pub skill_mapper: Arc<dyn SkillMapper>,
    pub skill_resource_mapper: Arc<dyn SkillResourceMapper>,
    pub sub_agent_mapper: Arc<dyn SubAgentMapper>,
    pub secret_key_mapper: Arc<dyn SecretKeyMapper>,
    pub ai_agent_mapper: Arc<dyn AiAgentMapper>,
    pub shell_session_pool: Arc<super::shell_session_pool::ShellSessionPool>,
    pub channel_runtime: Arc<crab_channels::ChannelRuntime>,
    pub mcp_runtime: Arc<crab_mcp::McpRuntime>,
    pub mcp_server_mapper: Arc<dyn McpServerMapper>,
    pub workspace_info_mapper: Arc<dyn WorkspaceInfoMapper>,
    pub quest_info_mapper: Arc<dyn QuestInfoMapper>,
    pub skin_manager: Arc<crab_skin::SkinManager>,
    pub chat_stop_flags: Arc<Mutex<HashMap<String, Arc<std::sync::atomic::AtomicBool>>>>,
    pub chat_agent_registry: Arc<ChatAgentRegistry>,
    pub browser_handler: Arc<std::sync::Mutex<Option<Arc<dyn BrowserHandler>>>>,
    pub computer_use_handler: Option<Arc<dyn ComputerUseHandler>>,
    /// 运维模式 6 个 Handler 集合体（ToolBuildContext 按 agent role 注入）
    pub ops_handlers: Arc<super::handler_context::ops_handlers::OpsHandlers>,
    pub data_dir: std::path::PathBuf,
    pub resource_dir: std::path::PathBuf,
    /// 代码知识图谱索引服务（供 stream_chat 构建工具上下文 + workspace 派发后台索引）
    pub code_graph_service: Arc<CodeGraphService>,
}

/// 应用全局状态
#[allow(dead_code)]
pub struct AppState {
    /// 数据库连接池
    pub db: Arc<DbPool>,

    // ==================== Mapper 实例 ====================
    pub ai_agent_mapper: Arc<dyn AiAgentMapper>,
    pub ai_agent_config_mapper: Arc<dyn AiAgentConfigMapper>,
    pub ai_agent_relation_mapper: Arc<dyn AiAgentRelationMapper>,
    pub app_metadata_mapper: Arc<dyn AppMetadataMapper>,
    pub a2a_agent_info_mapper: Arc<dyn A2aAgentInfoMapper>,
    pub channel_mapper: Arc<dyn ChannelMapper>,
    pub entities_vec_mapper: Arc<dyn EntitiesVecMapper>,
    pub event_record_mapper: Arc<dyn EventRecordMapper>,
    pub kg_entities_mapper: Arc<dyn KgEntitiesMapper>,
    pub kg_entity_content_mapper: Arc<dyn KgEntityContentMapper>,
    pub kg_relations_mapper: Arc<dyn KgRelationsMapper>,
    pub mcp_server_mapper: Arc<dyn McpServerMapper>,
    pub quest_info_mapper: Arc<dyn QuestInfoMapper>,
    pub raw_memory_mapper: Arc<dyn RawMemoryMapper>,
    pub schedule_task_mapper: Arc<dyn ScheduleTaskMapper>,
    pub secret_key_mapper: Arc<dyn SecretKeyMapper>,
    pub short_term_memory_mapper: Arc<dyn ShortTermMemoryMapper>,
    pub skill_mapper: Arc<dyn SkillMapper>,
    pub skill_resource_mapper: Arc<dyn SkillResourceMapper>,
    pub skill_vec_mapper: Arc<dyn SkillVecMapper>,
    pub sub_agent_mapper: Arc<dyn SubAgentMapper>,
    pub system_config_mapper: Arc<dyn SystemConfigMapper>,
    pub todo_item_mapper: Arc<dyn TodoItemMapper>,
    pub workspace_info_mapper: Arc<dyn WorkspaceInfoMapper>,

    // ==================== 运维模式 Mapper ====================
    pub ops_server_mapper: Arc<dyn OpsServerMapper>,
    pub ops_server_metric_mapper: Arc<dyn OpsServerMetricMapper>,
    pub ops_alert_mapper: Arc<dyn OpsAlertMapper>,
    pub ops_chat_session_mapper: Arc<dyn OpsChatSessionMapper>,
    pub ops_audit_log_mapper: Arc<dyn OpsAuditLogMapper>,

    // ==================== 代码图谱 Mapper ====================
    pub code_graph_files_mapper: Arc<dyn CodeGraphFilesMapper>,
    pub code_graph_symbols_mapper: Arc<dyn CodeGraphSymbolsMapper>,
    pub code_graph_refs_mapper: Arc<dyn CodeGraphRefsMapper>,

    // ==================== 运行时状态 ====================

    /// 应用数据根目录 (data/)
    pub data_dir: std::path::PathBuf,

    /// 资源根目录 (resources/)
    pub resource_dir: std::path::PathBuf,

    /// 正在运行的对话停止标志 (agentId -> stop_flag)
    pub chat_stop_flags: Arc<Mutex<HashMap<String, Arc<std::sync::atomic::AtomicBool>>>>,

    /// 系统配置缓存 (config_key -> config_value)
    pub system_config_cache: Arc<Mutex<HashMap<String, String>>>,

    /// Shell 命令会话池 (executorId -> ShellSessionHolder)
    pub shell_session_pool: Arc<ShellSessionPool>,

    /// SSH 连接池 (serverId -> SshSessionHolder)
    pub ssh_connection_pool: Arc<SshConnectionPool>,

    /// 运维指标采集器（定时采样 + 阈值告警）
    pub ops_metric_collector: Arc<OpsMetricCollector>,

    /// 告警联动排查器（§4.3：超阈值告警自动驱动运维智能体排查并回写结论）
    pub ops_alert_analyzer: Arc<OpsAlertAnalyzer>,

    /// 运维命令人工确认管理器（messageId -> 待确认命令，5 分钟超时自动取消）
    pub ops_confirm_manager: Arc<super::ops_confirm::OpsConfirmManager>,

    /// 运维后台执行注册表（executorId -> 执行状态/输出，execCommand 转后台用）
    pub ops_executor_registry: Arc<super::handler_context::ops_handlers::OpsExecutorRegistry>,

    /// 运维模式 6 个 Handler 实现集合体（4b2 注入 ToolBuildContext 与 AGUI 事件 sink）
    pub ops_handlers: Arc<super::handler_context::ops_handlers::OpsHandlers>,

    /// 微信扫码登录会话管理器 (agentId -> QrLoginSession)
    pub weixin_qr_login_manager: WeixinQrLoginManager,

    /// 渠道运行时 (agentId:channelType -> Channel 实例)
    pub channel_runtime: Arc<crab_channels::ChannelRuntime>,

    /// ChatAgent 运行时注册表 (agentId -> ChatAgentHolder)
    pub chat_agent_registry: Arc<ChatAgentRegistry>,

    /// 浏览器处理器（全局共享）
    pub browser_handler: Arc<std::sync::Mutex<Option<Arc<dyn BrowserHandler>>>>,

    /// 桌面控制处理器
    pub computer_use_handler: Option<Arc<dyn ComputerUseHandler>>,

    /// 定时任务引擎
    pub schedule_engine: Arc<ScheduleEngine>,

    /// 皮肤管理器 (data/skin/)
    pub skin_manager: Arc<crab_skin::SkinManager>,

    /// MCP 客户端运行时 (serverId -> MCP 连接)
    pub mcp_runtime: Arc<crab_mcp::McpRuntime>,

    /// 代码知识图谱索引服务（工作区级全量重建 + 符号检索）
    pub code_graph_service: Arc<CodeGraphService>,

    /// 移动端中继运行时（WebSocket 连接手机端远程对话）
    pub relay_runtime: Arc<RelayRuntime>,

    /// 应用更新状态机（检查更新/下载进度）
    pub update_status: Arc<Mutex<crate::updater::UpdateStatus>>,
}

impl AppState {
    /// 构建 AppState
    pub fn new(db: DbPool, data_dir: std::path::PathBuf, resource_dir: std::path::PathBuf) -> Self {
        let db = Arc::new(db);
        let channel_runtime = Arc::new(crab_channels::ChannelRuntime::new(db.clone()));
        let skin_manager = Arc::new(crab_skin::SkinManager::new(data_dir.join("skin")));

        // 代码图谱 mapper 提前构造，供 CodeGraphService 组装
        let code_graph_files_mapper: Arc<dyn CodeGraphFilesMapper> =
            Arc::new(CodeGraphFilesMapperImpl::new(db.clone()));
        let code_graph_symbols_mapper: Arc<dyn CodeGraphSymbolsMapper> =
            Arc::new(CodeGraphSymbolsMapperImpl::new(db.clone()));
        let code_graph_refs_mapper: Arc<dyn CodeGraphRefsMapper> =
            Arc::new(CodeGraphRefsMapperImpl::new(db.clone()));
        let workspace_info_mapper: Arc<dyn WorkspaceInfoMapper> =
            Arc::new(WorkspaceInfoMapperImpl::new(db.clone()));
        let code_graph_service = Arc::new(CodeGraphService::new(
            workspace_info_mapper.clone(),
            code_graph_files_mapper.clone(),
            code_graph_symbols_mapper.clone(),
            code_graph_refs_mapper.clone(),
        ));

        // 运维模式 mapper 提前构造，供 SshConnectionPool 解析 server_id → 连接信息 + 凭证
        let ops_server_mapper: Arc<dyn OpsServerMapper> =
            Arc::new(OpsServerMapperImpl::new(db.clone()));
        let secret_key_mapper: Arc<dyn SecretKeyMapper> =
            Arc::new(SecretKeyMapperImpl::new(db.clone()));
        let ssh_connection_pool = Arc::new(SshConnectionPool::new(
            ops_server_mapper.clone(),
            secret_key_mapper.clone(),
        ));
        let ops_server_metric_mapper: Arc<dyn OpsServerMetricMapper> =
            Arc::new(OpsServerMetricMapperImpl::new(db.clone()));
        let ops_alert_mapper: Arc<dyn OpsAlertMapper> =
            Arc::new(OpsAlertMapperImpl::new(db.clone()));
        let system_config_mapper: Arc<dyn SystemConfigMapper> =
            Arc::new(SystemConfigMapperImpl::new(db.clone()));
        let event_record_mapper: Arc<dyn EventRecordMapper> =
            Arc::new(EventRecordMapperImpl::new(db.clone()));
        let chat_stop_flags = Arc::new(Mutex::new(HashMap::new()));
        let chat_agent_registry = Arc::new(ChatAgentRegistry::new());
        let ops_alert_analyzer = Arc::new(OpsAlertAnalyzer::new(
            ops_alert_mapper.clone(),
            ops_server_mapper.clone(),
            ops_server_metric_mapper.clone(),
            event_record_mapper.clone(),
            chat_stop_flags.clone(),
            chat_agent_registry.clone(),
        ));
        let ops_metric_collector = Arc::new(OpsMetricCollector::new(
            ssh_connection_pool.clone(),
            ops_server_mapper.clone(),
            ops_server_metric_mapper.clone(),
            ops_alert_mapper.clone(),
            system_config_mapper.clone(),
            ops_alert_analyzer.clone(),
        ));

        // 运维模式：确认管理器 / 后台执行注册表 / 6 个 Handler 实现（阶段 4b1）
        let ops_audit_log_mapper: Arc<dyn OpsAuditLogMapper> =
            Arc::new(OpsAuditLogMapperImpl::new(db.clone()));
        let ops_confirm_manager =
            Arc::new(super::ops_confirm::OpsConfirmManager::new());
        let ops_executor_registry =
            Arc::new(super::handler_context::ops_handlers::OpsExecutorRegistry::new());
        let ops_shared_deps =
            Arc::new(super::handler_context::ops_handlers::OpsSharedDeps::new(
                ssh_connection_pool.clone(),
                ops_server_mapper.clone(),
                ops_server_metric_mapper.clone(),
                ops_alert_mapper.clone(),
                ops_audit_log_mapper.clone(),
                secret_key_mapper.clone(),
                system_config_mapper.clone(),
                ops_confirm_manager.clone(),
                ops_executor_registry.clone(),
                data_dir.clone(),
                resource_dir.clone(),
            ));
        // reportAlert 插告警后触发 §4.3 联动排查
        ops_shared_deps.set_alert_analyzer(ops_alert_analyzer.clone());
        let ops_handlers = Arc::new(super::handler_context::ops_handlers::OpsHandlers::new(
            ops_shared_deps,
        ));

        Self {
            ai_agent_mapper: Arc::new(AiAgentMapperImpl::new(db.clone())),
            ai_agent_config_mapper: Arc::new(AiAgentConfigMapperImpl::new(db.clone())),
            ai_agent_relation_mapper: Arc::new(AiAgentRelationMapperImpl::new(db.clone())),
            app_metadata_mapper: Arc::new(AppMetadataMapperImpl::new(db.clone())),
            a2a_agent_info_mapper: Arc::new(A2aAgentInfoMapperImpl::new(db.clone())),
            channel_mapper: Arc::new(ChannelMapperImpl::new(db.clone())),
            entities_vec_mapper: Arc::new(EntitiesVecMapperImpl::new(db.clone())),
            event_record_mapper,
            kg_entities_mapper: Arc::new(KgEntitiesMapperImpl::new(db.clone())),
            kg_entity_content_mapper: Arc::new(KgEntityContentMapperImpl::new(db.clone())),
            kg_relations_mapper: Arc::new(KgRelationsMapperImpl::new(db.clone())),
            mcp_server_mapper: Arc::new(McpServerMapperImpl::new(db.clone())),
            quest_info_mapper: Arc::new(QuestInfoMapperImpl::new(db.clone())),
            raw_memory_mapper: Arc::new(RawMemoryMapperImpl::new(db.clone())),
            schedule_task_mapper: Arc::new(ScheduleTaskMapperImpl::new(db.clone())),
            secret_key_mapper,
            short_term_memory_mapper: Arc::new(ShortTermMemoryMapperImpl::new(db.clone())),
            skill_mapper: Arc::new(SkillMapperImpl::new(db.clone())),
            skill_resource_mapper: Arc::new(SkillResourceMapperImpl::new(db.clone())),
            skill_vec_mapper: Arc::new(SkillVecMapperImpl::new(db.clone())),
            sub_agent_mapper: Arc::new(SubAgentMapperImpl::new(db.clone())),
            system_config_mapper,
            todo_item_mapper: Arc::new(TodoItemMapperImpl::new(db.clone())),
            workspace_info_mapper,

            ops_server_mapper,
            ops_server_metric_mapper,
            ops_alert_mapper,
            ops_chat_session_mapper: Arc::new(OpsChatSessionMapperImpl::new(db.clone())),
            ops_audit_log_mapper,
            ops_confirm_manager,
            ops_executor_registry,
            ops_handlers,

            code_graph_files_mapper,
            code_graph_symbols_mapper,
            code_graph_refs_mapper,

            weixin_qr_login_manager: WeixinQrLoginManager::new(db.clone()),
            db,
            data_dir: data_dir.clone(),
            resource_dir,
            chat_stop_flags,
            system_config_cache: Arc::new(Mutex::new(HashMap::new())),
            shell_session_pool: Arc::new(ShellSessionPool::new()),
            ssh_connection_pool,
            ops_metric_collector,
            ops_alert_analyzer,
            channel_runtime,
            chat_agent_registry,
            browser_handler: Arc::new(std::sync::Mutex::new(None)),
            computer_use_handler: {
                #[cfg(target_os = "windows")]
                { Some(Arc::new(crate::computer_use::WindowsComputerUseHandler::new()) as Arc<dyn ComputerUseHandler>) }
                #[cfg(target_os = "macos")]
                { Some(Arc::new(crate::computer_use::MacComputerUseHandler::new()) as Arc<dyn ComputerUseHandler>) }
                #[cfg(target_os = "linux")]
                { Some(Arc::new(crate::computer_use::LinuxComputerUseHandler::new()) as Arc<dyn ComputerUseHandler>) }
                #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
                { None }
            },
            schedule_engine: Arc::new(ScheduleEngine::new()),
            skin_manager,
            mcp_runtime: Arc::new(crab_mcp::McpRuntime::with_config(
                crab_mcp::McpRuntimeConfig {
                    oauth_credential_dir: Some(data_dir.join("mcp").join("oauth")),
                    tool_content_dir: Some(data_dir.join("mcp").join("content")),
                },
            )),
            code_graph_service,
            relay_runtime: Arc::new(RelayRuntime::new()),
            update_status: Arc::new(Mutex::new(crate::updater::UpdateStatus::Idle)),
        }
    }

    /// 获取系统配置值（优先缓存）
    pub async fn get_config_value(&self, key: &str) -> Option<String> {
        // 先查缓存
        {
            let cache = self.system_config_cache.lock().await;
            if let Some(val) = cache.get(key) {
                return Some(val.clone());
            }
        }
        // 缓存未命中，查数据库
        if let Ok(Some(po)) = self.system_config_mapper.select_by_key(key).await {
            let val = po.config_value.unwrap_or_default();
            let mut cache = self.system_config_cache.lock().await;
            cache.insert(key.to_string(), val.clone());
            Some(val)
        } else {
            None
        }
    }

    /// 刷新系统配置缓存
    pub async fn refresh_config_cache(&self) {
        if let Ok(configs) = self.system_config_mapper.select_all().await {
            let mut cache = self.system_config_cache.lock().await;
            cache.clear();
            for po in configs {
                cache.insert(po.config_key.clone(), po.config_value.unwrap_or_default());
            }
        }
    }

    /// 提取运行时数据（供 `tokio::spawn` 后台任务使用）
    ///
    /// 克隆所有 mapper 和运行时引用到 `AgentRunData`，供 `handle_stream_chat`
    /// 和 `answer_ask_user` 在后台任务中复用，避免借用 `State<'_, AppState>`。
    pub fn extract_run_data(&self) -> AgentRunData {
        AgentRunData {
            ai_agent_config_mapper: self.ai_agent_config_mapper.clone(),
            ai_agent_relation_mapper: self.ai_agent_relation_mapper.clone(),
            app_metadata_mapper: self.app_metadata_mapper.clone(),
            system_config_mapper: self.system_config_mapper.clone(),
            kg_entities_mapper: self.kg_entities_mapper.clone(),
            kg_entity_content_mapper: self.kg_entity_content_mapper.clone(),
            kg_relations_mapper: self.kg_relations_mapper.clone(),
            entities_vec_mapper: self.entities_vec_mapper.clone(),
            raw_memory_mapper: self.raw_memory_mapper.clone(),
            event_record_mapper: self.event_record_mapper.clone(),
            short_term_memory_mapper: self.short_term_memory_mapper.clone(),
            schedule_task_mapper: self.schedule_task_mapper.clone(),
            todo_item_mapper: self.todo_item_mapper.clone(),
            skill_mapper: self.skill_mapper.clone(),
            skill_resource_mapper: self.skill_resource_mapper.clone(),
            sub_agent_mapper: self.sub_agent_mapper.clone(),
            secret_key_mapper: self.secret_key_mapper.clone(),
            ai_agent_mapper: self.ai_agent_mapper.clone(),
            shell_session_pool: self.shell_session_pool.clone(),
            channel_runtime: self.channel_runtime.clone(),
            mcp_runtime: self.mcp_runtime.clone(),
            mcp_server_mapper: self.mcp_server_mapper.clone(),
            workspace_info_mapper: self.workspace_info_mapper.clone(),
            quest_info_mapper: self.quest_info_mapper.clone(),
            skin_manager: self.skin_manager.clone(),
            chat_stop_flags: self.chat_stop_flags.clone(),
            chat_agent_registry: self.chat_agent_registry.clone(),
            browser_handler: self.browser_handler.clone(),
            computer_use_handler: self.computer_use_handler.clone(),
            ops_handlers: self.ops_handlers.clone(),
            data_dir: self.data_dir.clone(),
            resource_dir: self.resource_dir.clone(),
            code_graph_service: self.code_graph_service.clone(),
        }
    }
}

/// MCP 运行时事件桥接：OAuth 授权链接自动打开浏览器并通知前端，工具变更通知前端刷新
pub struct McpEventBridge {
    app_handle: tauri::AppHandle,
}

impl McpEventBridge {
    pub fn new(app_handle: tauri::AppHandle) -> Self {
        Self { app_handle }
    }
}

impl crab_mcp::McpEventHandler for McpEventBridge {
    fn on_oauth_authorize_url(&self, server_id: &str, url: &str) {
        use tauri::Emitter;
        use tauri_plugin_opener::OpenerExt;

        if let Err(e) = self.app_handle.opener().open_url(url, None::<&str>) {
            tracing::warn!(server_id, error = %e, "自动打开 OAuth 授权链接失败");
        }
        if let Err(e) = self.app_handle.emit(
            "mcp-oauth-authorize",
            serde_json::json!({"serverId": server_id, "url": url}),
        ) {
            tracing::warn!(server_id, error = %e, "MCP OAuth 事件推送失败");
        }
    }

    fn on_tools_changed(&self, server_id: &str) {
        use tauri::Emitter;

        if let Err(e) = self
            .app_handle
            .emit("mcp-tools-changed", serde_json::json!({"serverId": server_id}))
        {
            tracing::warn!(server_id, error = %e, "MCP 工具变更事件推送失败");
        }
    }
}
