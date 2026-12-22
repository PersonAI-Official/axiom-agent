//! # crab-reactmodel
//!
//! ReAct 模型层，对应 Java 模块 `crab-ai-engine-reactmodel`。
//!
//! 实现 ReAct (Reasoning + Acting) 循环引擎，负责：
//! - 结构化 ReAct 同步执行器 ([`react::ReactFunctionCallText`])
//! - Agent 内部统一事件模型 ([`protocol::InternalEvent`])
//! - 工具框架与权限检查 ([`tools`])
//! - ChatModel 事件到 InternalEvent 的适配 ([`adaptor::ChatModelEventAdapter`])
//!
//! 核心依赖 `crab-chatmodel` 提供的 AI 对话模型接口。

pub mod adaptor;
pub mod entity;
pub mod event;
pub mod prompt;
pub mod protocol;
pub mod react;
pub mod tools;

pub use adaptor::ChatModelEventAdapter;
pub use entity::{
    AiResultFunctionCall, CommonToolRunRequest, CommonToolRunResponse,
    PendingUserMessage, PendingUserMessageQueue, QuestionStartExecutionRequest,
    ToolRunResultExecutionRequest, new_pending_user_message_queue,
};
pub use event::{EventDispatcher, EventListener, InternalEventDispatcher, InternalEventListener};
pub use protocol::{InternalEvent, ToolLogStreamType};
pub use prompt::ReactFunctionCallTextPrompt;
pub use react::{DelegateCompletion, DelegateCompletionHandler, DelegateValidator, DynamicSystemPromptProvider, LoopDetectionConfig, ReactFunctionCallText, ReactFunctionCallTextBuilder, ReactModel, execute_tool_action};
pub use tools::{
    LoadToolCategoryToolsTool, ToolCallAction, ToolCategory, ToolDefinition,
    ToolPermissionChecker, ToolPermissionType,
};
