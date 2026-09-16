//! SSH 连接池（服务器运维模式）
//!
//! 按 `server_id` 缓存 SSH 会话，空闲 10 分钟自动断开。
//! `ssh2` 为同步 crate，所有 SSH 调用均通过 `tokio::task::spawn_blocking` 执行，
//! 避免阻塞 tokio 运行时。
//!
//! 凭证流：`server_id` → `OpsServerMapper` 查连接信息 → `ops_server.credential`（密文）
//! → `credential_crypto` 解密 → 密码/私钥明文（仅内存使用，不写日志）。
//!
//! 路由：作为远程操作的统一门面，`auth_type == "plugin"` 的服务器委托给
//! [`PluginConnectionPool`]（gRPC 插件通道），其余 auth_type 走本池的 SSH 路径。

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use crab_chatmodel::ToolOutputEmitter;
use crab_storage::{OpsServerMapper, OpsServerPo};
use serde::Serialize;
use ssh2::{CheckResult, KnownHostFileKind, Session};
use tokio::sync::Mutex;

use crate::config::credential_crypto;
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

/// SSH 会话持有器
struct SshSessionHolder {
    session: StdMutex<Session>,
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
        let known_hosts_path = self.known_hosts_path.clone();
        let session = tokio::task::spawn_blocking(move || {
            establish_session(&po, &credential, &known_hosts_path)
        })
        .await
        .map_err(|e| format!("SSH 连接任务异常: {e}"))??;

