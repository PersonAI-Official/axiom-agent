//! 微信 Bot 协议模块
//!
//! 基于 `wx-aibot-rust-sdk` crate 封装，对应 Java `WeixinClientLifecycleClient`。
//!
//! SDK 已内置扫码登录、长轮询、发消息、输入态 API 及本地状态持久化，
//! 本层负责桥接 SDK 事件到 [`ChannelHandler`](crate::ChannelHandler)、
//! 管理输入态心跳、Token 失效处理与 QR 图片多格式解析。

pub mod client;
pub mod qr_decode;
pub mod qr_login;
pub mod typing;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::RwLock;

use crate::{ChannelError, ChannelHandler, ChannelInterface, Result, UnifiedMessage};
use crab_storage::ChannelMapper;

pub use client::{WechatClientWrapper, WeixinConfig};
pub use typing::OutboundContext;

/// 微信渠道
pub struct WeixinChannel {
    agent_id: String,
    client: Arc<RwLock<WechatClientWrapper>>,
    config: WeixinConfig,
    stop_flag: Arc<AtomicBool>,
    #[allow(dead_code)]
    db: Arc<crab_storage::DbPool>,
    last_outbound: Arc<RwLock<Option<OutboundContext>>>,
}

impl WeixinChannel {
    pub fn new(agent_id: String, config: WeixinConfig, db: Arc<crab_storage::DbPool>) -> Self {
        let wrapper = WechatClientWrapper::new(config.clone());
        Self {
            agent_id,
            client: Arc::new(RwLock::new(wrapper)),
            config,
            stop_flag: Arc::new(AtomicBool::new(false)),
            db,
            last_outbound: Arc::new(RwLock::new(None)),
        }
    }

    pub fn client(&self) -> Arc<RwLock<WechatClientWrapper>> {
        self.client.clone()
    }

    pub fn config(&self) -> &WeixinConfig {
        &self.config
    }

    pub fn agent_id(&self) -> &str {
        &self.agent_id
    }

    #[allow(dead_code)]
    async fn clear_auth_in_db(&self) {
        let mapper = crab_storage::ChannelMapperImpl::new(self.db.clone());
        match mapper
            .select_by_type("weixin")
            .await
        {
            Ok(Some(_po)) => {
                tracing::info!("已清空微信渠道鉴权信息: agent_id={}", self.agent_id);
            }
            Ok(None) => {}
            Err(e) => {
                tracing::error!("清空微信鉴权信息失败: {e}");
            }
        }
    }
}

#[async_trait::async_trait]
impl ChannelInterface for WeixinChannel {
    fn channel_name(&self) -> &str {
        "weixin"
    }

    async fn is_available(&self) -> bool {
        self.client.read().await.is_available().await
    }

    async fn refresh(&self) -> Result<()> {
        self.stop_flag.store(true, Ordering::Relaxed);
        tokio::time::sleep(Duration::from_millis(100)).await;
        self.stop_flag.store(false, Ordering::Relaxed);

        if self.config.bot_token.is_some() {
            let mut client = self.client.write().await;
            client.reinit(&self.config)?;
        }
        Ok(())
    }

    async fn send_msg(&self, _agent_id: &str, content: &str) -> Result<()> {
        let client = self.client.read().await;
        let outbound = self.last_outbound.read().await;
        let user_id = outbound
            .as_ref()
            .ok_or(ChannelError::NoContext)?
            .user_id
            .as_str();
        client.send_text_message(user_id, content, None).await
    }

