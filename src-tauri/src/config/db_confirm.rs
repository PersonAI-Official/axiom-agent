//! 数据库 SQL 人工确认管理器
//!
//! 对应设计文档: `docs/服务器运维智能体设计文档/03-后端模块设计.md` §4.12b / `04-运维智能体设计.md` §5.2.6b
//!
//! 确认状态存内存 `messageId -> DbPendingEntry`，
//! 注册后超时自动取消；应用重启/会话中断调 [`DbConfirmManager::cancel_all`]，
//! 删除数据源时调 [`DbConfirmManager::cancel_for_datasource`] 取消该数据源在途待确认单。
//!
//! 事件推送：经注入的 [`DbEventSink`]（与 ops 侧 `OpsEventSink` 同形态，
//! 集成层注入 app.emit 闭包）推送 `ops_db_command_*` 事件；未注入 sink 时跳过推送，
//! 确认流本身不受影响。事件持久化到 event_record 由集成层统一处理（仿 ops 侧 shared.rs）。

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use serde_json::{json, Value};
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

// ─── AGUI 事件名（§10.5） ────────────────────────────────────

pub const OPS_DB_EVENT_PENDING: &str = "ops_db_command_pending";
pub const OPS_DB_EVENT_CONFIRMED: &str = "ops_db_command_confirmed";
pub const OPS_DB_EVENT_CANCELLED: &str = "ops_db_command_cancelled";
pub const OPS_DB_EVENT_FINISHED: &str = "ops_db_command_finished";

/// AGUI 事件发射器抽象：参数为 (事件名, payload)；与 ops 侧 `OpsEventSink` 同形态，
/// 由集成层注入 app.emit 闭包，本管理器不自行创建
pub type DbEventSink = Arc<dyn Fn(&str, Value) + Send + Sync>;

/// 待确认表项（携带数据源上下文，用于按数据源取消与事件回放）
struct DbPendingEntry {
    sender: oneshot::Sender<ConfirmResolution>,
    datasource_id: String,
    sql: String,
    risk: String,
}

/// 数据库 SQL 确认管理器
pub struct DbConfirmManager {
    pending: Arc<Mutex<HashMap<String, DbPendingEntry>>>,
    timeout: Duration,
    event_sink: RwLock<Option<DbEventSink>>,
}

impl DbConfirmManager {
    pub fn new() -> Self {
        Self::with_timeout(DEFAULT_CONFIRM_TIMEOUT)
    }

    /// 指定超时时长（测试可注入更短时长）
    pub fn with_timeout(timeout: Duration) -> Self {
        Self {
            pending: Arc::new(Mutex::new(HashMap::new())),
            timeout,
            event_sink: RwLock::new(None),
        }
    }

    /// 注入事件推送通道（集成层在 app.emit 可用后调用；为 None 时跳过推送）
    pub fn set_event_sink(&self, sink: Option<DbEventSink>) {
        *self.event_sink.write().unwrap() = sink;
    }

    /// 注册一条待确认 SQL，返回等待句柄；超时后自动取消。
    /// 同时推送 `ops_db_command_pending` 事件（携带 datasourceId / sql / risk）。
    pub fn register(
        &self,
        message_id: &str,
        datasource_id: &str,
        sql: &str,
        risk: &str,
    ) -> oneshot::Receiver<ConfirmResolution> {
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(
            message_id.to_string(),
            DbPendingEntry {
                sender: tx,
                datasource_id: datasource_id.to_string(),
                sql: sql.to_string(),
                risk: risk.to_string(),
            },
        );

        self.emit(
            OPS_DB_EVENT_PENDING,
            json!({
                "messageId": message_id,
                "datasourceId": datasource_id,
                "sql": sql,
                "risk": risk,
            }),
        );

        let pending = self.pending.clone();
        let event_sink = self.event_sink.read().unwrap().clone();
        let id = message_id.to_string();
        let timeout = self.timeout;
        tokio::spawn(async move {
            tokio::time::sleep(timeout).await;
            // 移除发送端并丢弃，等待方收到 RecvError 按超时取消处理
            if let Some(entry) = pending.lock().unwrap().remove(&id) {
                tracing::warn!(message_id = %id, "[ops-db] 待确认 SQL 超时自动取消");
                emit_with(
                    &event_sink,
                    OPS_DB_EVENT_CANCELLED,
                    json!({
                        "messageId": id,
                        "datasourceId": entry.datasource_id,
                        "sql": entry.sql,
                        "risk": entry.risk,
                        "reason": "确认超时自动取消",
                    }),
                );
            }
        });
        rx
    }

