//! 移动端中继运行时
//!
//! 管理 WebSocket 长连接生命周期（连接 / register / 指数退避重连），
//! 将服务端转发的手机端指令桥接到本地智能体引擎：
//!
//! - `quest.new` -> 构建 ChatAgent 运行，AGUI 事件上行 `chat.event`
//! - `tool_confirm` -> 走现有 `ChatAgentRegistry` 恢复路径
//! - `quest.cancel` -> 停止标志 + 注册表停止
//! - `workspaces.list` / `quests.list` -> 查询本地 Mapper 透传
//! - `quest.messages` -> 读取本地 chatLog 分页返回历史消息

pub mod listener;
pub mod handlers;
pub mod r#loop;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crab_serverapi::relay::QuestMessageItem;
use crab_storage::SystemConfigMapper;
use serde::Serialize;
use tokio::sync::{mpsc, Mutex};
use tokio::task::JoinHandle;

use crate::config::AgentRunData;

/// 中继状态 VO（前端展示用）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayStatusVo {
    pub enabled: bool,
    pub connected: bool,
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
    pub(crate) stop_flag: Arc<AtomicBool>,
    pub(crate) outbound_tx: Option<mpsc::Sender<String>>,
    pub(crate) quest_meta: HashMap<String, QuestMeta>,
    pub(crate) run_handle: Option<JoinHandle<()>>,
}

impl RelayInner {
    pub(crate) fn new() -> Self {
        Self {
            enabled: false,
            device_name: String::new(),
            connected: false,
            stop_flag: Arc::new(AtomicBool::new(false)),
            outbound_tx: None,
            quest_meta: HashMap::new(),
            run_handle: None,
        }
    }
}

/// 移动端中继运行时
pub struct RelayRuntime {
    pub(crate) inner: Arc<Mutex<RelayInner>>,
}

