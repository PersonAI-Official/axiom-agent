pub mod audit;
pub mod chat;
pub mod dashboard;
pub mod servers;
pub mod settings;

/// 当前时间（毫秒时间戳）
pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
