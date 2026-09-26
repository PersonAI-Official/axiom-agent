//! HandlerContext 实现
//!
//! 对应 Java: `HandlerContextImpl` + 各 Handler 实现
//!
//! 桥接 `crab-chatagent` 的 sync handler trait 到 `crab-storage` 的 async mapper。
//! 使用 `tokio::task::block_in_place` 在 sync 上下文中调用 async mapper 方法。

use std::collections::HashMap;
use std::sync::atomic::AtomicI64;
use std::sync::Arc;

use crab_chatagent::handler::*;
use crab_chatagent::{HandlerContext, MemoryOrganization};
use crab_reactmodel::ToolPermissionType;
use crab_storage::OpsChatSessionMapper;

use data_handlers::{
    TauriAgentConfigHandler, TauriMultiChannelHandler, TauriScheduleHandler, TauriSkillHandler,
    TauriSubAgentHandler, TauriTodoHandler,
};
use integration_handlers::{NoOpMemoryOrganization, TauriAgentSiteHandler, TauriHttpExecHandler, TauriMcpHandler, TauriMultimediaClient, TauriSearchClient, TauriWebFetchHandler};
use local_exec::TauriToolLocalExecHandler;
use mcp_server_config_handler::TauriMcpServerConfigHandler;
use memory_handlers::{TauriMemoryGraphHandler, TauriMemoryOriHandler, TauriMemoryShortHandler};

mod builder;
mod data_handlers;
mod integration_handlers;
mod local_exec;
mod mcp_server_config_handler;
mod memory_handlers;
pub mod ops_handlers;

pub use builder::{MemoryGraphExtras, TauriHandlerContextBuilder};
pub use data_handlers::SubAgentStore;
pub(crate) use data_handlers::schedule_po_to_engine_task;
pub use data_handlers::TauriWidgetHandler;

/// 在 sync 上下文中执行 async future
pub(crate) fn block_on_async<F>(fut: F) -> F::Output
where
    F: std::future::Future,
{
    tokio::task::block_in_place(|| tokio::runtime::Handle::current().block_on(fut))
}

/// Tauri HandlerContext 实现
///
/// 聚合所有 handler 实现，注入到 ChatAgent 中。
/// 通过 `TauriHandlerContextBuilder` 构建。
pub struct TauriHandlerContext {
    agent_id: String,
    data_dir: String,
    workspace_id: String,
    quest_id: String,
    workspace: String,
    memory_graph: Arc<TauriMemoryGraphHandler>,
    memory_ori: Arc<TauriMemoryOriHandler>,
    memory_short: Arc<TauriMemoryShortHandler>,
    tool_local_exec: Arc<TauriToolLocalExecHandler>,
    multi_channel: Arc<TauriMultiChannelHandler>,
    schedule: Arc<TauriScheduleHandler>,
    sub_agent: Arc<TauriSubAgentHandler>,
    skill: Arc<TauriSkillHandler>,
    todo: Arc<TauriTodoHandler>,
    agent_config: Arc<TauriAgentConfigHandler>,
    mcp: Option<Arc<TauriMcpHandler>>,
    mcp_server_config: Option<Arc<TauriMcpServerConfigHandler>>,
    search_client: Option<Arc<TauriSearchClient>>,
    http_handler: Option<Arc<TauriHttpExecHandler>>,
    web_fetch_handler: Option<Arc<TauriWebFetchHandler>>,
    multimedia_handler: Option<Arc<TauriMultimediaClient>>,
    agent_site_handler: Option<Arc<TauriAgentSiteHandler>>,
    permission_map: HashMap<String, ToolPermissionType>,
    /// ops 内部确认工具的 confirmLevel 门槛 Map（构建期已展开回退全局 opsScriptConfirmLevel）
    confirm_levels: HashMap<String, String>,
    memory_org: Arc<NoOpMemoryOrganization>,
    shared_seq: AtomicI64,
    /// 运维会话绑定（会话 → 主机资源），解析记忆节点的本机资源基准
    ops_chat_session: Arc<dyn OpsChatSessionMapper>,
}

impl HandlerContext for TauriHandlerContext {
    fn agent_id(&self) -> &str {
        &self.agent_id
    }

    fn data_dir(&self) -> &str {
        &self.data_dir
    }

    fn workspace_id(&self) -> &str {
        &self.workspace_id
    }

    fn workspace(&self) -> &str {
        &self.workspace
    }

    fn quest_id(&self) -> &str {
        &self.quest_id
    }

