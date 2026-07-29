//! SSH 执行层：基于 ssh2 crate 的同步 API。
//! 调用方必须用 tokio::task::spawn_blocking 包裹，避免阻塞异步运行时。

use ssh2::Session;
use std::io::Read;
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

pub struct SshOutput {
    pub output: String,
    pub exit_code: i32,
    pub duration_ms: i64,
}

/// 建立 SSH 连接并执行命令，返回 (stdout+stderr 合并输出, 退出码, 耗时 ms)。
///
/// - TCP 连接带超时；
/// - password 为空/None 时回退 userauth_agent（本机 ssh-agent）；
/// - 读流设置超时（timeout_secs），由调用方再做整体超时兜底。
pub fn exec_blocking(
    host: &str,
    port: u16,
    username: &str,
    password: Option<&str>,
    command: &str,
    timeout_secs: u64,
) -> Result<SshOutput, String> {
    let started = Instant::now();
    let timeout = Duration::from_secs(timeout_secs.max(5));

    // 1. TCP 连接（带超时）
    let addr_str = format!("{}:{}", host, port);
    let addr = addr_str
        .to_socket_addrs()
        .map_err(|e| format!("解析地址失败 {}: {}", addr_str, e))?
        .next()
        .ok_or_else(|| format!("无法解析地址: {}", addr_str))?;
    let stream = TcpStream::connect_timeout(&addr, timeout)
        .map_err(|e| format!("TCP 连接失败 {}: {}", addr_str, e))?;
    stream
        .set_read_timeout(Some(timeout))
        .map_err(|e| e.to_string())?;
    stream
        .set_write_timeout(Some(timeout))
        .map_err(|e| e.to_string())?;

    // 2. SSH 握手
    let mut sess = Session::new().map_err(|e| format!("创建 SSH 会话失败: {}", e))?;
    sess.set_tcp_stream(stream);
    sess.handshake().map_err(|e| format!("SSH 握手失败: {}", e))?;

    // 3. 认证：密码优先，无密码尝试 agent
    let authed = match password {
        Some(pwd) if !pwd.is_empty() => sess.userauth_password(username, pwd).is_ok(),
        _ => sess.userauth_agent(username).is_ok(),
    };
    if !authed || !sess.authenticated() {
        return Err(format!("SSH 认证失败 (用户: {})", username));
    }

    // 4. 执行命令
    let mut channel = sess
        .channel_session()
        .map_err(|e| format!("打开 SSH 通道失败: {}", e))?;
    channel
        .exec(command)
        .map_err(|e| format!("命令下发失败: {}", e))?;

    let mut stdout = String::new();
    channel
        .read_to_string(&mut stdout)
        .map_err(|e| format!("读取输出失败(可能超时): {}", e))?;
    let mut stderr = String::new();
    channel
        .stderr()
        .read_to_string(&mut stderr)
        .map_err(|e| format!("读取错误输出失败: {}", e))?;
    channel.wait_close().map_err(|e| e.to_string())?;
    let exit_code = channel.exit_status().unwrap_or(-1);

    let output = if stderr.trim().is_empty() {
        stdout
    } else {
        format!("{}{}", stdout, stderr)
    };

    Ok(SshOutput {
        output,
        exit_code,
        duration_ms: started.elapsed().as_millis() as i64,
    })
}
