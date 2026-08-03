// Tauri commands 模块
// 纯服务器运维（ops）转型后的保留集合：系统配置 / 智能体配置 / 定时任务 /
// 服务器运维 / 移动端中继 / 服务端授权 / 备份 / 皮肤 / 更新

pub mod chat;
pub mod config;
pub mod schedule;
pub mod relay;
pub mod server_auth;
pub mod backup;
pub mod ops;
pub mod ops_metric_aggregation;
pub mod ops_notify;
pub mod ops_prediction;
pub mod ops_quick_action;
pub mod ops_report;
pub mod ops_server_group;
pub mod ops_graph;
pub mod skin;
pub mod updater;
pub mod agent_config;
pub mod agent_init;
pub mod skill;
