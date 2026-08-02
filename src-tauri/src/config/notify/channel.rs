//! 通知渠道抽象与实现
//!
//! [`NotifyChannel`] 统一告警通知出口，由 [`dispatcher::NotifyDispatcher`] 调用。
//! 每种渠道类型（desktop / webhook / email / relay）对应一个实现。
//!
//! 渠道配置以 JSON 字符串存储于 `ops_notify_channel.config`，由各实现自行解析。

use std::sync::Arc;

use async_trait::async_trait;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufStream};

use crate::config::relay_runtime::RelayRuntime;

/// 渠道类型枚举
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NotifyChannelType {
    Desktop,
    Webhook,
    Email,
    Relay,
}

impl NotifyChannelType {
    /// 从存储的 channel_type 字符串解析
    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "desktop" => Some(Self::Desktop),
            "webhook" => Some(Self::Webhook),
            "email" => Some(Self::Email),
            "relay" => Some(Self::Relay),
            _ => None,
        }
    }

    #[allow(dead_code)]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Desktop => "desktop",
            Self::Webhook => "webhook",
            Self::Email => "email",
            Self::Relay => "relay",
        }
    }
}

/// 通知消息（统一 payload）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotifyMessage {
    /// 关联告警 ID
    pub alert_id: String,
    /// 告警级别：critical / warning / info
    pub level: String,
    /// 服务器名称（展示用）
    pub server_name: String,
    /// 告警标题/摘要
    pub title: String,
    /// 告警内容
    pub message: String,
    /// 触发时间
    pub triggered_at: String,
}

/// 通知渠道抽象 trait
///
/// 各实现负责：
/// 1. 解析 `config` JSON 为自身所需配置
/// 2. 按 [`NotifyMessage`] 发送通知
/// 3. 返回发送结果（成功 / 失败原因）
#[async_trait]
pub trait NotifyChannel: Send + Sync {
    /// 渠道类型
    fn channel_type(&self) -> NotifyChannelType;

    /// 发送通知
    ///
    /// # 参数
    /// - `config_json`：`ops_notify_channel.config` 字段值（JSON 字符串）
    /// - `message`：通知消息
    ///
    /// # 返回
    /// 成功返回 `Ok(())`，失败返回 `Err(错误描述)`
    async fn send(&self, config_json: &str, message: &NotifyMessage) -> Result<(), String>;
}

// ─── 桌面通知 ──────────────────────────────────────────────

/// 桌面通知渠道
///
/// 通过 Tauri 事件推送到前端，前端调用 Notification API 展示系统通知。
/// 不依赖 `config` 配置，事件名固定为 `ops_desktop_notify`。
pub struct DesktopNotifier {
    /// 事件 sink（注入 OpsHandlers 的 app.emit 闭包）
    event_sink: tokio::sync::Mutex<Option<Arc<dyn Fn(&str, Value) + Send + Sync>>>,
}

impl DesktopNotifier {
    pub fn new() -> Self {
        Self {
            event_sink: tokio::sync::Mutex::new(None),
        }
    }

    /// 注入事件 sink（与 OpsHandlers 共用同一 app.emit）
    pub async fn set_event_sink(&self, sink: Arc<dyn Fn(&str, Value) + Send + Sync>) {
        let mut guard = self.event_sink.lock().await;
        *guard = Some(sink);
    }
}

impl Default for DesktopNotifier {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl NotifyChannel for DesktopNotifier {
    fn channel_type(&self) -> NotifyChannelType {
        NotifyChannelType::Desktop
    }

