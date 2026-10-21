use std::collections::HashMap;
use std::sync::atomic::AtomicI64;
use std::sync::Arc;

use crab_reactmodel::ToolPermissionType;
use crab_storage::*;

use crate::config::shell_session_pool::ShellSessionPool;

use super::data_handlers::{
    SkillRepoClient, SubAgentStore, TauriAgentConfigHandler, TauriMultiChannelHandler,
    TauriScheduleHandler, TauriSkillHandler, TauriSubAgentHandler, TauriTodoHandler,
};
use super::integration_handlers::{NoOpMemoryOrganization, TauriAgentSiteHandler, TauriHttpExecHandler, TauriMcpHandler, TauriMultimediaClient, TauriSearchClient, TauriWebFetchHandler};
use super::local_exec::TauriToolLocalExecHandler;
use super::mcp_server_config_handler::TauriMcpServerConfigHandler;
use super::ops_handlers::OpsSharedDeps;
use super::memory_handlers::{TauriMemoryGraphHandler, TauriMemoryOriHandler, TauriMemoryShortHandler};
use super::TauriHandlerContext;

/// TauriHandlerContext 构建器
pub struct TauriHandlerContextBuilder {
    agent_id: String,
    data_dir: String,
    workspace_id: String,
    quest_id: String,
    workspace: String,
    conversation_id: String,
    permission_map: HashMap<String, ToolPermissionType>,
    /// ops 内部确认工具的 confirmLevel 门槛 Map（构建期已展开回退全局 opsScriptConfirmLevel）
    confirm_levels: HashMap<String, String>,
    mcp_handler: Option<Arc<TauriMcpHandler>>,
    mcp_server_config_handler: Option<Arc<TauriMcpServerConfigHandler>>,
    search_client: Option<Arc<TauriSearchClient>>,
    http_handler: Option<Arc<TauriHttpExecHandler>>,
    web_fetch_handler: Option<Arc<TauriWebFetchHandler>>,
    multimedia_handler: Option<Arc<TauriMultimediaClient>>,
    /// 智能体页面发布处理器（需要服务端授权信息，未配置时发布工具不可用）
    agent_site_handler: Option<Arc<TauriAgentSiteHandler>>,
    memory_graph_extras: Option<MemoryGraphExtras>,
    mappers: Option<MapperRefs>,
    /// 定时任务调度引擎（可选，CLI 等无引擎场景不注入）
    schedule_engine: Option<Arc<crab_chatagent::schedule::ScheduleEngine>>,
    /// 子智能体共享存储（内存态虚拟子智能体注册表；缺省时创建独立空存储）
    sub_agent_store: Option<SubAgentStore>,
    /// bundled 运行时资源目录（node/python），用于注入 PATH 使智能体可直接调用
    resource_dir: Option<std::path::PathBuf>,
    /// 远程技能仓库客户端（需要服务端授权信息，未配置时远程技能工具不可用）
    skill_repo: Option<Arc<SkillRepoClient>>,
    /// 运维确认流共享依赖（注入后本地命令/文件变更走五级风险确认流；None 维持旧行为）
    ops_deps: Option<Arc<OpsSharedDeps>>,
    /// AppHandle（可选）：技能列表变更后向前端广播 skills-changed；CLI 等无窗口场景不注入
    app: Option<tauri::AppHandle>,
}

pub struct MemoryGraphExtras {
    pub entities_vec_mapper: Arc<dyn EntitiesVecMapper>,
    pub app_metadata_mapper: Arc<dyn AppMetadataMapper>,
    pub embedding_model: Option<Arc<crab_embedding::EmbeddingModel>>,
    /// 技能向量 Mapper（技能混合检索与向量写入；None 时技能检索退化为纯分词）
    pub skill_vec_mapper: Option<Arc<dyn SkillVecMapper>>,
}

