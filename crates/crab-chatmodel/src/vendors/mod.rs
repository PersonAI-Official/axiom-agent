//! 厂商实现层
//!
//! 包含厂商枚举、构建器和所有厂商的对话模型实现。

pub mod common;
pub mod vendor;
pub mod builder;
pub mod openai;
pub mod retry;
pub mod server_remote;
pub mod deepseek;
pub mod doubao;
pub mod glm;
pub mod kimi;
pub mod minimax;
pub mod qwen;
pub mod openrouter;

// 厂商实现重导出
pub use builder::ChatAiModelBuilder;
pub use openai::OpenChatAiChat;
pub use server_remote::ServerRemoteChat;
pub use deepseek::DeepSeekChat;
pub use doubao::DoubaoChat;
pub use glm::GLMChat;
pub use kimi::KimiChat;
pub use minimax::MiniMaxChat;
pub use qwen::QwenChat;
pub use openrouter::OpenRouterChat;
pub use vendor::ChatAiModelVendor;
