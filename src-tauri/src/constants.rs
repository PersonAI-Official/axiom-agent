//! 纯服务器运维（ops）单智能体常量
//!
//! 应用只有一个内置智能体「运维助手」与一个默认工作空间，
//! 原 `ai_agent` / `workspace_info` 表的身份信息由此处常量表达，
//! 其余配置项（workspacePath / soulContent / agentInitialized）存于 `system_config`。
//!
//! 当前项目已删除 agent_id / workspace_id 维度，ops 常量与
//! `crate::config::{DEFAULT_AGENT_ID, DEFAULT_WORKSPACE_ID}` 对齐。

use crate::config::{DEFAULT_AGENT_ID, DEFAULT_WORKSPACE_ID};

/// 内置「运维助手」智能体 ID（与单智能体 DEFAULT_AGENT_ID 一致）
pub const OPS_AGENT_ID: &str = DEFAULT_AGENT_ID;

/// 内置「运维助手」智能体名称
pub const OPS_AGENT_NAME: &str = "运维助手";

/// 默认工作空间 ID（与单工作空间 DEFAULT_WORKSPACE_ID 一致）
pub const OPS_WORKSPACE_ID: &str = DEFAULT_WORKSPACE_ID;

/// 默认工作空间名称
pub const OPS_WORKSPACE_NAME: &str = "默认工作空间";