    async fn send(&self, _config_json: &str, message: &NotifyMessage) -> Result<(), String> {
        let sink = {
            let guard = self.event_sink.lock().await;
            guard
                .clone()
                .ok_or_else(|| "桌面通知事件 sink 未注入".to_string())?
        };
        let payload = serde_json::to_value(message)
            .map_err(|e| format!("序列化桌面通知 payload 失败: {e}"))?;
        sink("ops_desktop_notify", payload);
        Ok(())
    }
}

// ─── Webhook 通知 ──────────────────────────────────────────

/// Webhook 配置
#[derive(Debug, Deserialize)]
pub struct WebhookConfig {
    /// 目标 URL
    pub url: String,
    /// HMAC-SHA256 签名密钥（可选，供接收方校验）
    pub secret: Option<String>,
    /// 自定义请求头（可选）
    #[serde(default)]
    pub headers: std::collections::HashMap<String, String>,
}

/// Webhook 通知渠道
///
/// HTTP POST JSON payload，支持 HMAC-SHA256 签名（`X-Signature` 头）供接收方校验。
pub struct WebhookNotifier {
    http_client: reqwest::Client,
}

impl WebhookNotifier {
    pub fn new() -> Self {
        let http_client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .map_err(|e| {
                tracing::warn!("[notify] 构建 Webhook HTTP 客户端失败: {e}");
                e
            })
            .unwrap_or_else(|_| reqwest::Client::new());
        Self { http_client }
    }

    /// 计算 HMAC-SHA256 签名（hex 小写）
    fn sign(secret: &str, payload: &str) -> String {
        use std::fmt::Write;
        // HMAC-SHA256 简化实现（避免引入额外 crate）
        let key_bytes = secret.as_bytes();
        let block_size = 64;
        let mut key = if key_bytes.len() > block_size {
            sha256(key_bytes).to_vec()
        } else {
            key_bytes.to_vec()
        };
        key.resize(block_size, 0);

        let mut o_key_pad = vec![0x5cu8; block_size];
        let mut i_key_pad = vec![0x36u8; block_size];
        for i in 0..block_size {
            o_key_pad[i] ^= key[i];
            i_key_pad[i] ^= key[i];
        }

        let mut inner_input = i_key_pad;
        inner_input.extend_from_slice(payload.as_bytes());
        let inner_hash = sha256(&inner_input);

        let mut outer_input = o_key_pad;
        outer_input.extend_from_slice(&inner_hash);
        let outer_hash = sha256(&outer_input);

        let mut hex = String::with_capacity(64);
        for b in &outer_hash {
            let _ = write!(hex, "{:02x}", b);
        }
        hex
    }
}

impl Default for WebhookNotifier {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl NotifyChannel for WebhookNotifier {
    fn channel_type(&self) -> NotifyChannelType {
        NotifyChannelType::Webhook
    }

    async fn send(&self, config_json: &str, message: &NotifyMessage) -> Result<(), String> {
        let config: WebhookConfig = serde_json::from_str(config_json)
            .map_err(|e| format!("Webhook 配置解析失败: {e}"))?;

        if config.url.trim().is_empty() {
            return Err("Webhook URL 为空".into());
        }

        let payload = serde_json::to_string(message)
            .map_err(|e| format!("序列化 Webhook payload 失败: {e}"))?;

        let mut req = self.http_client.post(&config.url).body(payload.clone());
        // 默认 Content-Type
        req = req.header("Content-Type", "application/json");
        // 自定义请求头
        for (k, v) in &config.headers {
            req = req.header(k, v);
        }
        // HMAC-SHA256 签名
        if let Some(secret) = &config.secret {
            if !secret.is_empty() {
                let sig = Self::sign(secret, &payload);
                req = req.header("X-Signature", format!("sha256={}", sig));
            }
        }

        let resp = req
            .send()
            .await
            .map_err(|e| format!("Webhook 请求失败: {e}"))?;

        if !resp.status().is_success() {
            return Err(format!("Webhook 返回非 2xx: {}", resp.status()));
        }
        Ok(())
    }
}

// ─── 邮件通知 ──────────────────────────────────────────────

/// 邮件配置（简化 SMTP）
#[derive(Debug, Deserialize)]
pub struct EmailConfig {
    /// SMTP 主机
    pub smtp_host: String,
    /// SMTP 端口
    pub smtp_port: u16,
    /// 是否启用 STARTTLS（推荐 587 端口设为 true）
    #[serde(default)]
    pub use_tls: bool,
    /// SMTP 账号
    pub username: String,
    /// SMTP 密码/授权码
    pub password: String,
    /// 发件人地址
    pub from: String,
    /// 收件人地址（逗号分隔多个）
    pub to: String,
}

/// 邮件通知渠道
///
/// 使用原生 SMTP 协议（避免引入 lettre 重量级依赖，桌面端告警量低），
/// 通过 TCP + STARTTLS 发送纯文本邮件。
pub struct EmailNotifier;

impl EmailNotifier {
    pub fn new() -> Self {
        Self
    }

