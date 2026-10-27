//! SSH 连接池（服务器运维模式）
//!
//! 按 `server_id` 缓存 SSH 会话，空闲 10 分钟自动断开。
//! 基于 `russh`（纯 Rust 原生异步 SSH 实现），连接与会话直接在 tokio
//! 运行时上异步执行，无需 `spawn_blocking`；同一会话可并发执行多条命令
//! （每条命令/传输独立开 channel）。
//!
//! 凭证流：`server_id` → `OpsServerMapper` 查连接信息 → `ops_server.credential`（密文）
//! → `credential_crypto` 解密 → 密码/私钥明文（仅内存使用，不写日志）。
//!
//! 路由：作为远程操作的统一门面，`auth_type == "plugin"` 的服务器委托给
//! [`PluginConnectionPool`]（gRPC 插件通道），其余 auth_type 走本池的 SSH 路径。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use crab_chatmodel::ToolOutputEmitter;
use crab_storage::{OpsServerMapper, OpsServerPo};
use russh::keys::{PrivateKeyWithHashAlg, PrivateKey as SshPrivateKey};
use russh_sftp::client::SftpSession;
use russh_sftp::protocol::OpenFlags;
use serde::Serialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::Mutex;

use crate::config::credential_crypto;
use crate::config::os_probe::{parse_windows_os_info, PROBE_HOSTNAME, PROBE_LINUX, PROBE_WINDOWS};
use crate::config::plugin_connection_pool::PluginConnectionPool;

/// 空闲超时时间（10 分钟）
const IDLE_TIMEOUT: Duration = Duration::from_secs(600);
/// TCP 连接超时
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// SSH 命令执行结果
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SshExecResult {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
    pub duration_ms: u64,
}

/// SSH 连接测试结果
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TestConnectionResult {
    pub ok: bool,
    pub latency_ms: u64,
    pub distro: String,
    /// 主机名（`hostname` 命令探测；识别失败为空串）
    pub hostname: String,
    pub error: Option<String>,
}

/// SSH 会话持有器：russh 客户端连接句柄
///
/// `Handle` 可并发开多个 channel（exec/SFTP 各自独立），无需互斥串行化。
/// `last_used` 用标准库 Mutex（仅纳秒级读写，且在 retain 闭包等同步上下文中访问）。
pub(crate) struct SshSessionHolder {
    pub(crate) handle: russh::client::Handle<SshHostKeyHandler>,
    last_used: StdMutex<Instant>,
}

/// SSH 连接池（远程操作统一门面：auth_type=plugin 时委托 plugin_pool 走 gRPC 插件通道）
pub struct SshConnectionPool {
    sessions: Arc<Mutex<HashMap<String, Arc<SshSessionHolder>>>>,
    plugin_pool: PluginConnectionPool,
    ops_server_mapper: Arc<dyn OpsServerMapper>,
    known_hosts_path: PathBuf,
    data_dir: PathBuf,
}

impl SshConnectionPool {
    pub fn new(
        ops_server_mapper: Arc<dyn OpsServerMapper>,
        known_hosts_path: impl Into<PathBuf>,
        data_dir: impl Into<PathBuf>,
    ) -> Self {
        let data_dir = data_dir.into();
        Self {
            sessions: Arc::new(Mutex::new(HashMap::new())),
            // 与 SSH 池共用同一 mapper 与 data_dir（凭证解密主密钥位于 data_dir）
            plugin_pool: PluginConnectionPool::new(ops_server_mapper.clone(), data_dir.clone()),
            ops_server_mapper,
            known_hosts_path: known_hosts_path.into(),
            data_dir,
        }
    }

    /// 仅加载 server_id 对应的 ops_server 记录（不解密凭证）
    async fn load_po(&self, server_id: &str) -> Result<OpsServerPo, String> {
        self.ops_server_mapper
            .get_by_id(server_id)
            .await
            .map_err(|e| format!("查询服务器失败: {e}"))?
            .ok_or_else(|| "服务器不存在".to_string())
    }

