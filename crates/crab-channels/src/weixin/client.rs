//! 微信客户端封装
//!
//! 桥接 `wx-aibot-rust-sdk` 的 `WeixinClient`，提供扫码登录、长轮询、
//! 发消息、输入态管理等能力。

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;

use wx_aibot_rust_sdk::weixin::{
    WeixinClient, WeixinClientOptions, WeixinGetConfigResponse, WeixinMessage,
    WeixinTypingStatus,
};

use crate::{ChannelError, Result};

/// 与 SDK `WeixinClient::post_json` 一致的鉴权类型头
const AUTHORIZATION_TYPE: &str = "ilink_bot_token";
/// 与 SDK `WeixinClientOptions::DEFAULT_CHANNEL_VERSION`（默认值）一致的 base_info.channel_version
const CHANNEL_VERSION: &str = "rust-sdk";
/// 与 SDK 一致的单次 API 超时
const API_TIMEOUT: Duration = Duration::from_secs(15);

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

impl WeixinConfig {
    /// 从 `system_config.{channel}Config` 的扁平字符串属性表构造配置
    ///
    /// 字段口径与扫码登录落库侧（`QrLoginManager::persist_system_config`）一致：
    /// camelCase 优先、蛇形兜底；游标另有历史键 `cursor`（首启迁移写入）需兼容。
    pub fn from_attrs(attrs: &HashMap<String, String>) -> Self {
        let get = |camel: &str, snake: &str| -> Option<String> {
            attrs
                .get(camel)
                .or_else(|| attrs.get(snake))
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        };
        Self {
            base_url: get("baseUrl", "base_url").unwrap_or_default(),
            bot_token: get("botToken", "bot_token"),
            account_id: get("accountId", "account_id"),
            // 历史键 `cursor`：首启迁移（agent_init/migration.rs）与旧版本扫码登录写入
            get_updates_buf: get("getUpdatesBuf", "get_updates_buf").or_else(|| get("cursor", "cursor")),
            user_id: get("userId", "user_id"),
        }
    }
}

/// 渠道属性表中的 `enabled` 是否为启用态
///
/// `enabled` 以字符串存于 `system_config.{channel}Config`（`bool::to_string()` 写入），
/// 兼容手工/历史写入的 `1`/`yes`/`on`。
pub fn channel_enabled(attrs: &HashMap<String, String>) -> bool {
    matches!(
        attrs
            .get("enabled")
            .map(|v| v.trim().to_ascii_lowercase())
            .as_deref(),
        Some("true") | Some("1") | Some("yes") | Some("on")
    )
}

// ─── getUpdates 业务失败分类 ─────────────────────────────────

/// `getUpdates` 业务失败分类
///
/// 网关在 **HTTP 200** 下用响应体的 `ret`/`errcode` 表达失败（实测：
/// 失效 token → `{"errcode":-14,"errmsg":"session timeout"}`；
/// 非法游标 → `{"ret":-1}`），必须据响应体分类，否则会把失败当成功空转。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GetUpdatesErrorKind {
    /// 会话/Token 失效，需要清空登录态并让用户重新扫码
    SessionExpired,
    /// 游标失效（服务端不认识该 buf），需要重置为空游标重新拉取
    CursorInvalid,
    /// 其它业务失败
    Other,
}

/// 判定 `getUpdates` 响应体的业务失败类别
pub fn classify_get_updates_error(
    ret: Option<i32>,
    errcode: Option<i32>,
    errmsg: Option<&str>,
) -> GetUpdatesErrorKind {
    let msg = errmsg.unwrap_or_default().to_ascii_lowercase();
    let session_expired = errcode == Some(-14)
        || msg.contains("session timeout")
        || msg.contains("session expired")
        || msg.contains("unauthorized")
        || (msg.contains("token") && (msg.contains("invalid") || msg.contains("expired")));
    if session_expired {
        return GetUpdatesErrorKind::SessionExpired;
    }
    // 游标非法：网关只回 {"ret":-1}，无 errcode/errmsg
    if ret.is_some() && ret != Some(0) && errcode.unwrap_or(0) == 0 && msg.is_empty() {
        return GetUpdatesErrorKind::CursorInvalid;
    }
    GetUpdatesErrorKind::Other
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
    /// 出站 HTTP 客户端（发送路径需要读取响应体的 ret/errcode，SDK 未暴露）
    http: reqwest::Client,
}