    fn get_session_server_ids(&self, session_id: &str) -> Vec<String> {
        if session_id.is_empty() {
            return Vec::new();
        }
        block_on_async(self.ops_chat_session.get_by_id(session_id))
            .ok()
            .flatten()
            .map(|session| {
                session
                    .server_ids
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default()
    }

    fn memory_graph_handler(&self) -> &dyn MemoryGraphHandler {
        &*self.memory_graph
    }

    fn memory_ori_handler(&self) -> &dyn MemoryOriHandler {
        &*self.memory_ori
    }

    fn memory_short_handler(&self) -> &dyn MemoryShortHandler {
        &*self.memory_short
    }

    fn local_tool_exec_handler(&self) -> &dyn ToolLocalExecHandler {
        &*self.tool_local_exec
    }

    fn multi_channel_handler(&self) -> &dyn MultiChannelHandler {
        &*self.multi_channel
    }

    fn schedule_handler(&self) -> &dyn ScheduleHandler {
        &*self.schedule
    }

    fn sub_agent_handler(&self) -> &dyn SubAgentHandler {
        &*self.sub_agent
    }

    fn skill_handler(&self) -> &dyn SkillHandler {
        &*self.skill
    }

    fn todo_handler(&self) -> &dyn TodoHandler {
        &*self.todo
    }

    fn agent_config_handler(&self) -> &dyn AgentConfigHandler {
        &*self.agent_config
    }

    fn agent_config_handler_arc(&self) -> Arc<dyn AgentConfigHandler> {
        self.agent_config.clone()
    }

    fn sub_agent_handler_arc(&self) -> Arc<dyn SubAgentHandler> {
        self.sub_agent.clone()
    }

    fn skill_handler_arc(&self) -> Arc<dyn SkillHandler> {
        self.skill.clone()
    }

    fn tool_permission_map(&self) -> &HashMap<String, ToolPermissionType> {
        &self.permission_map
    }

    fn tool_confirm_levels(&self) -> Option<&HashMap<String, String>> {
        Some(&self.confirm_levels)
    }

    fn search_client(&self) -> Option<&dyn SearchClient> {
        self.search_client.as_ref().map(|c| c.as_ref() as &dyn SearchClient)
    }

    fn mcp_handler(&self) -> Option<Arc<dyn McpHandler>> {
        self.mcp.clone().map(|m| m as Arc<dyn McpHandler>)
    }

    fn mcp_server_config_handler(&self) -> Option<Arc<dyn McpServerConfigHandler>> {
        self.mcp_server_config
            .clone()
            .map(|h| h as Arc<dyn McpServerConfigHandler>)
    }

    fn memory_organization(&self) -> &dyn MemoryOrganization {
        &*self.memory_org
    }

    fn set_memory_organization(&self, _org: Box<dyn MemoryOrganization>) {}

    fn shared_sequence(&self) -> &AtomicI64 {
        &self.shared_seq
    }
}

/// 为 ToolBuildContext 提供 Arc 引用
impl TauriHandlerContext {
    pub fn tool_local_exec_handler_arc(&self) -> Arc<dyn ToolLocalExecHandler> {
        self.tool_local_exec.clone()
    }
    pub fn multi_channel_handler_arc(&self) -> Arc<dyn MultiChannelHandler> {
        self.multi_channel.clone()
    }
    pub fn schedule_handler_arc(&self) -> Arc<dyn ScheduleHandler> {
        self.schedule.clone()
    }
    pub fn skill_handler_arc(&self) -> Arc<dyn SkillHandler> {
        self.skill.clone()
    }
    pub fn memory_graph_handler_arc(&self) -> Arc<dyn MemoryGraphHandler> {
        self.memory_graph.clone()
    }
    pub fn memory_ori_handler_arc(&self) -> Arc<dyn MemoryOriHandler> {
        self.memory_ori.clone()
    }
    pub fn todo_handler_arc(&self) -> Arc<dyn TodoHandler> {
        self.todo.clone()
    }
    /// 获取互联网搜索客户端的 Arc 引用
    pub fn search_client_arc(&self) -> Option<Arc<dyn SearchClient>> {
        self.search_client.clone().map(|c| c as Arc<dyn SearchClient>)
    }
    /// 获取 HTTP 请求处理器的 Arc 引用
    pub fn http_handler_arc(&self) -> Option<Arc<dyn HttpExecHandler>> {
        self.http_handler.clone().map(|h| h as Arc<dyn HttpExecHandler>)
    }
    /// 获取网页抓取处理器的 Arc 引用
    pub fn web_fetch_handler_arc(&self) -> Option<Arc<dyn WebFetchHandler>> {
        self.web_fetch_handler.clone().map(|h| h as Arc<dyn WebFetchHandler>)
    }
    /// 获取多媒体生成处理器的 Arc 引用
    pub fn multimedia_handler_arc(&self) -> Option<Arc<dyn MultimediaHandler>> {
        self.multimedia_handler.clone().map(|h| h as Arc<dyn MultimediaHandler>)
    }
    /// 获取智能体页面发布处理器的 Arc 引用（供 ToolBuildContext.agent_site_handler 使用）
    pub fn agent_site_handler_arc(&self) -> Option<Arc<dyn AgentSiteHandler>> {
        self.agent_site_handler.clone().map(|h| h as Arc<dyn AgentSiteHandler>)
    }
    /// 获取 MCP 服务器配置处理器的 Arc 引用（供 ToolBuildContext.mcp_server_config_handler 使用）
    pub fn mcp_server_config_handler_arc(&self) -> Option<Arc<dyn McpServerConfigHandler>> {
        self.mcp_server_config
            .clone()
            .map(|h| h as Arc<dyn McpServerConfigHandler>)
    }
}
