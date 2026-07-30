//! 运维命令人工确认管理器
//!
//! 对应设计文档: `docs/2026-07-29-服务器运维模式实施方案.md` §4.5
//!
//! 确认状态存内存：`messageId -> oneshot::Sender<bool>`。
//! 每条待确认命令注册后超时 5 分钟自动取消（发送端被移除并丢弃，
//! 等待方收到 `RecvError` 按超时取消处理）。
//! 应用重启/会话中断时调用 [`OpsConfirmManager::cancel_all`] 全部置为取消。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::oneshot;

/// 默认确认超时（5 分钟）
pub const DEFAULT_CONFIRM_TIMEOUT: Duration = Duration::from_secs(300);

/// 等待确认的结果
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmOutcome {
    /// 用户确认执行
    Confirmed,
    /// 用户手动取消
    Cancelled,
    /// 超时自动取消（或会话中断取消）
    Timeout,
}

/// 运维命令确认管理器
pub struct OpsConfirmManager {
    pending: Arc<Mutex<HashMap<String, oneshot::Sender<bool>>>>,
    timeout: Duration,
}

impl OpsConfirmManager {
    pub fn new() -> Self {
        Self::with_timeout(DEFAULT_CONFIRM_TIMEOUT)
    }

    /// 指定超时时长（测试可注入更短时长）
    pub fn with_timeout(timeout: Duration) -> Self {
        Self {
            pending: Arc::new(Mutex::new(HashMap::new())),
            timeout,
        }
    }

    /// 注册一条待确认命令，返回等待句柄；超时后自动取消
    pub fn register(&self, message_id: &str) -> oneshot::Receiver<bool> {
        let (tx, rx) = oneshot::channel();
        self.pending
            .lock()
            .unwrap()
            .insert(message_id.to_string(), tx);

        let pending = self.pending.clone();
        let id = message_id.to_string();
        let timeout = self.timeout;
        tokio::spawn(async move {
            tokio::time::sleep(timeout).await;
            // 移除发送端并丢弃，等待方收到 RecvError 按超时处理
            if pending.lock().unwrap().remove(&id).is_some() {
                tracing::warn!(message_id = %id, "[ops] 待确认命令超时自动取消");
            }
        });
        rx
    }

    /// 用户确认/取消；messageId 存在返回 true，不存在（已超时/已处理）返回 false
    pub fn resolve(&self, message_id: &str, confirmed: bool) -> bool {
        match self.pending.lock().unwrap().remove(message_id) {
            Some(tx) => {
                let _ = tx.send(confirmed);
                true
            }
            None => false,
        }
    }

    /// 取消全部待确认命令（应用重启/会话中断）
    pub fn cancel_all(&self) {
        let senders: Vec<oneshot::Sender<bool>> =
            self.pending.lock().unwrap().drain().map(|(_, tx)| tx).collect();
        for tx in senders {
            let _ = tx.send(false);
        }
    }

    /// 当前待确认数量
    pub fn pending_count(&self) -> usize {
        self.pending.lock().unwrap().len()
    }

    /// 等待确认结果（挂起直到确认/取消/超时）
    pub async fn wait(rx: oneshot::Receiver<bool>) -> ConfirmOutcome {
        match rx.await {
            Ok(true) => ConfirmOutcome::Confirmed,
            Ok(false) => ConfirmOutcome::Cancelled,
            Err(_) => ConfirmOutcome::Timeout,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn register_and_confirm() {
        let mgr = OpsConfirmManager::new();
        let rx = mgr.register("msg-1");
        assert_eq!(mgr.pending_count(), 1);

        assert!(mgr.resolve("msg-1", true));
        assert_eq!(OpsConfirmManager::wait(rx).await, ConfirmOutcome::Confirmed);
        assert_eq!(mgr.pending_count(), 0);
    }

    #[tokio::test]
    async fn register_and_cancel() {
        let mgr = OpsConfirmManager::new();
        let rx = mgr.register("msg-2");

        assert!(mgr.resolve("msg-2", false));
        assert_eq!(OpsConfirmManager::wait(rx).await, ConfirmOutcome::Cancelled);
    }

    #[tokio::test]
    async fn resolve_unknown_message_returns_false() {
        let mgr = OpsConfirmManager::new();
        assert!(!mgr.resolve("no-such", true));
    }

    #[tokio::test]
    async fn timeout_auto_cancels() {
        let mgr = OpsConfirmManager::with_timeout(Duration::from_millis(50));
        let rx = mgr.register("msg-3");
        assert_eq!(mgr.pending_count(), 1);

        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(mgr.pending_count(), 0);
        assert_eq!(OpsConfirmManager::wait(rx).await, ConfirmOutcome::Timeout);
        // 超时后 resolve 已无效
        assert!(!mgr.resolve("msg-3", true));
    }

    #[tokio::test]
    async fn cancel_all_cancels_everything() {
        let mgr = OpsConfirmManager::new();
        let rx1 = mgr.register("msg-a");
        let rx2 = mgr.register("msg-b");
        assert_eq!(mgr.pending_count(), 2);

        mgr.cancel_all();
        assert_eq!(mgr.pending_count(), 0);
        assert_eq!(OpsConfirmManager::wait(rx1).await, ConfirmOutcome::Cancelled);
        assert_eq!(OpsConfirmManager::wait(rx2).await, ConfirmOutcome::Cancelled);
    }

    #[tokio::test]
    async fn resolve_twice_second_fails() {
        let mgr = OpsConfirmManager::new();
        let rx = mgr.register("msg-4");
        assert!(mgr.resolve("msg-4", true));
        assert!(!mgr.resolve("msg-4", true));
        assert_eq!(OpsConfirmManager::wait(rx).await, ConfirmOutcome::Confirmed);
    }
}