    /// 解析 server_id → (服务器连接信息, 凭证明文)（ops_server.credential 为密文，此处解密）
    async fn resolve(&self, server_id: &str) -> Result<(OpsServerPo, String), String> {
        let po = self.load_po(server_id).await?;
        let encrypted = po
            .credential
            .clone()
            .filter(|c| !c.is_empty())
            .ok_or_else(|| "服务器未配置凭证".to_string())?;
        let credential = credential_crypto::decrypt_server_credential(&self.data_dir, &encrypted)
            .map_err(|e| format!("凭证解密失败: {e}"))?;
        Ok((po, credential))
    }

    /// 取缓存会话，不存在则新建连接；顺带清扫空闲超时会话
    async fn get_or_connect(&self, server_id: &str) -> Result<Arc<SshSessionHolder>, String> {
        {
            let mut sessions = self.sessions.lock().await;
            let now = Instant::now();
            sessions.retain(|_, holder| {
                now.duration_since(*holder.last_used.lock().unwrap()) < IDLE_TIMEOUT
            });
            if let Some(holder) = sessions.get(server_id) {
                *holder.last_used.lock().unwrap() = now;
                return Ok(holder.clone());
            }
        }

        let (po, credential) = self.resolve(server_id).await?;
        let holder = Arc::new(SshSessionHolder {
            handle: establish_session(&po, &credential, &self.known_hosts_path).await?,
            last_used: StdMutex::new(Instant::now()),
        });
        let mut sessions = self.sessions.lock().await;
        sessions.insert(server_id.to_string(), holder.clone());
        Ok(holder)
    }

    /// 判断目标服务器是否为 Windows
    ///
    /// 优先使用连接测试回写的 `distro`（插件目标为 `Windows 10.0.26200 AMD64` 之类），
    /// `distro` 为空或只有架构标记（如 `AMD64`，旧版本连接测试解析版本号失败时的
    /// 遗留回写）时发一次 Windows 探测命令；探测往返失败按非 Windows 处理（与
    /// `os_probe` 的判定口径一致）。
    pub async fn server_is_windows(&self, server_id: &str, distro: &str) -> bool {
        let distro = distro.trim();
        if !distro.is_empty() && !crate::config::os_probe::is_arch_only_distro(distro) {
            return crate::config::os_probe::is_windows_distro(distro);
        }
        self.exec(server_id, crate::config::os_probe::PROBE_WINDOWS, None)
            .await
            .map(|r| r.exit_code == 0)
            .unwrap_or(false)
    }

    /// 在指定服务器上执行命令
    ///
    /// `on_output` 可选：命令执行期间 stdout/stderr 增量实时回调（TOOL_CALL_CHUNK 通道），
    /// 参数为 `(增量, 流类型)`，流类型约定 `stdout` / `stderr`。
    pub async fn exec(
        &self,
        server_id: &str,
        command: &str,
        on_output: Option<ToolOutputEmitter>,
    ) -> Result<SshExecResult, String> {
        // 按 auth_type 路由：plugin 走 gRPC 插件通道（超时用插件默认，on_output 透传），其余走 SSH
        if self.load_po(server_id).await?.auth_type == "plugin" {
            return self
                .plugin_pool
                .exec(server_id, command, None, on_output)
                .await;
        }
        let holder = self.get_or_connect(server_id).await?;
        let started = Instant::now();
        let (stdout, stderr, exit_code) = exec_on_session(&holder.handle, command, on_output).await?;
        Ok(SshExecResult {
            stdout,
            stderr,
            exit_code,
            duration_ms: started.elapsed().as_millis() as u64,
        })
    }

    /// 打开 SSH 直连通道（direct-tcpip）：本地随机端口 → 远端 host:port
    ///
    /// 用于采集中间件端口只监听 `127.0.0.1` 的场景（办公网直连必然失败）。
    /// 插件通道（auth_type=plugin）没有 SSH 会话，返回 Err 由调用方走原路径。
    pub async fn open_tunnel(
        &self,
        server_id: &str,
        remote_host: &str,
        remote_port: u16,
    ) -> Result<crate::config::ssh_tunnel::SshTunnel, String> {
        if self.load_po(server_id).await?.auth_type == "plugin" {
            return Err("插件通道不支持 SSH 端口转发".to_string());
        }
        let holder = self.get_or_connect(server_id).await?;
        crate::config::ssh_tunnel::spawn_forwarder(
            holder,
            remote_host.to_string(),
            remote_port,
        )
        .await
    }

