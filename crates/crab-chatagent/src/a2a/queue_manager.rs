//! 有界事件队列管理器
//!
//! 对应 Java: `BoundedA2aQueueManager`
//! 使用 tokio broadcast channel 实现每个任务的事件分发

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::{broadcast, RwLock};

use super::types::StreamingEventKind;

const DEFAULT_CHANNEL_CAPACITY: usize = 256;

struct QueueEntry {
    sender: broadcast::Sender<StreamingEventKind>,
    last_touched_at: Instant,
    is_closed: bool,
}

/// A2A 事件队列管理器
pub struct A2aQueueManager {
    queues: Arc<RwLock<HashMap<String, QueueEntry>>>,
    max_tracked_tasks: usize,
    finalized_ttl: Duration,
}

impl A2aQueueManager {
    pub fn new(max_tracked_tasks: usize, finalized_ttl_secs: u64) -> Self {
        let mgr = Self {
            queues: Arc::new(RwLock::new(HashMap::new())),
            max_tracked_tasks,
            finalized_ttl: Duration::from_secs(finalized_ttl_secs),
        };
        mgr.start_cleanup_task();
        mgr
    }

    fn start_cleanup_task(&self) {
        let queues = self.queues.clone();
        let finalized_ttl = self.finalized_ttl;
        let max_tracked = self.max_tracked_tasks;
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(30)).await;
                let mut map = queues.write().await;
                let now = Instant::now();
                map.retain(|_, entry| {
                    if entry.is_closed && now.duration_since(entry.last_touched_at) > finalized_ttl {
                        return false;
                    }
                    true
                });
                while map.len() > max_tracked {
                    if let Some(oldest_key) = map.iter()
                        .filter(|(_, e)| e.is_closed)
                        .min_by_key(|(_, e)| e.last_touched_at)
                        .map(|(k, _)| k.clone())
                    {
                        map.remove(&oldest_key);
                    } else {
                        break;
                    }
                }
            }
        });
    }

    /// 获取或创建任务的事件广播通道
    pub async fn get_or_create(&self, task_id: &str) -> broadcast::Receiver<StreamingEventKind> {
        let mut map = self.queues.write().await;
        if let Some(entry) = map.get_mut(task_id) {
            entry.last_touched_at = Instant::now();
            return entry.sender.subscribe();
        }
        let (tx, rx) = broadcast::channel(DEFAULT_CHANNEL_CAPACITY);
        map.insert(task_id.to_string(), QueueEntry {
            sender: tx,
            last_touched_at: Instant::now(),
            is_closed: false,
        });
        rx
    }

    /// 向任务队列推送事件
    pub async fn push(&self, task_id: &str, event: StreamingEventKind) {
        let map = self.queues.read().await;
        if let Some(entry) = map.get(task_id) {
            let _ = entry.sender.send(event);
        }
    }

    /// 关闭任务队列
    pub async fn close(&self, task_id: &str) {
        let mut map = self.queues.write().await;
        if let Some(entry) = map.get_mut(task_id) {
            entry.is_closed = true;
        }
    }
}