        let holder = Arc::new(SshSessionHolder {
            session: StdMutex::new(session),
            last_used: StdMutex::new(Instant::now()),
        });
        let mut sessions = self.sessions.lock().await;
        sessions.insert(server_id.to_string(), holder.clone());
        Ok(holder)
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
        let command = command.to_string();
        let started = Instant::now();
        let (stdout, stderr, exit_code) =
            tokio::task::spawn_blocking(move || {
                let session = holder.session.lock().unwrap();
                exec_on_session(&session, &command, on_output)
            })
            .await
            .map_err(|e| format!("SSH 执行任务异常: {e}"))??;
        Ok(SshExecResult {
            stdout,
            stderr,
            exit_code,
            duration_ms: started.elapsed().as_millis() as u64,
        })
    }

    /// 连接测试：建立连接并识别操作系统发行版、架构与主机名
    ///
    /// 连接/执行失败不返回 Err，而是 `ok=false` + `error`，便于调用方统一回写状态。
    pub async fn test_connection(&self, server_id: &str) -> Result<TestConnectionResult, String> {
        // 按 auth_type 路由：plugin 走 gRPC 插件通道，其余走 SSH
        if self.load_po(server_id).await?.auth_type == "plugin" {
            return self.plugin_pool.test_connection(server_id).await;
        }
        let started = Instant::now();
        match self
            .exec(server_id, "uname -sm; cat /etc/os-release 2>/dev/null", None)
            .await
        {
            Ok(result) if result.exit_code == 0 => {
                let distro = parse_os_info(&result.stdout);
                // 主机名探测（复用已缓存会话，失败不影响整体测试结果）
                let hostname = self
                    .exec(server_id, "hostname 2>/dev/null", None)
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
            Ok(result) => Ok(TestConnectionResult {
                ok: false,
                latency_ms: started.elapsed().as_millis() as u64,
                distro: String::new(),
                hostname: String::new(),
                error: Some(format!("探测命令执行失败 (exit={}): {}", result.exit_code, result.stderr)),
            }),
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
        let mut sessions = self.sessions.lock().await;
        sessions.remove(server_id);
        drop(sessions);
        self.plugin_pool.disconnect(server_id).await;
    }

    /// 通过 SFTP 上传本地文件到远程服务器
    ///
    /// 同步阻塞执行（内部 `spawn_blocking`），通过 `progress` 回调上报已传输字节数与总字节数。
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
        let local_path = local_path.to_string();
        let remote_path = remote_path.to_string();
        tokio::task::spawn_blocking(move || {
            let session = holder.session.lock().unwrap();
            let sftp = session
                .sftp()
                .map_err(|e| format!("创建 SFTP 通道失败: {e}"))?;
            let mut file = sftp
                .open_mode(
                    std::path::Path::new(&remote_path),
                    ssh2::OpenFlags::CREATE | ssh2::OpenFlags::WRITE | ssh2::OpenFlags::TRUNCATE,
                    0o644,
                    ssh2::OpenType::File,
                )
                .map_err(|e| format!("打开远程文件失败 {remote_path}: {e}"))?;

            let local_data = std::fs::read(&local_path)
                .map_err(|e| format!("读取本地文件失败 {local_path}: {e}"))?;
            let total = local_data.len() as u64;

            // 分块写入（64KB / 块），每块后回调进度
            const CHUNK: usize = 64 * 1024;
            let mut sent: u64 = 0;
            for chunk in local_data.chunks(CHUNK) {
                file.write_all(chunk)
                    .map_err(|e| format!("写入远程文件失败: {e}"))?;
                sent += chunk.len() as u64;
                if let Some(ref cb) = progress {
                    cb(sent, total);
                }
            }
            file.flush().map_err(|e| format!("刷新远程文件失败: {e}"))?;
            *holder.last_used.lock().unwrap() = Instant::now();
            Ok::<(), String>(())
        })
        .await
        .map_err(|e| format!("SFTP 上传任务异常: {e}"))?
    }

    /// 通过 SFTP 下载远程文件到本地
    ///
    /// 同步阻塞执行（内部 `spawn_blocking`），通过 `progress` 回调上报已接收字节数与总字节数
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
        let remote_path = remote_path.to_string();
        let local_path = local_path.to_string();
        tokio::task::spawn_blocking(move || {
            let session = holder.session.lock().unwrap();
            let sftp = session
                .sftp()
                .map_err(|e| format!("创建 SFTP 通道失败: {e}"))?;
            let mut remote = sftp
                .open(std::path::Path::new(&remote_path))
                .map_err(|e| format!("打开远程文件失败 {remote_path}: {e}"))?;
            let total = remote
                .stat()
                .ok()
                .and_then(|m| m.size)
                .unwrap_or(0);

            let mut local = std::fs::File::create(&local_path)
                .map_err(|e| format!("创建本地文件失败 {local_path}: {e}"))?;

            // 分块读取（64KB / 块），每块后回调进度
            const CHUNK: usize = 64 * 1024;
            let mut received: u64 = 0;
            loop {
                let mut buf = [0u8; CHUNK];
                let n = remote
                    .read(&mut buf)
                    .map_err(|e| format!("读取远程文件失败: {e}"))?;
                if n == 0 {
                    break;
                }
                local
                    .write_all(&buf[..n])
                    .map_err(|e| format!("写入本地文件失败 {local_path}: {e}"))?;
                received += n as u64;
                if let Some(ref cb) = progress {
                    cb(received, total);
                }
            }
            local.flush().map_err(|e| format!("刷新本地文件失败: {e}"))?;
            *holder.last_used.lock().unwrap() = Instant::now();
            Ok::<(), String>(())
        })
        .await
        .map_err(|e| format!("SFTP 下载任务异常: {e}"))?
    }

    /// 断开全部连接（SSH 会话与插件 Channel/Token 一并清空）
    #[allow(dead_code)]
    pub async fn disconnect_all(&self) {
        let mut sessions = self.sessions.lock().await;
        sessions.clear();
        drop(sessions);
        self.plugin_pool.disconnect_all().await;
    }
}

/// 校验/记录 SSH 主机密钥（TOFU：首次连接自动记录，变更则拒绝）
fn verify_host_key(
    session: &Session,
    host: &str,
    port: u16,
    known_hosts_path: &std::path::Path,
) -> Result<(), String> {
    let mut known_hosts = session
        .known_hosts()
        .map_err(|e| format!("无法创建 known_hosts: {e}"))?;

    if let Some(parent) = known_hosts_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if known_hosts_path.exists() {
        known_hosts
            .read_file(known_hosts_path, KnownHostFileKind::OpenSSH)
            .map_err(|e| format!("读取 known_hosts 失败: {e}"))?;
    }

    let (key, key_type) = session
        .host_key()
        .ok_or_else(|| "服务器未返回主机密钥".to_string())?;

    match known_hosts.check_port(host, port, key) {
        CheckResult::Match => Ok(()),
        CheckResult::NotFound => {
            tracing::info!(host, port, "首次连接 SSH 服务器，记录主机密钥");
            known_hosts
                .add(host, key, "", key_type.into())
                .map_err(|e| format!("记录主机密钥失败: {e}"))?;
            known_hosts
                .write_file(known_hosts_path, KnownHostFileKind::OpenSSH)
                .map_err(|e| format!("写入 known_hosts 失败: {e}"))?;
            Ok(())
        }
        CheckResult::Mismatch => Err(format!(
            "{}:{} 主机密钥与 known_hosts 中记录不一致，可能存在中间人攻击",
            host, port
        )),
        CheckResult::Failure => Err("主机密钥校验内部失败".to_string()),
    }
}