    async fn start(&self, handler: Arc<dyn ChannelHandler>) -> Result<()> {
        self.stop_flag.store(false, Ordering::Relaxed);

        {
            let client = self.client.read().await;
            if !client.is_available().await {
                if self.config.bot_token.is_some() {
                    drop(client);
                    let mut client = self.client.write().await;
                    client.reinit(&self.config)?;
                } else {
                    return Err(ChannelError::NotLoggedIn(
                        "微信未登录，请先扫码登录".into(),
                    ));
                }
            }
        }

        let client = self.client.clone();
        let stop = self.stop_flag.clone();
        let last_outbound = self.last_outbound.clone();
        let agent_id = self.agent_id.clone();

        tokio::spawn(async move {
            tracing::info!("微信长轮询启动: agent_id={}", agent_id);
            loop {
                if stop.load(Ordering::Relaxed) {
                    break;
                }

                let messages = {
                    let c = client.read().await;
                    match c.get_updates().await {
                        Ok(msgs) => msgs,
                        Err(e) => {
                            let err_str = format!("{e}");
                            if Self::is_auth_error_from_str(&err_str) {
                                let mut c = client.write().await;
                                c.clear_auth_state();
                                tracing::error!(
                                    "微信 Token 失效，已清空登录态: agent_id={}",
                                    agent_id
                                );
                                break;
                            }
                            tracing::error!("微信长轮询错误: {e}");
                            tokio::time::sleep(Duration::from_secs(5)).await;
                            continue;
                        }
                    }
                };

                for msg in messages {
                    let content = WechatClientWrapper::extract_text_content(&msg);
                    if content.is_empty() {
                        continue;
                    }

                    let from_user_id = msg.from_user_id.clone().unwrap_or_default();
                    let message_id = msg.message_id.map(|id| id.to_string()).unwrap_or_default();

                    *last_outbound.write().await = Some(OutboundContext {
                        user_id: from_user_id.clone(),
                    });

                    let unified = UnifiedMessage {
                        channel_name: "weixin".into(),
                        agent_id: agent_id.clone(),
                        content: content.clone(),
                        sender_id: from_user_id.clone(),
                        msg_id: format!("weixin-{message_id}"),
                        files: vec![],
                    };

                    // 启动输入态
                    let typing_ticket = {
                        let c = client.read().await;
                        c.get_config(&from_user_id, msg.context_token.as_deref())
                            .await
                            .ok()
                            .and_then(|resp| resp.typing_ticket)
                    };

                    let typing_task = if let Some(ref ticket) = typing_ticket {
                        {
                            let c = client.read().await;
                            let _ = c.send_typing(&from_user_id, ticket).await;
                        }

                        let c2 = client.clone();
                        let uid = from_user_id.clone();
                        let ticket2 = ticket.clone();
                        let stop2 = stop.clone();
                        Some(tokio::spawn(async move {
                            let mut interval =
                                tokio::time::interval(Duration::from_secs(4));
                            loop {
                                interval.tick().await;
                                if stop2.load(Ordering::Relaxed) {
                                    break;
                                }
                                let c = c2.read().await;
                                let _ = c.send_typing(&uid, &ticket2).await;
                            }
                        }))
                    } else {
                        None
                    };

                    // 串行发送队列：里程碑进度消息 + 最终回复
                    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
                    let sender_task = {
                        let client = client.clone();
                        let uid = from_user_id.clone();
                        tokio::spawn(async move {
                            while let Some(text) = rx.recv().await {
                                let c = client.read().await;
                                let _ = c.send_text_message(&uid, &text, None).await;
                            }
                        })
                    };

                    // AGUI 事件 -> 里程碑进度消息（工具调用/子智能体/错误）
                    let milestones = Arc::new(std::sync::Mutex::new(
                        crate::event_format::MilestoneFormatter::new(),
                    ));
                    let sink: crate::ChannelEventSink = {
                        let milestones = milestones.clone();
                        let tx = tx.clone();
                        Arc::new(move |event| {
                            let msg = match milestones.lock() {
                                Ok(mut m) => m.on_event(&event),
                                Err(_) => None,
                            };
                            if let Some(text) = msg {
                                let _ = tx.send(text);
                            }
                        })
                    };

                    // AI 处理并发送回复
                    match handler.handle_message(unified, sink).await {
                        Ok(reply) => {
                            // 最终回复：思考摘要 + 最终答案，超长拆分为多条
                            let mut final_msg = String::new();
                            if let Ok(m) = milestones.lock() {
                                if let Some(summary) = m.thinking_summary(800) {
                                    final_msg.push_str("💭 思考摘要：\n");
                                    final_msg.push_str(&summary);
                                    final_msg.push_str("\n\n");
                                }
                            }
                            final_msg.push_str(if reply.trim().is_empty() {
                                "（无回复）"
                            } else {
                                reply.trim()
                            });
                            for part in crate::event_format::split_message(&final_msg, 1500) {
                                let _ = tx.send(part);
                            }
                        }
                        Err(e) => {
                            tracing::error!("微信消息处理失败: {e}");
                            let _ = tx.send("处理失败，请稍后重试".to_string());
                        }
                    }

                    // 等待队列发送完毕（超时兜底，避免发送任务悬挂）
                    drop(tx);
                    let _ = tokio::time::timeout(Duration::from_secs(15), sender_task).await;

                    // 先终止输入态心跳再发取消，否则心跳会在取消之后继续续期，导致"正在输入"永不消失
                    if let Some(task) = typing_task {
                        task.abort();
                        let _ = task.await;
                    }
                    if let Some(ref ticket) = typing_ticket {
                        let c = client.read().await;
                        let _ = c.send_typing_cancel(&from_user_id, ticket).await;
                    }
                }
            }
            tracing::info!("微信长轮询已停止: agent_id={}", agent_id);
        });

        Ok(())
    }

    async fn stop(&self) -> Result<()> {
        self.stop_flag.store(true, Ordering::Relaxed);
        let mut client = self.client.write().await;
        client.clear_auth_state();
        tracing::info!("微信渠道已停止: agent_id={}", self.agent_id);
        Ok(())
    }
}

impl WeixinChannel {
    fn is_auth_error_from_str(msg: &str) -> bool {
        let msg = msg.to_lowercase();
        msg.contains("401")
            || msg.contains("403")
            || msg.contains("unauthorized")
            || (msg.contains("token")
                && (msg.contains("invalid") || msg.contains("expired")))
    }
}
