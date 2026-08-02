//! 通知推送通道框架
//!
//! 对应 `docs/功能增强实施计划.md` Sprint 1 任务 1.1
//!
//! 统一的告警通知出口：聚合告警 → 路由匹配渠道 → 限流/静默校验 → 渠道发送 → 记录日志。
//!
//! - 抽象 trait [`NotifyChannel`]，四种实现：desktop / webhook / email / relay
//! - 告警聚合与抑制（critical 首报即时、warning 聚合、info 仅记录）
//! - 告警路由（按级别匹配渠道）
//! - 限流与静默时段
//!
//! 入口：[`NotifyDispatcher::dispatch_alert`]，由告警采集器/巡检在写入 ops_alert 后调用。

pub mod channel;
pub mod dispatcher;

pub use dispatcher::NotifyDispatcher;
