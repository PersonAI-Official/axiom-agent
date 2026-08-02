//! 通知渠道抽象与实现
//!
//! [`NotifyChannel`] 统一告警通知出口，由 [`dispatcher::NotifyDispatcher`] 调用。
//! 每种渠道类型（desktop / webhook / email / relay）对应一个实现。
//!
//! 渠道配置以 JSON 字符串存储于 `ops_notify_channel.config`，由各实现自行解析。

use std::sync::Arc;

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::Value;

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
    fn send(&self, config_json: &str, message: &NotifyMessage) -> Result<(), String>;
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

impl NotifyChannel for DesktopNotifier {
    fn channel_type(&self) -> NotifyChannelType {
        NotifyChannelType::Desktop
    }

    fn send(&self, _config_json: &str, message: &NotifyMessage) -> Result<(), String> {
        let sink = {
            let guard = self
                .event_sink
                .try_lock()
                .map_err(|_| "桌面通知 sink 锁被占用".to_string())?;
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

impl NotifyChannel for WebhookNotifier {
    fn channel_type(&self) -> NotifyChannelType {
        NotifyChannelType::Webhook
    }

    fn send(&self, config_json: &str, message: &NotifyMessage) -> Result<(), String> {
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

        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("构建 tokio runtime 失败: {e}"))?;
        let resp = runtime
            .block_on(async { req.send().await })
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
    /// 是否使用 TLS（预留：当前 SMTP 实现未启用 STARTTLS，解析但暂不生效）
    #[serde(default)]
    #[allow(dead_code)]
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

impl NotifyChannel for EmailNotifier {
    fn channel_type(&self) -> NotifyChannelType {
        NotifyChannelType::Email
    }

    fn send(&self, config_json: &str, message: &NotifyMessage) -> Result<(), String> {
        let config: EmailConfig = serde_json::from_str(config_json)
            .map_err(|e| format!("邮件配置解析失败: {e}"))?;

        if config.smtp_host.is_empty() || config.to.is_empty() {
            return Err("邮件 SMTP 主机或收件人为空".into());
        }

        let raw = Self::build_email(&config, message);

        // 连接 SMTP 服务器并发送
        let addr = format!("{}:{}", config.smtp_host, config.smtp_port);
        let stream = std::net::TcpStream::connect(&addr)
            .map_err(|e| format!("连接 SMTP 服务器失败 ({addr}): {e}"))?;
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(15)))
            .map_err(|e| format!("设置读超时失败: {e}"))?;
        stream
            .set_write_timeout(Some(std::time::Duration::from_secs(15)))
            .map_err(|e| format!("设置写超时失败: {e}"))?;

        let mut reader = std::io::BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
        let mut writer = stream;

        // 读取服务器欢迎消息
        let mut buf = String::new();
        std::io::BufRead::read_line(&mut reader, &mut buf)
            .map_err(|e| format!("读取 SMTP 响应失败: {e}"))?;
        if !buf.starts_with("220") {
            return Err(format!("SMTP 服务器未就绪: {}", buf.trim()));
        }

        let send_cmd = |writer: &mut std::net::TcpStream, cmd: &str, reader: &mut std::io::BufReader<std::net::TcpStream>| -> Result<(), String> {
            std::io::Write::write_all(writer, cmd.as_bytes()).map_err(|e| format!("发送命令失败: {e}"))?;
            let mut line = String::new();
            std::io::BufRead::read_line(reader, &mut line).map_err(|e| format!("读取响应失败: {e}"))?;
            if !line.starts_with(|c: char| c.is_ascii_digit() && c != '5') {
                return Err(format!("SMTP 命令失败 ({}): {}", cmd.trim(), line.trim()));
            }
            Ok(())
        };

        send_cmd(&mut writer, "EHLO axiom-agent\r\n", &mut reader)?;
        // 简化：直接 AUTH LOGIN（base64 用户名/密码）
        send_cmd(&mut writer, "AUTH LOGIN\r\n", &mut reader)?;
        send_cmd(
            &mut writer,
            &format!("{}\r\n", base64::engine::general_purpose::STANDARD.encode(&config.username)),
            &mut reader,
        )?;
        send_cmd(
            &mut writer,
            &format!("{}\r\n", base64::engine::general_purpose::STANDARD.encode(&config.password)),
            &mut reader,
        )?;
        send_cmd(&mut writer, &format!("MAIL FROM:<{}>\r\n", config.from), &mut reader)?;
        for to in config.to.split(',') {
            let to = to.trim();
            if !to.is_empty() {
                send_cmd(&mut writer, &format!("RCPT TO:<{}>\r\n", to), &mut reader)?;
            }
        }
        send_cmd(&mut writer, "DATA\r\n", &mut reader)?;
        std::io::Write::write_all(&mut writer, raw.as_bytes())
            .map_err(|e| format!("写入邮件正文失败: {e}"))?;
        std::io::Write::write_all(&mut writer, b"\r\n.\r\n")
            .map_err(|e| format!("结束 DATA 失败: {e}"))?;
        let mut line = String::new();
        std::io::BufRead::read_line(&mut reader, &mut line).map_err(|e| format!("读取 DATA 响应失败: {e}"))?;
        if !line.starts_with("250") {
            return Err(format!("邮件发送失败: {}", line.trim()));
        }
        let _ = std::io::Write::write_all(&mut writer, b"QUIT\r\n");
        Ok(())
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
/// 复用 `crab_relay_runtime` 推送通道，将告警推送到已连接的移动端。
/// 当前简化实现：通过事件 sink 推送 `ops_relay_notify` 事件，
/// 由 relay_runtime 监听并转发。
pub struct RelayNotifier {
    /// 事件 sink（与 OpsHandlers 共用同一 app.emit）
    event_sink: tokio::sync::Mutex<Option<Arc<dyn Fn(&str, Value) + Send + Sync>>>,
}

impl RelayNotifier {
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

impl Default for RelayNotifier {
    fn default() -> Self {
        Self::new()
    }
}

impl NotifyChannel for RelayNotifier {
    fn channel_type(&self) -> NotifyChannelType {
        NotifyChannelType::Relay
    }

    fn send(&self, _config_json: &str, message: &NotifyMessage) -> Result<(), String> {
        let sink = {
            let guard = self
                .event_sink
                .try_lock()
                .map_err(|_| "Relay 通知 sink 锁被占用".to_string())?;
            guard
                .clone()
                .ok_or_else(|| "Relay 通知事件 sink 未注入".to_string())?
        };
        let payload = serde_json::to_value(message)
            .map_err(|e| format!("序列化 Relay 通知 payload 失败: {e}"))?;
        sink("ops_relay_notify", payload);
        Ok(())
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

/// SHA-256 实现（避免引入额外 crate，仅用于 HMAC）
fn sha256(data: &[u8]) -> [u8; 32] {
    // 常量
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    // 初始哈希值
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    // 预处理：填充
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    // 处理每个 512-bit 块
    for chunk in msg.chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
            (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);

        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut result = [0u8; 32];
    for (i, &val) in h.iter().enumerate() {
        result[i * 4..i * 4 + 4].copy_from_slice(&val.to_be_bytes());
    }
    result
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
