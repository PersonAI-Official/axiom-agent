//! 客户端插件（plugin）gRPC 连接池（服务器运维模式）
//!
//! 按 `server_id` 缓存 tonic Channel（h2 多路复用，clone 廉价），空闲 10 分钟自动清理，
//! 结构与 `ssh_connection_pool` 保持一致。
//!
//! 鉴权流：`server_id` → `OpsServerMapper` 查连接信息 → `ops_server.credential`（密文）
//! → `credential_crypto` 解密得到**授权码**（仅内存使用，不写日志）→
//! `AuthService.ExchangeToken` 换取访问 Token（带 TTL，按 `server_id` 缓存，临近过期自动重换）→
//! 受保护请求在 gRPC metadata `authorization: Bearer <token>` 中携带 Token。
//!
//! 与 SSH 池的方法签名尽量对称（`exec` / `upload_file` / `download_file` / `test_connection`），
//! 结果类型直接复用 `SshExecResult` / `TestConnectionResult`，便于后续路由层按
//! `auth_type`（`password` / `private_key` / `plugin`）二选一。
//!
//! TLS 说明：插件客户端（axiom-agent-client）已支持 TLS；主系统侧当前使用明文 h2c
//! （`http://` Endpoint），TLS / CA 校验接入为后续项。

use std::collections::HashMap;
use std::io::Write as IoWrite;
use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crab_chatmodel::ToolOutputEmitter;
use crab_storage::OpsServerMapper;
use tonic::metadata::MetadataValue;
use tonic::transport::{Channel, Endpoint};
use tonic::{Code, Request, Status};
use tokio::sync::Mutex;

use crate::config::credential_crypto;
use crate::config::os_probe::{parse_windows_os_info, PROBE_HOSTNAME, PROBE_LINUX, PROBE_WINDOWS};
use crate::config::ssh_connection_pool::{parse_os_info, SshExecResult, TestConnectionResult};
use crate::plugin_proto::auth_service_client::AuthServiceClient;
use crate::plugin_proto::cmd_exec_service_client::CmdExecServiceClient;
use crate::plugin_proto::file_transfer_service_client::FileTransferServiceClient;
use crate::plugin_proto::{
    exec_response, file_upload_request, ExecRequest, ExchangeTokenRequest, FileDownloadRequest,
    FileUploadMetadata, FileUploadRequest,
};

/// 空闲超时时间（10 分钟，与 SSH 池一致）
const IDLE_TIMEOUT: Duration = Duration::from_secs(600);
/// gRPC 连接超时
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// 插件 gRPC 默认端口
pub(crate) const DEFAULT_PLUGIN_PORT: u16 = 50051;
/// Token 提前刷新余量（秒）：剩余有效期不足该值时即重新换取，避免请求途中过期
const TOKEN_REFRESH_MARGIN_SECS: i64 = 30;
/// 文件传输分块大小（64KB，与 SSH 池一致）
const TRANSFER_CHUNK_SIZE: usize = 64 * 1024;

/// Token 缓存条目
#[derive(Debug, Clone)]
struct CachedToken {
    token: String,
    /// 过期时间（Unix 秒，来自 ExchangeTokenResponse）
    expires_at: i64,
}

/// gRPC Channel 持有器
struct PluginChannelHolder {
    channel: Channel,
    last_used: StdMutex<Instant>,
}

/// 客户端插件（plugin）gRPC 连接池
pub struct PluginConnectionPool {
    channels: Arc<Mutex<HashMap<String, Arc<PluginChannelHolder>>>>,
    tokens: Arc<Mutex<HashMap<String, CachedToken>>>,
    ops_server_mapper: Arc<dyn OpsServerMapper>,
    data_dir: PathBuf,
}

impl PluginConnectionPool {
    pub fn new(ops_server_mapper: Arc<dyn OpsServerMapper>, data_dir: impl Into<PathBuf>) -> Self {
        Self {
            channels: Arc::new(Mutex::new(HashMap::new())),
            tokens: Arc::new(Mutex::new(HashMap::new())),
            ops_server_mapper,
            data_dir: data_dir.into(),
        }
    }

