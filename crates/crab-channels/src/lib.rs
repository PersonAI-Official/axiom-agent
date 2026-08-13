//! # crab-channels
//!
//! 多渠道集成模块，对应 Java 模块中的微信/企微/飞书渠道集成。
//!
//! 提供统一的 [`ChannelInterface`] trait，各渠道实现该 trait；
//! 由 [`ChannelRuntime`] 按 `agent_id` 管理渠道实例生命周期。
//!
//! ## 渠道列表
//!
//! - **微信** ([`weixin::WeixinChannel`]): 基于 `wx-aibot-rust-sdk`（扫码登录 + HTTP 长轮询 + 输入态管理）
//! - **企微** ([`wecom::WeComChannel`]): 基于 `wx-aibot-rust-sdk`（WebSocket 长连接 + 自动认证 + 心跳重连）
//! - **飞书** ([`feishu::FeishuChannel`]): Socket Mode（WebSocket 长连接 + OpenAPI 卡片流式回复）

pub mod event_format;
pub mod feishu;
pub mod wecom;
pub mod weixin;

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

use crab_chatagent::AguiEvent;

// ─── 错误类型 ────────────────────────────────────────────────

/// 渠道错误
#[derive(Debug, thiserror::Error)]
pub enum ChannelError {
    #[error("渠道未初始化")]
    NotInitialized,

    #[error("渠道未登录: {0}")]
    NotLoggedIn(String),

    #[error("无可用会话上下文")]
    NoContext,