    /// 构建 MIME 邮件内容
    fn build_email(config: &EmailConfig, message: &NotifyMessage) -> String {
        let subject = format!("[{}] {} - {}", level_label(&message.level), message.server_name, message.title);
        let body = format!(
            "告警级别：{}\n服务器：{}\n标题：{}\n内容：{}\n触发时间：{}\n告警ID：{}",
            level_label(&message.level),
            message.server_name,
            message.title,
            message.message,
            message.triggered_at,
            message.alert_id
        );
        let date = chrono::Local::now().format("%a, %d %b %Y %H:%M:%S %z").to_string();
        let message_id = format!(
            "<{}@axiom-agent.local>",
            uuid::Uuid::new_v4()
        );

        // 收件人按逗号拆分，每行一个 To 头
        let to_headers: String = config
            .to
            .split(',')
            .map(|t| t.trim())
            .filter(|t| !t.is_empty())
            .map(|t| format!("To: {}\r\n", t))
            .collect();

        format!(
            "From: {}\r\n{}Subject: =?UTF-8?B?{}?=\r\nDate: {}\r\nMessage-ID: {}\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=UTF-8\r\nContent-Transfer-Encoding: 8bit\r\n\r\n{}",
            config.from,
            to_headers,
            base64::engine::general_purpose::STANDARD.encode(subject.as_bytes()),
            date,
            message_id,
            body
        )
    }
}

impl Default for EmailNotifier {
    fn default() -> Self {
        Self::new()
    }
}

/// 读取 SMTP 多行响应（直到第 4 个字符不是 `-`）
///
/// SMTP 响应格式：`NNN-text\r\n`（续行）或 `NNN text\r\n`（末行）
async fn smtp_read_response<S>(stream: &mut BufStream<S>) -> Result<String, String>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut result = String::new();
    loop {
        let mut line = String::new();
        let n = stream
            .read_line(&mut line)
            .await
            .map_err(|e| format!("读取 SMTP 响应失败: {e}"))?;
        if n == 0 {
            return Err("SMTP 连接已关闭".to_string());
        }
        result.push_str(&line);
        // 第 4 个字符为 '-' 表示续行，否则为末行
        if line.len() < 4 || line.as_bytes().get(3) != Some(&b'-') {
            break;
        }
    }
    Ok(result)
}

/// 发送 SMTP 命令并读取响应，校验响应码首位为 2 或 3
async fn smtp_send_cmd<S>(stream: &mut BufStream<S>, cmd: &str) -> Result<String, String>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    stream
        .write_all(cmd.as_bytes())
        .await
        .map_err(|e| format!("发送 SMTP 命令失败: {e}"))?;
    stream
        .flush()
        .await
        .map_err(|e| format!("flush SMTP 失败: {e}"))?;
    let resp = smtp_read_response(stream).await?;
    // 校验响应码首位（2=成功，3=中间回复）
    match resp.chars().next() {
        Some('2') | Some('3') => Ok(resp),
        _ => Err(format!("SMTP 命令失败 ({}): {}", cmd.trim(), resp.trim())),
    }
}