struct MapperRefs {
    kg_entities_mapper: Arc<dyn KgEntitiesMapper>,
    kg_entity_content_mapper: Arc<dyn KgEntityContentMapper>,
    kg_relations_mapper: Arc<dyn KgRelationsMapper>,
    raw_memory_mapper: Arc<dyn RawMemoryMapper>,
    event_record_mapper: Arc<dyn EventRecordMapper>,
    short_term_memory_mapper: Arc<dyn ShortTermMemoryMapper>,
    schedule_task_mapper: Arc<dyn ScheduleTaskMapper>,
    todo_item_mapper: Arc<dyn TodoItemMapper>,
    skill_mapper: Arc<dyn SkillMapper>,
    skill_resource_mapper: Arc<dyn SkillResourceMapper>,
    secret_key_mapper: Arc<dyn SecretKeyMapper>,
    script_exec_record_mapper: Arc<dyn ScriptExecRecordMapper>,
    system_config_mapper: Arc<dyn SystemConfigMapper>,
    ops_chat_session_mapper: Arc<dyn OpsChatSessionMapper>,
    shell_session_pool: Arc<ShellSessionPool>,
    channel_runtime: Arc<crab_channels::ChannelRuntime>,
}

impl TauriHandlerContextBuilder {
    pub fn new(agent_id: String, workspace_id: String, quest_id: String) -> Self {
        Self {
            agent_id,
            data_dir: String::new(),
            workspace_id,
            quest_id,
            workspace: String::new(),
            conversation_id: String::new(),
            permission_map: HashMap::new(),
            confirm_levels: HashMap::new(),
            mcp_handler: None,
            mcp_server_config_handler: None,
            search_client: None,
            http_handler: None,
            web_fetch_handler: None,
            multimedia_handler: None,
            agent_site_handler: None,
            memory_graph_extras: None,
            mappers: None,
            schedule_engine: None,
            sub_agent_store: None,
            resource_dir: None,
            skill_repo: None,
            ops_deps: None,
            app: None,
        }
    }

    pub fn workspace(mut self, workspace: impl Into<String>) -> Self {
        self.workspace = workspace.into();
        self
    }

    pub fn data_dir(mut self, data_dir: impl Into<String>) -> Self {
        self.data_dir = data_dir.into();
        self
    }

    pub fn conversation_id(mut self, conversation_id: impl Into<String>) -> Self {
        self.conversation_id = conversation_id.into();
        self
    }

    pub fn permission_map(mut self, map: HashMap<String, ToolPermissionType>) -> Self {
        self.permission_map = map;
        self
    }

    /// 注入 ops 内部确认工具的 confirmLevel 门槛 Map（见 stream_chat::read_tool_confirm_levels）
    pub fn confirm_levels(mut self, map: HashMap<String, String>) -> Self {
        self.confirm_levels = map;
        self
    }

    pub fn mcp_handler(
        mut self,
        mcp_runtime: Arc<crab_mcp::McpRuntime>,
        mcp_server_mapper: Arc<dyn McpServerMapper>,
    ) -> Self {
        self.mcp_handler = Some(Arc::new(TauriMcpHandler::new(
            mcp_runtime,
            mcp_server_mapper,
        )));
        self
    }

    /// 注入 MCP 服务器配置处理器，启用 mcpServerConfig 工具分类
    pub fn mcp_server_config_handler(
        mut self,
        mcp_server_mapper: Arc<dyn McpServerMapper>,
        mcp_runtime: Arc<crab_mcp::McpRuntime>,
    ) -> Self {
        self.mcp_server_config_handler = Some(Arc::new(TauriMcpServerConfigHandler::new(
            mcp_server_mapper,
            mcp_runtime,
        )));
        self
    }

    /// 注入互联网搜索客户端（需要服务端授权信息）
    pub fn search_client(mut self, server_url: String, token: String, client_id: String, public_key: String) -> Self {
        if !server_url.is_empty() && !token.is_empty() {
            self.search_client = Some(Arc::new(TauriSearchClient::new(server_url, token, client_id, public_key)));
        }
        self
    }

    /// 注入 HTTP 请求处理器和网页抓取处理器；`secret_key_mapper` 供 `httpRequest` 解析
    /// `${name}` 密钥占位符（URL / 请求头 / query / 请求体，未登记即明确失败，不静默透传）
    pub fn network_handlers(mut self, secret_key_mapper: Arc<dyn SecretKeyMapper>) -> Self {
        self.http_handler = Some(Arc::new(
            TauriHttpExecHandler::new().with_secret_key_mapper(secret_key_mapper),
        ));
        self.web_fetch_handler = Some(Arc::new(TauriWebFetchHandler::new()));
        self
    }

    /// 注入多媒体生成处理器（需要服务端授权信息）
    pub fn multimedia_handler(mut self, server_url: String, token: String, client_id: String) -> Self {
        if !server_url.is_empty() && !token.is_empty() {
            self.multimedia_handler = Some(Arc::new(TauriMultimediaClient::new(server_url, token, client_id)));
        }
        self
    }