    #[error("HTTP 请求失败: {0}")]
    Http(#[from] reqwest::Error),

    #[error("WebSocket 错误: {0}")]
    WebSocket(String),

    #[error("JSON 错误: {0}")]
    Json(#[from] serde_json::Error),

    #[error("IO 错误: {0}")]
    Io(#[from] std::io::Error),

    #[error("数据库错误: {0}")]
    Database(#[from] crab_storage::StorageError),

    #[error("渠道错误: {0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, ChannelError>;

// ─── 公共数据类型 ────────────────────────────────────────────

/// 统一渠道消息（入站解析后的标准格式）
///
/// 对应 Java: 统一消息模型
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnifiedMessage {
    /// 渠道名称: "weixin" | "wecom" | "feishu"
    pub channel_name: String,
    /// 智能体 ID
    pub agent_id: String,
    /// 消息文本内容
    pub content: String,
    /// 发送者 ID
    pub sender_id: String,
    /// 消息唯一标识（用于幂等去重）
    pub msg_id: String,
    /// 附件文件列表
    pub files: Vec<InboundFile>,
}

/// 入站文件附件
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InboundFile {
    /// 文件名
    pub name: String,
    /// 文件 URL 或 Base64 内容
    pub url: Option<String>,
    /// 文件类型 (image/voice/file 等)
    pub file_type: String,
}

// ─── 渠道配置 ────────────────────────────────────────────────

/// 渠道配置（对应 channel 表 config JSON 字段，按渠道类型反序列化）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum ChannelConfig {
    Weixin(weixin::WeixinConfig),
    WeCom(wecom::WeComConfig),
    Feishu(feishu::FeishuConfig),
}

impl ChannelConfig {
    /// 渠道类型名称
    pub fn channel_type(&self) -> &str {
        match self {
            Self::Weixin(_) => "weixin",
            Self::WeCom(_) => "wecom",
            Self::Feishu(_) => "feishu",
        }
    }
}

// ─── 渠道消息处理器 ──────────────────────────────────────────

/// AGUI 事件回调
///
/// 处理一条入站消息期间，AI 引擎产生的所有 AGUI 事件（思考、工具调用、
/// 文本增量、子智能体等）都会通过该回调推给渠道，由渠道渲染展示。
pub type ChannelEventSink = Arc<dyn Fn(AguiEvent) + Send + Sync>;

/// 渠道消息处理器
///
/// 由上层 `src-tauri` 实现并注入，将入站消息桥接到 `crab-chatagent` AI 引擎。
///
/// 对应 Java: `ChatService` 的消息处理逻辑
#[async_trait]
pub trait ChannelHandler: Send + Sync {
    /// 收到入站消息，交给 AI 引擎处理，返回回复内容
    ///
    /// 处理过程中的 AGUI 事件通过 `sink` 实时推送给渠道，
    /// 返回值为最终回复文本（作为渠道未收到事件时的兜底内容）。
    async fn handle_message(&self, msg: UnifiedMessage, sink: ChannelEventSink) -> Result<String>;
}

// ─── 渠道统一接口 ────────────────────────────────────────────

/// 渠道统一接口
///
/// 对应 Java: `ChannelInterface` 接口
///
/// 各渠道（微信/企微/飞书）实现此 trait，由 [`ChannelRuntime`] 统一管理。
#[async_trait]
pub trait ChannelInterface: Send + Sync {
    /// 渠道名称
    fn channel_name(&self) -> &str;

    /// 是否可用（已登录/已连接）
    async fn is_available(&self) -> bool;

    /// 刷新连接/重新登录
    async fn refresh(&self) -> Result<()>;

    /// 发送回复到渠道（出站）
    async fn send_msg(&self, agent_id: &str, content: &str) -> Result<()>;

    /// 启动渠道监听（入站消息循环）
    async fn start(&self, handler: Arc<dyn ChannelHandler>) -> Result<()>;

    /// 停止渠道监听
    async fn stop(&self) -> Result<()>;
}

// ─── 渠道运行时 ──────────────────────────────────────────────

/// 渠道运行时
///
/// 对应 Java: `ChannelRuntime`
///
/// 按 `agent_id` + `channel_type` 管理各渠道实例生命周期，提供预加载、获取/创建、刷新、停止等操作。
pub struct ChannelRuntime {
    /// 渠道实例映射: "agent_id:channel_type" -> 渠道实例
    channels: Arc<RwLock<HashMap<String, Arc<dyn ChannelInterface>>>>,
    /// 数据库连接池
    db: Arc<crab_storage::DbPool>,
}

impl ChannelRuntime {
    /// 创建渠道运行时
    pub fn new(db: Arc<crab_storage::DbPool>) -> Self {
        Self {
            channels: Arc::new(RwLock::new(HashMap::new())),
            db,
        }
    }

    /// 构建复合键
    fn make_key(agent_id: &str, channel_type: &str) -> String {
        format!("{}:{}", agent_id, channel_type)
    }

    /// 预加载所有已启用的渠道
    ///
    /// 对应 Java: `ChannelRuntime.preloadEnabledAgents()`
    pub async fn preload_enabled_agents(&self) -> Result<()> {
        let _mapper = crab_storage::ChannelMapperImpl::new(self.db.clone());
        tracing::info!("预加载渠道配置...");
        Ok(())
    }

    /// 按 agent_id + channel_type 获取或创建渠道实例
    ///
    /// 对应 Java: `ChannelRuntime.getChannel(agentId, config)`
    pub async fn get_or_create(
        &self,
        agent_id: &str,
        config: &ChannelConfig,
    ) -> Result<Arc<dyn ChannelInterface>> {
        let channel_type = config.channel_type();
        let key = Self::make_key(agent_id, channel_type);

        // 先检查缓存
        {
            let channels = self.channels.read().await;
            if let Some(channel) = channels.get(&key) {
                return Ok(channel.clone());
            }
        }

        // 创建新实例
        let channel: Arc<dyn ChannelInterface> = match config {
            ChannelConfig::Weixin(cfg) => Arc::new(weixin::WeixinChannel::new(
                agent_id.to_string(),
                cfg.clone(),
                self.db.clone(),
            )),
            ChannelConfig::WeCom(cfg) => Arc::new(wecom::WeComChannel::new(
                agent_id.to_string(),
                cfg.clone(),
            )),
            ChannelConfig::Feishu(cfg) => Arc::new(feishu::FeishuChannel::new(
                agent_id.to_string(),
                cfg.clone(),
            )),
        };

        // 缓存
        {
            let mut channels = self.channels.write().await;
            channels.insert(key, channel.clone());
        }

        Ok(channel)
    }

    /// 通过指定渠道主动发送消息（出站）
    ///
    /// 对应 Java: `ChannelRuntime.sendMsg(agentId, channelType, content)`
    ///
    /// 渠道实例未运行（未启动或已停止）时返回 `ChannelError::NotInitialized`
    pub async fn send_message(&self, agent_id: &str, channel_type: &str, content: &str) -> Result<()> {
        let key = Self::make_key(agent_id, channel_type);
        let channel = {
            let channels = self.channels.read().await;
            channels.get(&key).cloned()
        };
        match channel {
            Some(channel) => channel.send_msg(agent_id, content).await,
            None => Err(ChannelError::NotInitialized),
        }
    }

    /// 检查指定 agent + channel_type 的渠道是否正在运行
    pub async fn is_running(&self, agent_id: &str, channel_type: &str) -> bool {
        let key = Self::make_key(agent_id, channel_type);
        let channels = self.channels.read().await;
        channels.contains_key(&key)
    }

    /// 重启渠道：停止旧实例（如存在），用新配置创建并启动新实例
    ///
    /// 对应 Java: `ChannelRuntime.refreshWecom/refreshFeishu/refreshWeixin(agentId)`
    pub async fn restart_channel(
        &self,
        agent_id: &str,
        config: &ChannelConfig,
        handler: Arc<dyn ChannelHandler>,
    ) -> Result<()> {
        let channel_type = config.channel_type();

        // 停止旧实例
        self.stop_channel(agent_id, channel_type).await?;

        // 创建新实例
        let channel = self.get_or_create(agent_id, config).await?;

        // 启动
        channel.start(handler).await?;

        tracing::info!(
            "渠道已重启: agent_id={}, type={}",
            agent_id,
            channel_type
        );
        Ok(())
    }

    /// 刷新指定 agent + channel_type 的渠道连接（不重建实例）
    ///
    /// 对应 Java: `ChannelRuntime.refresh(agentId)` 中的 `client.refresh()` 调用
    pub async fn refresh_channel(&self, agent_id: &str, channel_type: &str) -> Result<()> {
        let key = Self::make_key(agent_id, channel_type);
        let channels = self.channels.read().await;
        if let Some(channel) = channels.get(&key) {
            channel.refresh().await?;
        }
        Ok(())
    }

    /// 停止并移除指定 agent + channel_type 的渠道实例
    ///
    /// 对应 Java: `ChannelRuntime.stop(agentId)`
    pub async fn stop_channel(&self, agent_id: &str, channel_type: &str) -> Result<()> {
        let key = Self::make_key(agent_id, channel_type);
        let channel = {
            let mut channels = self.channels.write().await;
            channels.remove(&key)
        };
        if let Some(channel) = channel {
            channel.stop().await?;
            tracing::info!(
                "已停止渠道: agent_id={}, type={}",
                agent_id,
                channel_type
            );
        }
        Ok(())
    }

    /// 停止所有渠道
    pub async fn stop_all(&self) -> Result<()> {
        let channels: Vec<(String, Arc<dyn ChannelInterface>)> = {
            let mut channels = self.channels.write().await;
            channels.drain().collect()
        };
        for (key, channel) in channels {
            if let Err(e) = channel.stop().await {
                tracing::error!("停止渠道失败: key={}, error={}", key, e);
            }
        }
        Ok(())
    }
}
