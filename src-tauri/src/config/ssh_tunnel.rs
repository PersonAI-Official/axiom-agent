//! SSH 直连通道（`direct-tcpip`）端口转发
//!
//! 中间件端口大多只监听 `127.0.0.1` / docker 网桥 / 机房内网，agent 跑在办公网或
//! 者 macOS 上时**直连必然失败**（22 端口通、业务端口不通）。这里借助已建立的 SSH
//! 会话，在远端打开到目标端口的 TCP 通道，本地监听一个随机端口做双向转发；采集器
//! 只需把地址改写成 `127.0.0.1:<本地端口>`，协议实现（RESP / HTTP / stats CSV …）
//! 完全复用，不需要为每种中间件写一套远端命令行。
//!
//! 生命周期：一个 [`SshTunnel`] 对应一次采集尝试，`Drop` 时关闭监听与通道。

use std::sync::Arc;

use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

/// 一次端口转发会话：`local_port` 上暴露的就是远端 `host:port`
pub struct SshTunnel {
    local_port: u16,
    shutdown: Option<oneshot::Sender<()>>,
    task: JoinHandle<()>,
}

impl SshTunnel {
    pub(crate) fn new(local_port: u16, shutdown: oneshot::Sender<()>, task: JoinHandle<()>) -> Self {
        Self {
            local_port,
            shutdown: Some(shutdown),
            task,
        }
    }

    /// 本地转发地址（`127.0.0.1:<port>`）
    pub fn local_address(&self) -> String {
        format!("127.0.0.1:{}", self.local_port)
    }

    pub fn local_port(&self) -> u16 {
        self.local_port
    }
}

impl Drop for SshTunnel {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        self.task.abort();
    }
}

/// 在本地启动监听器，把每条连接经 `holder` 的 SSH 会话转发到远端 `remote_host:remote_port`
pub(crate) async fn spawn_forwarder(
    holder: Arc<super::ssh_connection_pool::SshSessionHolder>,
    remote_host: String,
    remote_port: u16,
) -> Result<SshTunnel, String> {
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .map_err(|e| format!("本地监听失败：{e}"))?;
    let local_port = listener
        .local_addr()
        .map_err(|e| format!("读取本地端口失败：{e}"))?
        .port();
    // 先开一条通道做「远端可达性」校验：TCP 探活只看本地监听端口，
    // 若不预开通道，远端端口拒绝时也会被误判成 probe_up=1
    // 同时占一个通道配额，与 exec / SFTP 共用 sshd 单连接 MaxSessions 预算
    let first_slot = holder.acquire_channel_slot().await?;
    let first_channel = holder
        .handle
        .channel_open_direct_tcpip(remote_host.clone(), remote_port as u32, "127.0.0.1", 0)
        .await
        .map_err(|e| {
            let hint = if e.to_string().contains("AdministrativelyProhibited") {
                "（目标主机 sshd 禁止 TCP 转发：AllowTcpForwarding）"
            } else {
                ""
            };
            format!("远端 {remote_host}:{remote_port} 打开通道失败：{e}{hint}")
        })?;
    let (tx, mut rx) = oneshot::channel();
    let task = tokio::spawn(async move {
        let mut prefetched = Some((first_channel, first_slot));
        loop {
            tokio::select! {
                _ = &mut rx => break,
                accepted = listener.accept() => {
                    let Ok((mut local, _peer)) = accepted else { break };
                    let holder = holder.clone();
                    let host = remote_host.clone();
                    let prefetched = prefetched.take();
                    tokio::spawn(async move {
                        // 每条本地连接配一个 direct-tcpip 通道（首条复用预开通道）
                        let (channel, slot) = match prefetched {
                            Some(pair) => pair,
                            None => {
                                let slot = match holder.acquire_channel_slot().await {
                                    Ok(slot) => slot,
                                    Err(e) => {
                                        tracing::debug!(error = %e, "[ops] SSH 通道配额不足");
                                        return;
                                    }
                                };
                                match holder
                                    .handle
                                    .channel_open_direct_tcpip(host, remote_port as u32, "127.0.0.1", 0)
                                    .await
                                {
                                    Ok(channel) => (channel, slot),
                                    Err(e) => {
                                        tracing::debug!(error = %e, "[ops] SSH 通道打开失败");
                                        return;
                                    }
                                }
                            }
                        };
                        let mut stream = channel.into_stream();
                        let _ = tokio::io::copy_bidirectional(&mut local, &mut stream).await;
                        // 转发结束才归还通道配额
                        drop(slot);
                    });
                }
            }
        }
    });
    Ok(SshTunnel::new(local_port, tx, task))
}