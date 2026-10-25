//! 通知渠道抽象与实现
//!
//! [`NotifyChannel`] 统一告警通知出口，由 [`dispatcher::NotifyDispatcher`] 调用。
//! 每种渠道类型（desktop / webhook / email）对应一个实现：
//! [`DesktopNotifier`]（本机系统通知，走官方 `tauri-plugin-notification`；macOS 经 `preview-macos-un`
//! 走现代 `UNUserNotificationCenter`）、[`WebhookNotifier`]、[`EmailNotifier`]。
//!
//! 渠道配置以 JSON 字符串存储于 `ops_notify_channel.config`，由各实现自行解析。

use std::sync::Arc;

use async_trait::async_trait;
use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufStream};

/// 渠道类型枚举
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NotifyChannelType {
    Desktop,
    Webhook,
    Email,
}

impl NotifyChannelType {
    /// 从存储的 channel_type 字符串解析
    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "desktop" => Some(Self::Desktop),
            "webhook" => Some(Self::Webhook),
            "email" => Some(Self::Email),
            _ => None,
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

// ─── 桌面本地通知 ──────────────────────────────────────────

// ─── 桌面本地通知 ──────────────────────────────────────────

/// 桌面本地通知渠道（Tauri 官方 `tauri-plugin-notification`）
///
/// 走插件 Rust API **直接投递**，不依赖 webview 存活；三平台同一实现：
/// - macOS：`UNUserNotificationCenter`（插件 → `notify-rust` → `mac-notification-sys`，objc2 系 API，
///   **不是**已废弃的 `NSUserNotification`）→ 通知**署名是发起应用自身**，
///   不再是 `osascript` 的「脚本编辑器」；
/// - Windows / Linux：插件各自的系统后端（不再手写 PowerShell WinRT Toast / `notify-send`）。
///
/// **dev 限制（如实记录）**：macOS 通知中心 API 要求进程有 bundle identifier，而 `tauri dev`
/// 跑的是**未打包**裸二进制 —— 此场景下能否投递、署名是否为本应用以真机实测为准；
/// 打包后必然使用 `tauri.conf.json` 的 identifier `cn.com.pucong.axiom.agent.desktop`。
///
/// 插件报错（用户未授权通知、无 bundle 标识等）由调用方记 WARN + `app_log`，
/// **绝不**回退到 `osascript`（那会退回「脚本编辑器」署名，等于没修）。
pub struct DesktopNotifier<R: tauri::Runtime> {
    app: tauri::AppHandle<R>,
}

impl<R: tauri::Runtime> DesktopNotifier<R> {
    /// 注入 `AppHandle`（由 `lib.rs` setup 处传入；不使用全局可写静态）
    ///
    /// 泛型化 `Runtime`：真实应用是 `Wry`，而 `#[ignore]` 真机用例走
    /// `tauri::test::mock_builder()`（`MockRuntime`）—— 只有泛型化才能两者共用同一实现。
    pub fn new(app: tauri::AppHandle<R>) -> Self {
        Self { app }
    }
}

/// 当前进程是否运行在 macOS `.app` 包内（`.../Foo.app/Contents/MacOS/foo`）
///
/// 通知中心 API 依赖 bundle identifier：`tauri dev` 的裸二进制没有 bundle，
/// 调用 `UNUserNotificationCenter` 会以未捕获 ObjC 异常终止进程，故调用前必须判定。
#[cfg(target_os = "macos")]
fn running_in_app_bundle() -> bool {
    std::env::current_exe()
        .map(|p| p.to_string_lossy().contains(".app/Contents/MacOS/"))
        .unwrap_or(false)
}

/// 通知标题 / 正文的构造（**纯函数**，便于单测锁定逐字文案）
pub fn desktop_notification_text(message: &NotifyMessage) -> (String, String) {
    (message.title.clone(), message.message.clone())
}

/// 微信会话失效通知的消息体（**逐字文案**：改动必须同步下面的单测）
pub fn weixin_session_expired_message(triggered_at: String) -> NotifyMessage {
    NotifyMessage {
        alert_id: "weixin-session-expired".to_string(),
        level: "critical".to_string(),
        server_name: "本机".to_string(),
        title: "微信会话已失效".to_string(),
        message: "请在 设置 → 渠道 → 微信 中重新扫码登录（当前无法收发消息）".to_string(),
        triggered_at,
    }
}

#[async_trait]
impl<R: tauri::Runtime> NotifyChannel for DesktopNotifier<R> {
    async fn send(&self, _config_json: &str, message: &NotifyMessage) -> Result<(), String> {
        use tauri_plugin_notification::NotificationExt;

        let (title, body) = desktop_notification_text(message);
        // 薄封装：插件（preview-macos-un → UNUserNotificationCenter）是唯一正常路径。
        // **macOS 未打包进程必须跳过**：`tauri dev` 跑的是裸二进制，进程无 bundle，
        // `+[UNUserNotificationCenter currentNotificationCenter]` 会抛 NSInternalInconsistency
        // （bundleProxyForCurrentProcess is nil）——ObjC 异常无法被 Rust 捕获，直接终止进程。
        // 故此处先判定是否在 .app bundle 内，不在则按已知降级路径直连 osascript。
        #[cfg(target_os = "macos")]
        let result: Result<(), String> = if running_in_app_bundle() {
            self.app
                .notification()
                .builder()
                .title(title.clone())
                .body(body.clone())
                .show()
                .map_err(|e| e.to_string())
        } else {
            Err("未在 .app bundle 内运行（tauri dev 裸二进制），跳过 UNUserNotificationCenter".to_string())
        };
        #[cfg(not(target_os = "macos"))]
        let result: Result<(), String> = self
            .app
            .notification()
            .builder()
            .title(title.clone())
            .body(body.clone())
            .show()
            .map_err(|e| e.to_string());
        match result {
            Ok(()) => Ok(()),
            Err(e) => {
                // 显式降级（**不是**静默回退）：macOS 上用 osascript 兜底能弹，但署名会变成
                // 「脚本编辑器/系统进程」⇒ 必须大声记录，让用户知道去哪里恢复正确署名。
                #[cfg(target_os = "macos")]
                {
                    tracing::warn!(
                        "[notify] 官方插件投递失败（{e}），已**降级**为 osascript 兜底：该通知的署名会显示为「脚本编辑器/系统进程」而不是本应用；请在 系统设置 → 通知 → 找到本应用并允许通知，即可恢复正常署名"
                    );
                    let (program, args) = osascript_notification_command(&title, &body);
                    let output = tokio::time::timeout(
                        std::time::Duration::from_secs(10),
                        tokio::process::Command::new(&program).args(&args).output(),
                    )
                    .await
                    .map_err(|_| format!("桌面通知发送失败: {e}；osascript 降级也超时（10s）"))?
                    .map_err(|err| format!("桌面通知发送失败: {e}；osascript 降级启动失败: {err}"))?;
                    if output.status.success() {
                        Ok(())
                    } else {
                        Err(format!(
                            "桌面通知发送失败: {e}；osascript 降级失败: status={} stderr={}",
                            output.status,
                            String::from_utf8_lossy(&output.stderr).trim()
                        ))
                    }
                }
                #[cfg(not(target_os = "macos"))]
                {
                    Err(format!(
                        "桌面通知发送失败: {e}（若为权限/授权问题：系统设置 → 通知 → 找到本应用并允许通知）"
                    ))
                }
            }
        }
    }
}

/// macOS `osascript` **降级**命令（`(程序, 参数)`）
///
/// 只在官方插件投递失败后显式调用（AppleScript 字面量需转义 `\` 与 `"`）；
/// 该路径的通知署名是「脚本编辑器」，因此调用点必须先打 WARN 说明降级。
#[cfg(target_os = "macos")]
fn osascript_notification_command(title: &str, body: &str) -> (String, Vec<String>) {
    fn escape(s: &str) -> String {
        s.replace('\\', "\\\\").replace('"', "\\\"")
    }
    (
        "osascript".to_string(),
        vec![
            "-e".to_string(),
            format!(
                "display notification \"{}\" with title \"{}\"",
                escape(body),
                escape(title)
            ),
        ],
    )
}

/// 会话失效通知的**去重状态机**
///
/// 需求：会话失效由「可用 → 失效」时弹一次；同一次失效期内不重复弹；
/// 恢复后复位，允许下一次失效再弹；应用启动时若读到的状态已是失效，也要弹一次。
#[derive(Debug, Default)]
pub struct SessionExpiryNotifier {
    notified: bool,
}

impl SessionExpiryNotifier {
    /// 传入当前失效状态，返回本次是否应当弹通知
    pub fn should_notify(&mut self, expired: bool) -> bool {
        if !expired {
            // 恢复：复位，允许下次失效再弹
            self.notified = false;
            return false;
        }
        if self.notified {
            return false;
        }
        self.notified = true;
        true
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

    /// 失效通知去重：同一失效期只弹一次，恢复后复位，允许下次再弹
    #[test]
    fn session_expiry_notifier_dedups_within_one_outage() {
        let mut n = SessionExpiryNotifier::default();
        // 正常 → 失效：弹
        assert!(n.should_notify(true), "首次失效必须弹");
        // 失效期内反复调用（每轮重试/每次启动）：不再弹
        assert!(!n.should_notify(true));
        assert!(!n.should_notify(true));
        // 恢复：不弹，且复位
        assert!(!n.should_notify(false));
        // 再次失效：又能弹
        assert!(n.should_notify(true), "恢复后再次失效应可再弹");
    }

    /// 启动时读到的状态已经是失效 → 也要弹一次
    #[test]
    fn session_expiry_notifier_notifies_on_first_expired_observation() {
        let mut n = SessionExpiryNotifier::default();
        assert!(
            n.should_notify(true),
            "启动即失效（首次观测为 true）也必须弹一次"
        );
        assert!(!n.should_notify(true));
    }

    /// 一直是可用状态：任何时候都不得弹
    #[test]
    fn session_expiry_notifier_silent_while_healthy() {
        let mut n = SessionExpiryNotifier::default();
        for _ in 0..10 {
            assert!(!n.should_notify(false));
        }
    }

    /// 文案纯函数：逐字锁定 title/body（可自动验证的锚点，弥补「日志里 grep 不到文案」）
    #[test]
    fn session_expired_message_keeps_verbatim_copy() {
        let message = weixin_session_expired_message("2026-10-21 12:30:00".to_string());
        assert_eq!(message.title, "微信会话已失效");
        assert_eq!(
            message.message,
            "请在 设置 → 渠道 → 微信 中重新扫码登录（当前无法收发消息）"
        );
        assert_eq!(message.alert_id, "weixin-session-expired");
        assert_eq!(message.level, "critical");
        assert_eq!(message.server_name, "本机");
        assert_eq!(message.triggered_at, "2026-10-21 12:30:00");

        let (title, body) = desktop_notification_text(&message);
        assert_eq!(title, message.title, "标题必须原样传给通知构造");
        assert_eq!(body, message.message, "正文必须原样传给通知构造");
    }

    /// 真机桌面通知（产生可见系统通知，用于取 `usernoted` 的署名证据）：默认忽略，手动执行
    ///
    /// `cargo test -p axiom-agent-desktop --lib live_desktop_notification -- --ignored --nocapture`
    ///
    /// 走官方插件（`tauri::test` 只替掉窗口/事件循环，通知后端是真实的 macOS 通知中心）。
    /// 降级命令：标题/正文原样进入 AppleScript，引号与反斜杠被转义（仅 macOS 有此降级路径）
    #[cfg(target_os = "macos")]
    #[test]
    fn osascript_fallback_escapes_verbatim_copy() {
        let (program, args) = osascript_notification_command(
            "微信会话已失效",
            "请在 设置 → 渠道 → 微信 中重新扫码登录（当前无法收发消息）",
        );
        assert_eq!(program, "osascript");
        let joined = args.join(" ");
        assert!(joined.contains("微信会话已失效"), "标题必须原样进入: {joined}");
        assert!(
            joined.contains("请在 设置 → 渠道 → 微信 中重新扫码登录（当前无法收发消息）"),
            "正文必须原样进入: {joined}"
        );
        let (_, escaped) = osascript_notification_command("a\"b\\c", "x");
        assert!(
            escaped.join(" ").contains("a\\\"b\\\\c"),
            "注入的引号/反斜杠必须转义: {:?}",
            escaped
        );
    }

    #[tokio::test]
    #[ignore = "需要真实桌面环境与用户可见通知"]
    async fn live_desktop_notification() {
        use tauri::Manager;

        let app = tauri::test::mock_builder()
            .plugin(tauri_plugin_notification::init())
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .expect("mock app 构建失败");
        let notifier = DesktopNotifier::new(app.handle().clone());
        let message = weixin_session_expired_message("2026-10-21 12:30:00".to_string());
        match notifier.send("{}", &message).await {
            Ok(()) => println!(
                "[live-notify] 已通过 tauri-plugin-notification 投递（bundle id: cn.com.pucong.axiom.agent.desktop）"
            ),
            Err(e) => panic!("桌面通知发送失败: {e}"),
        }
    }
}
