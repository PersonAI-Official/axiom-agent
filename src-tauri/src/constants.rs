//! 纯服务器运维（ops）单智能体常量
//!
//! 应用只有一个内置智能体「运维助手」与一个默认工作空间，
//! 原 `ai_agent` / `workspace_info` 表的身份信息由此处常量表达，
//! 其余配置项（workspacePath / soulContent / agentInitialized）存于 `system_config`。

/// 内置「运维助手」智能体 ID（quest_info / event_record 等表的 agent_id 列统一使用该值）
pub const OPS_AGENT_ID: &str = "ops-assistant";

/// 内置「运维助手」智能体名称
pub const OPS_AGENT_NAME: &str = "运维助手";

/// 默认工作空间 ID（quest_info / event_record / schedule_task 等表的 workspace_id 列统一使用该值）
pub const OPS_WORKSPACE_ID: &str = "ops-workspace";

/// 默认工作空间名称
pub const OPS_WORKSPACE_NAME: &str = "默认工作空间";
