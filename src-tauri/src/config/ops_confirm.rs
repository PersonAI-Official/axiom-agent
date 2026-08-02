//! 运维命令人工确认管理器
//!
//! 对应设计文档: `docs/2026-07-29-服务器运维模式实施方案.md` §4.5
//!
//! 确认状态存内存：`messageId -> PendingEntry`。
//! 每条待确认命令注册后超时 5 分钟自动取消（发送端被移除并丢弃，
//! 等待方收到 `RecvError` 按超时取消处理）。
//! 应用重启/会话中断时调用 [`OpsConfirmManager::cancel_all`] 全部置为取消。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::oneshot;

/// 默认确认超时（5 分钟）
pub const DEFAULT_CONFIRM_TIMEOUT: Duration = Duration::from_secs(300);

/// 确认/取消的决议（oneshot 通道载荷）
#[derive(Debug, Clone)]
pub struct ConfirmResolution {
    pub confirmed: bool,
    pub reason: Option<String>,
}

/// 等待确认的结果
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmOutcome {
    /// 用户确认执行
    Confirmed,
    /// 用户手动取消（携带可选原因）
    Cancelled {
        reason: Option<String>,
    },
    /// 超时自动取消（或会话中断取消）
    Timeout,
}

/// 待确认表项（附带 session_id，用于按会话取消）
struct PendingEntry {
    sender: oneshot::Sender<ConfirmResolution>,
    session_id: Option<String>,
}

/// 运维命令确认管理器
pub struct OpsConfirmManager {
    pending: Arc<Mutex<HashMap<String, PendingEntry>>>,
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
    pub fn register(
        &self,
        message_id: &str,
        session_id: Option<String>,
    ) -> oneshot::Receiver<ConfirmResolution> {
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(
            message_id.to_string(),
            PendingEntry {
                sender: tx,
                session_id,
            },
        );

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
    pub fn resolve(&self, message_id: &str, confirmed: bool, reason: Option<String>) -> bool {
        match self.pending.lock().unwrap().remove(message_id) {
            Some(entry) => {
                let _ = entry.sender.send(ConfirmResolution { confirmed, reason });
                true
            }
            None => false,
        }
    }

    /// 取消全部待确认命令（应用重启/会话中断）
    pub fn cancel_all(&self) {
        let entries: Vec<PendingEntry> = self
            .pending
            .lock()
            .unwrap()
            .drain()
            .map(|(_, e)| e)
            .collect();
        for entry in entries {
            let _ = entry
                .sender
                .send(ConfirmResolution {
                    confirmed: false,
                    reason: None,
                });
        }
    }

    /// 取消指定会话的待确认命令（ops_chat_stop 用，解除 await_confirmation 死锁）
    /// 返回已取消的数量
    pub fn cancel_for_session(&self, session_id: &str) -> usize {
        let mut pending = self.pending.lock().unwrap();
        let ids: Vec<String> = pending
            .iter()
            .filter(|(_, e)| e.session_id.as_deref() == Some(session_id))
            .map(|(k, _)| k.clone())
            .collect();
        let count = ids.len();
        for id in &ids {
            if let Some(entry) = pending.remove(id) {
                let _ = entry.sender.send(ConfirmResolution {
                    confirmed: false,
                    reason: None,
                });
            }
        }
        count
    }

    /// 当前待确认数量
    pub fn pending_count(&self) -> usize {
        self.pending.lock().unwrap().len()
    }

    /// 等待确认结果（挂起直到确认/取消/超时）
    pub async fn wait(rx: oneshot::Receiver<ConfirmResolution>) -> ConfirmOutcome {
        match rx.await {
            Ok(r) if r.confirmed => ConfirmOutcome::Confirmed,
            Ok(r) => ConfirmOutcome::Cancelled { reason: r.reason },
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
        let rx = mgr.register("msg-1", None);
        assert_eq!(mgr.pending_count(), 1);

        assert!(mgr.resolve("msg-1", true, None));
        assert_eq!(
            OpsConfirmManager::wait(rx).await,
            ConfirmOutcome::Confirmed
        );
        assert_eq!(mgr.pending_count(), 0);
    }

    #[tokio::test]
    async fn register_and_cancel() {
        let mgr = OpsConfirmManager::new();
        let rx = mgr.register("msg-2", None);

        assert!(mgr.resolve("msg-2", false, None));
        assert_eq!(
            OpsConfirmManager::wait(rx).await,
            ConfirmOutcome::Cancelled { reason: None }
        );
    }

    #[tokio::test]
    async fn cancel_with_reason() {
        let mgr = OpsConfirmManager::new();
        let rx = mgr.register("msg-reason", None);

        assert!(mgr.resolve("msg-reason", false, Some("参数有误".to_string())));
        assert_eq!(
            OpsConfirmManager::wait(rx).await,
            ConfirmOutcome::Cancelled {
                reason: Some("参数有误".to_string())
            }
        );
    }

    #[tokio::test]
    async fn resolve_unknown_message_returns_false() {
        let mgr = OpsConfirmManager::new();
        assert!(!mgr.resolve("no-such", true, None));
    }

    #[tokio::test]
    async fn timeout_auto_cancels() {
        let mgr = OpsConfirmManager::with_timeout(Duration::from_millis(50));
        let rx = mgr.register("msg-3", None);
        assert_eq!(mgr.pending_count(), 1);

        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(mgr.pending_count(), 0);
        assert_eq!(OpsConfirmManager::wait(rx).await, ConfirmOutcome::Timeout);
        // 超时后 resolve 已无效
        assert!(!mgr.resolve("msg-3", true, None));
    }

    #[tokio::test]
    async fn cancel_all_cancels_everything() {
        let mgr = OpsConfirmManager::new();
        let rx1 = mgr.register("msg-a", None);
        let rx2 = mgr.register("msg-b", None);
        assert_eq!(mgr.pending_count(), 2);

        mgr.cancel_all();
        assert_eq!(mgr.pending_count(), 0);
        assert_eq!(
            OpsConfirmManager::wait(rx1).await,
            ConfirmOutcome::Cancelled { reason: None }
        );
        assert_eq!(
            OpsConfirmManager::wait(rx2).await,
            ConfirmOutcome::Cancelled { reason: None }
        );
    }

    #[tokio::test]
    async fn resolve_twice_second_fails() {
        let mgr = OpsConfirmManager::new();
        let rx = mgr.register("msg-4", None);
        assert!(mgr.resolve("msg-4", true, None));
        assert!(!mgr.resolve("msg-4", true, None));
        assert_eq!(
            OpsConfirmManager::wait(rx).await,
            ConfirmOutcome::Confirmed
        );
    }

    #[tokio::test]
    async fn cancel_for_session_isolates() {
        let mgr = OpsConfirmManager::new();
        let rx1 = mgr.register("msg-s1", Some("session-1".to_string()));
        let rx2 = mgr.register("msg-s2", Some("session-2".to_string()));
        assert_eq!(mgr.pending_count(), 2);

        // 只取消 session-1，不影响 session-2
        let count = mgr.cancel_for_session("session-1");
        assert_eq!(count, 1);
        assert_eq!(mgr.pending_count(), 1);
        assert_eq!(
            OpsConfirmManager::wait(rx1).await,
            ConfirmOutcome::Cancelled { reason: None }
        );

        // session-2 仍可正常确认
        assert!(mgr.resolve("msg-s2", true, None));
        assert_eq!(
            OpsConfirmManager::wait(rx2).await,
            ConfirmOutcome::Confirmed
        );
    }
}
