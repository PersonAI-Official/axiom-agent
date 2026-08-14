//! 企微 AI Bot 协议模块
//!
//! 基于 `wx-aibot-rust-sdk` crate 封装，对应 Java `WeComAiBotLifecycleClient`。
//!
//! SDK 已内置 WebSocket 长连接、自动认证、心跳保活、断线重连（指数退避）、
//! 消息分发、事件回调、流式回复、串行回复队列与 AES-256-CBC 文件解密，
//! 本层负责注册事件回调桥接到 [`ChannelHandler`](crate::ChannelHandler)、
//! 欢迎语配置与消息回环过滤。

pub mod handler;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

use wx_aibot_rust_sdk::wecom::{WeComAiBotClient, WeComAiBotClientOptions, WsFrame};

use crate::{ChannelError, ChannelHandler, ChannelInterface, Result, UnifiedMessage};

pub use handler::WeComConfig;

/// 企微渠道上下文（供主动发送使用）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WeComOutboundContext {
    pub req_id: String,
    pub chat_id: Option<String>,
    pub user_id: Option<String>,
}

/// 企微渠道
pub struct WeComChannel {
    agent_id: String,
    config: WeComConfig,
    client: Arc<RwLock<Option<Arc<WeComAiBotClient>>>>,
    stop_flag: Arc<AtomicBool>,
    last_context: Arc<RwLock<Option<WeComOutboundContext>>>,
}

impl WeComChannel {
    pub fn new(agent_id: String, config: WeComConfig) -> Self {
        Self {
            agent_id,
            config,
            client: Arc::new(RwLock::new(None)),
            stop_flag: Arc::new(AtomicBool::new(false)),
            last_context: Arc::new(RwLock::new(None)),
        }
    }

    pub fn agent_id(&self) -> &str {
        &self.agent_id
    }

    pub fn config(&self) -> &WeComConfig {
        &self.config
    }

    pub async fn last_context(&self) -> Option<WeComOutboundContext> {
        self.last_context.read().await.clone()
    }

    fn build_sdk_options(&self) -> WeComAiBotClientOptions {
        let mut builder = WeComAiBotClientOptions::builder(
            &self.config.bot_id,
            &self.config.secret,
        );

        if let Some(ref ws_url) = self.config.ws_url {
            builder = builder.ws_url(ws_url);
        }
        if let Some(interval) = self.config.heartbeat_interval {
            builder = builder.heartbeat_interval(Duration::from_millis(interval));
        }
        if let Some(interval) = self.config.reconnect_interval {
            builder = builder.reconnect_base_delay(Duration::from_millis(interval));
        }
        if let Some(attempts) = self.config.max_reconnect_attempts {
            builder = builder.max_reconnect_attempts(attempts);
        }
        if let Some(timeout) = self.config.request_timeout {
            builder = builder.request_timeout(Duration::from_millis(timeout));
        }
        if let Some(scene) = self.config.scene.as_ref().and_then(|s| s.parse::<u32>().ok()) {
            builder = builder.scene(scene);
        }
        if let Some(ref plug_version) = self.config.plug_version {
            builder = builder.plug_version(plug_version);
        }

        builder.build()
    }
}

#[async_trait::async_trait]
impl ChannelInterface for WeComChannel {
    fn channel_name(&self) -> &str {
        "wecom"
    }

    async fn is_available(&self) -> bool {
        let client = self.client.read().await;
        match client.as_ref() {
            Some(c) => c.is_connected().await,
            None => false,
        }
    }

    async fn refresh(&self) -> Result<()> {
        self.stop().await?;
        self.start(Arc::new(NoopHandler)).await
    }

    async fn send_msg(&self, _agent_id: &str, content: &str) -> Result<()> {
        let client = self.client.read().await;
        let client = client
            .as_ref()
            .ok_or(ChannelError::NotInitialized)?;

        let ctx = self
            .last_context
            .read()
            .await
            .clone()
            .ok_or(ChannelError::NoContext)?;

        let frame: WsFrame<serde_json::Value> = WsFrame {
            headers: {
                let mut h = std::collections::HashMap::new();
                h.insert(
                    "req_id".to_string(),
                    serde_json::Value::String(ctx.req_id),
                );
                h
            },
            ..Default::default()
        };
        client
            .reply_simple_text(&frame, content)
            .await
            .map_err(|e| ChannelError::Other(format!("企微发送失败: {e}")))?;
        Ok(())
    }

    async fn start(&self, handler: Arc<dyn ChannelHandler>) -> Result<()> {
        self.stop_flag.store(false, Ordering::Relaxed);

        let options = self.build_sdk_options();
        let sdk_client = WeComAiBotClient::new(options);
        let sdk_client = Arc::new(sdk_client);

        *self.client.write().await = Some(sdk_client.clone());

        let welcome_text = self
            .config
            .welcome_text
            .clone()
            .unwrap_or_else(|| "你好，我是 Axiom-Agent。".to_string());

        let listener = handler::build_listener(
            sdk_client.clone(),
            handler,
            self.agent_id.clone(),
            self.last_context.clone(),
            welcome_text,
            self.stop_flag.clone(),
        );

        sdk_client.add_listener(Arc::new(listener));
        sdk_client
            .connect()
            .map_err(|e| ChannelError::Other(format!("企微连接失败: {e}")))?;

        tracing::info!("企微渠道已启动: agent_id={}", self.agent_id);
        Ok(())
    }

    async fn stop(&self) -> Result<()> {
        self.stop_flag.store(true, Ordering::Relaxed);

        let client = self.client.read().await;
        if let Some(ref c) = *client {
            c.close();
        }
        drop(client);

        *self.client.write().await = None;
        tracing::info!("企微渠道已停止: agent_id={}", self.agent_id);
        Ok(())
    }
}

/// 空操作 Handler（用于 refresh 时重新 start）
struct NoopHandler;

#[async_trait::async_trait]
impl ChannelHandler for NoopHandler {
    async fn handle_message(
        &self,
        _msg: UnifiedMessage,
        _sink: crate::ChannelEventSink,
    ) -> Result<String> {
        Ok(String::new())
    }
}
