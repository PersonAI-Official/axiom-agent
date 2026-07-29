//! 全局应用状态：数据库句柄、挂起中的命令确认通道、HTTP 客户端。

use crate::db::Db;
use parking_lot::Mutex;
use std::collections::HashMap;
use tokio::sync::oneshot;

pub struct AppState {
    pub db: Db,
    /// message_id -> 确认通道。confirm_command/cancel_command 向挂起的管道任务发送 true/false。
    pub pending_confirms: Mutex<HashMap<String, oneshot::Sender<bool>>>,
    pub http: reqwest::Client,
}

impl AppState {
    pub fn new(db: Db) -> Self {
        Self {
            db,
            pending_confirms: Mutex::new(HashMap::new()),
            http: reqwest::Client::new(),
        }
    }
}