/// 执行 AUTH → MAIL → RCPT → DATA → QUIT 流程（TLS/非TLS 通用）
async fn smtp_send_mail<S>(
    stream: &mut BufStream<S>,
    config: &EmailConfig,
    raw: &str,
) -> Result<(), String>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    smtp_send_cmd(stream, "AUTH LOGIN\r\n").await?;
    smtp_send_cmd(
        stream,
        &format!(
            "{}\r\n",
            base64::engine::general_purpose::STANDARD.encode(&config.username)
        ),
    )
    .await?;
    smtp_send_cmd(
        stream,
        &format!(
            "{}\r\n",
            base64::engine::general_purpose::STANDARD.encode(&config.password)
        ),
    )
    .await?;
    smtp_send_cmd(stream, &format!("MAIL FROM:<{}>\r\n", config.from))
        .await?;
    for to in config.to.split(',') {
        let to = to.trim();
        if !to.is_empty() {
            smtp_send_cmd(stream, &format!("RCPT TO:<{}>\r\n", to))
                .await?;
        }
    }
    smtp_send_cmd(stream, "DATA\r\n").await?;
    stream
        .write_all(raw.as_bytes())
        .await
        .map_err(|e| format!("写入邮件正文失败: {e}"))?;
    stream
        .write_all(b"\r\n.\r\n")
        .await
        .map_err(|e| format!("结束 DATA 失败: {e}"))?;
    stream
        .flush()
        .await
        .map_err(|e| format!("flush 失败: {e}"))?;
    let data_resp = smtp_read_response(stream).await?;
    if !data_resp.starts_with("250") {
        return Err(format!("邮件发送失败: {}", data_resp.trim()));
    }
    let _ = smtp_send_cmd(stream, "QUIT\r\n").await;
    Ok(())
}

#[async_trait]
impl NotifyChannel for EmailNotifier {
    fn channel_type(&self) -> NotifyChannelType {
        NotifyChannelType::Email
    }

    async fn send(&self, config_json: &str, message: &NotifyMessage) -> Result<(), String> {
        let config: EmailConfig = serde_json::from_str(config_json)
            .map_err(|e| format!("邮件配置解析失败: {e}"))?;

        if config.smtp_host.is_empty() || config.to.is_empty() {
            return Err("邮件 SMTP 主机或收件人为空".into());
        }

        let raw = Self::build_email(&config, message);
        let addr = format!("{}:{}", config.smtp_host, config.smtp_port);

        // 连接 SMTP 服务器
        let tcp = tokio::net::TcpStream::connect(&addr)
            .await
            .map_err(|e| format!("连接 SMTP 服务器失败 ({addr}): {e}"))?;
        let mut stream = BufStream::new(tcp);

        // 读取欢迎消息 (220)
        let greeting = smtp_read_response(&mut stream).await?;
        if !greeting.starts_with("220") {
            return Err(format!("SMTP 服务器未就绪: {}", greeting.trim()));
        }

        // EHLO
        let ehlo_resp = smtp_send_cmd(&mut stream, "EHLO axiom-agent\r\n").await?;

        // STARTTLS
        if config.use_tls {
            if !ehlo_resp.to_lowercase().contains("starttls") {
                return Err("SMTP 服务器不支持 STARTTLS".into());
            }
            smtp_send_cmd(&mut stream, "STARTTLS\r\n").await?;

            // 升级为 TLS
            let tcp = stream.into_inner();
            let mut root_store = rustls::RootCertStore::empty();
            root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            let tls_config = rustls::ClientConfig::builder()
                .with_root_certificates(root_store)
                .with_no_client_auth();
            let connector = tokio_rustls::TlsConnector::from(Arc::new(tls_config));
            let server_name =
                rustls::pki_types::ServerName::try_from(config.smtp_host.clone())
                    .map_err(|e| format!("解析 TLS 域名失败: {e}"))?;
            let tls = connector
                .connect(server_name, tcp)
                .await
                .map_err(|e| format!("TLS 握手失败: {e}"))?;
            let mut tls_stream = BufStream::new(tls);

            // TLS 后重新 EHLO
            smtp_send_cmd(&mut tls_stream, "EHLO axiom-agent\r\n").await?;
            smtp_send_mail(&mut tls_stream, &config, &raw).await
        } else {
            smtp_send_mail(&mut stream, &config, &raw).await
        }
    }
}

// ─── Relay 通知（移动端中继）──────────────────────────────

/// Relay 配置
#[derive(Debug, Deserialize)]
#[allow(dead_code)]
pub struct RelayConfig {
    /// 中继消息类型（可选，默认 alert）
    #[serde(default = "default_relay_type")]
    pub message_type: String,
}

#[allow(dead_code)]
fn default_relay_type() -> String {
    "alert".to_string()
}

/// Relay 通知渠道
///
/// 复用 `RelayRuntime` 推送通道，将告警推送到已连接的移动端。
pub struct RelayNotifier {
    /// 中继运行时（注入后用于推送告警）
    relay_runtime: tokio::sync::Mutex<Option<Arc<RelayRuntime>>>,
}

