use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;

use tokio::sync::Mutex;
use tokio::task::JoinHandle;

use crate::config::AgentRunData;

/// 中继状态 VO（前端展示用）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayStatusVo {
    pub enabled: bool,
    pub connected: bool,
    pub mobile_online: bool,
    pub server_url: String,
    pub client_id: String,
    pub device_name: String,
}

#[allow(dead_code)]
pub(crate) struct QuestMeta {
    pub(crate) agent_id: String,
    pub(crate) conversation_id: String,
    pub(crate) seq: u64,
}

pub(crate) struct RelayInner {
    pub(crate) enabled: bool,
    pub(crate) device_name: String,
    pub(crate) connected: bool,
    pub(crate) mobile_online: bool,
    pub(crate) stop_flag: Arc<AtomicBool>,
    pub(crate) outbound_tx: Option<tokio::sync::mpsc::Sender<String>>,
    pub(crate) quest_meta: HashMap<String, QuestMeta>,
    pub(crate) run_handle: Option<JoinHandle<()>>,
}

impl RelayInner {
    pub(crate) fn new() -> Self {
        Self {
            enabled: false,
            device_name: String::new(),
            connected: false,
            mobile_online: false,
            stop_flag: Arc::new(AtomicBool::new(false)),
            outbound_tx: None,
            quest_meta: HashMap::new(),
            run_handle: None,
        }
    }
}

/// 移动端中继运行时
pub struct RelayRuntime {
    inner: Arc<Mutex<RelayInner>>,
}

impl RelayRuntime {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(RelayInner::new())),
        }
    }

    /// 启动中继连接（若已启用且已登录）
    pub async fn start(&self, app: tauri::AppHandle, run_data: AgentRunData) {
        let mut inner = self.inner.lock().await;
        if inner.run_handle.is_some() {
            return;
        }
        inner.stop_flag.store(false, Ordering::Relaxed);
        inner.enabled = true;

        let inner_arc = self.inner.clone();
        let stop_flag = inner.stop_flag.clone();

        let handle = tokio::spawn(async move {
            super::relay_loop::relay_run_loop(app, run_data, inner_arc, stop_flag).await;
        });
        inner.run_handle = Some(handle);
    }

    /// 停止中继连接
    pub async fn stop(&self) {
        let mut inner = self.inner.lock().await;
        inner.enabled = false;
        inner.stop_flag.store(true, Ordering::Relaxed);
        // 关闭出站通道促使写入器退出
        inner.outbound_tx = None;
        if let Some(handle) = inner.run_handle.take() {
            handle.abort();
        }
        inner.connected = false;
    }

    /// 重启中继连接
    pub async fn restart(&self, app: tauri::AppHandle, run_data: AgentRunData) {
        self.stop().await;
        // 短暂等待旧任务退出
        tokio::time::sleep(Duration::from_millis(200)).await;
        self.start(app, run_data).await;
    }

    /// 更新配置并按需启停
    pub async fn update_config(
        &self,
        app: tauri::AppHandle,
        run_data: AgentRunData,
        enabled: bool,
        device_name: &str,
    ) {
        let was_enabled = {
            let mut inner = self.inner.lock().await;
            inner.device_name = device_name.to_string();
            let was = inner.enabled;
            inner.enabled = enabled;
            was
        };

        if enabled && !was_enabled {
            self.start(app, run_data).await;
        } else if !enabled && was_enabled {
            self.stop().await;
        } else if enabled {
            // 配置变更但已运行 -- 重启以应用新设备名
            self.restart(app, run_data).await;
        }
    }

    /// 查询当前状态
    pub async fn status(&self, run_data: &AgentRunData) -> RelayStatusVo {
        let inner = self.inner.lock().await;
        let server_url = super::relay_loop::get_config(&run_data.system_config_mapper, "serverurl").await;
        let client_id = super::relay_loop::get_config(&run_data.system_config_mapper, "serverAuthClientId").await;
        RelayStatusVo {
            enabled: inner.enabled,
            connected: inner.connected,
            mobile_online: inner.mobile_online,
            server_url,
            client_id,
            device_name: inner.device_name.clone(),
        }
    }
}

impl Default for RelayRuntime {
    fn default() -> Self {
        Self::new()
    }
}