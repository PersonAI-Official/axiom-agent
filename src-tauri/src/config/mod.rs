//! 配置与模块声明

pub mod app_config;
pub mod app_state;
pub mod channel_handler;
pub mod chat_agent_registry;
pub mod credential_crypto;
pub mod datasource_pool;
pub mod db_adapter;
pub mod db_confirm;
pub mod db_metric_aggregator;
pub mod db_metric_collector;
pub mod db_scan_queries;
pub mod db_space;
pub mod db_sql_risk_judge;
pub mod file_backup;
pub mod handler_context;
pub mod http_egress;
pub mod metric_provider;
pub mod model_window;
pub mod notify;
pub mod ops_alert_analyzer;
pub mod ops_alert_report;
pub mod ops_command_risk_judge;
pub mod ops_log_bridge;
pub mod ops_metric_aggregator;
pub mod ops_metric_collector;
pub mod ops_purge;
pub mod resource_collector;
pub mod ops_k8s_dependency;
pub mod resource_dependency_infer;
pub mod resource_discovery;
pub mod ssh_tunnel;
pub mod resource_profile;
pub mod resource_topology;
pub mod ops_prediction_engine;
pub mod prometheus_metric_provider;
pub mod ops_report_engine;
pub mod ops_scan_engine;
pub mod ops_scan_rules;
pub mod os_commands;
pub mod os_probe;
pub mod plugin_connection_pool;
pub mod secret_placeholders;
pub mod shell_session_pool;
pub mod ssh_connection_pool;
pub mod time_format;
pub mod usage_level;
pub mod weixin_qr_login;

/// 单运维智能体固定 ID（协议字段保留，恒为该值）
pub const DEFAULT_AGENT_ID: &str = "default";
/// 默认工作空间固定 ID（协议字段保留，恒为该值）
pub const DEFAULT_WORKSPACE_ID: &str = "default";

pub use app_state::{AgentRunData, AppState, McpEventBridge};
