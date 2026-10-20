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

pub use client::{channel_enabled, WechatClientWrapper, WeixinConfig};
pub use typing::OutboundContext;

/// 游标失效后「重置游标 + 立即重拉」的最大连续次数，超过则转入长退避
const MAX_CURSOR_RESET_STREAK: u32 = 3;
/// 单次游标失效后的短退避（避免服务端连返 `{"ret":-1}` 时形成热循环）
const CURSOR_RESET_DELAY: Duration = Duration::from_secs(1);
/// 游标连续失效超限后的长退避
const CURSOR_RESET_BACKOFF: Duration = Duration::from_secs(30);

/// 游标连续失效时的处理策略
///
/// 返回 `(是否重置游标, 本轮退避时长)`：前 [`MAX_CURSOR_RESET_STREAK`] 次重置游标并短退避，
/// 之后不再重置（重置已证明无效）只做长退避，保证不会变成无间隔热循环。
fn cursor_reset_backoff(streak: u32) -> (bool, Duration) {
    if streak > MAX_CURSOR_RESET_STREAK {
        (false, CURSOR_RESET_BACKOFF)
    } else {
        (true, CURSOR_RESET_DELAY)
    }
}

/// 微信渠道
pub struct WeixinChannel {
    agent_id: String,
    client: Arc<RwLock<WechatClientWrapper>>,
    config: WeixinConfig,
    stop_flag: Arc<AtomicBool>,
    db: Arc<crab_storage::DbPool>,
    last_outbound: Arc<RwLock<Option<OutboundContext>>>,
    /// 运行期最近一次失败原因（Token 失效、发送被网关拒绝等），供 UI 展示
    runtime_error: Arc<RwLock<Option<String>>>,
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
            runtime_error: Arc::new(RwLock::new(None)),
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