    /// 用户确认/取消；messageId 存在返回 true，不存在（已超时/已处理）返回 false。
    /// 分别推送 `ops_db_command_confirmed` / `ops_db_command_cancelled` 事件。
    pub fn resolve(&self, message_id: &str, confirmed: bool, reason: Option<String>) -> bool {
        match self.pending.lock().unwrap().remove(message_id) {
            Some(entry) => {
                let payload = json!({
                    "messageId": message_id,
                    "datasourceId": entry.datasource_id,
                    "sql": entry.sql,
                    "risk": entry.risk,
                    "reason": reason,
                });
                let _ = entry.sender.send(ConfirmResolution { confirmed, reason });
                self.emit(
                    if confirmed {
                        OPS_DB_EVENT_CONFIRMED
                    } else {
                        OPS_DB_EVENT_CANCELLED
                    },
                    payload,
                );
                true
            }
            None => false,
        }
    }

    /// 取消全部待确认 SQL（应用重启/会话中断）
    pub fn cancel_all(&self) {
        let entries: Vec<(String, DbPendingEntry)> = self.pending.lock().unwrap().drain().collect();
        for (id, entry) in entries {
            let _ = entry.sender.send(ConfirmResolution {
                confirmed: false,
                reason: None,
            });
            self.emit(
                OPS_DB_EVENT_CANCELLED,
                json!({
                    "messageId": id,
                    "datasourceId": entry.datasource_id,
                    "sql": entry.sql,
                    "risk": entry.risk,
                    "reason": "会话中断，取消待确认 SQL",
                }),
            );
        }
    }

    /// 取消指定数据源的全部在途待确认 SQL（删除数据源时用）。
    /// 返回已取消的数量。
    pub fn cancel_for_datasource(&self, datasource_id: &str) -> usize {
        let ids: Vec<String> = self
            .pending
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, e)| e.datasource_id == datasource_id)
            .map(|(k, _)| k.clone())
            .collect();
        let count = ids.len();
        for id in ids {
            if let Some(entry) = self.pending.lock().unwrap().remove(&id) {
                let _ = entry.sender.send(ConfirmResolution {
                    confirmed: false,
                    reason: None,
                });
                self.emit(
                    OPS_DB_EVENT_CANCELLED,
                    json!({
                        "messageId": id,
                        "datasourceId": entry.datasource_id,
                        "sql": entry.sql,
                        "risk": entry.risk,
                        "reason": "数据源已删除，取消待确认 SQL",
                    }),
                );
            }
        }
        count
    }

    /// 当前待确认数量
    pub fn pending_count(&self) -> usize {
        self.pending.lock().unwrap().len()
    }

    /// 推送 `ops_db_command_finished` 事件（SQL 执行完成后由执行层调用，
    /// payload 由执行层组装，如携带 messageId / datasourceId / sql / risk / execStrategy / 结果摘要）
    pub fn emit_finished(&self, payload: Value) {
        self.emit(OPS_DB_EVENT_FINISHED, payload);
    }

    /// 等待确认结果（挂起直到确认/取消/超时）
    pub async fn wait(rx: oneshot::Receiver<ConfirmResolution>) -> ConfirmOutcome {
        match rx.await {
            Ok(r) if r.confirmed => ConfirmOutcome::Confirmed,
            Ok(r) => ConfirmOutcome::Cancelled { reason: r.reason },
            Err(_) => ConfirmOutcome::Timeout,
        }
    }

    fn emit(&self, event: &str, payload: Value) {
        if let Some(sink) = self.event_sink.read().unwrap().as_ref() {
            sink(event, payload);
        }
    }
}

