use std::collections::HashMap;
use std::sync::atomic::AtomicI64;
use std::sync::Arc;

use crab_reactmodel::ToolPermissionType;
use crab_storage::*;

use crate::config::code_graph_service::CodeGraphService;
use crate::config::file_backup::FileBackupManager;
use crate::config::shell_session_pool::ShellSessionPool;

use super::data_handlers::{
    TauriAgentConfigHandler, TauriMultiChannelHandler, TauriScheduleHandler, TauriSkillHandler,
    TauriSubAgentHandler, TauriTodoHandler,
};
use super::integration_handlers::{FileBackupHandlerImpl, NoOpMemoryOrganization, TauriCodeGraphHandler, TauriHttpExecHandler, TauriMcpHandler, TauriMultimediaClient, TauriSearchClient, TauriWebFetchHandler};
use super::local_exec_handler::TauriToolLocalExecHandler;
use super::mcp_server_config_handler::TauriMcpServerConfigHandler;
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
    mcp_handler: Option<Arc<TauriMcpHandler>>,
    mcp_server_config_handler: Option<Arc<TauriMcpServerConfigHandler>>,
    code_graph_service: Option<Arc<CodeGraphService>>,
    search_client: Option<Arc<TauriSearchClient>>,
    http_handler: Option<Arc<TauriHttpExecHandler>>,
    web_fetch_handler: Option<Arc<TauriWebFetchHandler>>,
    multimedia_handler: Option<Arc<TauriMultimediaClient>>,
    memory_graph_extras: Option<MemoryGraphExtras>,
    mappers: Option<MapperRefs>,
}

pub struct MemoryGraphExtras {
    pub entities_vec_mapper: Arc<dyn EntitiesVecMapper>,
    pub app_metadata_mapper: Arc<dyn AppMetadataMapper>,
    pub embedding_model: Option<Arc<crab_embedding::EmbeddingModel>>,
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
    sub_agent_mapper: Arc<dyn SubAgentMapper>,
    secret_key_mapper: Arc<dyn SecretKeyMapper>,
    ai_agent_mapper: Arc<dyn AiAgentMapper>,
    ai_agent_config_mapper: Arc<dyn AiAgentConfigMapper>,
    ai_agent_relation_mapper: Arc<dyn AiAgentRelationMapper>,
    workspace_info_mapper: Arc<dyn WorkspaceInfoMapper>,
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
            mcp_handler: None,
            mcp_server_config_handler: None,
            code_graph_service: None,
            search_client: None,
            http_handler: None,
            web_fetch_handler: None,
            multimedia_handler: None,
            memory_graph_extras: None,
            mappers: None,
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

