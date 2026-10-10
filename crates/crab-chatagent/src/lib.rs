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

pub mod agent;
pub mod handler;
pub mod protocol;
pub mod schedule;
pub mod system_prompt;
pub mod sub_agent_manager;
pub mod tools;
pub mod usage;
pub mod util;

pub use agent::{
    ChatAgent, ChatAgentOption, ChatAgentOptionBuilder, ChatAgentRuntime, PersonAgentEngineBuilder, ReactModelAdapter,
    ShortTermMemoryMode, SubAgentTypeEnum,
    MAIN_AGENT_DEFAULT_VISIBLE_TOOLS,
};
pub use agent::AguiEventHandler;
pub use handler::{
    AgentConfigHandler, AgentInfoVo, DelegationContext, HandlerContext, MemoryGraphHandler, MemoryOriHandler, MemoryOrganization,
    MemoryShortHandler, MultiChannelHandler, ScheduleHandler, SkillHandler,
    SubAgentChatHandler, SubAgentHandler, SubAgentInfo, SubAgentRef,
    TodoHandler, ToolLocalExecHandler,
};
pub use protocol::{
    AgentPhase, AguiEvent, EventVisibility, InternalToAguiEventAdaptor, ProtocolEventAdaptor,
};
pub use schedule::{ScheduleEngine, ScheduleTask, MIN_SCHEDULE_INTERVAL_MINUTES, validate_cron_interval, validate_cron_min_interval};
pub use system_prompt::SystemPromptHandler;
pub use sub_agent_manager::{
    ActiveSubAgentRegistry, ConfiguredDelegationHandler, SubAgentChatHandlerImpl, SubAgentChatRouter,
    SubAgentManager, SubAgentManagerDefault, SUB_AGENT_SUSPENDED_MARKER,
};
pub use usage::UsageLevel;
pub use util::{CommandExecutor, ContentTreeExtractor, ContentTreeNode, ContentTreeProcessor, ExecResult, LocalShell, ShellSession, ShortTermMemoryOrganizer};