/// 供超时任务使用：按注入的 sink 推送事件（无 sink 时跳过）
fn emit_with(event_sink: &Option<DbEventSink>, event: &str, payload: Value) {
    if let Some(sink) = event_sink {
        sink(event, payload);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 收集事件的测试 sink
    fn collector() -> (DbEventSink, Arc<Mutex<Vec<(String, Value)>>>) {
        let events: Arc<Mutex<Vec<(String, Value)>>> = Arc::new(Mutex::new(Vec::new()));
        let events_clone = events.clone();
        let sink: DbEventSink = Arc::new(move |event: &str, payload: Value| {
            events_clone
                .lock()
                .unwrap()
                .push((event.to_string(), payload));
        });
        (sink, events)
    }

    #[tokio::test]
    async fn register_and_confirm() {
        let mgr = DbConfirmManager::new();
        let (sink, events) = collector();
        mgr.set_event_sink(Some(sink));

        let rx = mgr.register("msg-1", "ds-1", "UPDATE t SET a = 1 WHERE id = 1", "medium");
        assert_eq!(mgr.pending_count(), 1);
        assert_eq!(events.lock().unwrap().len(), 1);
        assert_eq!(events.lock().unwrap()[0].0, OPS_DB_EVENT_PENDING);
        assert_eq!(events.lock().unwrap()[0].1["datasourceId"], "ds-1");
        assert_eq!(events.lock().unwrap()[0].1["risk"], "medium");

        assert!(mgr.resolve("msg-1", true, None));
        assert_eq!(DbConfirmManager::wait(rx).await, ConfirmOutcome::Confirmed);
        assert_eq!(mgr.pending_count(), 0);
        assert_eq!(events.lock().unwrap()[1].0, OPS_DB_EVENT_CONFIRMED);
    }

    #[tokio::test]
    async fn register_and_cancel_with_reason() {
        let mgr = DbConfirmManager::new();
        let rx = mgr.register("msg-2", "ds-1", "DELETE FROM t WHERE id = 1", "medium");

        assert!(mgr.resolve("msg-2", false, Some("影响行数过大".to_string())));
        assert_eq!(
            DbConfirmManager::wait(rx).await,
            ConfirmOutcome::Cancelled {
                reason: Some("影响行数过大".to_string())
            }
        );
    }

    #[tokio::test]
    async fn resolve_unknown_message_returns_false() {
        let mgr = DbConfirmManager::new();
        assert!(!mgr.resolve("no-such", true, None));
    }

    #[tokio::test]
    async fn timeout_auto_cancels() {
        let mgr = DbConfirmManager::with_timeout(Duration::from_millis(50));
        let (sink, events) = collector();
        mgr.set_event_sink(Some(sink));

        let rx = mgr.register("msg-3", "ds-1", "DROP TABLE t", "critical");
        assert_eq!(mgr.pending_count(), 1);

        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(mgr.pending_count(), 0);
        assert_eq!(DbConfirmManager::wait(rx).await, ConfirmOutcome::Timeout);
        // 超时后 resolve 已无效
        assert!(!mgr.resolve("msg-3", true, None));
        // 推送了 pending + cancelled 两个事件
        let events = events.lock().unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[1].0, OPS_DB_EVENT_CANCELLED);
        assert_eq!(events[1].1["reason"], "确认超时自动取消");
    }

    #[tokio::test]
    async fn cancel_for_datasource_isolates() {
        let mgr = DbConfirmManager::new();
        let rx1 = mgr.register("msg-d1", "ds-1", "UPDATE a SET x = 1", "high");
        let rx2 = mgr.register("msg-d2", "ds-2", "UPDATE b SET x = 1", "high");
        assert_eq!(mgr.pending_count(), 2);

        // 删除 ds-1：只取消其待确认单，不影响 ds-2
        let count = mgr.cancel_for_datasource("ds-1");
        assert_eq!(count, 1);
        assert_eq!(mgr.pending_count(), 1);
        assert_eq!(
            DbConfirmManager::wait(rx1).await,
            ConfirmOutcome::Cancelled { reason: None }
        );

        // ds-2 仍可正常确认
        assert!(mgr.resolve("msg-d2", true, None));
        assert_eq!(DbConfirmManager::wait(rx2).await, ConfirmOutcome::Confirmed);
    }

    #[tokio::test]
    async fn cancel_all_cancels_everything() {
        let mgr = DbConfirmManager::new();
        let rx1 = mgr.register("msg-a", "ds-1", "SELECT 1", "low");
        let rx2 = mgr.register("msg-b", "ds-2", "SELECT 2", "low");
        assert_eq!(mgr.pending_count(), 2);

        mgr.cancel_all();
        assert_eq!(mgr.pending_count(), 0);
        assert_eq!(
            DbConfirmManager::wait(rx1).await,
            ConfirmOutcome::Cancelled { reason: None }
        );
        assert_eq!(
            DbConfirmManager::wait(rx2).await,
            ConfirmOutcome::Cancelled { reason: None }
        );
    }

    #[tokio::test]
    async fn emit_finished_goes_through_sink() {
        let mgr = DbConfirmManager::new();
        let (sink, events) = collector();
        mgr.set_event_sink(Some(sink));

        mgr.emit_finished(json!({
            "messageId": "msg-1",
            "datasourceId": "ds-1",
            "risk": "medium",
            "execStrategy": "confirm",
            "affectedRows": 3,
        }));
        let events = events.lock().unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].0, OPS_DB_EVENT_FINISHED);
        assert_eq!(events[0].1["affectedRows"], 3);
    }

    #[tokio::test]
    async fn works_without_sink() {
        // 未注入 sink 时确认流不受影响
        let mgr = DbConfirmManager::new();
        let rx = mgr.register("msg-9", "ds-1", "SELECT 1", "low");
        assert!(mgr.resolve("msg-9", true, None));
        assert_eq!(DbConfirmManager::wait(rx).await, ConfirmOutcome::Confirmed);
    }
}
