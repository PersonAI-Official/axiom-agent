// Tauri commands 模块
// 各子模块的 command 在此统一导出，对应 Java 层 19 个 Controller

pub mod chat;
pub mod config;
pub mod agent_config;
pub mod skill;
pub mod schedule;
pub mod workspace;
pub mod memory;
pub mod todo_item;
pub mod secret_key;
pub mod file;
pub mod server_auth;
pub mod voice;
pub mod channel;
pub mod mcp;
pub mod backup;
pub mod skin;
pub mod updater;
pub mod agent_init;
pub mod ops;
pub mod ops_notify;
pub mod ops_prediction;
pub mod ops_quick_action;
pub mod ops_report;
pub mod ops_scan;
pub mod ops_server_group;
pub mod ops_graph;
