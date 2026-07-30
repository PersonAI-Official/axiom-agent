//! 有界内存 TaskStore
//!
//! 对应 Java: `BoundedA2aTaskStore`
//! 纯内存实现，有界容量 + LRU 淘汰 + 终态 TTL 自动清理

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::RwLock;

use super::types::A2aTask;

struct StoredTask {
    task: A2aTask,
    last_saved_at: Instant,
    is_finalized: bool,
}

/// 有界内存任务存储
pub struct BoundedTaskStore {
    tasks: Arc<RwLock<HashMap<String, StoredTask>>>,
    max_tasks: usize,
    finalized_ttl: Duration,
}

impl BoundedTaskStore {
    pub fn new(max_tasks: usize, finalized_ttl_secs: u64) -> Self {
        let store = Self {
            tasks: Arc::new(RwLock::new(HashMap::new())),
            max_tasks,
            finalized_ttl: Duration::from_secs(finalized_ttl_secs),
        };
        store.start_cleanup_task();
        store
    }

    fn start_cleanup_task(&self) {
        let tasks = self.tasks.clone();
        let finalized_ttl = self.finalized_ttl;
        let max_tasks = self.max_tasks;
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(60)).await;
                let mut map = tasks.write().await;
                let now = Instant::now();
                map.retain(|_, stored| {
                    if stored.is_finalized && now.duration_since(stored.last_saved_at) > finalized_ttl {
                        return false;
                    }
                    true
                });
                while map.len() > max_tasks {
                    if let Some(oldest_key) = map.iter()
                        .filter(|(_, s)| s.is_finalized)
                        .min_by_key(|(_, s)| s.last_saved_at)
                        .map(|(k, _)| k.clone())
                    {
                        map.remove(&oldest_key);
                    } else if let Some(oldest_key) = map.iter()
                        .min_by_key(|(_, s)| s.last_saved_at)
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

    pub async fn save(&self, task: A2aTask) {
        let is_finalized = task.status.state.is_final();
        let mut map = self.tasks.write().await;
        map.insert(task.id.clone(), StoredTask {
            task,
            last_saved_at: Instant::now(),
            is_finalized,
        });
    }

    pub async fn get(&self, task_id: &str) -> Option<A2aTask> {
        let map = self.tasks.read().await;
        map.get(task_id).map(|s| s.task.clone())
    }

    pub async fn delete(&self, task_id: &str) {
        let mut map = self.tasks.write().await;
        map.remove(task_id);
    }
}
