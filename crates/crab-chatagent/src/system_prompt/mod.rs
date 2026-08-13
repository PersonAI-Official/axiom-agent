//! 系统提示词处理器
//!
//! 对应 Java: `agent.handler.SystemPromptHandler`
//!
//! 负责组装智能体的系统提示词，包括智能体基本信息（名称、角色、描述）、灵魂内容、工具提示词
//! 以及短期记忆中已获取的技能详情内容。

pub mod types;
pub mod builder;
pub mod assembly;
pub mod sections;

pub use types::{workspace_prompt_lines, SubAgentPromptIdentity, MAX_SKILL_CONTENT_COUNT, MAX_FULL_SKILL_LIST_COUNT, MAX_RETRIEVED_SKILL_COUNT};
pub use builder::SystemPromptHandler;
pub use sections::skills::build_skill_content_provider;