    /// 解析 server_id → (host, port, 授权码明文)（ops_server.credential 为密文，此处解密）
    async fn resolve(&self, server_id: &str) -> Result<(String, u16, String), String> {
        let po = self
            .ops_server_mapper
            .get_by_id(server_id)
            .await
            .map_err(|e| format!("查询服务器失败: {e}"))?
            .ok_or_else(|| "服务器不存在".to_string())?;
        let encrypted = po
            .credential
            .clone()
            .filter(|c| !c.is_empty())
            .ok_or_else(|| "服务器未配置凭证（plugin 方式需在凭证中保存授权码）".to_string())?;
        let auth_code = credential_crypto::decrypt_server_credential(&self.data_dir, &encrypted)
            .map_err(|e| format!("凭证解密失败: {e}"))?;
        let port = if po.port > 0 {
            po.port as u16
        } else {
            DEFAULT_PLUGIN_PORT
        };
        Ok((po.host.clone(), port, auth_code))
    }

    /// 取缓存 Channel，不存在则新建连接；顺带清扫空闲超时 Channel 与对应 Token
    async fn get_or_connect(&self, server_id: &str) -> Result<Arc<PluginChannelHolder>, String> {
        {
            let mut channels = self.channels.lock().await;
            let now = Instant::now();
            let mut evicted: Vec<String> = Vec::new();
            channels.retain(|sid, holder| {
                let alive = now.duration_since(*holder.last_used.lock().unwrap()) < IDLE_TIMEOUT;
                if !alive {
                    evicted.push(sid.clone());
                }
                alive
            });
            if let Some(holder) = channels.get(server_id) {
                *holder.last_used.lock().unwrap() = now;
                return Ok(holder.clone());
            }
            // 被清扫的 Channel 其 Token 一并清除，避免地址变更后误用旧 Token
            if !evicted.is_empty() {
                let mut tokens = self.tokens.lock().await;
                for sid in evicted {
                    tokens.remove(&sid);
                }
            }
        }

        let (host, port, _) = self.resolve(server_id).await?;
        let url = endpoint_url(&host, port);
        let channel = Endpoint::new(url.clone())
            .map_err(|e| format!("插件地址非法 {url}: {e}"))?
            .connect_timeout(CONNECT_TIMEOUT)
            .connect()
            .await
            .map_err(|e| format!("连接插件服务失败 {url}: {e}"))?;

        let holder = Arc::new(PluginChannelHolder {
            channel,
            last_used: StdMutex::new(Instant::now()),
        });
        let mut channels = self.channels.lock().await;
        channels.insert(server_id.to_string(), holder.clone());
        Ok(holder)
    }

    /// 确保持有有效 Token：缓存新鲜则直接返回，否则用授权码调 ExchangeToken 换新并缓存
    async fn ensure_token(&self, server_id: &str, channel: &Channel) -> Result<String, String> {
        let now = now_unix_secs();
        {
            let tokens = self.tokens.lock().await;
            if let Some(cached) = tokens.get(server_id) {
                if token_fresh(cached.expires_at, now) {
                    return Ok(cached.token.clone());
                }
            }
        }

        // 授权码从 credential 解密得到（仅用于本次交换，不缓存明文）
        let (_, _, auth_code) = self.resolve(server_id).await?;
        let mut client = AuthServiceClient::new(channel.clone());
        let resp = client
            .exchange_token(Request::new(ExchangeTokenRequest { auth_code }))
            .await
            .map_err(|e| map_exchange_error(&e))?
            .into_inner();

        let cached = CachedToken {
            token: resp.token,
            expires_at: resp.expires_at,
        };
        let token = cached.token.clone();
        let mut tokens = self.tokens.lock().await;
        tokens.insert(server_id.to_string(), cached);
        Ok(token)
    }

    /// 构造携带 Token 的 gRPC 请求（metadata: `authorization: Bearer <token>`）
    fn authed_request<T>(message: T, token: &str) -> Result<Request<T>, String> {
        let mut request = Request::new(message);
        let value = MetadataValue::try_from(format!("Bearer {token}"))
            .map_err(|e| format!("Token 构造 metadata 失败: {e}"))?;
        request.metadata_mut().insert("authorization", value);
        Ok(request)
    }

    /// 请求返回 Unauthenticated 时的统一处理：清除缓存 Token，下次调用自动重新换取
    async fn on_unauthenticated(&self, server_id: &str, status: &Status) -> String {
        let mut tokens = self.tokens.lock().await;
        tokens.remove(server_id);
        format!("插件鉴权失败（Token 已失效）: {}", status.message())
    }

