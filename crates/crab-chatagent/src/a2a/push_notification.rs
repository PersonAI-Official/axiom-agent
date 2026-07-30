//! 有界推送通知配置存储
//!
//! 对应 Java: `BoundedA2aPushNotificationConfigStore`
//! 简单的内存存储，TTL 过期 + 容量限制

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

/// 推送通知配置
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PushNotificationConfig {
    pub id: String,
    pub url: String,
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub authentication: Option<serde_json::Value>,
}

struct StoredConfig {
    config: PushNotificationConfig,
    created_at: Instant,
}

/// 有界推送通知配置存储
pub struct BoundedPushNotificationStore {
    store: Arc<RwLock<HashMap<String, Vec<StoredConfig>>>>,
    max_tasks: usize,
    config_ttl: Duration,
}

impl BoundedPushNotificationStore {
    pub fn new(max_tasks: usize, config_ttl_secs: u64) -> Self {
        let s = Self {
            store: Arc::new(RwLock::new(HashMap::new())),
            max_tasks,
            config_ttl: Duration::from_secs(config_ttl_secs),
        };
        s.start_cleanup_task();
        s
    }

    fn start_cleanup_task(&self) {
        let store = self.store.clone();
        let ttl = self.config_ttl;
        let max = self.max_tasks;
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(60)).await;
                let mut map = store.write().await;
                let now = Instant::now();
                for configs in map.values_mut() {
                    configs.retain(|c| now.duration_since(c.created_at) < ttl);
                }
                map.retain(|_, v| !v.is_empty());
                while map.len() > max {
                    if let Some(key) = map.keys().next().cloned() {
                        map.remove(&key);
                    } else {
                        break;
                    }
                }
            }
        });
    }

    pub async fn set(&self, task_id: &str, config: PushNotificationConfig) {
        let mut map = self.store.write().await;
        let configs = map.entry(task_id.to_string()).or_insert_with(Vec::new);
        if let Some(existing) = configs.iter_mut().find(|c| c.config.id == config.id) {
            existing.config = config;
            existing.created_at = Instant::now();
        } else {
            configs.push(StoredConfig { config, created_at: Instant::now() });
        }
    }

    pub async fn get(&self, task_id: &str) -> Vec<PushNotificationConfig> {
        let map = self.store.read().await;
        map.get(task_id)
            .map(|configs| configs.iter().map(|c| c.config.clone()).collect())
            .unwrap_or_default()
    }

    pub async fn delete(&self, task_id: &str, config_id: Option<&str>) {
        let mut map = self.store.write().await;
        if let Some(cid) = config_id {
            if let Some(configs) = map.get_mut(task_id) {
                configs.retain(|c| c.config.id != cid);
            }
        } else {
            map.remove(task_id);
        }
    }
}