    pub fn mcp_handler(mut self, mcp_runtime: Arc<crab_mcp::McpRuntime>) -> Self {
        self.mcp_handler = Some(Arc::new(TauriMcpHandler::new(mcp_runtime)));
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

    /// 注入代码图谱索引服务，启用 codeGraph 工具分类
    pub fn code_graph_service(mut self, service: Arc<CodeGraphService>) -> Self {
        self.code_graph_service = Some(service);
        self
    }

    /// 注入互联网搜索客户端（需要服务端授权信息）
    pub fn search_client(mut self, server_url: String, token: String, client_id: String, public_key: String) -> Self {
        if !server_url.is_empty() && !token.is_empty() {
            self.search_client = Some(Arc::new(TauriSearchClient::new(server_url, token, client_id, public_key)));
        }
        self
    }

    /// 注入 HTTP 请求处理器和网页抓取处理器
    pub fn network_handlers(mut self) -> Self {
        self.http_handler = Some(Arc::new(TauriHttpExecHandler::new()));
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

    /// 注入记忆图谱的向量检索与 embedding 生成依赖
    pub fn memory_graph_extras(mut self, extras: MemoryGraphExtras) -> Self {
        self.memory_graph_extras = Some(extras);
        self
    }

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
        sub_agent_mapper: Arc<dyn SubAgentMapper>,
        secret_key_mapper: Arc<dyn SecretKeyMapper>,
        ai_agent_mapper: Arc<dyn AiAgentMapper>,
        ai_agent_config_mapper: Arc<dyn AiAgentConfigMapper>,
        ai_agent_relation_mapper: Arc<dyn AiAgentRelationMapper>,
        workspace_info_mapper: Arc<dyn WorkspaceInfoMapper>,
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
            sub_agent_mapper,
            secret_key_mapper,
            ai_agent_mapper,
            ai_agent_config_mapper,
            ai_agent_relation_mapper,
            workspace_info_mapper,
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
        let backup_manager = FileBackupManager::new(&self.data_dir, &self.quest_id, &self.conversation_id)
            .map(Arc::new);
        // 任一标识为空时不装配备份恢复 handler（与 FileBackupManager 空值语义一致）
        let file_backup = if self.data_dir.is_empty()
            || self.quest_id.is_empty()
            || self.conversation_id.is_empty()
        {
            None
        } else {
            Some(Arc::new(FileBackupHandlerImpl::new(
                &self.data_dir,
                &self.quest_id,
                &self.workspace,
            )))
        };

        let extras = self.memory_graph_extras;
        Arc::new(TauriHandlerContext {
            agent_id: self.agent_id,
            data_dir: self.data_dir,
            workspace_id: self.workspace_id,
            quest_id: self.quest_id,
            workspace: self.workspace,
            workspace_info_mapper: m.workspace_info_mapper,
            memory_graph: Arc::new(TauriMemoryGraphHandler {
                agent_id: agent_id.clone(),
                kg_entities_mapper: m.kg_entities_mapper,
                kg_entity_content_mapper: m.kg_entity_content_mapper,
                kg_relations_mapper: m.kg_relations_mapper,
                entities_vec_mapper: extras.as_ref().map(|e| e.entities_vec_mapper.clone()),
                app_metadata_mapper: extras.as_ref().map(|e| e.app_metadata_mapper.clone()),
                embedding_model: extras.and_then(|e| e.embedding_model),
            }),
            memory_ori: Arc::new(TauriMemoryOriHandler {
                agent_id: agent_id.clone(),
                workspace_id: workspace_id.clone(),
                quest_id: quest_id.clone(),
                workspace: workspace.clone(),
                raw_memory_mapper: m.raw_memory_mapper,
                event_record_mapper: m.event_record_mapper,
            }),
            memory_short: Arc::new(TauriMemoryShortHandler {
                agent_id: agent_id.clone(),
                quest_id: quest_id.clone(),
                short_term_memory_mapper: m.short_term_memory_mapper,
            }),
            tool_local_exec: Arc::new(TauriToolLocalExecHandler {
                agent_id: agent_id.clone(),
                workspace: workspace,
                backup_manager,
                secret_key_mapper: m.secret_key_mapper,
                shell_session_pool: m.shell_session_pool,
                executions: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
                foreground_timeout: super::local_exec_handler::FOREGROUND_MAX_WAIT,
            }),
            multi_channel: Arc::new(TauriMultiChannelHandler {
                channel_runtime: m.channel_runtime,
            }),
            schedule: Arc::new(TauriScheduleHandler {
                agent_id: agent_id.clone(),
                schedule_task_mapper: m.schedule_task_mapper,
            }),
            skill: Arc::new(TauriSkillHandler {
                agent_id: agent_id.clone(),
                skill_mapper: m.skill_mapper,
                skill_resource_mapper: m.skill_resource_mapper,
            }),
            sub_agent: Arc::new(TauriSubAgentHandler {
                agent_id: agent_id.clone(),
                sub_agent_mapper: m.sub_agent_mapper,
                ai_agent_mapper: m.ai_agent_mapper.clone(),
                ai_agent_config_mapper: m.ai_agent_config_mapper.clone(),
                ai_agent_relation_mapper: m.ai_agent_relation_mapper,
            }),
            todo: Arc::new(TauriTodoHandler {
                agent_id: agent_id.clone(),
                todo_item_mapper: m.todo_item_mapper,
            }),
            agent_config: Arc::new(TauriAgentConfigHandler {
                agent_id: agent_id.clone(),
                ai_agent_mapper: m.ai_agent_mapper,
                ai_agent_config_mapper: m.ai_agent_config_mapper,
            }),
            mcp: self.mcp_handler,
            mcp_server_config: self.mcp_server_config_handler,
            file_backup,
            code_graph: self
                .code_graph_service
                .map(|service| Arc::new(TauriCodeGraphHandler::new(service))),
            search_client: self.search_client,
            http_handler: self.http_handler,
            web_fetch_handler: self.web_fetch_handler,
            multimedia_handler: self.multimedia_handler,
            permission_map: self.permission_map,
            memory_org: Arc::new(NoOpMemoryOrganization),
            shared_seq: AtomicI64::new(0),
        })
    }
}
