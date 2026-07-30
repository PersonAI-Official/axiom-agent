//! # crab-chatagent
//!
//! 智能体层，对应 Java 模块 `crab-ai-engine-chatAgent`。
//!
//! 实现 ReAct (思考-行动-观察) 架构的聊天智能体，包含：
//! - 主智能体入口 ([`agent::ChatAgent`])
//! - AGUI 协议事件模型 ([`protocol::AguiEvent`])
//! - 内部事件到 AGUI 事件适配器 ([`protocol::InternalToAguiEventAdaptor`])
//! - 处理器上下文接口 ([`handler::HandlerContext`])
//! - 定时任务引擎 ([`schedule::ScheduleEngine`])
//! - ReactModel 适配器 ([`agent::ReactModelAdapter`])，桥接 chatmodel 与 reactmodel

pub mod a2a;
pub mod agent;
pub mod handler;
pub mod protocol;
pub mod schedule;
pub mod system_prompt;
pub mod sub_agent_manager;
pub mod tools;
pub mod util;

pub use agent::{
    ChatAgent, ChatAgentOption, ChatAgentOptionBuilder, ChatAgentRuntime, PersonAgentEngineBuilder, ReactModelAdapter, SubAgentTypeEnum,
};
pub use agent::AguiEventHandler;
pub use handler::{
    AgentConfigHandler, AgentInfoVo, HandlerContext, MemoryGraphHandler, MemoryOriHandler, MemoryOrganization,
    MemoryShortHandler, MultiChannelHandler, ScheduleHandler, SkillHandler, SubAgentHandler,
    SubAgentInfo, SubAgentRef, TodoHandler, ToolLocalExecHandler,
};
pub use protocol::{
    AgentPhase, AguiEvent, EventVisibility, InternalToAguiEventAdaptor, ProtocolEventAdaptor,
};
pub use schedule::{ScheduleEngine, ScheduleTask};
pub use system_prompt::SystemPromptHandler;
pub use sub_agent_manager::{
    ActiveSubAgentRegistry, ConfiguredDelegationHandler, SubAgentChatRouter, SubAgentManager, SubAgentManagerDefault,
    SubAgentChatHandlerImpl, SUB_AGENT_SUSPENDED_MARKER, shared_active_sub_agent_registry, stop_all_sub_agents,
};
pub use util::{CommandExecutor, ContentTreeExtractor, ContentTreeNode, ContentTreeProcessor, ExecResult, ShellSession, ShortTermMemoryOrganizer};
pub use a2a::{A2aRequestHandler, A2aAgentExecutor, A2aQueueManager, BoundedTaskStore};