    /// 将 gRPC 错误映射为可读错误；Unauthenticated 顺带清除 Token 缓存
    async fn map_call_error(&self, server_id: &str, status: Status) -> String {
        if status.code() == Code::Unauthenticated {
            return self.on_unauthenticated(server_id, &status).await;
        }
        format!("插件调用失败: {}", status.message())
    }

    /// 在指定服务器的插件上执行命令，聚合返回 stdout/stderr/exit_code
    ///
    /// `timeout_secs` 为服务端执行超时（None 时用插件默认 300s）；
    /// `on_output` 可选：执行期间 stdout/stderr 增量实时回调（与 SSH 池约定一致，
    /// 参数为 `(增量, 流类型)`，流类型为 `stdout` / `stderr`）。
    pub async fn exec(
        &self,
        server_id: &str,
        command: &str,
        timeout_secs: Option<i32>,
        on_output: Option<ToolOutputEmitter>,
    ) -> Result<SshExecResult, String> {
        let holder = self.get_or_connect(server_id).await?;
        let token = self.ensure_token(server_id, &holder.channel).await?;
        let started = Instant::now();

        let mut client = CmdExecServiceClient::new(holder.channel.clone());
        let request = Self::authed_request(
            ExecRequest {
                command: command.to_string(),
                working_dir: String::new(),
                env: Default::default(),
                timeout_seconds: timeout_secs.unwrap_or(0),
            },
            &token,
        )?;
        let mut stream = match client.execute(request).await {
            Ok(resp) => resp.into_inner(),
            Err(e) => return Err(self.map_call_error(server_id, e).await),
        };

        let mut stdout = String::new();
        let mut stderr = String::new();
        let mut exit_code = -1;
        loop {
            let item = match stream.message().await {
                Ok(Some(item)) => item,
                Ok(None) => break,
                Err(e) => return Err(self.map_call_error(server_id, e).await),
            };
            match item.output {
                Some(exec_response::Output::Stdout(text)) => {
                    stdout.push_str(&text);
                    if let Some(cb) = &on_output {
                        cb(&text, "stdout");
                    }
                }
                Some(exec_response::Output::Stderr(text)) => {
                    stderr.push_str(&text);
                    if let Some(cb) = &on_output {
                        cb(&text, "stderr");
                    }
                }
                None => {}
            }
            if item.finished {
                exit_code = item.exit_code;
            }
        }
        *holder.last_used.lock().unwrap() = Instant::now();
        Ok(SshExecResult {
            stdout,
            stderr,
            exit_code,
            duration_ms: started.elapsed().as_millis() as u64,
        })
    }

    /// 上传本地文件到服务器（FileTransferService.Upload，客户端流式）
    ///
    /// 通过 `progress` 回调上报已传输字节数与总字节数（与 SSH 池一致）。
    pub async fn upload_file(
        &self,
        server_id: &str,
        local_path: &str,
        remote_path: &str,
        progress: Option<Arc<dyn Fn(u64, u64) + Send + Sync>>,
    ) -> Result<(), String> {
        let holder = self.get_or_connect(server_id).await?;
        let token = self.ensure_token(server_id, &holder.channel).await?;

        let data = std::fs::read(local_path)
            .map_err(|e| format!("读取本地文件失败 {local_path}: {e}"))?;
        let total = data.len() as u64;

        // 首条消息为文件元信息，后续为 64KB 内容块（分块读取，每块后回调进度）
        let metadata = FileUploadRequest {
            payload: Some(file_upload_request::Payload::Metadata(FileUploadMetadata {
                file_path: remote_path.to_string(),
                file_mode: 0o644,
                overwrite: true,
                total_size: total,
            })),
        };
        let mut sent: u64 = 0;
        let mut messages = Vec::with_capacity((data.len() / TRANSFER_CHUNK_SIZE) + 2);
        messages.push(metadata);
        for chunk in data.chunks(TRANSFER_CHUNK_SIZE) {
            messages.push(FileUploadRequest {
                payload: Some(file_upload_request::Payload::Content(chunk.to_vec())),
            });
            sent += chunk.len() as u64;
            if let Some(ref cb) = progress {
                cb(sent, total);
            }
        }

        let mut client = FileTransferServiceClient::new(holder.channel.clone());
        let request = Self::authed_request(tokio_stream::iter(messages), &token)?;
        match client.upload(request).await {
            Ok(resp) => {
                let info = resp.into_inner();
                tracing::info!(
                    file_path = info.file_path,
                    size = info.size,
                    "插件文件上传完成"
                );
                *holder.last_used.lock().unwrap() = Instant::now();
                Ok(())
            }
            Err(e) => Err(self.map_call_error(server_id, e).await),
        }
    }

