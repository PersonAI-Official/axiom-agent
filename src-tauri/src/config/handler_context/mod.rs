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

use data_handlers::{
    TauriAgentConfigHandler, TauriMultiChannelHandler, TauriScheduleHandler, TauriSkillHandler,
    TauriSubAgentHandler, TauriTodoHandler,
};
use integration_handlers::{FileBackupHandlerImpl, NoOpMemoryOrganization, TauriCodeGraphHandler, TauriHttpExecHandler, TauriMcpHandler, TauriMultimediaClient, TauriSearchClient, TauriWebFetchHandler};
use local_exec_handler::TauriToolLocalExecHandler;
use mcp_server_config_handler::TauriMcpServerConfigHandler;
use memory_handlers::{TauriMemoryGraphHandler, TauriMemoryOriHandler, TauriMemoryShortHandler};

mod builder;
mod data_handlers;
mod integration_handlers;
mod local_exec_handler;
mod mcp_server_config_handler;
mod memory_handlers;
pub mod ops_handlers;

pub use builder::{MemoryGraphExtras, TauriHandlerContextBuilder};

/// 在 sync 上下文中执行 async future
fn block_on_async<F>(fut: F) -> F::Output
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
    workspace_info_mapper: Arc<dyn crab_storage::WorkspaceInfoMapper>,
    memory_graph: Arc<TauriMemoryGraphHandler>,
    memory_ori: Arc<TauriMemoryOriHandler>,
    memory_short: Arc<TauriMemoryShortHandler>,
    tool_local_exec: Arc<TauriToolLocalExecHandler>,
    multi_channel: Arc<TauriMultiChannelHandler>,
    schedule: Arc<TauriScheduleHandler>,
    skill: Arc<TauriSkillHandler>,
    sub_agent: Arc<TauriSubAgentHandler>,
    todo: Arc<TauriTodoHandler>,
    agent_config: Arc<TauriAgentConfigHandler>,
    mcp: Option<Arc<TauriMcpHandler>>,
    mcp_server_config: Option<Arc<TauriMcpServerConfigHandler>>,
    file_backup: Option<Arc<FileBackupHandlerImpl>>,
    code_graph: Option<Arc<TauriCodeGraphHandler>>,
    search_client: Option<Arc<TauriSearchClient>>,
    http_handler: Option<Arc<TauriHttpExecHandler>>,
    web_fetch_handler: Option<Arc<TauriWebFetchHandler>>,
    multimedia_handler: Option<Arc<TauriMultimediaClient>>,
    permission_map: HashMap<String, ToolPermissionType>,
    memory_org: Arc<NoOpMemoryOrganization>,
    shared_seq: AtomicI64,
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

    fn get_workspace_info(&self, workspace_id: &str) -> Option<WorkspaceInfoVo> {
        block_on_async(self.workspace_info_mapper.get_by_id(workspace_id))
            .ok()
            .flatten()
            .map(|po| WorkspaceInfoVo {
                id: po.id,
                name: po.name,
                absolute_path: po.absolute_path,
            })
    }

    fn quest_id(&self) -> &str {
        &self.quest_id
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

    fn skill_handler(&self) -> &dyn SkillHandler {
        &*self.skill
    }

    fn sub_agent_handler(&self) -> &dyn SubAgentHandler {
        &*self.sub_agent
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

    fn skill_handler_arc(&self) -> Arc<dyn SkillHandler> {
        self.skill.clone()
    }

    fn sub_agent_handler_arc(&self) -> Arc<dyn SubAgentHandler> {
        self.sub_agent.clone()
    }

    fn tool_permission_map(&self) -> &HashMap<String, ToolPermissionType> {
        &self.permission_map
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
    pub fn sub_agent_handler_arc(&self) -> Arc<dyn SubAgentHandler> {
        self.sub_agent.clone()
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
    pub fn file_backup_handler_arc(&self) -> Option<Arc<dyn FileBackupHandler>> {
        self.file_backup.clone().map(|h| h as Arc<dyn FileBackupHandler>)
    }
    /// 获取代码图谱处理器的 Arc 引用（供 ToolBuildContext.code_graph_handler 使用）
    pub fn code_graph_handler_arc(&self) -> Option<Arc<dyn CodeGraphHandler>> {
        self.code_graph
            .clone()
            .map(|h| h as Arc<dyn CodeGraphHandler>)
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
    /// 获取 MCP 服务器配置处理器的 Arc 引用（供 ToolBuildContext.mcp_server_config_handler 使用）
    pub fn mcp_server_config_handler_arc(&self) -> Option<Arc<dyn McpServerConfigHandler>> {
        self.mcp_server_config
            .clone()
            .map(|h| h as Arc<dyn McpServerConfigHandler>)
    }
}
