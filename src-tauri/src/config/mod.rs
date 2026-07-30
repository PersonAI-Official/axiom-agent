//! 配置与模块声明

pub mod app_state;
pub mod channel_handler;
pub mod chat_agent_registry;
pub mod code_graph_service;
pub mod command_safety;
pub mod file_backup;
pub mod handler_context;
pub mod ops_alert_analyzer;
pub mod ops_command_risk_judge;
pub mod ops_confirm;
pub mod ops_metric_collector;
pub mod relay_runtime;
pub mod shell_session_pool;
pub mod ssh_connection_pool;
pub mod weixin_qr_login;

pub use app_state::{AgentRunData, AppState, McpEventBridge};