impl WechatClientWrapper {
    /// 从 channel 表配置创建封装
    pub fn new(config: WeixinConfig) -> Self {
        let cursor_init = config.get_updates_buf.clone();
        let http = reqwest::Client::builder()
            .connect_timeout(API_TIMEOUT)
            .build()
            .unwrap_or_default();
        Self {
            config,
            client: None,
            cursor: Arc::new(Mutex::new(cursor_init)),
            http,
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
    ///
    /// 网关失败时 HTTP 状态仍为 200、失败信息在响应体的 `ret`/`errcode`/`errmsg`，
    /// 因此必须显式判定 [`WeixinGetUpdatesResponse::success`]，否则 Token 失效/游标失效
    /// 会被当成「本轮没有新消息」，长轮询空转且完全无日志。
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
            .map_err(|e| ChannelError::Other(format!("getUpdates 请求失败: {e}")))?;

        if !resp.success() {
            let detail = format!(
                "getUpdates 被网关拒绝: ret={:?} errcode={:?} errmsg={:?}",
                resp.ret, resp.errcode, resp.errmsg
            );
            return Err(match classify_get_updates_error(resp.ret, resp.errcode, resp.errmsg.as_deref())
            {
                GetUpdatesErrorKind::SessionExpired => ChannelError::SessionExpired(detail),
                GetUpdatesErrorKind::CursorInvalid => ChannelError::CursorInvalid(detail),
                GetUpdatesErrorKind::Other => ChannelError::Other(detail),
            });
        }

        // 更新游标
        if let Some(new_buf) = resp.get_updates_buf {
            if !new_buf.is_empty() {
                let mut cursor_guard = self.cursor.lock().await;
                *cursor_guard = Some(new_buf);
            }
        }

        Ok(resp.msgs.unwrap_or_default())
    }

    /// 当前游标（用于落库，重启后从上次位置续拉，避免丢消息/重复回复）
    pub async fn cursor(&self) -> Option<String> {
        self.cursor.lock().await.clone()
    }

    /// 重置游标（服务端返回 `{"ret":-1}` 表示 buf 非法时自愈）
    pub async fn reset_cursor(&mut self) {
        *self.cursor.lock().await = None;
    }

    /// 发送文本消息（不带会话上下文）
    pub async fn send_text_message(
        &self,
        user_id: &str,
        content: &str,
        context_token: Option<&str>,
    ) -> Result<()> {
        self.send_text_message_with_session(user_id, content, context_token, None)
            .await
    }

    /// 发送文本消息，并把网关的业务失败（`ret`/`errcode`）作为错误返回
    ///
    /// 不复用 SDK `WeixinClient::send_message`：SDK 的 `post_json` 只判定 HTTP 状态码，
    /// 而网关在发送失败时同样返回 **HTTP 200**（实测缺少会话上下文时返回
    /// `{"ret":-2,"errmsg":"prepare failed"}`），因此 SDK 会把发送失败当成功返回，
    /// 上层永远看不到失败。这里按 SDK 完全相同的 URL / 请求体 / 鉴权头发送，
    /// 并额外校验响应体。
    pub async fn send_text_message_with_session(
        &self,
        user_id: &str,
        content: &str,
        context_token: Option<&str>,
        session_id: Option<&str>,
    ) -> Result<()> {
        if user_id.trim().is_empty() {
            return Err(ChannelError::Other(
                "sendMessage 失败: to_user_id 为空".into(),
            ));
        }
        let token = self
            .config
            .bot_token
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .ok_or_else(|| ChannelError::NotLoggedIn("缺少 bot_token".into()))?;

        let client_id = generate_client_id();
        let msg = build_text_message_payload(user_id, content, context_token, session_id, &client_id);
        let body = json!({ "msg": msg, "base_info": { "channel_version": CHANNEL_VERSION } });
        let url = format!(
            "{}ilink/bot/sendmessage",
            normalized_base(&self.config.base_url)
        );

        let resp = self
            .http
            .post(&url)
            .header("Content-Type", "application/json")
            .header("AuthorizationType", AUTHORIZATION_TYPE)
            .header("X-WECHAT-UIN", random_wechat_uin())
            .header("Authorization", format!("Bearer {token}"))
            .timeout(API_TIMEOUT)
            .body(serde_json::to_string(&body)?)
            .send()
            .await
            .map_err(|e| ChannelError::Other(format!("sendMessage 请求失败: {e}")))?;

        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(ChannelError::Other(format!(
                "sendMessage HTTP 失败: {status} {text}"
            )));
        }

        let value: serde_json::Value = serde_json::from_str(&text).map_err(|e| {
            ChannelError::Other(format!("sendMessage 响应解析失败: {e}; body={text}"))
        })?;
        let ret = value.get("ret").and_then(|v| v.as_i64()).unwrap_or(0);
        let errcode = value.get("errcode").and_then(|v| v.as_i64()).unwrap_or(0);
        if ret != 0 || errcode != 0 {
            let errmsg = value
                .get("errmsg")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            return Err(ChannelError::Other(format!(
                "sendMessage 被网关拒绝: ret={ret} errcode={errcode} errmsg={errmsg:?}"
            )));
        }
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

// ─── 出站报文构造（与 SDK `send_message` + `ensure_outbound_defaults` 等价）───

/// base_url 归一化（与 SDK `WeixinClient::normalized_base` 一致）
fn normalized_base(base_url: &str) -> String {
    let base = if base_url.trim().is_empty() {
        WeixinClientOptions::DEFAULT_BASE_URL
    } else {
        base_url.trim()
    };
    if base.ends_with('/') {
        base.to_string()
    } else {
        format!("{base}/")
    }
}

/// 构造文本消息体（与 SDK `ensure_outbound_defaults` 补齐后的字段一致）
///
/// `client_id` 由调用方注入以便测试断言；生产路径用 [`generate_client_id`]。
pub fn build_text_message_payload(
    user_id: &str,
    content: &str,
    context_token: Option<&str>,
    session_id: Option<&str>,
    client_id: &str,
) -> serde_json::Value {
    let mut msg = WeixinMessage::text(user_id, content, context_token);
    msg.client_id = Some(client_id.to_string());
    msg.session_id = session_id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    serde_json::to_value(&msg).unwrap_or_else(|_| json!({}))
}

/// 生成 `openclaw-weixin-<24 hex>` 形态的 client_id（与 SDK 生成规则一致）
fn generate_client_id() -> String {
    format!(
        "openclaw-weixin-{}",
        uuid::Uuid::new_v4().simple().to_string()[..24].to_string()
    )
}

/// `X-WECHAT-UIN`：随机 u32 十进制字符串的 base64（与 SDK 生成规则一致）
fn random_wechat_uin() -> String {
    let n = uuid::Uuid::new_v4().as_u128() as u32;
    base64::engine::general_purpose::STANDARD.encode(n.to_string().as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use wx_aibot_rust_sdk::weixin::{WeixinMessageItem, WeixinGetUpdatesResponse};

    fn attrs(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    // ── 配置解析 ──────────────────────────────────────────────

    #[test]
    fn from_attrs_reads_camel_case() {
        let config = WeixinConfig::from_attrs(&attrs(&[
            ("baseUrl", "https://ilinkai.weixin.qq.com"),
            ("botToken", "tok"),
            ("accountId", "82b213f63de5@im.bot"),
            ("userId", "o9cq@im.wechat"),
            ("getUpdatesBuf", "CAAY-1"),
        ]));
        assert_eq!(config.base_url, "https://ilinkai.weixin.qq.com");
        assert_eq!(config.bot_token.as_deref(), Some("tok"));
        assert_eq!(config.account_id.as_deref(), Some("82b213f63de5@im.bot"));
        assert_eq!(config.user_id.as_deref(), Some("o9cq@im.wechat"));
        assert_eq!(config.get_updates_buf.as_deref(), Some("CAAY-1"));
    }

    #[test]
    fn from_attrs_falls_back_to_snake_case_and_cursor() {
        // 旧版落库口径：蛇形键 + 首启迁移写入的历史游标键 `cursor`
        let config = WeixinConfig::from_attrs(&attrs(&[
            ("base_url", "https://example.com"),
            ("bot_token", "tok"),
            ("account_id", "acc"),
            ("user_id", "uid"),
            ("cursor", "CAAY-legacy"),
        ]));
        assert_eq!(config.base_url, "https://example.com");
        assert_eq!(config.bot_token.as_deref(), Some("tok"));
        assert_eq!(config.account_id.as_deref(), Some("acc"));
        assert_eq!(config.user_id.as_deref(), Some("uid"));
        assert_eq!(config.get_updates_buf.as_deref(), Some("CAAY-legacy"));
    }

    #[test]
    fn from_attrs_treats_blank_values_as_absent() {
        let config = WeixinConfig::from_attrs(&attrs(&[
            ("botToken", "   "),
            ("accountId", ""),
            ("cursor", ""),
            ("baseUrl", "https://ilinkai.weixin.qq.com"),
        ]));
        assert!(config.bot_token.is_none());
        assert!(config.account_id.is_none());
        assert!(config.get_updates_buf.is_none());
        assert_eq!(config.base_url, "https://ilinkai.weixin.qq.com");
    }

    // ── 启用判定 ──────────────────────────────────────────────

    #[test]
    fn channel_enabled_accepts_truthy_spellings_only() {
        for truthy in ["true", "TRUE", " true ", "1", "yes", "on"] {
            assert!(
                channel_enabled(&attrs(&[("enabled", truthy)])),
                "{truthy} 应判定为启用"
            );
        }
        for falsy in ["false", "FALSE", "0", "no", "off", ""] {
            assert!(
                !channel_enabled(&attrs(&[("enabled", falsy)])),
                "{falsy} 不应判定为启用"
            );
        }
        assert!(!channel_enabled(&HashMap::new()), "缺 enabled 键视为未启用");
    }

    // ── getUpdates 业务失败分类（实测报文）────────────────────

    #[test]
    fn classify_session_timeout_from_live_gateway() {
        // 实测（失效 token）：HTTP 200 + {"errcode":-14,"errmsg":"session timeout"}
        assert_eq!(
            classify_get_updates_error(None, Some(-14), Some("session timeout")),
            GetUpdatesErrorKind::SessionExpired
        );
    }

    #[test]
    fn classify_invalid_cursor_from_live_gateway() {
        // 实测（非法 get_updates_buf）：HTTP 200 + {"ret":-1}
        assert_eq!(
            classify_get_updates_error(Some(-1), None, None),
            GetUpdatesErrorKind::CursorInvalid
        );
    }

    #[test]
    fn classify_other_business_failure() {
        assert_eq!(
            classify_get_updates_error(Some(-2), Some(0), Some("prepare failed")),
            GetUpdatesErrorKind::Other
        );
    }

    #[test]
    fn get_updates_success_flags_match_body() {
        let ok = WeixinGetUpdatesResponse {
            msgs: Some(vec![]),
            get_updates_buf: Some("CAAY-1".into()),
            ..Default::default()
        };
        assert!(ok.success());
        let session_timeout = WeixinGetUpdatesResponse {
            errcode: Some(-14),
            errmsg: Some("session timeout".into()),
            ..Default::default()
        };
        assert!(!session_timeout.success());
        let bad_cursor = WeixinGetUpdatesResponse {
            ret: Some(-1),
            ..Default::default()
        };
        assert!(!bad_cursor.success());
    }

    // ── 消息解析 ──────────────────────────────────────────────

    #[test]
    fn extract_text_content_reads_text_item() {
        let msg = WeixinMessage {
            from_user_id: Some("o9cq@im.wechat".into()),
            item_list: Some(vec![WeixinMessageItem::text("你好")]),
            ..Default::default()
        };
        assert_eq!(WechatClientWrapper::extract_text_content(&msg), "你好");
    }

    #[test]
    fn extract_text_content_ignores_non_text_messages() {
        let msg = WeixinMessage {
            item_list: Some(vec![WeixinMessageItem {
                r#type: Some(WeixinMessageItem::TYPE_IMAGE),
                ..Default::default()
            }]),
            ..Default::default()
        };
        assert!(WechatClientWrapper::extract_text_content(&msg).is_empty());
        let no_items = WeixinMessage::default();
        assert!(WechatClientWrapper::extract_text_content(&no_items).is_empty());
    }

    // ── 发送参数（与 SDK 报文逐字段等价）──────────────────────

    #[test]
    fn build_text_message_payload_matches_sdk_shape() {
        let payload =
            build_text_message_payload("o9cq@im.wechat", "测试", Some("ctx-1"), None, "cid-1");
        assert_eq!(payload["to_user_id"], "o9cq@im.wechat");
        assert_eq!(payload["message_type"], 2); // BOT
        assert_eq!(payload["message_state"], 2); // FINISH
        assert_eq!(payload["context_token"], "ctx-1");
        assert_eq!(payload["client_id"], "cid-1");
        assert_eq!(payload["item_list"][0]["type"], 1); // TEXT
        assert_eq!(payload["item_list"][0]["text_item"]["text"], "测试");
        assert!(payload.get("session_id").is_none());

        // 除 client_id 外必须与 SDK `WeixinMessage::text` 的序列化完全一致
        let sdk = WeixinMessage::text("o9cq@im.wechat", "测试", Some("ctx-1"));
        let mut expected = serde_json::to_value(&sdk).unwrap();
        expected["client_id"] = json!("cid-1");
        assert_eq!(payload, expected);
    }

    #[test]
    fn build_text_message_payload_carries_session_id_when_present() {
        let payload =
            build_text_message_payload("u", "hi", Some("ctx"), Some("sess-1"), "cid");
        assert_eq!(payload["context_token"], "ctx");
        assert_eq!(payload["session_id"], "sess-1");

        // 空字符串的会话上下文不应写进报文（SDK 用 skip_serializing_if 省略 None）
        let blank = build_text_message_payload("u", "hi", None, Some("  "), "cid");
        assert!(blank.get("context_token").is_none());
        assert!(blank.get("session_id").is_none());
    }

    #[test]
    fn normalized_base_matches_sdk_and_falls_back_to_default() {
        assert_eq!(
            normalized_base("https://ilinkai.weixin.qq.com"),
            "https://ilinkai.weixin.qq.com/"
        );
        assert_eq!(
            normalized_base("https://ilinkai.weixin.qq.com/"),
            "https://ilinkai.weixin.qq.com/"
        );
        assert_eq!(
            normalized_base("  "),
            format!("{}/", WeixinClientOptions::DEFAULT_BASE_URL)
        );
        assert_eq!(
            format!(
                "{}ilink/bot/sendmessage",
                normalized_base("https://ilinkai.weixin.qq.com")
            ),
            "https://ilinkai.weixin.qq.com/ilink/bot/sendmessage"
        );
    }

    // ── 游标推进 ──────────────────────────────────────────────

    #[tokio::test]
    async fn cursor_initialized_from_config_and_resettable() {
        let config = WeixinConfig {
            base_url: "https://ilinkai.weixin.qq.com".into(),
            bot_token: Some("tok".into()),
            account_id: None,
            user_id: None,
            get_updates_buf: Some("CAAY-1".into()),
        };
        let mut wrapper = WechatClientWrapper::new(config);
        assert_eq!(wrapper.cursor().await.as_deref(), Some("CAAY-1"));

        // 服务端回 {"ret":-1} 时重置游标（空游标 = 从最新位置重拉）
        wrapper.reset_cursor().await;
        assert!(wrapper.cursor().await.is_none());

        let blank = WechatClientWrapper::new(WeixinConfig {
            base_url: String::new(),
            bot_token: None,
            account_id: None,
            user_id: None,
            get_updates_buf: None,
        });
        assert!(blank.cursor().await.is_none());
    }

    // ── 出站未登录直接失败（不静默）───────────────────────────

    #[tokio::test]
    async fn send_without_token_fails_loudly() {
        let wrapper = WechatClientWrapper::new(WeixinConfig {
            base_url: "https://ilinkai.weixin.qq.com".into(),
            bot_token: None,
            account_id: None,
            user_id: None,
            get_updates_buf: None,
        });
        let err = wrapper
            .send_text_message_with_session("u", "hi", Some("ctx"), None)
            .await
            .expect_err("缺 token 必须报错而不是静默成功");
        assert!(matches!(err, ChannelError::NotLoggedIn(_)), "got {err:?}");
    }

    // ── 真实网关冒烟（默认 ignore，凭据仅经环境变量传入，不落任何文件）──────

    /// 端到端冒烟：需要真实 `ilinkai` 机器人凭据
    ///
    /// 运行方式（token 不进入命令行历史与任何文件）：
    /// `AXIOM_WEIXIN_TOKEN=$(...) AXIOM_WEIXIN_USER_ID=$(...) cargo test -p crab-channels --lib live_gateway_probe -- --ignored --nocapture`
    ///
    /// 断言三件事：
    /// 1. 空游标首次 `getUpdates` 可用，且游标推进（可落库续拉）；
    /// 2. 同一目标、同一报文下，SDK `send_message` 把网关拒绝（HTTP 200 + `ret`）当成功，
    ///    而本封装返回错误 —— 这就是「发不出去且完全无日志」的根因证据；
    /// 3. 失效凭据下 `getUpdates` 返回 [`ChannelError::SessionExpired`]，不再空转。
    #[tokio::test]
    #[ignore = "需要真实微信网关凭据 AXIOM_WEIXIN_TOKEN / AXIOM_WEIXIN_USER_ID"]
    async fn live_gateway_probe() {
        let (Ok(token), Ok(user_id)) = (
            std::env::var("AXIOM_WEIXIN_TOKEN"),
            std::env::var("AXIOM_WEIXIN_USER_ID"),
        ) else {
            eprintln!("skip: 未提供 AXIOM_WEIXIN_TOKEN / AXIOM_WEIXIN_USER_ID");
            return;
        };
        let base_url = std::env::var("AXIOM_WEIXIN_BASE_URL")
            .unwrap_or_else(|_| WeixinClientOptions::DEFAULT_BASE_URL.to_string());

        let config = WeixinConfig {
            base_url: base_url.clone(),
            bot_token: Some(token),
            account_id: None,
            user_id: Some(user_id.clone()),
            get_updates_buf: None,
        };
        let mut wrapper = WechatClientWrapper::new(config.clone());
        wrapper.reinit(&config).expect("reinit");

        // 1) 收：空游标首拉 + 游标推进
        let msgs = wrapper.get_updates().await.expect("getUpdates 应成功");
        eprintln!("[live] getUpdates ok, msgs={}", msgs.len());
        assert!(
            wrapper.cursor().await.is_some(),
            "游标应被推进，才能落库续拉"
        );

        // 2) 发：SDK 静默 vs 本封装报错（同目标同报文）
        let probe_text = "[axiom-agent] 微信渠道出站链路自检，可忽略";
        let sdk_result = wrapper
            .sdk_client()
            .expect("reinit 后应有 SDK 客户端")
            .send_text_message(&user_id, probe_text, None)
            .await;
        eprintln!(
            "[live] SDK send_message -> {}",
            match &sdk_result {
                Ok(_) => "Ok（网关实际拒绝被吞掉）".to_string(),
                Err(e) => format!("Err({e})"),
            }
        );
        assert!(
            sdk_result.is_ok(),
            "SDK 只判 HTTP 状态码，网关在 HTTP 200 下拒绝时仍返回 Ok"
        );

        let checked = wrapper
            .send_text_message_with_session(&user_id, probe_text, None, None)
            .await;
        eprintln!("[live] checked send_message -> {checked:?}");
        let err = checked.expect_err("网关拒绝必须被识别为错误，不能再静默成功");
        assert!(
            err.to_string().contains("sendMessage 被网关拒绝"),
            "错误应携带 ret/errcode/errmsg，got {err}"
        );

        // 3) 失效凭据：getUpdates 不再空转
        let bad_config = WeixinConfig {
            base_url: base_url.clone(),
            bot_token: Some("invalid-probe-token".into()),
            account_id: None,
            user_id: None,
            get_updates_buf: None,
        };
        let mut bad = WechatClientWrapper::new(bad_config.clone());
        bad.reinit(&bad_config).expect("reinit");
        let err = bad.get_updates().await.expect_err("失效凭据必须报错");
        eprintln!("[live] invalid token getUpdates -> {err}");
        assert!(
            matches!(err, ChannelError::SessionExpired(_)),
            "失效凭据应分类为 SessionExpired, got {err}"
        );
    }

    /// E-3 端到端：捕获一条**真实入站消息**并用其 `context_token` 回发，证明出站被网关接受
    ///
    /// 运行前须知：必须让**用户先发消息**，且此刻不能有别的客户端（应用内已启用的微信渠道）
    /// 在同一条会话上抢拉，否则消息会被对方消费掉。应用侧微信开关**关闭**时运行最稳。
    ///
    /// `AXIOM_WEIXIN_CAPTURE_SECS` 控制监听窗口（默认 180s）。
    /// 断言：窗口内捕获到入站消息 → 携带其 `context_token`/`session_id` 回发 → 网关 `ret=0`。
    /// 输出全部脱敏（只给 `from_user_id` 前缀、`msg_id`、长度），token 只经环境变量传入。
    #[tokio::test]
    #[ignore = "需要用户配合发一条真实微信消息：AXIOM_WEIXIN_TOKEN / AXIOM_WEIXIN_USER_ID"]
    async fn live_capture_inbound_and_reply() {
        let (Ok(token), _) = (
            std::env::var("AXIOM_WEIXIN_TOKEN"),
            std::env::var("AXIOM_WEIXIN_USER_ID"),
        ) else {
            eprintln!("skip: 未提供 AXIOM_WEIXIN_TOKEN");
            return;
        };
        let secs: u64 = std::env::var("AXIOM_WEIXIN_CAPTURE_SECS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(180);
        let base_url = std::env::var("AXIOM_WEIXIN_BASE_URL")
            .unwrap_or_else(|_| WeixinClientOptions::DEFAULT_BASE_URL.to_string());
        let config = WeixinConfig {
            base_url,
            bot_token: Some(token),
            account_id: None,
            user_id: None,
            get_updates_buf: None,
        };
        let mut wrapper = WechatClientWrapper::new(config.clone());
        wrapper.reinit(&config).expect("reinit");

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(secs);
        eprintln!("[live-e3] 开始监听真实入站消息，窗口 {secs}s …");
        // 窗口内轮询：每次拉到消息就回复一条自检文本并结束；窗口耗尽仍无消息则失败。
        // 注意循环形态：用 `while 未到 deadline` + 循环外断言，避免 `loop { assert!(now < deadline) … }`
        // 被 clippy::never_loop 判定为「永不循环」（原写法所有路径都在第一轮 return/panic）。
        let mut replied = false;
        while std::time::Instant::now() < deadline {
            let msgs = wrapper.get_updates().await.expect("getUpdates 应成功");
            for msg in msgs {
                // 一次自检只回一条，避免同轮多条消息时连发
                if replied {
                    continue;
                }
                let content = WechatClientWrapper::extract_text_content(&msg);
                let from = msg.from_user_id.clone().unwrap_or_default();
                let ctx = msg
                    .context_token
                    .clone()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                let session_id = msg
                    .session_id
                    .clone()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                let from_prefix: String = from.chars().take(6).collect();
                eprintln!(
                    "[live-e3] 捕获入站消息: from={from_prefix}…, msg_id={:?}, content_len={}, \
                     context_token_len={}, session_id={}",
                    msg.message_id,
                    content.chars().count(),
                    ctx.as_deref().map(str::len).unwrap_or(0),
                    if session_id.is_some() { "present" } else { "absent" }
                );
                assert!(
                    ctx.is_some(),
                    "入站消息未带 context_token，无法证明出站链路（这是关键凭证）"
                );

                let reply = "[axiom-agent] 微信渠道出站链路自检回复";
                let res = wrapper
                    .send_text_message_with_session(
                        &from,
                        reply,
                        ctx.as_deref(),
                        session_id.as_deref(),
                    )
                    .await;
                match res {
                    Ok(()) => {
                        eprintln!("[live-e3] 回复成功（网关未回 ret/errcode 即视为接受），用户应已收到该文本");
                        replied = true;
                    }
                    Err(e) => panic!("携带真实 context_token 回复仍失败: {e}"),
                }
            }
            if replied {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        panic!("监听窗口 {secs}s 内未捕获到任何入站消息");
    }
}
