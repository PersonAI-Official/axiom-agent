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

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use crab_chatagent::{AguiEvent, AguiEventHandler};
use crab_serverapi::base::AuthorizedClientContext;
use crab_serverapi::relay::{
    self, AskUserAnswerMessage, ChatSendMessage, QuestMessageItem, QuestMessagesMessage, QuestNewMessage, QuestsListMessage,
    QuestSummary, RelayListener, ToolConfirmMessage, WorkspacesListMessage,
    WorkspaceSummary,
};
use crab_storage::{AiAgentPo, SystemConfigMapper};
use serde::Serialize;
use tauri::Emitter;
use tokio::sync::{mpsc, Mutex};
use tokio::task::JoinHandle;

use crate::commands::agent_init::{self, AgentInitContext};
use crate::commands::chat::message_convert;
use crate::commands::chat::stream_chat::build_chat_agent_only;
use crate::commands::chat::ChatRequest;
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
struct QuestMeta {
    agent_id: String,
    conversation_id: String,
    seq: u64,
}

struct RelayInner {
    enabled: bool,
    device_name: String,
    connected: bool,
    stop_flag: Arc<AtomicBool>,
    outbound_tx: Option<mpsc::Sender<String>>,
    quest_meta: HashMap<String, QuestMeta>,
    run_handle: Option<JoinHandle<()>>,
}

impl RelayInner {
    fn new() -> Self {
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
            relay_run_loop(app, run_data, inner_arc, stop_flag).await;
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
        let server_url = get_config(&run_data.system_config_mapper, "serverurl").await;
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
async fn get_config(mapper: &Arc<dyn SystemConfigMapper>, key: &str) -> String {
    mapper
        .select_by_key(key)
        .await
        .ok()
        .flatten()
        .and_then(|c| c.config_value)
        .unwrap_or_default()
}

/// 中继连接主循环：连接 -> register -> 读写 -> 断线退避重连
async fn relay_run_loop(
    app: tauri::AppHandle,
    run_data: AgentRunData,
    inner_arc: Arc<Mutex<RelayInner>>,
    stop_flag: Arc<AtomicBool>,
) {
    let mut backoff_secs: u64 = 1;

    loop {
        if stop_flag.load(Ordering::Relaxed) {
            break;
        }

        // 1. 读取服务端授权配置
        let server_url = get_config(&run_data.system_config_mapper, "serverurl").await;
        let token = get_config(&run_data.system_config_mapper, "serverAuthToken").await;
        let client_id = get_config(&run_data.system_config_mapper, "serverAuthClientId").await;

        if server_url.is_empty() || token.is_empty() || client_id.is_empty() {
            tracing::info!("[relay] 服务端授权未配置，等待重试");
            if !sleep_with_stop(&stop_flag, backoff_secs).await {
                break;
            }
            backoff_secs = (backoff_secs * 2).min(60);
            continue;
        }

        let device_name = {
            let inner = inner_arc.lock().await;
            if inner.device_name.is_empty() {
                format!("person-ai-desktop-{}", &client_id[..client_id.len().min(8)])
            } else {
                inner.device_name.clone()
            }
        };

        // 2. 建立 WebSocket 连接
        let context = AuthorizedClientContext::new()
            .with_token(&token)
            .with_client_id(&client_id);

        let client = match crab_serverapi::relay::RelayClient::new(&server_url) {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!("[relay] 创建客户端失败: {e}");
                if !sleep_with_stop(&stop_flag, backoff_secs).await {
                    break;
                }
                backoff_secs = (backoff_secs * 2).min(60);
                continue;
            }
        };

        let ws_stream = match client.connect(&context).await {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!("[relay] 连接失败: {e}");
                if !sleep_with_stop(&stop_flag, backoff_secs).await {
                    break;
                }
                backoff_secs = (backoff_secs * 2).min(60);
                continue;
            }
        };

        tracing::info!("[relay] 连接已建立");
        {
            let mut inner = inner_arc.lock().await;
            inner.connected = true;
        }
        let _ = app.emit("relay-status-changed", ());

        backoff_secs = 1;

        // 3. 拆分读写流 + 创建出站通道
        let (sink, stream) = relay::split_stream(ws_stream);
        let (tx, rx) = mpsc::channel::<String>(256);
        {
            let mut inner = inner_arc.lock().await;
            inner.outbound_tx = Some(tx.clone());
        }

        // 4. 发送 register
        let agents = run_data
            .ai_agent_mapper
            .select_all()
            .await
            .unwrap_or_default();
        let agent_pairs: Vec<(String, String)> = agents
            .iter()
            .map(|a: &AiAgentPo| (a.id.clone(), a.name.clone()))
            .collect();
        let register_json = relay::build_register(&device_name, &agent_pairs);
        let _ = tx.send(register_json).await;

        // 5. 写入器任务
        let writer_stop = stop_flag.clone();
        let writer_handle = tokio::spawn(async move {
            relay::run_writer(sink, rx, writer_stop).await;
        });

        // 6. 心跳：每 30s 发 ping，pong 超时 90s 主动断开
        let last_pong_at = Arc::new(AtomicU64::new(current_millis()));
        let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel::<()>();
        let heartbeat_handle = {
            let tx = tx.clone();
            let stop_flag = stop_flag.clone();
            let last_pong_at = last_pong_at.clone();
            tokio::spawn(async move {
                let mut interval = tokio::time::interval(Duration::from_secs(30));
                interval.tick().await;
                loop {
                    interval.tick().await;
                    if stop_flag.load(Ordering::Relaxed) {
                        break;
                    }
                    if tx.send(relay::build_ping()).await.is_err() {
                        break;
                    }
                    let now = current_millis();
                    let last = last_pong_at.load(Ordering::Relaxed);
                    if now > last && now - last > 90_000 {
                        tracing::warn!("[relay] pong 超时，主动断开");
                        let _ = cancel_tx.send(());
                        break;
                    }
                }
            })
        };

        // 7. 读取器：监听并分发（心跳超时则主动关闭）
        let listener = RelayRuntimeListener {
            app: app.clone(),
            run_data: run_data.clone(),
            inner: inner_arc.clone(),
            tx: tx.clone(),
            last_pong_at: last_pong_at.clone(),
        };
        tokio::select! {
            _ = crab_serverapi::relay::relay_listen(stream, &listener) => {}
            _ = cancel_rx => {
                tracing::info!("[relay] 心跳超时，主动关闭连接");
            }
        }

        // 8. 连接断开 -- 清理
        heartbeat_handle.abort();
        writer_handle.abort();
        {
            let mut inner = inner_arc.lock().await;
            inner.connected = false;
            inner.outbound_tx = None;
        }
        let _ = app.emit("relay-status-changed", ());

        tracing::info!("[relay] 连接已断开，准备重连");
        if !sleep_with_stop(&stop_flag, backoff_secs).await {
            break;
        }
        backoff_secs = (backoff_secs * 2).min(60);
    }

