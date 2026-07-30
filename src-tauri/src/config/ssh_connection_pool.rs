//! SSH 连接池（服务器运维模式）
//!
//! 按 `server_id` 缓存 SSH 会话，空闲 10 分钟自动断开。
//! `ssh2` 为同步 crate，所有 SSH 调用均通过 `tokio::task::spawn_blocking` 执行，
//! 避免阻塞 tokio 运行时。
//!
//! 凭证流：`server_id` → `OpsServerMapper` 查连接信息 → `secret_key_id` →
//! `SecretKeyMapper` 取密码/私钥（仅内存使用，不写日志、不落 ops_server 表）。

use std::collections::HashMap;
use std::io::Read;
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use crab_storage::{OpsServerMapper, OpsServerPo, SecretKeyMapper};
use serde::Serialize;
use ssh2::Session;
use tokio::sync::Mutex;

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
    pub error: Option<String>,
}

/// SSH 会话持有器
struct SshSessionHolder {
    session: StdMutex<Session>,
    last_used: StdMutex<Instant>,
}

/// SSH 连接池
pub struct SshConnectionPool {
    sessions: Arc<Mutex<HashMap<String, Arc<SshSessionHolder>>>>,
    ops_server_mapper: Arc<dyn OpsServerMapper>,
    secret_key_mapper: Arc<dyn SecretKeyMapper>,
}

impl SshConnectionPool {
    pub fn new(
        ops_server_mapper: Arc<dyn OpsServerMapper>,
        secret_key_mapper: Arc<dyn SecretKeyMapper>,
    ) -> Self {
        Self {
            sessions: Arc::new(Mutex::new(HashMap::new())),
            ops_server_mapper,
            secret_key_mapper,
        }
    }

    /// 解析 server_id → (服务器连接信息, 凭证)
    async fn resolve(&self, server_id: &str) -> Result<(OpsServerPo, String), String> {
        let po = self
            .ops_server_mapper
            .get_by_id(server_id)
            .await
            .map_err(|e| format!("查询服务器失败: {e}"))?
            .ok_or_else(|| "服务器不存在".to_string())?;
        let secret_key_id = po
            .secret_key_id
            .clone()
            .ok_or_else(|| "服务器未配置凭证".to_string())?;
        let credential = self
            .secret_key_mapper
            .get_content_by_id(&secret_key_id)
            .await
            .map_err(|e| format!("查询凭证失败: {e}"))?
            .ok_or_else(|| "凭证不存在或已被删除".to_string())?;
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
        let session = tokio::task::spawn_blocking(move || establish_session(&po, &credential))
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
    pub async fn exec(&self, server_id: &str, command: &str) -> Result<SshExecResult, String> {
        let holder = self.get_or_connect(server_id).await?;
        let command = command.to_string();
        let started = Instant::now();
        let (stdout, stderr, exit_code) =
            tokio::task::spawn_blocking(move || {
                let session = holder.session.lock().unwrap();
                exec_on_session(&session, &command)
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

    /// 连接测试：建立连接并识别系统发行版
    ///
    /// 连接/执行失败不返回 Err，而是 `ok=false` + `error`，便于调用方统一回写状态。
    pub async fn test_connection(&self, server_id: &str) -> Result<TestConnectionResult, String> {
        let started = Instant::now();
        match self
            .exec(server_id, "uname -a; cat /etc/os-release 2>/dev/null")
            .await
        {
            Ok(result) if result.exit_code == 0 => {
                let distro = parse_pretty_name(&result.stdout).unwrap_or_else(|| {
                    result.stdout.lines().next().unwrap_or("").trim().to_string()
                });
                Ok(TestConnectionResult {
                    ok: true,
                    latency_ms: started.elapsed().as_millis() as u64,
                    distro,
                    error: None,
                })
            }
            Ok(result) => Ok(TestConnectionResult {
                ok: false,
                latency_ms: started.elapsed().as_millis() as u64,
                distro: String::new(),
                error: Some(format!("探测命令执行失败 (exit={}): {}", result.exit_code, result.stderr)),
            }),
            Err(e) => Ok(TestConnectionResult {
                ok: false,
                latency_ms: started.elapsed().as_millis() as u64,
                distro: String::new(),
                error: Some(e),
            }),
        }
    }

    /// 断开指定服务器的连接
    pub async fn disconnect(&self, server_id: &str) {
        let mut sessions = self.sessions.lock().await;
        sessions.remove(server_id);
    }

    /// 断开全部连接
    #[allow(dead_code)]
    pub async fn disconnect_all(&self) {
        let mut sessions = self.sessions.lock().await;
        sessions.clear();
    }
}

/// 建立 SSH 会话（阻塞，须在 spawn_blocking 中调用）
fn establish_session(po: &OpsServerPo, credential: &str) -> Result<Session, String> {
    let addr = format!("{}:{}", po.host, po.port);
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
fn exec_on_session(session: &Session, command: &str) -> Result<(String, String, i32), String> {
    let mut channel = session
        .channel_session()
        .map_err(|e| format!("打开 SSH 通道失败: {e}"))?;
    channel.exec(command).map_err(|e| format!("命令下发失败: {e}"))?;

    let mut stdout = String::new();
    channel
        .read_to_string(&mut stdout)
        .map_err(|e| format!("读取 stdout 失败: {e}"))?;
    let mut stderr = String::new();
    channel
        .stderr()
        .read_to_string(&mut stderr)
        .map_err(|e| format!("读取 stderr 失败: {e}"))?;
    channel.wait_close().map_err(|e| format!("通道关闭失败: {e}"))?;
    let exit_code = channel.exit_status().unwrap_or(-1);
    Ok((stdout, stderr, exit_code))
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
}
