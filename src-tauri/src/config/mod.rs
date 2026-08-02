//! 配置与模块声明

pub mod app_state;
pub mod chat_agent_registry;
pub mod file_backup;
pub mod handler_context;
pub mod notify;
pub mod ops_alert_analyzer;
pub mod ops_command_risk_judge;
pub mod ops_confirm;
pub mod ops_metric_aggregator;
pub mod ops_metric_collector;
pub mod ops_prediction_engine;
pub mod ops_report_engine;
pub mod relay_runtime;
pub mod ssh_connection_pool;

pub use app_state::{AgentRunData, AppState};
