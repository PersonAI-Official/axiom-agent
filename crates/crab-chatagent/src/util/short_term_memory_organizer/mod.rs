//! 短期记忆整理器
//!
//! 对应 Java: `agent.util.shortTermMemoryOrganizer.ShortTermMemoryOrganizer`
//!
//! 根据配置整理当前会话原始记录和现有短期记忆，输出整理后的结果。
//! 同时实现 `crab_chatmodel::ContextCompressor`，可直接接入 `ChatContextManager`。

pub mod compressor;
pub mod config;
pub mod image_tokens;
pub mod message_utils;
pub mod organizer;
pub mod record;
pub mod summary;

#[cfg(test)]
pub mod tests;

pub use config::{
    estimate_tokens, FixedModelContextWindowResolver, ModelContextWindowResolver,
    ShortTermMemoryConfig, FALLBACK_MODEL_CONTEXT_WINDOW,
};
pub use image_tokens::{image_tokens_for, is_claude_family_model, parse_image_dimensions};
pub use organizer::ShortTermMemoryOrganizer;
pub use record::{
    OriMemoryRecord, ShortMemoryRecord, ShortMemorySaveDto, ShortTermMemoryOrganizeResult,
};