    /// 从服务器下载文件到本地（FileTransferService.Download，服务端流式）
    ///
    /// 通过 `progress` 回调上报已接收字节数与总字节数（与 SSH 池一致）。
    pub async fn download_file(
        &self,
        server_id: &str,
        remote_path: &str,
        local_path: &str,
        progress: Option<Arc<dyn Fn(u64, u64) + Send + Sync>>,
    ) -> Result<(), String> {
        let holder = self.get_or_connect(server_id).await?;
        let token = self.ensure_token(server_id, &holder.channel).await?;

        let mut client = FileTransferServiceClient::new(holder.channel.clone());
        let request = Self::authed_request(
            FileDownloadRequest {
                file_path: remote_path.to_string(),
                offset: 0,
                max_chunk_size: TRANSFER_CHUNK_SIZE as u32,
            },
            &token,
        )?;
        let mut stream = match client.download(request).await {
            Ok(resp) => resp.into_inner(),
            Err(e) => return Err(self.map_call_error(server_id, e).await),
        };

        let mut file = std::fs::File::create(local_path)
            .map_err(|e| format!("创建本地文件失败 {local_path}: {e}"))?;
        let mut received: u64 = 0;
        let mut total: u64 = 0;
        loop {
            let item = match stream.message().await {
                Ok(Some(item)) => item,
                Ok(None) => break,
                Err(e) => return Err(self.map_call_error(server_id, e).await),
            };
            if total == 0 && item.total_size > 0 {
                total = item.total_size;
            }
            if !item.content.is_empty() {
                file.write_all(&item.content)
                    .map_err(|e| format!("写入本地文件失败 {local_path}: {e}"))?;
                received += item.content.len() as u64;
                if let Some(ref cb) = progress {
                    cb(received, total);
                }
            }
            if item.finished {
                break;
            }
        }
        file.flush()
            .map_err(|e| format!("刷新本地文件失败 {local_path}: {e}"))?;
        *holder.last_used.lock().unwrap() = Instant::now();
        Ok(())
    }

    /// 连接测试：ExchangeToken 换取 Token 后执行探测命令识别系统信息
    ///
    /// 探测按「Linux 优先、Windows 回退」两段式进行（见 `os_probe`）：
    /// 目标 OS 事先未知，先发 Linux 探测命令，命令非零退出（典型为 Windows 目标，
    /// 插件端以 `cmd.exe /C` 执行命令）时回退 Windows 探测；exec 往返本身失败
    /// （连接/鉴权问题）不回退。
    ///
    /// 与 SSH 池约定一致：连接/执行失败不返回 Err，而是 `ok=false` + `error`，
    /// 便于调用方统一回写状态。
    pub async fn test_connection(&self, server_id: &str) -> Result<TestConnectionResult, String> {
        let started = Instant::now();
        let probe = match self.exec(server_id, PROBE_LINUX, None, None).await {
            Ok(result) if result.exit_code == 0 => {
                let distro = parse_os_info(&result.stdout);
                Ok((result, distro))
            }
            Ok(_) => match self.exec(server_id, PROBE_WINDOWS, None, None).await {
                Ok(result) if result.exit_code == 0 => {
                    let distro = parse_windows_os_info(&result.stdout);
                    Ok((result, distro))
                }
                Ok(result) => Err(format!(
                    "探测命令执行失败 (exit={}): {}",
                    result.exit_code, result.stderr
                )),
                Err(e) => Err(e),
            },
            Err(e) => Err(e),
        };
        match probe {
            Ok((_, distro)) => {
                // 主机名探测（失败不影响整体测试结果）
                let hostname = self
                    .exec(server_id, PROBE_HOSTNAME, None, None)
                    .await
                    .map(|r| {
                        if r.exit_code == 0 {
                            r.stdout.trim().to_string()
                        } else {
                            String::new()
                        }
                    })
                    .unwrap_or_default();
                Ok(TestConnectionResult {
                    ok: true,
                    latency_ms: started.elapsed().as_millis() as u64,
                    distro,
                    hostname,
                    error: None,
                })
            }
            Err(e) => Ok(TestConnectionResult {
                ok: false,
                latency_ms: started.elapsed().as_millis() as u64,
                distro: String::new(),
                hostname: String::new(),
                error: Some(e),
            }),
        }
    }

