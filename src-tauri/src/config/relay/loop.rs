// 中继连接主循环：连接 -> register -> 读写 -> 断线退避重连

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crab_serverapi::base::AuthorizedClientContext;
use crab_serverapi::relay;
use tauri::Emitter;
use tokio::sync::{mpsc, Mutex};

use crate::config::AgentRunData;
use crate::config::relay::listener::RelayRuntimeListener;

use super::{current_millis, get_config, sleep_with_stop, RelayInner};

pub(crate) async fn relay_run_loop(
    app: tauri::AppHandle,
    run_data: AgentRunData,
    inner_arc: Arc<Mutex<RelayInner>>,
    stop_flag: Arc<AtomicBool>,
) {
    let mut backoff_secs: u64 = 1;

    loop {
        if stop_flag.load(Ordering::Relaxed) {
            break;
        }

        // 1. 读取服务端授权配置
        let server_url = get_config(&run_data.system_config_mapper, "serverUrl").await;
        let token = get_config(&run_data.system_config_mapper, "serverAuthToken").await;
        let client_id = get_config(&run_data.system_config_mapper, "serverAuthClientId").await;

        if server_url.is_empty() || token.is_empty() || client_id.is_empty() {
            tracing::info!("[relay] 服务端授权未配置，等待重试");
            if !sleep_with_stop(&stop_flag, backoff_secs).await {
                break;
            }
            backoff_secs = (backoff_secs * 2).min(60);
            continue;
        }

        let device_name = {
            let inner = inner_arc.lock().await;
            if inner.device_name.is_empty() {
                format!("person-ai-desktop-{}", &client_id[..client_id.len().min(8)])
            } else {
                inner.device_name.clone()
            }
        };

        // 2. 建立 WebSocket 连接
        let context = AuthorizedClientContext::new()
            .with_token(&token)
            .with_client_id(&client_id);

        let client = match crab_serverapi::relay::RelayClient::new(&server_url) {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!("[relay] 创建客户端失败: {e}");
                if !sleep_with_stop(&stop_flag, backoff_secs).await {
                    break;
                }
                backoff_secs = (backoff_secs * 2).min(60);
                continue;
            }
        };

        let ws_stream = match client.connect(&context).await {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!("[relay] 连接失败: {e}");
                if !sleep_with_stop(&stop_flag, backoff_secs).await {
                    break;
                }
                backoff_secs = (backoff_secs * 2).min(60);
                continue;
            }
        };

        tracing::info!("[relay] 连接已建立");
        {
            let mut inner = inner_arc.lock().await;
            inner.connected = true;
        }
        let _ = app.emit("relay-status-changed", ());

        backoff_secs = 1;

        // 3. 拆分读写流 + 创建出站通道
        let (sink, stream) = relay::split_stream(ws_stream);
        let (tx, rx) = mpsc::channel::<String>(256);
        {
            let mut inner = inner_arc.lock().await;
            inner.outbound_tx = Some(tx.clone());
        }

        // 4. 发送 register（单智能体：内置「运维助手」常量）
        let agent_pairs: Vec<(String, String)> = vec![(
            crate::constants::OPS_AGENT_ID.to_string(),
            crate::constants::OPS_AGENT_NAME.to_string(),
        )];
        let register_json = relay::build_register(&device_name, &agent_pairs);
        let _ = tx.send(register_json).await;

        // 5. 写入器任务
        let writer_stop = stop_flag.clone();
        let writer_handle = tokio::spawn(async move {
            relay::run_writer(sink, rx, writer_stop).await;
        });

        // 6. 心跳：每 30s 发 ping，pong 超时 90s 主动断开
        let last_pong_at = Arc::new(AtomicU64::new(current_millis()));
        let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel::<()>();
        let heartbeat_handle = {
            let tx = tx.clone();
            let stop_flag = stop_flag.clone();
            let last_pong_at = last_pong_at.clone();
            tokio::spawn(async move {
                let mut interval = tokio::time::interval(Duration::from_secs(30));
                interval.tick().await;
                loop {
                    interval.tick().await;
                    if stop_flag.load(Ordering::Relaxed) {
                        break;
                    }
                    if tx.send(relay::build_ping()).await.is_err() {
                        break;
                    }
                    let now = current_millis();
                    let last = last_pong_at.load(Ordering::Relaxed);
                    if now > last && now - last > 90_000 {
                        tracing::warn!("[relay] pong 超时，主动断开");
                        let _ = cancel_tx.send(());
                        break;
                    }
                }
            })
        };

        // 7. 读取器：监听并分发（心跳超时则主动关闭）
        let listener = RelayRuntimeListener {
            app: app.clone(),
            run_data: run_data.clone(),
            inner: inner_arc.clone(),
            tx: tx.clone(),
            last_pong_at: last_pong_at.clone(),
        };
        tokio::select! {
            _ = crab_serverapi::relay::relay_listen(stream, &listener) => {}
            _ = cancel_rx => {
                tracing::info!("[relay] 心跳超时，主动关闭连接");
            }
        }

        // 8. 连接断开 -- 清理
        heartbeat_handle.abort();
        writer_handle.abort();
        {
            let mut inner = inner_arc.lock().await;
            inner.connected = false;
            inner.outbound_tx = None;
        }
        let _ = app.emit("relay-status-changed", ());

        tracing::info!("[relay] 连接已断开，准备重连");
        if !sleep_with_stop(&stop_flag, backoff_secs).await {
            break;
        }
        backoff_secs = (backoff_secs * 2).min(60);
    }

    // 最终清理
    {
        let mut inner = inner_arc.lock().await;
        inner.connected = false;
        inner.outbound_tx = None;
        inner.run_handle = None;
    }
    let _ = app.emit("relay-status-changed", ());
}