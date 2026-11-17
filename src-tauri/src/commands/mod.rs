// Tauri commands 模块
// 各子模块的 command 在此统一导出，对应 Java 层 19 个 Controller

pub mod agent_config;
pub mod agent_init;
pub mod channel;
pub mod chat;
pub mod config;
pub mod credits;
pub mod datasource;
pub mod external;
pub mod feedback;
pub mod file;
pub mod mcp;
pub mod memory;
pub mod model_config;
pub mod notifications;
pub mod ops;
pub mod ops_graph;
pub mod ops_notify;
pub mod ops_prediction;
pub mod ops_quick_action;
pub mod ops_report;
pub mod ops_scan;
pub mod ops_server_group;
pub mod person_ai;
pub mod plugin_client;
pub mod schedule;
pub mod secret_key;
pub mod server_auth;
pub mod skill;
pub mod skin;
pub mod todo_item;
pub mod updater;
pub mod voice;
pub mod widget;
pub mod workspace;