    /// 断开指定服务器的 Channel 并清除其 Token 缓存
    pub async fn disconnect(&self, server_id: &str) {
        let mut channels = self.channels.lock().await;
        channels.remove(server_id);
        let mut tokens = self.tokens.lock().await;
        tokens.remove(server_id);
    }

    /// 断开全部连接并清空 Token 缓存
    pub async fn disconnect_all(&self) {
        let mut channels = self.channels.lock().await;
        channels.clear();
        let mut tokens = self.tokens.lock().await;
        tokens.clear();
    }
}

/// 构造插件 gRPC Endpoint URL（明文 h2c；TLS 为后续项，见模块文档）
fn endpoint_url(host: &str, port: u16) -> String {
    let port = if port > 0 { port } else { DEFAULT_PLUGIN_PORT };
    format!("http://{host}:{port}")
}

/// 当前 Unix 秒
fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

/// Token 是否仍然新鲜（剩余有效期大于提前刷新余量）
fn token_fresh(expires_at: i64, now_secs: i64) -> bool {
    expires_at > now_secs + TOKEN_REFRESH_MARGIN_SECS
}

/// ExchangeToken 失败错误映射：引导用户回目标主机处理授权码
fn map_exchange_error(status: &Status) -> String {
    match status.code() {
        // 服务端对「授权码无效」与「授权码已过期」均返回 PermissionDenied
        Code::PermissionDenied => format!(
            "授权码已过期或无效，请在目标主机重新生成授权码并更新服务器凭证（{}）",
            status.message()
        ),
        Code::FailedPrecondition => format!(
            "插件授权码未初始化，请先在目标主机完成初始化（{}）",
            status.message()
        ),
        Code::Unavailable => format!("插件服务暂不可用（{}）", status.message()),
        _ => format!("换取插件 Token 失败: {}", status.message()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_token_fresh() {
        let now = 1_000_000i64;
        // 剩余有效期大于刷新余量：新鲜
        assert!(token_fresh(now + TOKEN_REFRESH_MARGIN_SECS + 1, now));
        // 剩余有效期恰好等于 / 小于刷新余量：视为过期，触发重换
        assert!(!token_fresh(now + TOKEN_REFRESH_MARGIN_SECS, now));
        assert!(!token_fresh(now, now));
        // 已过期
        assert!(!token_fresh(now - 1, now));
    }

    #[test]
    fn test_endpoint_url() {
        assert_eq!(endpoint_url("192.168.1.10", 50051), "http://192.168.1.10:50051");
        // port<=0（ops_server 未配置端口）时回退默认端口
        assert_eq!(endpoint_url("192.168.1.10", 0), "http://192.168.1.10:50051");
    }

    #[test]
    fn test_map_exchange_error() {
        // 授权码无效 / 过期：提示重新生成并更新凭证
        let err = map_exchange_error(&Status::permission_denied("授权码已过期，请重置授权码"));
        assert!(err.contains("重新生成授权码"), "got: {err}");
        assert!(err.contains("授权码已过期"), "got: {err}");
        // 授权码未初始化
        let err = map_exchange_error(&Status::failed_precondition("授权码未初始化"));
        assert!(err.contains("授权码未初始化"), "got: {err}");
        // 服务不可用
        let err = map_exchange_error(&Status::unavailable("connection refused"));
        assert!(err.contains("暂不可用"), "got: {err}");
        // 其他错误：透传 message
        let err = map_exchange_error(&Status::internal("boom"));
        assert!(err.contains("boom"), "got: {err}");
    }

    #[test]
    fn test_authed_request_carries_token() {
        let req = PluginConnectionPool::authed_request(
            ExchangeTokenRequest {
                auth_code: "x".to_string(),
            },
            "test-token",
        )
        .unwrap();
        let value = req.metadata().get("authorization").unwrap().to_str().unwrap();
        assert_eq!(value, "Bearer test-token");
    }
}