    /// 连接测试：建立连接并识别操作系统发行版、架构与主机名
    ///
    /// 探测按「Linux 优先、Windows 回退」两段式进行（见 `os_probe`）：
    /// 目标 OS 事先未知，先发 Linux 探测命令，命令非零退出（典型为 Windows 目标）
    /// 时回退 Windows 探测；exec 往返本身失败（连接/鉴权问题）不回退。
    ///
    /// 连接/执行失败不返回 Err，而是 `ok=false` + `error`，便于调用方统一回写状态。
    pub async fn test_connection(&self, server_id: &str) -> Result<TestConnectionResult, String> {
        // 按 auth_type 路由：plugin 走 gRPC 插件通道，其余走 SSH
        if self.load_po(server_id).await?.auth_type == "plugin" {
            return self.plugin_pool.test_connection(server_id).await;
        }
        let started = Instant::now();
        let probe = match self.exec(server_id, PROBE_LINUX, None).await {
            Ok(result) if result.exit_code == 0 => {
                let distro = parse_os_info(&result.stdout);
                Ok((result, distro))
            }
            Ok(_) => match self.exec(server_id, PROBE_WINDOWS, None).await {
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
                // 主机名探测（复用已缓存会话，失败不影响整体测试结果）
                let hostname = self
                    .exec(server_id, PROBE_HOSTNAME, None)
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

    /// 断开指定服务器的连接（SSH 会话缓存与插件 Channel/Token 一并清理）
    pub async fn disconnect(&self, server_id: &str) {
        let holder = {
            let mut sessions = self.sessions.lock().await;
            sessions.remove(server_id)
        };
        if let Some(holder) = holder {
            // 显式发送 SSH disconnect 消息后关闭连接（drop Handle 亦可，但显式断开更干净）
            let _ = holder
                .handle
                .disconnect(russh::Disconnect::ByApplication, "", "English")
                .await;
        }
        self.plugin_pool.disconnect(server_id).await;
    }

    /// 通过 SFTP 上传本地文件到远程服务器
    ///
    /// 异步执行，通过 `progress` 回调上报已传输字节数与总字节数。
    pub async fn upload_file(
        &self,
        server_id: &str,
        local_path: &str,
        remote_path: &str,
        progress: Option<Arc<dyn Fn(u64, u64) + Send + Sync>>,
    ) -> Result<(), String> {
        // 按 auth_type 路由：plugin 走 gRPC 插件通道，其余走 SSH SFTP
        if self.load_po(server_id).await?.auth_type == "plugin" {
            return self
                .plugin_pool
                .upload_file(server_id, local_path, remote_path, progress)
                .await;
        }
        let holder = self.get_or_connect(server_id).await?;
        let local_data = std::fs::read(local_path)
            .map_err(|e| format!("读取本地文件失败 {local_path}: {e}"))?;
        let total = local_data.len() as u64;

        let sftp = open_sftp(&holder.handle).await?;
        // CREATE|WRITE|TRUNCATE + 0o644，与原 ssh2 实现一致
        let mut file = sftp
            .open_with_flags_and_attributes(
                remote_path,
                OpenFlags::CREATE | OpenFlags::WRITE | OpenFlags::TRUNCATE,
                russh_sftp::protocol::FileAttributes {
                    permissions: Some(0o644),
                    ..Default::default()
                },
            )
            .await
            .map_err(|e| format!("打开远程文件失败 {remote_path}: {e}"))?;

        // 分块写入（64KB / 块），每块后回调进度
        const CHUNK: usize = 64 * 1024;
        let mut sent: u64 = 0;
        for chunk in local_data.chunks(CHUNK) {
            file.write_all(chunk)
                .await
                .map_err(|e| format!("写入远程文件失败: {e}"))?;
            sent += chunk.len() as u64;
            if let Some(ref cb) = progress {
                cb(sent, total);
            }
        }
        file.flush()
            .await
            .map_err(|e| format!("刷新远程文件失败: {e}"))?;
        file.shutdown()
            .await
            .map_err(|e| format!("关闭远程文件失败: {e}"))?;
        *holder.last_used.lock().unwrap() = Instant::now();
        Ok(())
    }

    /// 通过 SFTP 下载远程文件到本地
    ///
    /// 异步执行，通过 `progress` 回调上报已接收字节数与总字节数
    /// （总字节数取 SFTP metadata，获取失败为 0）。
    pub async fn download_file(
        &self,
        server_id: &str,
        remote_path: &str,
        local_path: &str,
        progress: Option<Arc<dyn Fn(u64, u64) + Send + Sync>>,
    ) -> Result<(), String> {
        // 按 auth_type 路由：plugin 走 gRPC 插件通道，其余走 SSH SFTP
        if self.load_po(server_id).await?.auth_type == "plugin" {
            return self
                .plugin_pool
                .download_file(server_id, remote_path, local_path, progress)
                .await;
        }
        let holder = self.get_or_connect(server_id).await?;
        let sftp = open_sftp(&holder.handle).await?;
        let mut remote = sftp
            .open(remote_path)
            .await
            .map_err(|e| format!("打开远程文件失败 {remote_path}: {e}"))?;
        let total = remote
            .metadata()
            .await
            .ok()
            .and_then(|m| m.size)
            .unwrap_or(0);

        let mut local = tokio::fs::File::create(local_path)
            .await
            .map_err(|e| format!("创建本地文件失败 {local_path}: {e}"))?;

        // 分块读取（64KB / 块），每块后回调进度
        const CHUNK: usize = 64 * 1024;
        let mut received: u64 = 0;
        loop {
            let mut buf = vec![0u8; CHUNK];
            let n = remote
                .read(&mut buf)
                .await
                .map_err(|e| format!("读取远程文件失败: {e}"))?;
            if n == 0 {
                break;
            }
            local
                .write_all(&buf[..n])
                .await
                .map_err(|e| format!("写入本地文件失败 {local_path}: {e}"))?;
            received += n as u64;
            if let Some(ref cb) = progress {
                cb(received, total);
            }
        }
        local
            .flush()
            .await
            .map_err(|e| format!("刷新本地文件失败: {e}"))?;
        *holder.last_used.lock().unwrap() = Instant::now();
        Ok(())
    }

    /// 断开全部连接（SSH 会话与插件 Channel/Token 一并清空）
    #[allow(dead_code)]
    pub async fn disconnect_all(&self) {
        let holders: Vec<Arc<SshSessionHolder>> = {
            let mut sessions = self.sessions.lock().await;
            sessions.drain().map(|(_, h)| h).collect()
        };
        for holder in holders {
            let _ = holder
                .handle
                .disconnect(russh::Disconnect::ByApplication, "", "English")
                .await;
        }
        self.plugin_pool.disconnect_all().await;
    }
}

/// 在已建立的连接上打开 SFTP 子系统通道
async fn open_sftp(
    handle: &russh::client::Handle<SshHostKeyHandler>,
) -> Result<SftpSession, String> {
    let channel = handle
        .channel_open_session()
        .await
        .map_err(|e| format!("打开 SSH 通道失败: {e}"))?;
    channel
        .request_subsystem(true, "sftp")
        .await
        .map_err(|e| format!("请求 SFTP 子系统失败: {e}"))?;
    SftpSession::new(channel.into_stream())
        .await
        .map_err(|e| format!("创建 SFTP 通道失败: {e}"))
}

/// 校验/记录 SSH 主机密钥（TOFU：首次连接自动记录，变更则拒绝）
///
/// 在 russh 的 `check_server_key` 回调中调用：匹配放行；未记录则写入
/// known_hosts（OpenSSH 格式）后放行；不一致返回 Err（连接失败）。
fn verify_host_key(
    server_key: &russh::keys::PublicKey,
    host: &str,
    port: u16,
    known_hosts_path: &Path,
) -> Result<(), String> {
    if let Some(parent) = known_hosts_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }

    use russh::keys::known_hosts::{check_known_hosts_path, learn_known_hosts_path};
    match check_known_hosts_path(host, port, server_key, known_hosts_path) {
        Ok(true) => Ok(()),
        Ok(false) => {
            tracing::info!(host, port, "首次连接 SSH 服务器，记录主机密钥");
            learn_known_hosts_path(host, port, server_key, known_hosts_path)
                .map_err(|e| format!("记录主机密钥失败: {e}"))
        }
        Err(russh::keys::Error::KeyChanged { .. }) => Err(format!(
            "{}:{} 主机密钥与 known_hosts 中记录不一致，可能存在中间人攻击",
            host, port
        )),
        Err(e) => Err(format!("主机密钥校验内部失败: {e}")),
    }
}

/// 实现 russh 客户端 Handler：在握手回调中做 TOFU 主机密钥校验
pub(crate) struct SshHostKeyHandler {
    host: String,
    port: u16,
    known_hosts_path: PathBuf,
}

/// Handler 错误类型：中文错误文案 + russh 内部错误（`From<russh::Error>` 约束所需）
#[derive(Debug)]
pub(crate) enum SshHandlerError {
    /// 携带面向用户的中文文案（如主机密钥校验失败）
    Message(String),
    /// russh 内部错误（握手/协议层）
    Russh(russh::Error),
}

impl From<russh::Error> for SshHandlerError {
    fn from(e: russh::Error) -> Self {
        SshHandlerError::Russh(e)
    }
}

impl From<SshHandlerError> for String {
    fn from(e: SshHandlerError) -> Self {
        match e {
            SshHandlerError::Message(msg) => msg,
            SshHandlerError::Russh(e) => e.to_string(),
        }
    }
}

/// 将 russh 连接错误转为面向用户的文案
///
/// TCP 层错误（连接拒绝/超时等 IO 错误）报「TCP 连接失败」，
/// 其余（握手、协议、主机密钥）报「SSH 连接失败」。
fn map_connect_error(addr: &str, e: russh::Error) -> String {
    match e {
        russh::Error::IO(io) => format!("TCP 连接失败 {addr}: {io}"),
        e => format!("SSH 连接失败 {addr}: {e}"),
    }
}

impl russh::client::Handler for SshHostKeyHandler {
    type Error = SshHandlerError;

    async fn check_server_key(
        &mut self,
        server_public_key: &russh::keys::PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let key = server_public_key.public_key();
        verify_host_key(&key, &self.host, self.port, &self.known_hosts_path)
            .map_err(SshHandlerError::Message)?;
        Ok(true)
    }
}

/// 建立 SSH 连接并完成认证（异步）
async fn establish_session(
    po: &OpsServerPo,
    credential: &str,
    known_hosts_path: &Path,
) -> Result<russh::client::Handle<SshHostKeyHandler>, String> {
    let port = po.port as u16;
    let addr = format!("{}:{}", po.host, port);
    let config = Arc::new(russh::client::Config {
        inactivity_timeout: Some(IDLE_TIMEOUT),
        ..Default::default()
    });
    let handler = SshHostKeyHandler {
        host: po.host.clone(),
        port,
        known_hosts_path: known_hosts_path.to_path_buf(),
    };

    // russh 的 connect 不带超时参数，用 tokio::time::timeout 包裹（含 TCP 连接 + 握手 + 主机密钥校验）
    let mut handle =
        tokio::time::timeout(CONNECT_TIMEOUT, russh::client::connect(config, addr.as_str(), handler))
            .await
            .map_err(|_| format!("TCP 连接失败 {addr}: 连接超时"))?
            .map_err(|e| match e {
                SshHandlerError::Message(msg) => msg,
                SshHandlerError::Russh(re) => map_connect_error(&addr, re),
            })?;

    match po.auth_type.as_str() {
        "password" => {
            let auth = handle
                .authenticate_password(&po.username, credential)
                .await
                .map_err(|e| format!("SSH 密码认证失败: {e}"))?;
            if !auth.success() {
                return Err("SSH 认证失败".to_string());
            }
        }
        "private_key" | "privateKey" => {
            // russh 支持从内存直接解析私钥（OpenSSH/PEM 格式），无需写临时文件
            let key: SshPrivateKey = russh::keys::decode_secret_key(credential, None)
                .map_err(|e| format!("SSH 私钥解析失败: {e}"))?;
            let hash_alg = handle
                .best_supported_rsa_hash()
                .await
                .map_err(|e| format!("SSH 私钥认证失败: {e}"))?
                .flatten();
            let auth = handle
                .authenticate_publickey(&po.username, PrivateKeyWithHashAlg::new(Arc::new(key), hash_alg))
                .await
                .map_err(|e| format!("SSH 私钥认证失败: {e}"))?;
            if !auth.success() {
                return Err("SSH 认证失败".to_string());
            }
        }
        other => return Err(format!("不支持的认证方式: {other}")),
    }
    Ok(handle)
}

/// 在已建立的连接上执行命令（异步）
///
/// stdout/stderr 逐块读取并实时回调增量（`on_output` 为 None 时静默），
/// 返回完整输出与退出码。
async fn exec_on_session(
    handle: &russh::client::Handle<SshHostKeyHandler>,
    command: &str,
    on_output: Option<ToolOutputEmitter>,
) -> Result<(String, String, i32), String> {
    let mut channel = handle
        .channel_open_session()
        .await
        .map_err(|e| format!("打开 SSH 通道失败: {e}"))?;
    channel
        .exec(true, command)
        .await
        .map_err(|e| format!("命令下发失败: {e}"))?;

    let mut stdout = String::new();
    let mut stderr = String::new();
    let mut exit_code: Option<u32> = None;
    // wait() 返回 None 表示通道已关闭（对端 EOF + Close 后自然退出循环）
    while let Some(msg) = channel.wait().await {
        match msg {
            russh::ChannelMsg::Data { ref data } => {
                let text = String::from_utf8_lossy(data).to_string();
                stdout.push_str(&text);
                if let Some(cb) = &on_output {
                    cb(&text, "stdout");
                }
            }
            russh::ChannelMsg::ExtendedData { ref data, .. } => {
                let text = String::from_utf8_lossy(data).to_string();
                stderr.push_str(&text);
                if let Some(cb) = &on_output {
                    cb(&text, "stderr");
                }
            }
            russh::ChannelMsg::ExitStatus { exit_status } => {
                exit_code = Some(exit_status);
                // 不能立即退出：之后可能还有缓冲的输出数据
            }
            russh::ChannelMsg::Eof | russh::ChannelMsg::Close => {}
            _ => {}
        }
    }
    Ok((stdout, stderr, exit_code.map(|c| c as i32).unwrap_or(-1)))
}

/// 从 `uname -sm; cat /etc/os-release` 输出解析「发行版 + 架构」
///
/// 首行为 `uname -sm` 输出（如 `Linux x86_64`），其后为 os-release 内容；
/// 系统名优先取 PRETTY_NAME，缺失时回退 uname 首行。
/// `pub(crate)`：plugin 连接池的 test_connection 复用同一解析逻辑。
pub(crate) fn parse_os_info(probe_output: &str) -> String {
    let first_line = probe_output.lines().next().unwrap_or("").trim();
    let arch = first_line.split_whitespace().nth(1).unwrap_or("");
    let name = parse_pretty_name(probe_output)
        .unwrap_or_else(|| first_line.split_whitespace().next().unwrap_or("").to_string());
    match (name.is_empty(), arch.is_empty()) {
        (true, true) => String::new(),
        (false, true) => name,
        (true, false) => arch.to_string(),
        (false, false) => format!("{name} {arch}"),
    }
}

/// 从 `cat /etc/os-release` 输出中解析 PRETTY_NAME
fn parse_pretty_name(os_release: &str) -> Option<String> {
    for line in os_release.lines() {
        if let Some(value) = line.strip_prefix("PRETTY_NAME=") {
            let value = value.trim().trim_matches('"');
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_pretty_name() {
        let output = "Linux prod-web-01 5.15.0 x86_64\nPRETTY_NAME=\"Ubuntu 22.04.3 LTS\"\nNAME=\"Ubuntu\"\n";
        assert_eq!(parse_pretty_name(output).as_deref(), Some("Ubuntu 22.04.3 LTS"));
        assert_eq!(parse_pretty_name("NAME=Debian"), None);
    }

    #[test]
    fn test_parse_os_info() {
        let output = "Linux x86_64\nPRETTY_NAME=\"Ubuntu 22.04.3 LTS\"\nNAME=\"Ubuntu\"\n";
        assert_eq!(parse_os_info(output), "Ubuntu 22.04.3 LTS x86_64");
        // 无 os-release（如 macOS / BSD）时回退 uname 首行
        assert_eq!(parse_os_info("Darwin arm64"), "Darwin arm64");
        assert_eq!(parse_os_info(""), "");
    }

    /// 路由测试桩：按 id 返回固定 po，其余方法不支持
    struct StubMapper {
        po: OpsServerPo,
    }

    #[async_trait::async_trait]
    impl OpsServerMapper for StubMapper {
        async fn select_all(&self) -> crab_storage::Result<Vec<OpsServerPo>> {
            unimplemented!()
        }
        async fn select_by_keyword(&self, _keyword: &str) -> crab_storage::Result<Vec<OpsServerPo>> {
            unimplemented!()
        }
        async fn get_by_id(&self, id: &str) -> crab_storage::Result<Option<OpsServerPo>> {
            Ok((id == self.po.id).then(|| self.po.clone()))
        }
        async fn select_names_by_ids(
            &self,
            _ids: &[String],
        ) -> crab_storage::Result<Vec<(String, String)>> {
            unimplemented!()
        }
        async fn insert(&self, _po: &OpsServerPo) -> crab_storage::Result<()> {
            unimplemented!()
        }
        async fn update(&self, _po: &OpsServerPo) -> crab_storage::Result<()> {
            unimplemented!()
        }
        async fn update_status(
            &self,
            _id: &str,
            _status: &str,
            _last_connected_at: Option<String>,
        ) -> crab_storage::Result<()> {
            unimplemented!()
        }
        async fn delete(&self, _id: &str) -> crab_storage::Result<()> {
            unimplemented!()
        }
        async fn count_group_by_status(&self) -> crab_storage::Result<Vec<(String, i64)>> {
            unimplemented!()
        }
        async fn update_notify_channels(
            &self,
            _id: &str,
            _channel_ids_json: &str,
        ) -> crab_storage::Result<()> {
            unimplemented!()
        }
        async fn batch_update_group(
            &self,
            _server_ids: &[String],
            _group_id: &str,
        ) -> crab_storage::Result<u64> {
            unimplemented!()
        }
        async fn update_group(&self, _server_id: &str, _group_id: &str) -> crab_storage::Result<()> {
            unimplemented!()
        }
    }

    fn stub_po(auth_type: &str) -> OpsServerPo {
        OpsServerPo {
            id: "srv-stub".to_string(),
            name: String::new(),
            host: "127.0.0.1".to_string(),
            // 无真实服务端监听的端口，连接必然立即失败
            port: 1,
            username: String::new(),
            auth_type: auth_type.to_string(),
            // 非 `v1:` 前缀按旧版明文原样返回，绕过测试环境的主密钥依赖
            credential: Some("plain-auth-code".to_string()),
            distro: String::new(),
            tags: String::new(),
            location: String::new(),
            status: "offline".to_string(),
            last_connected_at: None,
            create_time: None,
            update_time: None,
            notify_channel_ids: String::new(),
            group_id: String::new(),
            // 已废弃：两列仅为兼容保留（外部源不参与采集），测试替身写中性空值
            metric_source: String::new(),
            metric_instance: String::new(),
        }
    }

    fn stub_pool(auth_type: &str) -> SshConnectionPool {
        let data_dir = std::env::temp_dir().join(format!("ops-route-test-{}", uuid::Uuid::new_v4()));
        SshConnectionPool::new(
            Arc::new(StubMapper {
                po: stub_po(auth_type),
            }),
            data_dir.join("known_hosts"),
            data_dir,
        )
    }

    #[tokio::test]
    async fn test_exec_routes_plugin_to_plugin_pool() {
        let pool = stub_pool("plugin");
        let err = pool.exec("srv-stub", "echo hi", None).await.unwrap_err();
        // 应走到插件 gRPC 连接失败，而非 SSH 路径的「不支持的认证方式」
        assert!(err.contains("连接插件服务失败"), "got: {err}");
        assert!(!err.contains("不支持的认证方式"), "got: {err}");
    }

    #[tokio::test]
    async fn test_exec_password_stays_ssh_path() {
        // 非 plugin 类型仍走 SSH 路径（此处 TCP 连接失败），确认未误路由到插件池
        let pool = stub_pool("password");
        let err = pool.exec("srv-stub", "echo hi", None).await.unwrap_err();
        assert!(err.contains("TCP 连接失败"), "got: {err}");
    }
}
