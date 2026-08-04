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

use data_handlers::{TauriAgentConfigHandler, TauriScheduleHandler, TauriSkillHandler, TauriSubAgentHandler};
use local_exec_handler::TauriToolLocalExecHandler;
use memory_handlers::{TauriMemoryGraphHandler, TauriMemoryOriHandler, TauriMemoryShortHandler};

mod builder;
mod data_handlers;
mod local_exec_handler;
mod memory_handlers;
pub mod ops_handlers;

pub use builder::{MemoryGraphExtras, SkillExtras, TauriHandlerContextBuilder};

/// 在 sync 上下文中执行 async future
pub(crate) fn block_on_async<F>(fut: F) -> F::Output
where
    F: std::future::Future,
{
    tokio::task::block_in_place(|| tokio::runtime::Handle::current().block_on(fut))
}

/// MemoryOrganization 空实现（短期记忆整理由引擎内部调度，桌面端无需额外动作）
pub(crate) struct NoOpMemoryOrganization;

impl MemoryOrganization for NoOpMemoryOrganization {
    fn organization_short(&self, _conversation_id: &str) {}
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
    system_config_mapper: Arc<dyn crab_storage::SystemConfigMapper>,
    memory_graph: Arc<TauriMemoryGraphHandler>,
    memory_ori: Arc<TauriMemoryOriHandler>,
    memory_short: Arc<TauriMemoryShortHandler>,
    tool_local_exec: Arc<TauriToolLocalExecHandler>,
    schedule: Arc<TauriScheduleHandler>,
    sub_agent: Arc<TauriSubAgentHandler>,
    agent_config: Arc<TauriAgentConfigHandler>,
    skill: Arc<TauriSkillHandler>,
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

    /// 单工作空间：由常量 id/name + system_config 的 workspacePath 构造
    /// （workspace_info 表已移除）；路径未配置时返回 None
    fn get_workspace_info(&self, _workspace_id: &str) -> Option<WorkspaceInfoVo> {
        let path = block_on_async(self.system_config_mapper.select_by_key("workspacePath"))
            .ok()
            .flatten()
            .and_then(|c| c.config_value)
            .filter(|p| !p.is_empty())?;
        Some(WorkspaceInfoVo {
            id: crate::constants::OPS_WORKSPACE_ID.to_string(),
            name: crate::constants::OPS_WORKSPACE_NAME.to_string(),
            absolute_path: Some(path),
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

    fn schedule_handler(&self) -> &dyn ScheduleHandler {
        &*self.schedule
    }

    fn sub_agent_handler(&self) -> &dyn SubAgentHandler {
        &*self.sub_agent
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

    fn tool_permission_map(&self) -> &HashMap<String, ToolPermissionType> {
        &self.permission_map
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
    pub fn schedule_handler_arc(&self) -> Arc<dyn ScheduleHandler> {
        self.schedule.clone()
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

    pub fn skill_handler_arc(&self) -> Arc<dyn crab_chatagent::handler::SkillHandler> {
        self.skill.clone()
    }
}