    /// 注入智能体页面发布处理器（需要服务端授权信息），启用静态资源在线发布工具
    pub fn agent_site_handler(mut self, server_url: String, token: String, client_id: String, public_key: String) -> Self {
        if !server_url.is_empty() && !token.is_empty() {
            self.agent_site_handler = Some(Arc::new(TauriAgentSiteHandler::new(server_url, token, client_id, public_key)));
        }
        self
    }

    /// 注入记忆图谱的向量检索与 embedding 生成依赖
    pub fn memory_graph_extras(mut self, extras: MemoryGraphExtras) -> Self {
        self.memory_graph_extras = Some(extras);
        self
    }

    /// 注入定时任务调度引擎，智能体增删改定时任务时同步注册/移除
    pub fn schedule_engine(mut self, engine: Arc<crab_chatagent::schedule::ScheduleEngine>) -> Self {
        self.schedule_engine = Some(engine);
        self
    }

    /// 注入子智能体共享存储（AppState 级内存注册表，跨会话共享虚拟子智能体）
    pub fn sub_agent_store(mut self, store: SubAgentStore) -> Self {
        self.sub_agent_store = Some(store);
        self
    }

    /// 设置 bundled 运行时资源目录（node/python），注入 PATH 使智能体可直接调用
    pub fn resource_dir(mut self, dir: std::path::PathBuf) -> Self {
        self.resource_dir = Some(dir);
        self
    }

    /// 注入远程技能仓库客户端（需要服务端授权信息），启用远程技能检索/安装
    pub fn skill_repo_client(mut self, server_url: String, token: String) -> Self {
        if !server_url.is_empty() && !token.is_empty() {
            match crab_serverapi::skill::SkillRepositoryClient::new(server_url) {
                Ok(client) => {
                    let context = crab_serverapi::AuthorizedClientContext::new()
                        .with_token(&token)
                        .with_product_code(crate::updater::PRODUCT_CODE)
                        .with_product_version(crate::updater::PRODUCT_VERSION);
                    self.skill_repo = Some(Arc::new(SkillRepoClient { client, context }));
                }
                Err(e) => {
                    tracing::warn!("[skill] 远程技能仓库客户端构建失败: {}", e);
                }
            }
        }
        self
    }

    /// 注入运维确认流共享依赖，本地命令/文件变更接入五级风险确认流与审计
    pub fn ops_deps(mut self, deps: Arc<OpsSharedDeps>) -> Self {
        self.ops_deps = Some(deps);
        self
    }

    /// 注入 AppHandle，技能列表变更后向前端广播 skills-changed（CLI 等无窗口场景不注入）
    pub fn app_handle(mut self, app: tauri::AppHandle) -> Self {
        self.app = Some(app);
        self
    }

    #[allow(clippy::too_many_arguments)]
    pub fn with_mappers(
        mut self,
        kg_entities_mapper: Arc<dyn KgEntitiesMapper>,
        kg_entity_content_mapper: Arc<dyn KgEntityContentMapper>,
        kg_relations_mapper: Arc<dyn KgRelationsMapper>,
        raw_memory_mapper: Arc<dyn RawMemoryMapper>,
        event_record_mapper: Arc<dyn EventRecordMapper>,
        short_term_memory_mapper: Arc<dyn ShortTermMemoryMapper>,
        schedule_task_mapper: Arc<dyn ScheduleTaskMapper>,
        todo_item_mapper: Arc<dyn TodoItemMapper>,
        skill_mapper: Arc<dyn SkillMapper>,
        skill_resource_mapper: Arc<dyn SkillResourceMapper>,
        secret_key_mapper: Arc<dyn SecretKeyMapper>,
        script_exec_record_mapper: Arc<dyn ScriptExecRecordMapper>,
        system_config_mapper: Arc<dyn SystemConfigMapper>,
        ops_chat_session_mapper: Arc<dyn OpsChatSessionMapper>,
        shell_session_pool: Arc<ShellSessionPool>,
        channel_runtime: Arc<crab_channels::ChannelRuntime>,
    ) -> Self {
        self.mappers = Some(MapperRefs {
            kg_entities_mapper,
            kg_entity_content_mapper,
            kg_relations_mapper,
            raw_memory_mapper,
            event_record_mapper,
            short_term_memory_mapper,
            schedule_task_mapper,
            todo_item_mapper,
            skill_mapper,
            skill_resource_mapper,
            secret_key_mapper,
            script_exec_record_mapper,
            system_config_mapper,
            ops_chat_session_mapper,
            shell_session_pool,
            channel_runtime,
        });
        self
    }

