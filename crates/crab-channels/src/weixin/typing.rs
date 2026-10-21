//! 输入态管理
//!
//! 通过 4 秒心跳续期维持微信"正在输入"状态。

use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use super::client::WechatClientWrapper;
use crate::Result;

/// 出站会话上下文（用于主动发送消息）
///
/// 微信机器人网关的 `sendmessage` 必须携带入站消息的 `context_token`
/// （以及 `session_id`）才能把回复投递回原会话；缺失时网关返回
/// `{"ret":-2,"errmsg":"prepare failed"}`，因此入站时必须把这两个字段留存下来。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutboundContext {
    pub user_id: String,
    /// 入站消息的 context_token（回复鉴权/路由凭证）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_token: Option<String>,
    /// 入站消息的 session_id
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
}

/// 输入态会话管理器
pub struct TypingSession {
    cancel_tx: Arc<Mutex<bool>>,
}

impl TypingSession {
    pub fn new() -> Self {
        Self {
            cancel_tx: Arc::new(Mutex::new(false)),
        }
    }

    /// 启动输入态心跳，每 4 秒续期一次
    pub async fn start(
        &self,
        client: Arc<tokio::sync::RwLock<WechatClientWrapper>>,
        user_id: String,
        typing_ticket: String,
    ) {
        let cancel = self.cancel_tx.clone();

        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(4));
            loop {
                interval.tick().await;
                if *cancel.lock().await {
                    break;
                }
                let c = client.read().await;
                if let Err(e) = c.send_typing(&user_id, &typing_ticket).await {
                    tracing::warn!("微信输入态续期失败: {e}");
                    break;
                }
            }
        });
    }

    pub async fn stop(&self) {
        *self.cancel_tx.lock().await = true;
    }
}

impl Default for TypingSession {
    fn default() -> Self {
        Self::new()
    }
}

/// 启动输入态并返回会话句柄
pub async fn start_typing(
    client: Arc<tokio::sync::RwLock<WechatClientWrapper>>,
    user_id: &str,
) -> Result<(TypingSession, String)> {
    let typing_ticket = {
        let c = client.read().await;
        let resp = c.get_config(user_id, None).await?;
        resp.typing_ticket
            .ok_or_else(|| crate::ChannelError::Other("未获取到 typing_ticket".into()))?
    };

    {
        let c = client.read().await;
        c.send_typing(user_id, &typing_ticket).await?;
    }

    let session = TypingSession::new();
    session
        .start(client, user_id.to_string(), typing_ticket.clone())
        .await;

    Ok((session, typing_ticket))
}

/// 取消输入态：停止心跳 + 发送 CANCEL
pub async fn stop_typing(
    session: &TypingSession,
    client: &WechatClientWrapper,
    user_id: &str,
    typing_ticket: &str,
) -> Result<()> {
    session.stop().await;
    client.send_typing_cancel(user_id, typing_ticket).await
}