impl RelayRuntime {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(RelayInner::new())),
        }
    }

    /// 推送告警通知到已连接的移动端（通过 outbound 通道发送 JSON 消息）
    pub async fn push_notification(&self, payload: serde_json::Value) -> Result<(), String> {
        let tx = {
            let inner = self.inner.lock().await;
            if !inner.connected {
                return Err("中继未连接".to_string());
            }
            inner
                .outbound_tx
                .clone()
                .ok_or_else(|| "中继出站通道不可用".to_string())?
        };
        let json = serde_json::json!({ "type": "alert_notify", "data": payload }).to_string();
        tx.send(json)
            .await
            .map_err(|e| format!("中继消息发送失败: {e}"))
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
            r#loop::relay_run_loop(app, run_data, inner_arc, stop_flag).await;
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
        let server_url = get_config(&run_data.system_config_mapper, "serverUrl").await;
        let client_id = get_config(&run_data.system_config_mapper, "serverAuthClientId").await;
        RelayStatusVo {
            enabled: inner.enabled,
            connected: inner.connected,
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

/// 读取 system_config 值
pub(crate) async fn get_config(mapper: &Arc<dyn SystemConfigMapper>, key: &str) -> String {
    mapper
        .select_by_key(key)
        .await
        .ok()
        .flatten()
        .and_then(|c| c.config_value)
        .unwrap_or_default()
}

/// 当前 Unix 毫秒时间戳
pub(crate) fn current_millis() -> u64 {
    chrono::Utc::now().timestamp_millis() as u64
}

/// 带停止标志的 sleep，返回 false 表示应退出循环
pub(crate) async fn sleep_with_stop(stop_flag: &Arc<AtomicBool>, secs: u64) -> bool {
    let mut elapsed = 0u64;
    while elapsed < secs {
        if stop_flag.load(Ordering::Relaxed) {
            return false;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
        elapsed += 1;
    }
    true
}

/// 从 quest_info 查询任务关联的 workspace_id
pub(crate) async fn resolve_quest_workspace(run_data: &AgentRunData, quest_id: &str) -> String {
    run_data
        .quest_info_mapper
        .get_by_id(quest_id)
        .await
        .ok()
        .flatten()
        .map(|q| q.workspace_id)
        .unwrap_or_default()
}

/// 默认工作空间（单工作空间常量；workspace_info 表已移除）
pub(crate) async fn resolve_default_workspace(_run_data: &AgentRunData, _agent_id: &str) -> String {
    crate::constants::OPS_WORKSPACE_ID.to_string()
}

/// 确保 quest_info 记录存在（不存在则插入）
pub(crate) async fn ensure_quest_record(
    run_data: &AgentRunData,
    quest_id: &str,
    workspace_id: &str,
    content: &str,
) {
    if let Ok(Some(_)) = run_data.quest_info_mapper.get_by_id(quest_id).await {
        return;
    }
    let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let title: String = content.chars().take(30).collect();
    let po = crab_storage::QuestInfoPo {
        id: quest_id.to_string(),
        workspace_id: workspace_id.to_string(),
        name: if title.is_empty() {
            "移动端任务".to_string()
        } else {
            title
        },
        create_time: Some(now),
    };
    let _ = run_data.quest_info_mapper.insert(&po).await;
}

/// 读取 quest 的聊天历史记录，按时间倒序返回（最新在前）
///
/// 参考 `get_chat_history_event` 接口：从 event_record 表查询 AGUI 事件，
/// 重放 RUN_STARTED（提取用户输入）与 TEXT_MESSAGE_*（提取助手回复），
/// 转换为扁平的 QuestMessageItem 列表（每项附带 seq，供移动端去重与游标分页）。
///
/// 分页方式：
/// - `before` 存在（游标分页）：只取 sequence_no 更旧的事件，不受新事件写入影响
/// - `before` 为空（兼容旧移动端页码分页）：按 page/limit 计算 offset
///
/// 返回 limit + 1 条以判断 hasMore，调用方 take(limit) 后检查 len > limit
pub(crate) async fn load_quest_chat_messages(
    run_data: &AgentRunData,
    quest_id: &str,
    page: usize,
    limit: usize,
    before: Option<i64>,
) -> Vec<QuestMessageItem> {
    // 查询足够多的事件以覆盖 limit 轮对话
    // 每轮对话约产生 5-10 个事件（RUN_STARTED + MODEL_RUN_* + TEXT_MESSAGE_* + RUN_FINISHED），
    // 按 (page * limit + 1) 的 5 倍查询事件，确保能覆盖到目标页码
    let row_limit = ((page * limit + 1) as i64) * 5;
    let events = match before {
        Some(b) => {
            run_data
                .event_record_mapper
                .select_by_quest_id_before(quest_id, b, row_limit)
                .await
        }
        None => {
            run_data
                .event_record_mapper
                .select_by_quest_id(quest_id, row_limit)
                .await
        }
    };
    let events = match events {
        Ok(e) => e,
        Err(_) => return Vec::new(),
    };

    // 游标分页无需偏移；页码分页 offset = (page - 1) * limit
    let offset = if before.is_some() {
        0
    } else if page > 0 {
        (page - 1) * limit
    } else {
        0
    };

    let mut items: Vec<QuestMessageItem> = Vec::new();
    let mut count = 0;

    for record in events {
        // 跳过偏移量之前的记录
        if count < offset {
            count += 1;
            continue;
        }
        // 达到 limit + 1 数量后停止，多取一条用于判断 hasMore
        if items.len() >= limit + 1 {
            break;
        }

        let payload = match record.payload.as_ref() {
            Some(p) => p.clone(),
            None => continue,
        };
        let event: serde_json::Value = match serde_json::from_str(&payload) {
            Ok(v) => v,
            Err(_) => continue,
        };

        let event_type = event.get("type").and_then(|t| t.as_str()).unwrap_or("").to_string();

        // 跳过子智能体事件，只处理主智能体对话
        if event.get("subAgent").is_some() {
            continue;
        }

        items.push(QuestMessageItem {
            event_type,
            payload,
            seq: record.sequence_no,
        });
        count += 1;
    }

    // 反转为正序（最旧在前）
    items.reverse();
    items
}