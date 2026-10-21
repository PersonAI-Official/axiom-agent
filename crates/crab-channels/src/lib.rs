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

    /// 渠道会话/Token 已失效（微信网关 `errcode=-14 session timeout` 等业务失败）
    #[error("渠道会话已失效: {0}")]
    SessionExpired(String),

    /// 渠道消息游标失效（微信网关 `{"ret":-1}`），需重置游标后重拉
    #[error("渠道游标失效: {0}")]
    CursorInvalid(String),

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
    /// 群/群聊 ID（微信 SDK `group_id` 透传）；单聊为 `None`
    ///
    /// 用于把渠道会话按「联系人 / 群」拆分：单聊按 [`Self::sender_id`] 建会话，
    /// 群聊按本字段建（同一群里不同人发的消息应进同一会话）。其它渠道目前填 `None`。
    pub group_id: Option<String>,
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

/// 支持的渠道类型（`system_config` 键为 `{type}Config`）
pub const CHANNEL_TYPES: [&str; 3] = ["weixin", "wecom", "feishu"];

/// 由 `system_config.{channel_type}Config` 属性表构造渠道配置
///
/// 返回 `None` 表示「未启用」或渠道类型未知。启用判定统一走
/// [`weixin::channel_enabled`]（`enabled` 以字符串落库）。
pub fn channel_config_from_attrs(
    channel_type: &str,
    attrs: &HashMap<String, String>,
) -> Option<ChannelConfig> {
    if !weixin::channel_enabled(attrs) {
        return None;
    }
    let get = |camel: &str, snake: &str| -> String {
        attrs
            .get(camel)
            .or_else(|| attrs.get(snake))
            .cloned()
            .unwrap_or_default()
    };
    match channel_type {
        "weixin" => Some(ChannelConfig::Weixin(weixin::WeixinConfig::from_attrs(
            attrs,
        ))),
        "wecom" => Some(ChannelConfig::WeCom(wecom::WeComConfig {
            bot_id: attrs
                .get("agentId")
                .or_else(|| attrs.get("botId"))
                .cloned()
                .unwrap_or_default(),
            secret: get("secret", "secret"),
            scene: None,
            plug_version: None,
            ws_url: None,
            welcome_text: None,
            reconnect_interval: None,
            max_reconnect_attempts: None,
            heartbeat_interval: None,
            request_timeout: None,
        })),
        "feishu" => Some(ChannelConfig::Feishu(feishu::FeishuConfig {
            app_id: get("appId", "app_id"),
            app_secret: get("appSecret", "app_secret"),
            verification_token: get("verificationToken", "verification_token"),
            encrypt_key: get("encryptKey", "encrypt_key"),
            receive_id_type: attrs.get("receiveIdType").cloned(),
            receive_id: attrs.get("receiveId").cloned(),
        })),
        _ => None,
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

    /// 渠道运行期最近一次失败原因（如 Token 失效导致长轮询退出），无失败返回 `None`
    ///
    /// 默认实现返回 `None`；微信等需要向 UI 暴露运行异常的实现可覆写。
    async fn last_error(&self) -> Option<String> {
        None
    }

    /// 渠道会话是否已失效、需要用户重新登录（如微信网关 `errcode=-14 session timeout`）
    ///
    /// 与 [`Self::last_error`] 的区别：这是**类型化**的终态标志，由渠道在拿到结构化业务码
    /// （而非解析错误文案）时置位。前端据此把「已绑定」改成「会话已失效，请重新扫码」，
    /// 避免「Token 仍在、会话已死」时界面仍显示正常。默认实现返回 `false`。
    fn session_expired(&self) -> bool {
        false
    }

    /// 运行实例当前使用的凭据指纹（如微信 bot_token）
    ///
    /// 用于判断「重新扫码登录后是否需要用新凭据重建实例」：默认实现返回 `None`，
    /// 表示该渠道不支持比对。
    fn credential_fingerprint(&self) -> Option<String> {
        None
    }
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
    /// 最近一次渠道启停失败原因（"agent_id:channel_type" -> 原因），供 UI 观测
    last_errors: Arc<RwLock<HashMap<String, String>>>,
}

impl ChannelRuntime {
    /// 创建渠道运行时
    pub fn new(db: Arc<crab_storage::DbPool>) -> Self {
        Self {
            channels: Arc::new(RwLock::new(HashMap::new())),
            db,
            last_errors: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// 构建复合键
    fn make_key(agent_id: &str, channel_type: &str) -> String {
        format!("{}:{}", agent_id, channel_type)
    }

    /// 记录渠道最近一次失败原因
    async fn set_last_error(&self, key: &str, error: Option<String>) {
        let mut errors = self.last_errors.write().await;
        match error {
            Some(message) => {
                errors.insert(key.to_string(), message);
            }
            None => {
                errors.remove(key);
            }
        }
    }

    /// 最近一次渠道失败原因（启动失败或运行期失败），无失败时返回 `None`
    pub async fn last_error(&self, agent_id: &str, channel_type: &str) -> Option<String> {
        let key = Self::make_key(agent_id, channel_type);
        let runtime_error = self.last_errors.read().await.get(&key).cloned();
        if let Some(message) = runtime_error {
            return Some(message);
        }
        let channel = self.channels.read().await.get(&key).cloned();
        match channel {
            Some(channel) => channel.last_error().await,
            None => None,
        }
    }

    /// 渠道会话是否已失效（需要用户重新登录，如重新扫码）。无实例时返回 `false`
    ///
    /// 供 UI 把「已绑定」与「会话仍然有效」解耦：Token 存在不等于会话可用。
    pub async fn session_expired(&self, agent_id: &str, channel_type: &str) -> bool {
        let key = Self::make_key(agent_id, channel_type);
        let channel = self.channels.read().await.get(&key).cloned();
        match channel {
            Some(channel) => channel.session_expired(),
            None => false,
        }
    }

    /// 预加载所有已启用的渠道
    ///
    /// 对应 Java: `ChannelRuntime.preloadEnabledAgents()`
    ///
    /// 读取 `system_config` 中 `weixinConfig` / `wecomConfig` / `feishuConfig`，
    /// 对 `enabled="true"` 的渠道按配置创建并启动实例。**应用启动时必须调用**，
    /// 否则进程内没有任何渠道实例：表现为「渠道已启用、配置正确，但收不到消息」，
    /// 且 `send_message` 会因实例不存在直接返回 [`ChannelError::NotInitialized`]。
    ///
    /// 单个渠道启动失败不会中断其它渠道，失败原因通过 [`Self::last_error`] 暴露。
    /// 返回成功启动的渠道类型列表。
    pub async fn preload_enabled_agents(
        &self,
        agent_id: &str,
        handler: Arc<dyn ChannelHandler>,
    ) -> Result<Vec<String>> {
        use crab_storage::SystemConfigMapper;

        let mapper = crab_storage::SystemConfigMapperImpl::new(self.db.clone());
        let mut started = Vec::new();

        for channel_type in crate::CHANNEL_TYPES {
            let key = format!("{channel_type}Config");
            let value = mapper.select_by_key(&key).await.ok().flatten();
            let attrs: HashMap<String, String> = value
                .and_then(|po| po.config_value)
                .and_then(|v| serde_json::from_str(&v).ok())
                .unwrap_or_default();

            let Some(config) = channel_config_from_attrs(channel_type, &attrs) else {
                continue;
            };

            match self.restart_channel(agent_id, &config, handler.clone()).await {
                Ok(()) => {
                    tracing::info!("[channel] 启动时已恢复渠道: type={channel_type}");
                    started.push(channel_type.to_string());
                }
                Err(e) => {
                    tracing::error!("[channel] 启动时恢复渠道失败: type={channel_type}, error={e}");
                }
            }
        }

        Ok(started)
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

    /// 运行实例当前使用的凭据指纹；无实例或不支持比对时返回 `None`
    ///
    /// 注意：该值可能包含敏感凭据（如微信 bot_token），仅供内存内比对，禁止落日志/落库/上报。
    pub async fn credential_fingerprint(
        &self,
        agent_id: &str,
        channel_type: &str,
    ) -> Option<String> {
        let key = Self::make_key(agent_id, channel_type);
        let channel = self.channels.read().await.get(&key).cloned()?;
        channel.credential_fingerprint()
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
        let key = Self::make_key(agent_id, channel_type);

        // 停止旧实例
        self.stop_channel(agent_id, channel_type).await?;

        // 创建新实例
        let channel = self.get_or_create(agent_id, config).await?;

        // 启动：失败原因记录到运行时，供 UI 显示（否则「配置已保存但渠道没起来」完全不可见）
        match channel.start(handler).await {
            Ok(()) => {
                self.set_last_error(&key, None).await;
                tracing::info!(
                    "渠道已重启: agent_id={}, type={}",
                    agent_id,
                    channel_type
                );
                Ok(())
            }
            Err(e) => {
                self.set_last_error(&key, Some(format!("渠道启动失败: {e}")))
                    .await;
                tracing::error!("渠道启动失败: key={key}, error={e}");
                Err(e)
            }
        }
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
        self.set_last_error(&key, None).await;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn attrs(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    /// 启动预加载：只有 enabled 为真且配置能解析时才返回渠道配置
    #[test]
    fn preload_config_selected_only_when_enabled() {
        let weixin = attrs(&[
            ("enabled", "true"),
            ("botToken", "tok"),
            ("baseUrl", "https://ilinkai.weixin.qq.com"),
            ("getUpdatesBuf", "CAAY-1"),
        ]);
        let config = channel_config_from_attrs("weixin", &weixin).expect("启用且已配置应构造");
        match config {
            ChannelConfig::Weixin(cfg) => {
                assert_eq!(cfg.bot_token.as_deref(), Some("tok"));
                assert_eq!(cfg.base_url, "https://ilinkai.weixin.qq.com");
                // 启动时带上落库游标：重启不丢停机期间的消息
                assert_eq!(cfg.get_updates_buf.as_deref(), Some("CAAY-1"));
            }
            other => panic!("渠道类型错误: {other:?}"),
        }

        // 与真库现状一致的「未启用」：不得创建任何渠道实例
        let disabled = attrs(&[
            ("enabled", "false"),
            ("botToken", "tok"),
            ("accountId", "82b213f63de5@im.bot"),
        ]);
        assert!(channel_config_from_attrs("weixin", &disabled).is_none());

        // 缺 enabled 键同样视为未启用
        assert!(channel_config_from_attrs("weixin", &attrs(&[("botToken", "tok")])).is_none());

        // 未知渠道类型
        assert!(channel_config_from_attrs("unknown", &weixin).is_none());
    }

    /// 企微/飞书同样按 enabled 判定
    #[test]
    fn preload_config_maps_wecom_and_feishu() {
        let wecom = channel_config_from_attrs(
            "wecom",
            &attrs(&[("enabled", "1"), ("agentId", "bot-1"), ("secret", "s")]),
        )
        .expect("enabled=1 应视为启用");
        match wecom {
            ChannelConfig::WeCom(cfg) => {
                assert_eq!(cfg.bot_id, "bot-1");
                assert_eq!(cfg.secret, "s");
            }
            other => panic!("渠道类型错误: {other:?}"),
        }

        let feishu = channel_config_from_attrs(
            "feishu",
            &attrs(&[
                ("enabled", "true"),
                ("appId", "cli_1"),
                ("appSecret", "sec"),
                ("receiveIdType", "chat_id"),
            ]),
        )
        .expect("启用应构造");
        match feishu {
            ChannelConfig::Feishu(cfg) => {
                assert_eq!(cfg.app_id, "cli_1");
                assert_eq!(cfg.receive_id_type.as_deref(), Some("chat_id"));
            }
            other => panic!("渠道类型错误: {other:?}"),
        }
    }

    /// 渠道类型清单与 `system_config` 键口径一致
    #[test]
    fn channel_types_match_system_config_keys() {
        assert_eq!(CHANNEL_TYPES, ["weixin", "wecom", "feishu"]);
    }
}
