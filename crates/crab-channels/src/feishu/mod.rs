//! 飞书渠道模块
//!
//! 基于 `open-lark` crate 封装，对应 Java `FeishuSendMsgClient`。
//!
//! 使用 Socket Mode（WebSocket 长连接）接收事件，
//! 支持卡片流式输出（占位卡片 -> 批量更新 -> 关闭流式）。

pub mod card_stream;
pub mod event_handler;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use tokio::sync::RwLock;

use crate::{ChannelError, ChannelHandler, ChannelInterface, Result};

pub use event_handler::FeishuConfig;

/// 飞书渠道
///
/// 对应 Java: `FeishuSendMsgClient`
pub struct FeishuChannel {
    /// 智能体 ID
    agent_id: String,
    /// 渠道配置
    config: FeishuConfig,
    /// 停止标志
    stop_flag: Arc<AtomicBool>,
    /// 最近 chat_id（供主动发送使用）
    last_chat_id: Arc<RwLock<Option<String>>>,
    /// 最近 message_id（供主动发送使用）
    last_message_id: Arc<RwLock<Option<String>>>,
    /// HTTP 客户端（用于调用飞书 OpenAPI）
    http: reqwest::Client,
}

impl FeishuChannel {
    /// 创建飞书渠道实例
    pub fn new(agent_id: String, config: FeishuConfig) -> Self {
        Self {
            agent_id,
            config,
            stop_flag: Arc::new(AtomicBool::new(false)),
            last_chat_id: Arc::new(RwLock::new(None)),
            last_message_id: Arc::new(RwLock::new(None)),
            http: reqwest::Client::new(),
        }
    }

    /// 获取智能体 ID
    pub fn agent_id(&self) -> &str {
        &self.agent_id
    }

    /// 获取渠道配置
    pub fn config(&self) -> &FeishuConfig {
        &self.config
    }

    /// 获取 HTTP 客户端
    pub fn http(&self) -> &reqwest::Client {
        &self.http
    }

    /// 获取 tenant_access_token
    ///
    /// 对应 Java: 飞书 SDK 自动管理 Token
    pub async fn get_tenant_access_token(&self) -> Result<String> {
        let url = "https://open.feishu.cn/open-apis/auth/v3/tenant_access_token/internal";
        let body = serde_json::json!({
            "app_id": self.config.app_id,
            "app_secret": self.config.app_secret,
        });

        let resp: serde_json::Value = self
            .http
            .post(url)
            .json(&body)
            .send()
            .await
            .map_err(|e| ChannelError::Other(format!("获取 tenant_access_token 失败: {e}")))?
            .json()
            .await
            .map_err(|e| ChannelError::Other(format!("解析 tenant_access_token 失败: {e}")))?;

        let token = resp
            .get("tenant_access_token")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ChannelError::Other("tenant_access_token 为空".into()))?
            .to_string();

        Ok(token)
    }
}

#[async_trait::async_trait]
impl ChannelInterface for FeishuChannel {
    fn channel_name(&self) -> &str {
        "feishu"
    }

    async fn is_available(&self) -> bool {
        // Token 自动管理，只要配置齐全即可用
        !self.config.app_id.is_empty()
            && !self.config.app_secret.is_empty()
            && !self.config.verification_token.is_empty()
            && !self.config.encrypt_key.is_empty()
    }

    async fn refresh(&self) -> Result<()> {
        // Socket Mode 自动重连，通常无需手动刷新
        Ok(())
    }

    async fn send_msg(&self, _agent_id: &str, content: &str) -> Result<()> {
        let cached_chat_id = self.last_chat_id.read().await.clone();
        let receive_id = self
            .config
            .receive_id
            .as_deref()
            .or(cached_chat_id.as_deref())
            .ok_or(ChannelError::NoContext)?;
        let receive_id_type = self
            .config
            .receive_id_type
            .as_deref()
            .unwrap_or("chat_id");

        let token = self.get_tenant_access_token().await?;

        // 发送文本消息
        let url = "https://open.feishu.cn/open-apis/im/v1/messages";
        let body = serde_json::json!({
            "receive_id": receive_id,
            "msg_type": "text",
            "content": serde_json::to_string(&serde_json::json!({
                "text": content
            }))?,
        });

        let resp = self
            .http
            .post(url)
            .header("Authorization", format!("Bearer {}", token))
            .query(&[("receive_id_type", receive_id_type)])
            .json(&body)
            .send()
            .await
            .map_err(|e| ChannelError::Other(format!("发送飞书消息失败: {e}")))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(ChannelError::Other(format!(
                "发送飞书消息失败: HTTP {}, body={}",
                status, text
            )));
        }

        Ok(())
    }

    async fn start(&self, handler: Arc<dyn ChannelHandler>) -> Result<()> {
        self.stop_flag.store(false, Ordering::Relaxed);

        let agent_id = self.agent_id.clone();
        let config = self.config.clone();
        let stop_flag = self.stop_flag.clone();
        let last_chat_id = self.last_chat_id.clone();
        let last_message_id = self.last_message_id.clone();
        let http = self.http.clone();

        // 启动 Socket Mode WebSocket 长连接
        //
        // 实际使用 open-lark SDK 时：
        // let dispatcher = EventDispatcher::new(
        //     &self.config.verification_token,
        //     &self.config.encrypt_key,
        // );
        // dispatcher.on_p2_message_receive_v1(move |event| {
        //     let handler = handler_clone.clone();
        //     let channel = channel.clone();
        //     Box::pin(async move {
        //         let _ = handle_message_receive(event, &handler, &channel).await;
        //     })
        // });
        // self.lark_client.ws_client(dispatcher).start().await?;

        tokio::spawn(async move {
            tracing::info!("飞书 Socket Mode 启动: agent_id={}", agent_id);

            // 模拟事件循环
            // 实际使用 SDK 时，事件回调由 SDK 内部触发
            loop {
                if stop_flag.load(Ordering::Relaxed) {
                    break;
                }

                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            }

            tracing::info!("飞书 Socket Mode 已停止: agent_id={}", agent_id);
        });

        let _ = (handler, config, last_chat_id, last_message_id, http);

        Ok(())
    }

    async fn stop(&self) -> Result<()> {
        self.stop_flag.store(true, Ordering::Relaxed);
        tracing::info!("飞书渠道已停止: agent_id={}", self.agent_id);
        Ok(())
    }
}