    pub fn build(self) -> Arc<TauriHandlerContext> {
        let m = self.mappers.expect("with_mappers 必须先调用");
        let agent_id = self.agent_id.clone();
        let workspace_id = self.workspace_id.clone();
        let quest_id = self.quest_id.clone();
        let workspace = self.workspace.clone();

        let extras = self.memory_graph_extras;
        let embedding_model = extras.as_ref().and_then(|e| e.embedding_model.clone());
        Arc::new(TauriHandlerContext {
            agent_id: self.agent_id,
            data_dir: self.data_dir,
            workspace_id,
            quest_id: self.quest_id,
            workspace: self.workspace,
            memory_graph: Arc::new(TauriMemoryGraphHandler {
                kg_entities_mapper: m.kg_entities_mapper,
                kg_entity_content_mapper: m.kg_entity_content_mapper,
                kg_relations_mapper: m.kg_relations_mapper,
                entities_vec_mapper: extras.as_ref().map(|e| e.entities_vec_mapper.clone()),
                app_metadata_mapper: extras.as_ref().map(|e| e.app_metadata_mapper.clone()),
                embedding_model: embedding_model.clone(),
            }),
            memory_ori: Arc::new(TauriMemoryOriHandler {
                quest_id: quest_id.clone(),
                raw_memory_mapper: m.raw_memory_mapper,
                event_record_mapper: m.event_record_mapper,
            }),
            memory_short: Arc::new(TauriMemoryShortHandler {
                quest_id: quest_id.clone(),
                short_term_memory_mapper: m.short_term_memory_mapper,
            }),
            tool_local_exec: Arc::new(TauriToolLocalExecHandler {
                quest_id: quest_id.clone(),
                workspace,
                secret_key_mapper: m.secret_key_mapper,
                script_exec_record_mapper: m.script_exec_record_mapper,
                shell_session_pool: m.shell_session_pool,
                executions: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
                foreground_timeout: super::local_exec::FOREGROUND_MAX_WAIT,
                resource_dir: self.resource_dir.clone(),
                ops_deps: self.ops_deps.clone(),
            }),
            multi_channel: Arc::new(TauriMultiChannelHandler {
                agent_id: agent_id.clone(),
                channel_runtime: m.channel_runtime,
            }),
            schedule: Arc::new(TauriScheduleHandler {
                schedule_task_mapper: m.schedule_task_mapper,
                schedule_engine: self.schedule_engine.clone(),
            }),
            sub_agent: Arc::new(TauriSubAgentHandler {
                store: self
                    .sub_agent_store
                    .unwrap_or_else(|| Arc::new(std::sync::Mutex::new(std::collections::HashMap::new()))),
                permission_map: self.permission_map.clone(),
            }),
            skill: Arc::new(TauriSkillHandler {
                skill_mapper: m.skill_mapper,
                skill_resource_mapper: m.skill_resource_mapper,
                skill_vec_mapper: extras.as_ref().and_then(|e| e.skill_vec_mapper.clone()),
                app_metadata_mapper: extras.as_ref().map(|e| e.app_metadata_mapper.clone()),
                embedding_model,
                skill_repo: self.skill_repo.clone(),
                app: self.app.clone(),
            }),
            todo: Arc::new(TauriTodoHandler {
                todo_item_mapper: m.todo_item_mapper,
            }),
            agent_config: Arc::new(TauriAgentConfigHandler {
                system_config_mapper: m.system_config_mapper,
            }),
            mcp: self.mcp_handler,
            mcp_server_config: self.mcp_server_config_handler,
            search_client: self.search_client,
            http_handler: self.http_handler,
            web_fetch_handler: self.web_fetch_handler,
            multimedia_handler: self.multimedia_handler,
            agent_site_handler: self.agent_site_handler,
            permission_map: self.permission_map,
            confirm_levels: self.confirm_levels,
            memory_org: Arc::new(NoOpMemoryOrganization),
            shared_seq: AtomicI64::new(0),
            ops_chat_session: m.ops_chat_session_mapper,
        })
    }
}
