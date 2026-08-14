//! 配置与模块声明

pub mod app_config;
pub mod app_state;
pub mod channel_handler;
pub mod chat_agent_registry;
pub mod file_backup;
pub mod handler_context;
pub mod notify;
pub mod ops_alert_analyzer;
pub mod ops_alert_report;
pub mod ops_command_risk_judge;
pub mod ops_confirm;
pub mod ops_metric_aggregator;
pub mod ops_metric_collector;
pub mod ops_prediction_engine;
pub mod ops_report_engine;
pub mod ops_scan_engine;
pub mod ops_scan_rules;
pub mod shell_session_pool;
pub mod ssh_connection_pool;
pub mod weixin_qr_login;

/// 单运维智能体固定 ID（协议字段保留，恒为该值）
pub const DEFAULT_AGENT_ID: &str = "default";
/// 默认工作空间固定 ID（协议字段保留，恒为该值）
pub const DEFAULT_WORKSPACE_ID: &str = "default";

pub use app_state::{AgentRunData, AppState, McpEventBridge};
