//! 企微事件桥接
//!
//! 使用 `wx-aibot-rust-sdk` 的 `FnListener` 注册事件回调，
//! 桥接到 [`ChannelHandler`](crate::ChannelHandler)。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

use wx_aibot_rust_sdk::wecom::{
    generate_req_id, BaseMessage, EventMessage, FnListener, WeComAiBotClient, WsFrame,
};

use crate::{ChannelHandler, UnifiedMessage};

use super::WeComOutboundContext;

// ─── 配置 ────────────────────────────────────────────────────

/// 企微 AI Bot 配置（对应 channel 表 config JSON）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WeComConfig {
    pub bot_id: String,
    pub secret: String,
    pub scene: Option<String>,
    pub plug_version: Option<String>,
    pub ws_url: Option<String>,
    pub welcome_text: Option<String>,
    pub reconnect_interval: Option<u64>,
    pub max_reconnect_attempts: Option<i32>,
    pub heartbeat_interval: Option<u64>,
    pub request_timeout: Option<u64>,
}

// ─── 事件回调构建 ────────────────────────────────────────────

/// 构建 SDK FnListener，注册事件回调桥接到 ChannelHandler
pub fn build_listener(
    client: Arc<WeComAiBotClient>,
    handler: Arc<dyn ChannelHandler>,
    agent_id: String,
    last_context: Arc<RwLock<Option<WeComOutboundContext>>>,
    welcome_text: String,
    stop_flag: Arc<AtomicBool>,
) -> FnListener {
    // 1. 鉴权成功
    let listener = FnListener::new().on_authenticated(|| {
        tracing::info!("企微 Bot 鉴权成功");
    });

    // 2. 进入会话 -> 发送欢迎语
    let client_welcome = client.clone();
    let text = welcome_text;
    let listener = listener.on_enter_chat(move |frame: &WsFrame<EventMessage>| {
        let req_id = frame.req_id().unwrap_or("").to_string();
        let frame_headers = frame.headers.clone();
        let c = client_welcome.clone();
        let text = text.clone();
        tokio::spawn(async move {
            if !req_id.is_empty() {
                let frame_owned: WsFrame<EventMessage> = WsFrame {
                    headers: frame_headers,
                    ..Default::default()
                };
                let _ = c.reply_welcome_text(&frame_owned, &text).await;
            }
        });
    });

    // 3. 文本消息 -> 交给 AI 引擎处理 -> 流式回复
    let client_msg = client.clone();
    let handler = handler.clone();
    let agent_id = agent_id.clone();
    let last_context = last_context.clone();
    let listener = listener.on_text_message(move |frame: &WsFrame<BaseMessage>| {
        if stop_flag.load(Ordering::Relaxed) {
            return;
        }

        let content = frame
            .body
            .as_ref()
            .and_then(|b| b.text.as_ref())
            .and_then(|t| t.content.as_deref())
            .unwrap_or("")
            .to_string();

        let req_id = frame.req_id().unwrap_or("").to_string();
        let chat_id = frame.body.as_ref().and_then(|b| b.chat_id.clone());
        let user_id = frame
            .body
            .as_ref()
            .and_then(|b| b.from.as_ref())
            .and_then(|f| f.userid.clone());
        let msg_id = frame
            .body
            .as_ref()
            .and_then(|b| b.msg_id.clone())
            .unwrap_or_else(|| req_id.clone());

        let frame_clone = frame.clone();
        let c = client_msg.clone();
        let handler = handler.clone();
        let agent_id = agent_id.clone();
        let last_ctx = last_context.clone();

        tokio::spawn(async move {
            *last_ctx.write().await = Some(WeComOutboundContext {
                req_id: req_id.clone(),
                chat_id: chat_id.clone(),
                user_id: user_id.clone(),
            });

            if content.is_empty() {
                let _ = c.reply_simple_text(&frame_clone, "暂不支持空消息").await;
                return;
            }

            let unified = UnifiedMessage {
                channel_name: "wecom".into(),
                agent_id,
                content: content.clone(),
                sender_id: user_id.unwrap_or_default(),
                // 企业微信暂不透传群 ID（后续需要按群拆会话时在这里填）
                group_id: None,
                msg_id,
                files: vec![],
            };

            let stream_id = generate_req_id("stream");
            let _ = c
                .reply_stream(&frame_clone, &stream_id, "正在思考中...", false)
                .await;

            // AGUI 事件渲染器 + 串行刷新通道（节流，只发最新快照）
            let renderer = Arc::new(std::sync::Mutex::new(
                crate::event_format::EventRenderer::new(),
            ));
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
            let flusher = {
                let c = c.clone();
                let frame = frame_clone.clone();
                let stream_id = stream_id.clone();
                tokio::spawn(async move {
                    while let Some(mut content) = rx.recv().await {
                        // 合并丢弃过期快照，只发最新内容
                        while let Ok(newer) = rx.try_recv() {
                            content = newer;
                        }
                        if content.is_empty() {
                            continue;
                        }
                        let _ = c.reply_stream(&frame, &stream_id, &content, false).await;
                        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                    }
                })
            };

            let sink: crate::ChannelEventSink = {
                let renderer = renderer.clone();
                Arc::new(move |event| {
                    let mut r = match renderer.lock() {
                        Ok(r) => r,
                        Err(_) => return,
                    };
                    if r.on_event(&event) {
                        let _ = tx.send(r.content());
                    }
                })
            };

            match handler.handle_message(unified, sink).await {
                Ok(reply) => {
                    flusher.abort();
                    let content = {
                        let r = renderer.lock().map(|r| r.content()).unwrap_or_default();
                        if r.is_empty() { reply } else { r }
                    };
                    let content = if content.is_empty() {
                        "（无回复）".to_string()
                    } else {
                        content
                    };
                    let _ = c
                        .reply_stream(&frame_clone, &stream_id, &content, true)
                        .await;
                }
                Err(e) => {
                    flusher.abort();
                    tracing::error!("企微消息处理失败: {e}");
                    let _ = c
                        .reply_stream(
                            &frame_clone,
                            &stream_id,
                            "处理失败，请稍后重试",
                            true,
                        )
                        .await;
                }
            }
        });
    });

    // 4. 断开连接日志
    let listener = listener.on_disconnected(|reason: &str| {
        tracing::warn!("企微 WebSocket 连接断开: {}，SDK 将自动重连", reason);
    });

    // 5. 异常日志
    let listener = listener.on_error(|err| {
        tracing::error!("企微 WebSocket 异常: {err}");
    });

    listener
}