/// 建立 SSH 会话（阻塞，须在 spawn_blocking 中调用）
fn establish_session(
    po: &OpsServerPo,
    credential: &str,
    known_hosts_path: &std::path::Path,
) -> Result<Session, String> {
    let port = po.port as u16;
    let addr = format!("{}:{}", po.host, port);
    let socket_addr = addr
        .to_socket_addrs()
        .map_err(|e| format!("地址解析失败 {addr}: {e}"))?
        .next()
        .ok_or_else(|| format!("地址解析失败 {addr}"))?;
    let tcp = TcpStream::connect_timeout(&socket_addr, CONNECT_TIMEOUT)
        .map_err(|e| format!("TCP 连接失败 {addr}: {e}"))?;

    let mut session = Session::new().map_err(|e| format!("SSH 会话创建失败: {e}"))?;
    session.set_tcp_stream(tcp);
    session.handshake().map_err(|e| format!("SSH 握手失败: {e}"))?;

    verify_host_key(&session, &po.host, port, known_hosts_path)
        .map_err(|e| format!("主机密钥校验失败: {e}"))?;

    match po.auth_type.as_str() {
        "password" => session
            .userauth_password(&po.username, credential)
            .map_err(|e| format!("SSH 密码认证失败: {e}"))?,
        "private_key" | "privateKey" => {
            // userauth_pubkey_memory 不可用，写临时文件后走 file API，用完即删
            let key_path = std::env::temp_dir().join(format!("ops-ssh-key-{}", uuid::Uuid::new_v4()));
            std::fs::write(&key_path, credential)
                .map_err(|e| format!("私钥临时文件写入失败: {e}"))?;
            let auth_result = session.userauth_pubkey_file(&po.username, None, &key_path, None);
            let _ = std::fs::remove_file(&key_path);
            auth_result.map_err(|e| format!("SSH 私钥认证失败: {e}"))?;
        }
        other => return Err(format!("不支持的认证方式: {other}")),
    }
    if !session.authenticated() {
        return Err("SSH 认证失败".to_string());
    }
    Ok(session)
}

/// 在已建立的会话上执行命令（阻塞，须在 spawn_blocking 中调用）
///
/// stdout/stderr 逐块读取并实时回调增量（`on_output` 为 None 时静默），
/// 返回完整输出与退出码。
fn exec_on_session(
    session: &Session,
    command: &str,
    on_output: Option<ToolOutputEmitter>,
) -> Result<(String, String, i32), String> {
    let mut channel = session
        .channel_session()
        .map_err(|e| format!("打开 SSH 通道失败: {e}"))?;
    channel.exec(command).map_err(|e| format!("命令下发失败: {e}"))?;

    let mut stdout = String::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = channel
            .read(&mut buf)
            .map_err(|e| format!("读取 stdout 失败: {e}"))?;
        if n == 0 {
            break;
        }
        let text = String::from_utf8_lossy(&buf[..n]).to_string();
        stdout.push_str(&text);
        if let Some(cb) = &on_output {
            cb(&text, "stdout");
        }
    }

    let mut stderr = String::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = channel
            .stderr()
            .read(&mut buf)
            .map_err(|e| format!("读取 stderr 失败: {e}"))?;
        if n == 0 {
            break;
        }
        let text = String::from_utf8_lossy(&buf[..n]).to_string();
        stderr.push_str(&text);
        if let Some(cb) = &on_output {
            cb(&text, "stderr");
        }
    }

    channel.wait_close().map_err(|e| format!("通道关闭失败: {e}"))?;
    let exit_code = channel.exit_status().unwrap_or(-1);
    Ok((stdout, stderr, exit_code))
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