    /// 游标落库：写入 `system_config.weixinConfig`（`getUpdatesBuf`，并同步历史键 `cursor`）
    ///
    /// 游标此前只存在于内存，渠道重建/应用重启后必然从空游标重新拉取，
    /// 停机期间到达的消息会永久丢失（实测空游标即「从当前位置开始」）。
    async fn persist_cursor(db: &Arc<crab_storage::DbPool>, buf: &str) {
        use crab_storage::SystemConfigMapper;

        let key = "weixinConfig";
        let mapper = crab_storage::SystemConfigMapperImpl::new(db.clone());
        let Some(mut po) = mapper.select_by_key(key).await.ok().flatten() else {
            return;
        };
        let mut value: serde_json::Value = po
            .config_value
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_else(|| serde_json::json!({}));
        let Some(obj) = value.as_object_mut() else {
            return;
        };
        if obj.get("getUpdatesBuf").and_then(|v| v.as_str()) == Some(buf) {
            return;
        }
        obj.insert("getUpdatesBuf".into(), buf.into());
        obj.insert("cursor".into(), buf.into());

        po.config_value = Some(value.to_string());
        po.update_time = Some(chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string());
        if let Err(e) = mapper.update(&po).await {
            tracing::error!("微信游标落库失败: {e}");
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
        let ctx = outbound.as_ref().ok_or(ChannelError::NoContext)?;
        // 必须带上入站消息的 context_token/session_id，否则网关返回
        // {"ret":-2,"errmsg":"prepare failed"}（实测）
        client
            .send_text_message_with_session(
                &ctx.user_id,
                content,
                ctx.context_token.as_deref(),
                ctx.session_id.as_deref(),
            )
            .await
    }

    async fn last_error(&self) -> Option<String> {
        self.runtime_error.read().await.clone()
    }

    fn credential_fingerprint(&self) -> Option<String> {
        // 内存内比对用（重新扫码后 bot_token 变化 → 需要重建实例），禁止落日志
        self.config.bot_token.clone()
    }

    async fn start(&self, handler: Arc<dyn ChannelHandler>) -> Result<()> {
        self.stop_flag.store(false, Ordering::Relaxed);
        *self.runtime_error.write().await = None;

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
        let db = self.db.clone();
        let runtime_error = self.runtime_error.clone();

        tokio::spawn(async move {
            tracing::info!("微信长轮询启动: agent_id={}", agent_id);
            // 游标连续失效计数：`CursorInvalid` 分支会 `continue`，若不加计数与退避，
            // 服务端持续返回 {"ret":-1} 时这里会变成无间隔热循环（打满网络与 CPU）
            let mut cursor_reset_streak: u32 = 0;
            loop {
                if stop.load(Ordering::Relaxed) {
                    break;
                }

                let fetched = {
                    let c = client.read().await;
                    c.get_updates().await
                };

                let messages = match fetched {
                    Ok(msgs) => {
                        cursor_reset_streak = 0;
                        msgs
                    }
                    Err(e) => {
                        let err_str = format!("{e}");
                        match e {
                            ChannelError::SessionExpired(_) => {
                                let mut c = client.write().await;
                                c.clear_auth_state();
                                let msg = format!("微信会话已失效（{err_str}），请重新扫码登录");
                                *runtime_error.write().await = Some(msg.clone());
                                tracing::error!("{msg}: agent_id={agent_id}");
                                break;
                            }
                            ChannelError::CursorInvalid(_) => {
                                // 服务端不认识该游标：重置为空游标重新拉取（实测空游标从最新位置开始）
                                cursor_reset_streak += 1;
                                let (reset, delay) = cursor_reset_backoff(cursor_reset_streak);
                                if reset {
                                    client.write().await.reset_cursor().await;
                                    tracing::warn!(
                                        "微信游标失效，已重置游标重拉（第 {cursor_reset_streak} 次）: \
                                         agent_id={agent_id}, {err_str}"
                                    );
                                } else {
                                    tracing::error!(
                                        "微信游标连续失效 {cursor_reset_streak} 次，退避 {}s 后重试: \
                                         agent_id={agent_id}, {err_str}",
                                        delay.as_secs()
                                    );
                                }
                                tokio::time::sleep(delay).await;
                                continue;
                            }
                            _ => {}
                        }
                        if Self::is_auth_error_from_str(&err_str) {
                            let mut c = client.write().await;
                            c.clear_auth_state();
                            let msg = format!("微信 Token 失效，已清空登录态（{err_str}）");
                            *runtime_error.write().await = Some(msg.clone());
                            tracing::error!("{msg}: agent_id={agent_id}");
                            break;
                        }
                        tracing::error!("微信长轮询错误: {e}");
                        tokio::time::sleep(Duration::from_secs(5)).await;
                        continue;
                    }
                };

                // 游标落库：只在真正消费到消息后写，重启/重编译后可续拉，避免漏消息
                if !messages.is_empty() {
                    let cursor = client.read().await.cursor().await;
                    if let Some(buf) = cursor {
                        WeixinChannel::persist_cursor(&db, &buf).await;
                    }
                }

                for msg in messages {
                    let content = WechatClientWrapper::extract_text_content(&msg);
                    if content.is_empty() {
                        continue;
                    }

                    let from_user_id = msg.from_user_id.clone().unwrap_or_default();
                    let message_id = msg.message_id.map(|id| id.to_string()).unwrap_or_default();
                    // 入站凭证：回复必须原样带回 context_token/session_id（见 OutboundContext 说明）
                    let context_token = msg
                        .context_token
                        .clone()
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty());
                    let session_id = msg
                        .session_id
                        .clone()
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty());

                    let outbound = OutboundContext {
                        user_id: from_user_id.clone(),
                        context_token: context_token.clone(),
                        session_id: session_id.clone(),
                    };
                    *last_outbound.write().await = Some(outbound.clone());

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
                        c.get_config(&from_user_id, context_token.as_deref())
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
                        let outbound = outbound.clone();
                        let runtime_error = runtime_error.clone();
                        tokio::spawn(async move {
                            while let Some(text) = rx.recv().await {
                                let c = client.read().await;
                                if let Err(e) = c
                                    .send_text_message_with_session(
                                        &outbound.user_id,
                                        &text,
                                        outbound.context_token.as_deref(),
                                        outbound.session_id.as_deref(),
                                    )
                                    .await
                                {
                                    // 出站失败必须可见：此前为 `let _ =`，网关拒绝被完全吞掉
                                    let msg = format!("微信回复发送失败: {e}");
                                    *runtime_error.write().await = Some(msg.clone());
                                    tracing::error!("{msg}: user_id={}", outbound.user_id);
                                }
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
            || msg.contains("session timeout")
            || msg.contains("session expired")
            || !msg.contains("游标") && (msg.contains("token")
                && (msg.contains("invalid") || msg.contains("expired")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 游标连续失效必须有退避，否则 `continue` 会变成无间隔热循环
    #[test]
    fn cursor_reset_has_backoff_and_stops_resetting() {
        for streak in 1..=MAX_CURSOR_RESET_STREAK {
            let (reset, delay) = cursor_reset_backoff(streak);
            assert!(reset, "第 {streak} 次应重置游标");
            assert_eq!(delay, CURSOR_RESET_DELAY);
            assert!(!delay.is_zero(), "退避时长不得为零（热循环风险）");
        }
        let (reset, delay) = cursor_reset_backoff(MAX_CURSOR_RESET_STREAK + 1);
        assert!(!reset, "重置已证明无效后不应继续重置");
        assert_eq!(delay, CURSOR_RESET_BACKOFF);
        assert!(CURSOR_RESET_BACKOFF > CURSOR_RESET_DELAY);
    }

    /// 失效 Token 判定：既覆盖网关 errcode/-14 文案，也覆盖 SDK 的 HTTP 文案
    #[test]
    fn auth_error_detection_covers_gateway_and_http_messages() {
        for msg in [
            "渠道会话已失效: getUpdates 被网关拒绝: errcode=Some(-14) errmsg=Some(\"session timeout\")",
            "session expired",
            "HTTP 调用失败: 401 Unauthorized",
            "invalid token",
            "token expired",
        ] {
            assert!(WeixinChannel::is_auth_error_from_str(msg), "应判为鉴权失败: {msg}");
        }
        // 游标类错误不得误判为鉴权失败（否则会清空登录态并停掉渠道）
        assert!(!WeixinChannel::is_auth_error_from_str(
            "getUpdates 被网关拒绝: ret=Some(-1)"
        ));
    }
}