impl RelayNotifier {
    pub fn new() -> Self {
        Self {
            relay_runtime: tokio::sync::Mutex::new(None),
        }
    }

    /// 注入中继运行时
    pub async fn set_relay_runtime(&self, runtime: Arc<RelayRuntime>) {
        let mut guard = self.relay_runtime.lock().await;
        *guard = Some(runtime);
    }
}

impl Default for RelayNotifier {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl NotifyChannel for RelayNotifier {
    fn channel_type(&self) -> NotifyChannelType {
        NotifyChannelType::Relay
    }

    async fn send(&self, _config_json: &str, message: &NotifyMessage) -> Result<(), String> {
        let runtime = {
            let guard = self.relay_runtime.lock().await;
            guard
                .clone()
                .ok_or_else(|| "中继运行时未注入".to_string())?
        };
        let payload = serde_json::to_value(message)
            .map_err(|e| format!("序列化 Relay 通知 payload 失败: {e}"))?;
        runtime
            .push_notification(payload)
            .await
            .map_err(|e| format!("中继推送失败: {e}"))
    }
}

// ─── 辅助函数 ──────────────────────────────────────────────

/// 级别标签（中文展示）
fn level_label(level: &str) -> &'static str {
    match level {
        "critical" => "严重",
        "warning" => "警告",
        "info" => "信息",
        _ => "告警",
    }
}

/// SHA-256（使用 sha2 crate，仅用于 HMAC 签名）
fn sha256(data: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(data);
    let result = hasher.finalize();
    let mut arr = [0u8; 32];
    arr.copy_from_slice(&result);
    arr
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sha256_known_vectors() {
        // 空字符串
        let empty = sha256(b"");
        let empty_hex: String = empty.iter().map(|b| format!("{:02x}", b)).collect();
        assert_eq!(
            empty_hex,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );

        // "abc"
        let abc = sha256(b"abc");
        let abc_hex: String = abc.iter().map(|b| format!("{:02x}", b)).collect();
        assert_eq!(
            abc_hex,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn test_hmac_sha256_signature() {
        // RFC 4231 测试向量：key="Jefe", data="what do ya want for nothing?"
        let sig = WebhookNotifier::sign("Jefe", "what do ya want for nothing?");
        assert_eq!(
            sig,
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn test_channel_type_from_str() {
        assert_eq!(NotifyChannelType::from_str("webhook"), Some(NotifyChannelType::Webhook));
        assert_eq!(NotifyChannelType::from_str("email"), Some(NotifyChannelType::Email));
        assert_eq!(NotifyChannelType::from_str("desktop"), Some(NotifyChannelType::Desktop));
        assert_eq!(NotifyChannelType::from_str("relay"), Some(NotifyChannelType::Relay));
        assert_eq!(NotifyChannelType::from_str("unknown"), None);
    }

    #[test]
    fn test_email_build_format() {
        use base64::Engine;
        let config = EmailConfig {
            smtp_host: "smtp.example.com".to_string(),
            smtp_port: 587,
            use_tls: false,
            username: "user".to_string(),
            password: "pass".to_string(),
            from: "alert@example.com".to_string(),
            to: "ops@example.com".to_string(),
        };
        let msg = NotifyMessage {
            alert_id: "a1".to_string(),
            level: "critical".to_string(),
            server_name: "prod-web-01".to_string(),
            title: "CPU 超阈值".to_string(),
            message: "CPU 使用率 96%".to_string(),
            triggered_at: "2026-08-01 10:00:00".to_string(),
        };
        let raw = EmailNotifier::build_email(&config, &msg);
        assert!(raw.contains("From: alert@example.com"));
        assert!(raw.contains("To: ops@example.com"));
        assert!(raw.contains("Subject: =?UTF-8?B?"));
        // 主题应为 base64 编码的 "[严重] prod-web-01 - CPU 超阈值"
        let expected_subject_b64 = base64::engine::general_purpose::STANDARD
            .encode("[严重] prod-web-01 - CPU 超阈值".as_bytes());
        assert!(raw.contains(&expected_subject_b64));
        assert!(raw.contains("告警级别：严重"));
    }
}
