//! 微信客户端封装
//!
//! 桥接 `wx-aibot-rust-sdk` 的 `WeixinClient`，提供扫码登录、长轮询、
//! 发消息、输入态管理等能力。

use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::Mutex;

use wx_aibot_rust_sdk::weixin::{
    WeixinClient, WeixinClientOptions, WeixinGetConfigResponse, WeixinMessage,
    WeixinTypingStatus,
};

use crate::{ChannelError, Result};

// ─── 配置 ────────────────────────────────────────────────────

/// 微信 Bot 配置（对应 channel 表 config JSON）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WeixinConfig {
    /// 微信协议服务地址
    pub base_url: String,
    /// 扫码登录后的 Bot Token
    pub bot_token: Option<String>,
    /// 扫码账号 ID（SDK 用作 state namespace）
    pub account_id: Option<String>,
    /// 扫码用户 ID
    pub user_id: Option<String>,
    /// 消息游标
    pub get_updates_buf: Option<String>,
}

// ─── 客户端封装 ──────────────────────────────────────────────

/// 微信客户端封装
///
/// 基于 `wx-aibot-rust-sdk` 的 `WeixinClient`，封装长轮询游标管理。
pub struct WechatClientWrapper {
    /// 渠道配置
    config: WeixinConfig,
    /// SDK 客户端实例（已登录时存在）
    client: Option<WeixinClient>,
    /// 消息游标（get_updates_buf，需要内部可变性）
    cursor: Arc<Mutex<Option<String>>>,
}

impl WechatClientWrapper {
    /// 从 channel 表配置创建封装
    pub fn new(config: WeixinConfig) -> Self {
        let cursor_init = config.get_updates_buf.clone();
        Self {
            config,
            client: None,
            cursor: Arc::new(Mutex::new(cursor_init)),
        }
    }

    /// 是否可用（已登录）
    pub async fn is_available(&self) -> bool {
        self.client.is_some()
    }

    /// 重新初始化客户端（使用现有 token）
    pub fn reinit(&mut self, config: &WeixinConfig) -> Result<()> {
        let token = config
            .bot_token
            .as_ref()
            .ok_or_else(|| ChannelError::NotLoggedIn("缺少 bot_token".into()))?;

        // 未配置协议服务地址时使用 SDK 官方默认地址（ilinkai.weixin.qq.com）
        let base_url = if config.base_url.is_empty() {
            WeixinClientOptions::DEFAULT_BASE_URL.to_string()
        } else {
            config.base_url.clone()
        };

        let options = WeixinClientOptions::builder()
            .base_url(base_url)
            .token(token)
            .build();

        let client = WeixinClient::new(options)
            .map_err(|e| ChannelError::Other(format!("创建微信客户端失败: {e}")))?;

        self.client = Some(client);
        self.config = config.clone();
        Ok(())
    }

    /// 长轮询获取新消息
    pub async fn get_updates(&self) -> Result<Vec<WeixinMessage>> {
        let client = self
            .client
            .as_ref()
            .ok_or(ChannelError::NotInitialized)?;

        let cursor_guard = self.cursor.lock().await;
        let buf = cursor_guard.clone().unwrap_or_default();
        drop(cursor_guard);

        let resp = client
            .get_updates(&buf)
            .await
            .map_err(|e| ChannelError::Other(e.to_string()))?;

        // 更新游标
        if let Some(new_buf) = resp.get_updates_buf {
            let mut cursor_guard = self.cursor.lock().await;
            *cursor_guard = Some(new_buf);
        }

        Ok(resp.msgs.unwrap_or_default())
    }

    /// 发送文本消息
    pub async fn send_text_message(
        &self,
        user_id: &str,
        content: &str,
        context_token: Option<&str>,
    ) -> Result<()> {
        let client = self
            .client
            .as_ref()
            .ok_or(ChannelError::NotInitialized)?;
        client
            .send_text_message(user_id, content, context_token)
            .await
            .map_err(|e| ChannelError::Other(e.to_string()))?;
        Ok(())
    }

    /// 获取输入态配置（getConfig -> typing_ticket）
    pub async fn get_config(
        &self,
        user_id: &str,
        context_token: Option<&str>,
    ) -> Result<WeixinGetConfigResponse> {
        let client = self
            .client
            .as_ref()
            .ok_or(ChannelError::NotInitialized)?;
        client
            .get_config(user_id, context_token)
            .await
            .map_err(|e| ChannelError::Other(e.to_string()))
    }

    /// 发送输入态
    pub async fn send_typing(
        &self,
        user_id: &str,
        typing_ticket: &str,
    ) -> Result<()> {
        let client = self
            .client
            .as_ref()
            .ok_or(ChannelError::NotInitialized)?;
        client
            .send_typing(user_id, typing_ticket, WeixinTypingStatus::Typing)
            .await
            .map_err(|e| ChannelError::Other(e.to_string()))
    }

    /// 取消输入态
    pub async fn send_typing_cancel(
        &self,
        user_id: &str,
        typing_ticket: &str,
    ) -> Result<()> {
        let client = self
            .client
            .as_ref()
            .ok_or(ChannelError::NotInitialized)?;
        client
            .send_typing(user_id, typing_ticket, WeixinTypingStatus::Cancel)
            .await
            .map_err(|e| ChannelError::Other(e.to_string()))
    }

    /// 清空登录态（Token 失效时调用）
    pub fn clear_auth_state(&mut self) {
        self.client = None;
    }

    /// 从 SDK 消息中提取文本内容
    pub fn extract_text_content(msg: &WeixinMessage) -> String {
        if let Some(items) = &msg.item_list {
            for item in items {
                if let Some(text_item) = &item.text_item {
                    if let Some(text) = &text_item.text {
                        return text.clone();
                    }
                }
            }
        }
        String::new()
    }

    /// 获取当前配置
    pub fn config(&self) -> &WeixinConfig {
        &self.config
    }

    /// 获取 SDK 客户端引用（供扫码登录等外部调用）
    pub fn sdk_client(&self) -> Option<&WeixinClient> {
        self.client.as_ref()
    }

    /// 设置 SDK 客户端（扫码登录阶段注入，后续状态轮询复用同一实例）
    pub fn set_sdk_client(&mut self, client: WeixinClient) {
        self.client = Some(client);
    }
}