    // 最终清理
    {
        let mut inner = inner_arc.lock().await;
        inner.connected = false;
        inner.outbound_tx = None;
        inner.run_handle = None;
    }
    let _ = app.emit("relay-status-changed", ());
}

/// 当前 Unix 毫秒时间戳
fn current_millis() -> u64 {
    chrono::Utc::now().timestamp_millis() as u64
}

/// 带停止标志的 sleep，返回 false 表示应退出循环
async fn sleep_with_stop(stop_flag: &Arc<AtomicBool>, secs: u64) -> bool {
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

// ─── 监听器实现 ────────────────────────────────────────────

struct RelayRuntimeListener {
    app: tauri::AppHandle,
    run_data: AgentRunData,
    inner: Arc<Mutex<RelayInner>>,
    tx: mpsc::Sender<String>,
    last_pong_at: Arc<AtomicU64>,
}

#[async_trait]
impl RelayListener for RelayRuntimeListener {
    async fn on_quest_new(&self, msg: QuestNewMessage) {
        let tx = self.tx.clone();
        let app = self.app.clone();
        let run_data = self.run_data.clone();
        let inner = self.inner.clone();

        tokio::spawn(async move {
            handle_quest_new(app, run_data, inner, tx, msg).await;
        });
    }

    async fn on_tool_confirm(&self, msg: ToolConfirmMessage) {
        let quest_id = msg.quest_id.clone();
        let tool_call_id = msg.tool_call_id.clone();
        let confirmed = msg.confirmed;

        // 从注册表获取运行中的 ChatAgent（有状态路径）
        let agent = self.run_data.chat_agent_registry.get(&quest_id).await;
        if let Some(agent) = agent {
            agent
                .resolve_pending_permission_tool_call(&tool_call_id, confirmed)
                .await;
            let registry = self.run_data.chat_agent_registry.clone();
            let inner_clone = self.inner.clone();
            tokio::spawn(async move {
                let result = agent.resume().await;
                tracing::info!(
                    "[relay] tool_confirm 恢复完成 quest_id={}, result_len={}",
                    quest_id,
                    result.len()
                );
                if let Some(a) = registry.get(&quest_id).await {
                    if !a.is_awaiting_user_input() {
                        registry.unregister(&quest_id).await;
                        let mut inner = inner_clone.lock().await;
                        inner.quest_meta.remove(&quest_id);
                    }
                }
            });
        } else {
            tracing::warn!(
                "[relay] tool_confirm 未找到运行中的智能体 quest_id={}",
                quest_id
            );
        }
    }

    async fn on_ask_user_answer(&self, msg: AskUserAnswerMessage) {
        let app = self.app.clone();
        let tx = self.tx.clone();
        let run_data = self.run_data.clone();
        let inner = self.inner.clone();

        tokio::spawn(async move {
            handle_ask_user_answer(app, run_data, inner, tx, msg).await;
        });
    }

    async fn on_quest_messages(&self, msg: QuestMessagesMessage) {
        let tx = self.tx.clone();
        let run_data = self.run_data.clone();
        let quest_id = msg.quest_id.clone();
        let req_id = msg.req_id.clone();
        let limit = msg.limit.unwrap_or(20) as usize;
        let page = msg.page.unwrap_or(1) as usize;
        let before = msg.before;

        tokio::spawn(async move {
            let messages = load_quest_chat_messages(&run_data, &quest_id, page, limit, before).await;
            let has_more = messages.len() > limit;
            let items: Vec<QuestMessageItem> = messages
                .into_iter()
                .take(limit)
                .collect();
            let result = relay::build_quest_messages_result(&req_id, &quest_id, &items, has_more);
            let _ = tx.send(result).await;
        });
    }

    async fn on_chat_send(&self, msg: ChatSendMessage) {
        let tx = self.tx.clone();
        let app = self.app.clone();
        let run_data = self.run_data.clone();
        let inner = self.inner.clone();

        tokio::spawn(async move {
            handle_chat_send(app, run_data, inner, tx, msg).await;
        });
    }

    async fn on_quest_cancel(&self, quest_id: String) {
        tracing::info!("[relay] 取消任务 quest_id={}", quest_id);

        // 设置停止标志
        {
            let flags = self.run_data.chat_stop_flags.lock().await;
            if let Some(flag) = flags.get(&quest_id) {
                flag.store(true, Ordering::Relaxed);
            }
        }
        // 通过注册表停止 ReAct 循环
        self.run_data.chat_agent_registry.stop_agent(&quest_id).await;
        crab_chatagent::stop_all_sub_agents();

        // 清理元数据 + 发送 quest.done
        {
            let mut inner = self.inner.lock().await;
            inner.quest_meta.remove(&quest_id);
        }
        let done = relay::build_quest_done(&quest_id, "cancelled", None);
        let _ = self.tx.send(done).await;
    }

    async fn on_workspaces_list(&self, msg: WorkspacesListMessage) {
        let workspaces = match &msg.agent_id {
            Some(aid) if !aid.is_empty() => {
                self.run_data
                    .workspace_info_mapper
                    .select_by_agent_id(aid)
                    .await
            }
            _ => self.run_data.workspace_info_mapper.select_all().await,
        }
        .unwrap_or_default();

        // 查询智能体名称映射
        let agents = self
            .run_data
            .ai_agent_mapper
            .select_all()
            .await
            .unwrap_or_default();
        let agent_name_map: std::collections::HashMap<String, String> = agents
            .iter()
            .map(|a| (a.id.clone(), a.name.clone()))
            .collect();

        let summaries: Vec<WorkspaceSummary> = workspaces
            .iter()
            .map(|w| WorkspaceSummary {
                workspace_id: w.id.clone(),
                name: w.name.clone(),
                agent_id: w.agent_id.clone(),
                agent_name: agent_name_map.get(&w.agent_id).cloned().unwrap_or_default(),
            })
            .collect();
        let result = relay::build_workspaces_list_result(&msg.req_id, &summaries);
        let _ = self.tx.send(result).await;
    }

    async fn on_quests_list(&self, msg: QuestsListMessage) {
        let quests = match &msg.workspace_id {
            Some(ws) if !ws.is_empty() => {
                self.run_data
                    .quest_info_mapper
                    .select_by_workspace_id(ws)
                    .await
            }
            _ => self.run_data.quest_info_mapper.select_all().await,
        }
        .unwrap_or_default();

        let limit = msg.limit.unwrap_or(20) as usize;
        let registry = self.run_data.chat_agent_registry.clone();

        let mut summaries: Vec<QuestSummary> = Vec::new();
        for q in quests.into_iter().take(limit) {
            let status = if registry.is_running(&q.id).await {
                "running"
            } else {
                "finished"
            };
            summaries.push(QuestSummary {
                quest_id: q.id,
                title: q.name,
                status: status.to_string(),
                workspace_id: q.workspace_id.clone(),
                created_at: q.create_time.clone(),
                updated_at: q.create_time,
            });
        }

        let result = relay::build_quests_list_result(&msg.req_id, &summaries);
        let _ = self.tx.send(result).await;
    }

    async fn on_pong(&self) {
        self.last_pong_at.store(current_millis(), Ordering::Relaxed);
    }

    async fn on_closed(&self, code: u16, reason: String) {
        tracing::info!("[relay] 连接关闭 code={}, reason={}", code, reason);
    }

    async fn on_failure(&self, error: String) {
        tracing::warn!("[relay] 连接异常: {}", error);
    }
}

// ─── 任务执行 ──────────────────────────────────────────────

/// 处理 quest.new：构建智能体并运行，AGUI 事件上行
async fn handle_quest_new(
    app: tauri::AppHandle,
    run_data: AgentRunData,
    inner: Arc<Mutex<RelayInner>>,
    tx: mpsc::Sender<String>,
    msg: QuestNewMessage,
) {
    let quest_id = msg.quest_id.clone();
    let agent_id = msg.agent_id.clone();
    let content = msg.content.clone();

    tracing::info!(
        "[relay] 收到任务 quest_id={}, agent_id={}, content_len={}",
        quest_id,
        agent_id,
        content.len()
    );

    // 并发检查 + stop_flag 占位
    let stop_flag = Arc::new(AtomicBool::new(false));
    {
        let mut flags = run_data.chat_stop_flags.lock().await;
        if flags.contains_key(&quest_id)
            || run_data
                .chat_agent_registry
                .is_running(&quest_id)
                .await
        {
            let _ = tx
                .send(relay::build_quest_done(
                    &quest_id,
                    "error",
                    Some("智能体正在运行中"),
                ))
                .await;
            return;
        }
        flags.insert(quest_id.clone(), stop_flag);
    }

    // 解析 workspace_id：传入 > 智能体首个工作空间
    let workspace_id = if let Some(ws) = &msg.workspace_id {
        if !ws.is_empty() {
            ws.clone()
        } else {
            resolve_default_workspace(&run_data, &agent_id).await
        }
    } else {
        resolve_default_workspace(&run_data, &agent_id).await
    };

    if workspace_id.is_empty() {
        let _ = tx
            .send(relay::build_quest_done(
                &quest_id,
                "error",
                Some("智能体没有关联的工作空间"),
            ))
            .await;
        run_data.chat_stop_flags.lock().await.remove(&quest_id);
        return;
    }

    // 确保 quest_info 记录存在（手机端发起的任务也要在本地留痕）
    ensure_quest_record(&run_data, &quest_id, &workspace_id, &content).await;

    let req = ChatRequest {
        agent_id: agent_id.clone(),
        content: content.clone(),
        files: None,
        workspace_id: workspace_id.clone(),
        quest_id: quest_id.clone(),
        workspace_path: None,
    };

    // 构建 AGUI 事件处理器：emit 到前端 + 上行为 chat.event
    let tx_for_events = tx.clone();
    let quest_id_for_events = quest_id.clone();
    let inner_for_events = inner.clone();
    let app_for_handler = app.clone();
    let agui_handler: AguiEventHandler = Arc::new(move |event: AguiEvent| {
        let _ = app_for_handler.emit("agui-event", &event);

        // 计算自增 seq
        let seq = {
            let mut guard = match inner_for_events.try_lock() {
                Ok(g) => g,
                Err(_) => {
                    tracing::warn!("[relay] 获取锁失败，跳过事件上行");
                    return;
                }
            };
            let meta = guard.quest_meta.entry(quest_id_for_events.clone()).or_insert(QuestMeta {
                agent_id: String::new(),
                conversation_id: String::new(),
                seq: 0,
            });
            meta.seq += 1;
            meta.seq
        };

        let event_json = match serde_json::to_value(&event) {
            Ok(v) => v,
            Err(_) => return,
        };
        let msg = relay::build_chat_event(&quest_id_for_events, seq, &event_json);
        let _ = tx_for_events.try_send(msg);

        // 终态事件 -> quest.done
        match &event {
            AguiEvent::RunFinished { .. } => {
                let done = relay::build_quest_done(&quest_id_for_events, "finished", None);
                let _ = tx_for_events.try_send(done);
            }
            AguiEvent::RunError { message, .. } => {
                let done = relay::build_quest_done(
                    &quest_id_for_events,
                    "error",
                    Some(message),
                );
                let _ = tx_for_events.try_send(done);
            }
            _ => {}
        }
    });

    // 构建智能体
    let (chat_agent, runtime, conversation_id) = match build_chat_agent_only(
        app.clone(),
        &run_data,
        &req,
        None,
        None,
        Some(agui_handler),
        None,
    )
    .await
    {
        Ok(v) => v,
        Err(e) => {
            tracing::error!("[relay] 构建智能体失败: {e}");
            let _ = tx
                .send(relay::build_quest_done(&quest_id, "error", Some(&e)))
                .await;
            run_data.chat_stop_flags.lock().await.remove(&quest_id);
            return;
        }
    };

    // 记录元数据
    {
        let mut guard = inner.lock().await;
        guard.quest_meta.insert(
            quest_id.clone(),
            QuestMeta {
                agent_id: agent_id.clone(),
                conversation_id: conversation_id.clone(),
                seq: 0,
            },
        );
    }

    // 首次启动初始化
    let embedding_model =
        crate::commands::agent_init::build_embedding_model(&run_data.system_config_mapper)
            .await;
    let init_ctx = AgentInitContext {
        agent_id: agent_id.clone(),
        ai_agent_config_mapper: run_data.ai_agent_config_mapper.clone(),
        app_metadata_mapper: run_data.app_metadata_mapper.clone(),
        kg_entities_mapper: run_data.kg_entities_mapper.clone(),
        kg_entity_content_mapper: run_data.kg_entity_content_mapper.clone(),
        kg_relations_mapper: run_data.kg_relations_mapper.clone(),
        skill_mapper: run_data.skill_mapper.clone(),
        skill_resource_mapper: run_data.skill_resource_mapper.clone(),
        data_dir: run_data.data_dir.clone(),
        resource_dir: run_data.resource_dir.clone(),
    };
    agent_init::initialize_agent(&init_ctx, embedding_model.as_ref()).await;

    // 注册到 ChatAgentRegistry
    run_data.chat_agent_registry.register(
        quest_id.clone(),
        crate::config::chat_agent_registry::ChatAgentHolder {
            agent: chat_agent.clone(),
            agent_id: agent_id.clone(),
            conversation_id: conversation_id.clone(),
        },
    ).await;

    tracing::info!(
        "[relay] 开始运行智能体 agent_id={}, conversation_id={}",
        agent_id,
        conversation_id
    );

    // 运行 ReAct 循环
    let _result = runtime
        .run_agent(&chat_agent, &conversation_id, &content, vec![])
        .await;

    tracing::info!("[relay] 智能体运行完成 quest_id={}", quest_id);

    // 清理
    {
        let mut flags = run_data.chat_stop_flags.lock().await;
        flags.remove(&quest_id);
    }
    if let Some(a) = run_data.chat_agent_registry.get(&quest_id).await {
        if !a.is_awaiting_user_input() {
            run_data.chat_agent_registry.unregister(&quest_id).await;
            inner.lock().await.quest_meta.remove(&quest_id);
        }
    } else {
        run_data.chat_agent_registry.unregister(&quest_id).await;
        inner.lock().await.quest_meta.remove(&quest_id);
    }
}

/// 处理移动端 chat.send：新对话或续接已有 quest 发送消息
async fn handle_chat_send(
    app: tauri::AppHandle,
    run_data: AgentRunData,
    inner: Arc<Mutex<RelayInner>>,
    tx: mpsc::Sender<String>,
    msg: ChatSendMessage,
) {
    // quest_id 存在则续接，否则新建
    let is_new_quest;
    let quest_id = match msg.quest_id {
        Some(id) if !id.is_empty() => {
            is_new_quest = false;
            id
        }
        _ => {
            is_new_quest = true;
            uuid::Uuid::new_v4().to_string().replace('-', "")
        }
    };
    let agent_id = msg.agent_id.clone();
    let content = msg.content.clone();

    tracing::info!(
        "[relay] 收到 chat.send quest_id={}, agent_id={}, content_len={}",
        quest_id,
        agent_id,
        content.len()
    );

    // 立即回复 chat.send.result，使移动端创建/更新 quest 并显示用户消息
    let _ = tx
        .send(relay::build_chat_send_result(&msg.client_msg_id, &quest_id))
        .await;

    // 并发检查 + stop_flag 占位
    let stop_flag = Arc::new(AtomicBool::new(false));
    {
        let mut flags = run_data.chat_stop_flags.lock().await;
        if flags.contains_key(&quest_id)
            || run_data
                .chat_agent_registry
                .is_running(&quest_id)
                .await
        {
            let _ = tx
                .send(relay::build_quest_done(
                    &quest_id,
                    "error",
                    Some("智能体正在运行中"),
                ))
                .await;
            return;
        }
        flags.insert(quest_id.clone(), stop_flag);
    }

    // 解析 workspace_id：新对话从 agent 查询，续接从 quest_info 查询
    let workspace_id = if is_new_quest {
        if let Some(ws) = &msg.workspace_id {
            if !ws.is_empty() {
                ws.clone()
            } else {
                resolve_default_workspace(&run_data, &agent_id).await
            }
        } else {
            resolve_default_workspace(&run_data, &agent_id).await
        }
    } else if let Some(ws) = &msg.workspace_id {
        if !ws.is_empty() {
            ws.clone()
        } else {
            resolve_quest_workspace(&run_data, &quest_id).await
        }
    } else {
        resolve_quest_workspace(&run_data, &quest_id).await
    };

    if workspace_id.is_empty() {
        let _ = tx
            .send(relay::build_quest_done(
                &quest_id,
                "error",
                Some("无法找到任务关联的工作空间"),
            ))
            .await;
        run_data.chat_stop_flags.lock().await.remove(&quest_id);
        return;
    }

    // 新对话时确保 quest_info 记录存在
    if is_new_quest {
        ensure_quest_record(&run_data, &quest_id, &workspace_id, &content).await;
    }

    let req = ChatRequest {
        agent_id: agent_id.clone(),
        content: content.clone(),
        files: None,
        workspace_id: workspace_id.clone(),
        quest_id: quest_id.clone(),
        workspace_path: None,
    };

    // 构建 AGUI 事件处理器：emit 到前端 + 上行为 chat.event
    let tx_for_events = tx.clone();
    let quest_id_for_events = quest_id.clone();
    let inner_for_events = inner.clone();
    let app_for_handler = app.clone();
    let agui_handler: AguiEventHandler = Arc::new(move |event: AguiEvent| {
        let _ = app_for_handler.emit("agui-event", &event);

        let seq = {
            let mut guard = match inner_for_events.try_lock() {
                Ok(g) => g,
                Err(_) => {
                    tracing::warn!("[relay] 获取锁失败，跳过事件上行");
                    return;
                }
            };
            let meta = guard.quest_meta.entry(quest_id_for_events.clone()).or_insert(QuestMeta {
                agent_id: String::new(),
                conversation_id: String::new(),
                seq: 0,
            });
            meta.seq += 1;
            meta.seq
        };

        let event_json = match serde_json::to_value(&event) {
            Ok(v) => v,
            Err(_) => return,
        };
        let msg = relay::build_chat_event(&quest_id_for_events, seq, &event_json);
        let _ = tx_for_events.try_send(msg);

        match &event {
            AguiEvent::RunFinished { .. } => {
                let done = relay::build_quest_done(&quest_id_for_events, "finished", None);
                let _ = tx_for_events.try_send(done);
            }
            AguiEvent::RunError { message, .. } => {
                let done = relay::build_quest_done(
                    &quest_id_for_events,
                    "error",
                    Some(message),
                );
                let _ = tx_for_events.try_send(done);
            }
            _ => {}
        }
    });

    // 构建智能体
    let (chat_agent, runtime, conversation_id) = match build_chat_agent_only(
        app.clone(),
        &run_data,
        &req,
        None,
        None,
        Some(agui_handler),
        None,
    )
    .await
    {
        Ok(v) => v,
        Err(e) => {
            tracing::error!("[relay] chat.send 构建智能体失败: {e}");
            let _ = tx
                .send(relay::build_quest_done(&quest_id, "error", Some(&e)))
                .await;
            run_data.chat_stop_flags.lock().await.remove(&quest_id);
            return;
        }
    };

    // 记录元数据
    {
        let mut guard = inner.lock().await;
        guard.quest_meta.insert(
            quest_id.clone(),
            QuestMeta {
                agent_id: agent_id.clone(),
                conversation_id: conversation_id.clone(),
                seq: 0,
            },
        );
    }

    // 初始化
    let embedding_model =
        crate::commands::agent_init::build_embedding_model(&run_data.system_config_mapper)
            .await;
    let init_ctx = AgentInitContext {
        agent_id: agent_id.clone(),
        ai_agent_config_mapper: run_data.ai_agent_config_mapper.clone(),
        app_metadata_mapper: run_data.app_metadata_mapper.clone(),
        kg_entities_mapper: run_data.kg_entities_mapper.clone(),
        kg_entity_content_mapper: run_data.kg_entity_content_mapper.clone(),
        kg_relations_mapper: run_data.kg_relations_mapper.clone(),
        skill_mapper: run_data.skill_mapper.clone(),
        skill_resource_mapper: run_data.skill_resource_mapper.clone(),
        data_dir: run_data.data_dir.clone(),
        resource_dir: run_data.resource_dir.clone(),
    };
    agent_init::initialize_agent(&init_ctx, embedding_model.as_ref()).await;

    // 注册到 ChatAgentRegistry
    run_data.chat_agent_registry.register(
        quest_id.clone(),
        crate::config::chat_agent_registry::ChatAgentHolder {
            agent: chat_agent.clone(),
            agent_id: agent_id.clone(),
            conversation_id: conversation_id.clone(),
        },
    ).await;

    tracing::info!(
        "[relay] chat.send 开始运行智能体 agent_id={}, conversation_id={}",
        agent_id,
        conversation_id
    );

    // 运行 ReAct 循环
    let _result = runtime
        .run_agent(&chat_agent, &conversation_id, &content, vec![])
        .await;

    tracing::info!("[relay] chat.send 智能体运行完成 quest_id={}", quest_id);

    // 清理
    {
        let mut flags = run_data.chat_stop_flags.lock().await;
        flags.remove(&quest_id);
    }
    if let Some(a) = run_data.chat_agent_registry.get(&quest_id).await {
        if !a.is_awaiting_user_input() {
            run_data.chat_agent_registry.unregister(&quest_id).await;
            inner.lock().await.quest_meta.remove(&quest_id);
        }
    } else {
        run_data.chat_agent_registry.unregister(&quest_id).await;
        inner.lock().await.quest_meta.remove(&quest_id);
    }
}

/// 处理 chat.askUser.answer：从 short_term_memory 重建上下文，追加用户答案，继续执行
async fn handle_ask_user_answer(
    app: tauri::AppHandle,
    run_data: AgentRunData,
    inner: Arc<Mutex<RelayInner>>,
    tx: mpsc::Sender<String>,
    msg: AskUserAnswerMessage,
) {
    let quest_id = msg.quest_id.clone();
    let agent_id = msg.agent_id.clone();

    // 从 quest_meta 获取 conversation_id
    let conversation_id = {
        let inner_guard = inner.lock().await;
        inner_guard.quest_meta.get(&quest_id).map(|m| m.conversation_id.clone())
    };
    let conversation_id = match conversation_id {
        Some(id) if !id.is_empty() => id,
        _ => {
            tracing::error!("[relay] askUser 未找到 quest 元数据 quest_id={}", quest_id);
            let _ = tx.send(relay::build_quest_done(
                &quest_id, "error", Some("任务上下文未找到"),
            )).await;
            return;
        }
    };

    tracing::info!(
        "[relay] askUser 回答 quest_id={}, agent_id={}, conversation_id={}, answers={}",
        quest_id, agent_id, conversation_id, msg.answers.len()
    );

    // 并发检查 + stop_flag 占位
    let stop_flag = Arc::new(AtomicBool::new(false));
    {
        let mut flags = run_data.chat_stop_flags.lock().await;
        if flags.contains_key(&quest_id) {
            let _ = tx.send(relay::build_quest_done(
                &quest_id, "error", Some("智能体正在运行中"),
            )).await;
            return;
        }
        if let Some(agent) = run_data.chat_agent_registry.get(&quest_id).await {
            if !agent.is_awaiting_user_input() {
                let _ = tx.send(relay::build_quest_done(
                    &quest_id, "error", Some("智能体正在运行中"),
                )).await;
                return;
            }
        }
        flags.insert(quest_id.clone(), stop_flag);
    }

    // 从 short_term_memory 加载对话上下文
    let records = match run_data
        .short_term_memory_mapper
        .select_by_conversation_id(&agent_id, &conversation_id)
        .await
    {
        Ok(r) => r,
        Err(e) => {
            tracing::error!("[relay] askUser 加载上下文失败: {e}");
            run_data.chat_stop_flags.lock().await.remove(&quest_id);
            let _ = tx.send(relay::build_quest_done(
                &quest_id, "error", Some("对话上下文加载失败"),
            )).await;
            return;
        }
    };
    if records.is_empty() {
        run_data.chat_stop_flags.lock().await.remove(&quest_id);
        let _ = tx.send(relay::build_quest_done(
            &quest_id, "error", Some("对话上下文丢失"),
        )).await;
        return;
    }

    let max_seq = records.iter().map(|r| r.sequence_no).max().unwrap_or(0);
    let mut messages = message_convert::convert_to_ai_messages(records);

    // 获取 workspace_id
    let workspace_id = msg.workspace_id.clone().unwrap_or_default();

    // 追加用户答案为 ToolResultMessage + 持久化
    let base_seq = max_seq + 1;
    for (idx, answer) in msg.answers.iter().enumerate() {
        let content_json = serde_json::json!({
            "toolCallId": answer.tool_call_id,
            "toolName": "askUser",
            "result": answer.answer,
        }).to_string();

        let po = crab_storage::ShortTermMemoryPo {
            id: uuid::Uuid::new_v4().to_string(),
            agent_id: agent_id.clone(),
            upload_file_content: None,
            role: "tool".into(),
            content: Some(content_json),
            agent_type: "main".into(),
            conversation_id: Some(conversation_id.clone()),
            parent_conversation_id: None,
            input_token: 0,
            cached_input_token: 0,
            output_token: 0,
            answer_score: None,
            sequence_no: base_seq + idx as i32,
            workspace_id: Some(workspace_id.clone()),
            quest_id: Some(quest_id.clone()),
            create_time: Some(chrono::Utc::now().to_rfc3339()),
        };
        if let Err(e) = run_data.short_term_memory_mapper.insert(&po).await {
            tracing::warn!("[relay] askUser 持久化答案失败: {e}");
        }

        // 持久化 ASK_USER_ANSWERED 事件
        let answered_event = crab_chatagent::AguiEvent::Custom {
            conversation_id: conversation_id.clone(),
            agent_id: "main".to_string(),
            timestamp: chrono::Utc::now(),
            name: "ASK_USER_ANSWERED".to_string(),
            value: serde_json::json!({
                "toolCallId": answer.tool_call_id,
                "answer": answer.answer,
            }),
        };
        let event_po = crab_storage::EventRecordPo {
            id: uuid::Uuid::new_v4().to_string(),
            agent_id: agent_id.clone(),
            event_type: "CUSTOM".to_string(),
            agent_type: "main".into(),
            conversation_id: Some(conversation_id.clone()),
            agent_phase: None,
            visibility: None,
            payload: serde_json::to_string(&answered_event).ok(),
            sequence_no: (base_seq + idx as i32) as i64,
            workspace_id: Some(workspace_id.clone()),
            quest_id: Some(quest_id.clone()),
            create_time: Some(chrono::Utc::now().to_rfc3339()),
        };
        if let Err(e) = run_data.event_record_mapper.insert(&event_po).await {
            tracing::warn!("[relay] askUser 持久化已回答事件失败: {e}");
        }

        messages.push(crab_chatmodel::AiMessage::ToolResult(
            crab_chatmodel::entity::ToolResultMessage {
                role: "tool".into(),
                name: Some("askUser".into()),
                tool_call_id: answer.tool_call_id.clone(),
                content: answer.answer.clone(),
            },
        ));
    }

    // 重建 ChatContextManager
    let context_manager = crab_chatmodel::ChatContextManager::from_messages_with_conversation(
        messages,
        &conversation_id,
    );

    let req = ChatRequest {
        agent_id: agent_id.clone(),
        content: String::new(),
        files: None,
        workspace_id: workspace_id.clone(),
        quest_id: quest_id.clone(),
        workspace_path: None,
    };

    // 构建 AGUI 事件处理器
    let tx_for_events = tx.clone();
    let quest_id_for_events = quest_id.clone();
    let inner_for_events = inner.clone();
    let agui_handler: AguiEventHandler = Arc::new(move |event: AguiEvent| {
        let seq = {
            let mut guard = match inner_for_events.try_lock() {
                Ok(g) => g,
                Err(_) => return,
            };
            let meta = guard.quest_meta.entry(quest_id_for_events.clone()).or_insert(QuestMeta {
                agent_id: String::new(),
                conversation_id: String::new(),
                seq: 0,
            });
            meta.seq += 1;
            meta.seq
        };

        let event_json = match serde_json::to_value(&event) {
            Ok(v) => v,
            Err(_) => return,
        };
        let msg = relay::build_chat_event(&quest_id_for_events, seq, &event_json);
        let _ = tx_for_events.try_send(msg);

        match &event {
            AguiEvent::RunFinished { .. } => {
                let done = relay::build_quest_done(&quest_id_for_events, "finished", None);
                let _ = tx_for_events.try_send(done);
            }
            AguiEvent::RunError { message, .. } => {
                let done = relay::build_quest_done(&quest_id_for_events, "error", Some(message));
                let _ = tx_for_events.try_send(done);
            }
            _ => {}
        }
    });

    // 构建智能体
    let (chat_agent, _runtime, _cid) = match build_chat_agent_only(
        app,
        &run_data,
        &req,
        Some(context_manager),
        Some(&conversation_id),
        Some(agui_handler),
        None,
    ).await {
        Ok(v) => v,
        Err(e) => {
            tracing::error!("[relay] askUser 重建智能体失败: {e}");
            run_data.chat_stop_flags.lock().await.remove(&quest_id);
            let _ = tx.send(relay::build_quest_done(&quest_id, "error", Some(&e))).await;
            return;
        }
    };

    // 注册到 ChatAgentRegistry
    run_data.chat_agent_registry.register(
        quest_id.clone(),
        crate::config::chat_agent_registry::ChatAgentHolder {
            agent: chat_agent.clone(),
            agent_id: agent_id.clone(),
            conversation_id: conversation_id.clone(),
        },
    ).await;

    tracing::info!(
        "[relay] askUser 恢复执行 agent_id={}, conversation_id={}",
        agent_id, conversation_id
    );

    // 运行 ReAct 循环
    let result = chat_agent.run_with_existing_context(&conversation_id).await;
    tracing::info!(
        "[relay] askUser 恢复完成 quest_id={}, result_len={}",
        quest_id, result.len()
    );

    // 清理
    {
        let mut flags = run_data.chat_stop_flags.lock().await;
        flags.remove(&quest_id);
    }
    if let Some(a) = run_data.chat_agent_registry.get(&quest_id).await {
        if !a.is_awaiting_user_input() {
            run_data.chat_agent_registry.unregister(&quest_id).await;
            inner.lock().await.quest_meta.remove(&quest_id);
        }
    } else {
        run_data.chat_agent_registry.unregister(&quest_id).await;
        inner.lock().await.quest_meta.remove(&quest_id);
    }
}

/// 从 quest_info 查询任务关联的 workspace_id
async fn resolve_quest_workspace(run_data: &AgentRunData, quest_id: &str) -> String {
    run_data
        .quest_info_mapper
        .get_by_id(quest_id)
        .await
        .ok()
        .flatten()
        .map(|q| q.workspace_id)
        .unwrap_or_default()
}

/// 解析智能体的首个工作空间
async fn resolve_default_workspace(run_data: &AgentRunData, agent_id: &str) -> String {
    run_data
        .workspace_info_mapper
        .select_by_agent_id(agent_id)
        .await
        .ok()
        .and_then(|list| list.into_iter().next())
        .map(|ws| ws.id)
        .unwrap_or_default()
}

/// 确保 quest_info 记录存在（不存在则插入）
async fn ensure_quest_record(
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
async fn load_quest_chat_messages(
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
