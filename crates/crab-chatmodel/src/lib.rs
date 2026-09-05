//! # crab-chatmodel
//!
//! AI 对话模型层，对应 Java 模块 `crab-ai-engine-chatmodel`。
//!
//! 基于 OpenAI 标准接口协议，支持同步/流式请求、Function Calling、思考链。
//! 支持多厂商: OpenAI、DeepSeek、Doubao、GLM、Kimi、MiniMax、Qwen、OpenRouter、ServerRemote。

// ─── 模块声明 ──────────────────────────────────────────────

/// 核心抽象层: 数据类型、事件、模型 trait、上下文、工具
pub mod core;

/// 厂商实现层: 厂商枚举、构建器、各厂商对话模型
pub mod vendors;

// ─── 核心层重导出 (保持 crate::entity / crate::context 等路径兼容) ───

#[doc(inline)]
pub use self::core::context;
#[doc(inline)]
pub use self::core::entity;
#[doc(inline)]
pub use self::core::event;
#[doc(inline)]
pub use self::core::model;
#[doc(inline)]
pub use self::core::tool;

// ─── 厂商层重导出 (保持 crate::openai / crate::builder 等路径兼容) ────

#[doc(inline)]
pub use self::vendors::builder;
#[doc(inline)]
pub use self::vendors::deepseek;
#[doc(inline)]
pub use self::vendors::doubao;
#[doc(inline)]
pub use self::vendors::glm;
#[doc(inline)]
pub use self::vendors::kimi;
#[doc(inline)]
pub use self::vendors::minimax;
#[doc(inline)]
pub use self::vendors::openai;
#[doc(inline)]
pub use self::vendors::openrouter;
#[doc(inline)]
pub use self::vendors::qwen;
#[doc(inline)]
pub use self::vendors::server_remote;
#[doc(inline)]
pub use self::vendors::vendor;

// ─── 公共 API 重导出 ────────────────────────────────────────

pub use self::core::context::ChatContextManager;
pub use self::core::entity::{
    AiAnswer, AiMessage, AiTextAnswer, AiToolsAnswer, AgentUploadFile, ChatAiModelConfig, ToolCall,
};
pub use self::core::event::{ChatModelEvent, EventDispatcher, EventListener};
pub use self::core::model::{ChatAiModel, ChatModelError, ChatModelBase, ChatResult};
pub use self::core::tool::{
    FunctionTool, FunctionToolParam, FunctionToolResult, ToolOutputEmitter,
    current_tool_output_emitter, scope_tool_output_emitter,
};

pub use self::vendors::builder::ChatAiModelBuilder;
pub use self::vendors::deepseek::DeepSeekChat;
pub use self::vendors::doubao::DoubaoChat;
pub use self::vendors::glm::GLMChat;
pub use self::vendors::kimi::KimiChat;
pub use self::vendors::minimax::MiniMaxChat;
pub use self::vendors::openai::OpenChatAiChat;
pub use self::vendors::openrouter::OpenRouterChat;
pub use self::vendors::qwen::QwenChat;
pub use self::vendors::server_remote::{AUTO_MODEL_PLACEHOLDER, ServerRemoteChat};
pub use self::vendors::vendor::ChatAiModelVendor;

pub use crab_serverapi::gateway::QualityType;
