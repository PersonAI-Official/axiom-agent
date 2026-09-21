//! 实时语音转写 Tauri 命令
//!
//! 通过 WebSocket 连接服务端实时音频转写接口（crab-serverapi `audio` 模块协议），
//! 前端采集麦克风 PCM 音频分块上传，转写结果通过 `voice-transcribe-event` 事件实时推送。
//!
//! 说明：SDK 的 `AudioTranscriptionsSession::listen` 需独占 `&mut self` 直到连接关闭，
//! 无法与 send 并发调用，这里直接基于 tokio-tungstenite 收发分离实现，
//! 加密信封复用 SDK 的 `ClientEnvelopeEncryptor`。

use std::sync::atomic::{AtomicU64, Ordering};

use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};
use tokio::sync::Mutex;
use tokio_tungstenite::tungstenite::Message;

use crab_serverapi::audio::{AudioFileTranscriptionClient, MAX_AUDIO_FILE_BYTES};
use crab_serverapi::base::AuthorizedClientContext;
use crab_serverapi::crypto::ClientEnvelopeEncryptor;

use crate::config::AppState;
use crate::error::{AppError, Res};

/// 上传音频文件转写为文本（HTTP 文件转写接口，非 WebSocket 实时转写）
///
/// 对应 serverapi `POST /api/v1/audio/transcriptions`（multipart，仅需用户 Token），
/// 服务端同步返回完整转写文本。
#[tauri::command(rename_all = "camelCase")]
pub async fn transcribe_audio_file(
    state: State<'_, AppState>,
    file_name: String,
    audio_base64: String,
    language: Option<String>,
) -> Result<Res<String>, AppError> {
    use base64::Engine;

    let server_url = state.get_config_value("serverurl").await
        .ok_or_else(|| AppError::Validation("服务端基础地址未配置".into()))?;
    let token = state.get_config_value("serverAuthToken").await
        .ok_or_else(|| AppError::Business("客户端授权token不存在，请先登录".into()))?;

    let audio = base64::engine::general_purpose::STANDARD
        .decode(audio_base64)
        .map_err(|e| AppError::Validation(format!("音频数据解码失败: {}", e)))?;
    if audio.is_empty() {
        return Err(AppError::Validation("音频内容为空".into()));
    }
    if audio.len() > MAX_AUDIO_FILE_BYTES {
        return Err(AppError::Validation(format!(
            "音频文件大小超过上限（{}MB）",
            MAX_AUDIO_FILE_BYTES / 1024 / 1024
        )));
    }

    let client = AudioFileTranscriptionClient::new(server_url)?;
    let context = AuthorizedClientContext::new()
        .with_token(&token)
        .with_product_code(crate::updater::PRODUCT_CODE)
        .with_product_version(crate::updater::PRODUCT_VERSION);
    let text = client
        .transcribe(&context, &file_name, audio, language.as_deref())
        .await?;
    Ok(Res::ok(text))
}

/// 前端监听的转写事件名
pub const VOICE_TRANSCRIBE_EVENT: &str = "voice-transcribe-event";

const API_PREFIX: &str = "/api/v1";
const TRANSCRIBE_PATH: &str = "/ws/audio/transcriptions";

type WsStream = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;
type WsSink = futures_util::stream::SplitSink<WsStream, Message>;

struct VoiceSession {
    id: u64,
    sink: WsSink,
    public_key: String,
}

static VOICE_SESSION: Mutex<Option<VoiceSession>> = Mutex::const_new(None);
static SESSION_SEQ: AtomicU64 = AtomicU64::new(0);

/// 推送给前端的转写事件
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct VoiceTranscribeEventVo {
    /// realtime（转写文本）/ error / closed
    pub event_type: String,
    pub text: Option<String>,
    pub message: Option<String>,
}

fn emit_event(app: &AppHandle, event_type: &str, text: Option<String>, message: Option<String>) {
    let _ = app.emit(VOICE_TRANSCRIBE_EVENT, VoiceTranscribeEventVo {
        event_type: event_type.to_string(),
        text,
        message,
    });
}

/// 加密并发送一条业务消息
/// （信封 JSON 自带 `"type": "encrypted"` 标记，由 SDK ClientEncryptedEnvelope 序列化生成）
async fn send_payload(sink: &mut WsSink, public_key: &str, payload: &serde_json::Value) -> Result<(), AppError> {
    let raw = serde_json::to_string(payload)
        .map_err(|e| AppError::Business(format!("消息序列化失败: {}", e)))?;
    let envelope = ClientEnvelopeEncryptor::encrypt(public_key, &raw)
        .map_err(|e| AppError::Business(format!("消息加密失败: {}", e)))?;
    let envelope_json = serde_json::to_string(&envelope)
        .map_err(|e| AppError::Business(format!("信封序列化失败: {}", e)))?;
    sink.send(Message::Text(envelope_json.into()))
        .await
        .map_err(|e| AppError::Business(format!("发送消息失败: {}", e)))?;
    Ok(())
}

/// 构建转写 WebSocket URL（http->ws, https->wss，拼接授权参数）
fn build_ws_url(server_url: &str, token: &str, client_id: &str) -> Result<String, AppError> {
    let mut base = server_url.trim().trim_end_matches('/').to_string();
    if let Some(stripped) = base.strip_prefix("https://") {
        base = format!("wss://{}", stripped);
    } else if let Some(stripped) = base.strip_prefix("http://") {
        base = format!("ws://{}", stripped);
    }
    if base.ends_with(API_PREFIX) {
        base.truncate(base.len() - API_PREFIX.len());
    }

    let mut url = url::Url::parse(&format!("{}{}{}", base, API_PREFIX, TRANSCRIBE_PATH))
        .map_err(|e| AppError::Validation(format!("服务端地址无效: {}", e)))?;
    url.query_pairs_mut()
        .append_pair("token", token)
        .append_pair("client_id", client_id)
        // 浏览器/WS 无法附加自定义请求头，产品编码与 token/client_id 一致走查询参数
        .append_pair("product_code", crate::updater::PRODUCT_CODE);
    Ok(url.to_string())
}

/// 开始语音转写会话：建立 WebSocket 连接并发送 start 指令
#[tauri::command(rename_all = "camelCase")]
pub async fn voice_transcribe_start(state: State<'_, AppState>, app: AppHandle) -> Result<Res<bool>, AppError> {
    stop_voice_session().await;

    let server_url = state.get_config_value("serverurl").await
        .ok_or_else(|| AppError::Validation("服务端基础地址未配置".into()))?;
    let token = state.get_config_value("serverAuthToken").await
        .ok_or_else(|| AppError::Business("客户端授权token不存在，请先登录".into()))?;
    let client_id = state.get_config_value("serverAuthClientId").await
        .ok_or_else(|| AppError::Business("客户端授权client_id不存在，请先登录".into()))?;
    let public_key = state.get_config_value("serverAuthPublicKey").await
        .ok_or_else(|| AppError::Business("客户端授权public_key不存在，请先登录".into()))?;

    let ws_url = build_ws_url(&server_url, &token, &client_id)?;
    let (ws_stream, _) = tokio_tungstenite::connect_async(&ws_url)
        .await
        .map_err(|e| AppError::Business(format!("连接语音转写服务失败: {}", e)))?;
    let (mut sink, mut stream) = ws_stream.split();

    send_payload(&mut sink, &public_key, &serde_json::json!({
        "type": "start",
        "language": "zh",
        "target_language": null,
        "prompt": null,
        "vad": true,
        "delay": null,
    })).await?;

    let session_id = SESSION_SEQ.fetch_add(1, Ordering::SeqCst) + 1;

    // 读循环：接收转写结果并推送到前端
    let app_handle = app.clone();
    tauri::async_runtime::spawn(async move {
        // item_id -> 已推送给前端的确认文本（服务端 text/transcript 为累计全量，需换算增量）
        let mut committed_texts: std::collections::HashMap<String, String> = std::collections::HashMap::new();
        while let Some(msg) = stream.next().await {
            match msg {
                Ok(Message::Text(text)) => {
                    let Ok(message) = serde_json::from_str::<serde_json::Value>(&text) else {
                        continue;
                    };
                    let msg_type = message.get("type").and_then(|v| v.as_str()).unwrap_or("");
                    match msg_type {
                        // 增量转写：text 为已确认文本（累计），stash 为未确认尾部（忽略）
                        "conversation.item.input_audio_transcription.text" => {
                            let item_id = message.get("item_id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                            let stable = message.get("text").and_then(|v| v.as_str()).unwrap_or("");
                            let prev = committed_texts.get(&item_id).cloned().unwrap_or_default();
                            let delta = stable.strip_prefix(prev.as_str()).unwrap_or(stable);
                            committed_texts.insert(item_id, stable.to_string());
                            if !delta.is_empty() {
                                emit_event(&app_handle, "realtime", Some(delta.to_string()), None);
                            }
                        }
                        // 一句话转写完成：transcript 为该句完整文本，补发未推送的尾部
                        "conversation.item.input_audio_transcription.completed" => {
                            let item_id = message.get("item_id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                            let transcript = message.get("transcript").and_then(|v| v.as_str()).unwrap_or("");
                            let prev = committed_texts.remove(&item_id).unwrap_or_default();
                            let delta = transcript.strip_prefix(prev.as_str()).unwrap_or(transcript);
                            if !delta.is_empty() {
                                emit_event(&app_handle, "realtime", Some(delta.to_string()), None);
                            }
                        }
                        "realtime_event" => {
                            let text = message
                                .get("event")
                                .and_then(|e| e.get("text"))
                                .and_then(|t| t.as_str())
                                .filter(|t| !t.is_empty())
                                .map(|t| t.to_string());
                            if text.is_some() {
                                emit_event(&app_handle, "realtime", text, None);
                            }
                        }
                        "error" => {
                            let msg = message
                                .get("message")
                                .and_then(|v| v.as_str())
                                .unwrap_or("语音转写服务错误")
                                .to_string();
                            emit_event(&app_handle, "error", None, Some(msg));
                        }
                        _ => {}
                    }
                }
                Ok(Message::Close(_)) => break,
                Err(e) => {
                    emit_event(&app_handle, "error", None, Some(format!("语音转写连接异常: {}", e)));
                    break;
                }
                _ => {}
            }
        }
        emit_event(&app_handle, "closed", None, None);
        // 仅清理未被新会话替换的当前会话
        let mut guard = VOICE_SESSION.lock().await;
        if guard.as_ref().map(|s| s.id == session_id).unwrap_or(false) {
            *guard = None;
        }
    });

    *VOICE_SESSION.lock().await = Some(VoiceSession { id: session_id, sink, public_key });
    tracing::info!("[voice] 语音转写会话已开始 session_id={}", session_id);
    Ok(Res::ok(true))
}

/// 发送音频数据块（Base64 编码的 PCM 16kHz 16-bit 单声道）
#[tauri::command(rename_all = "camelCase")]
pub async fn voice_transcribe_send(audio_base64: String) -> Result<Res<bool>, AppError> {
    let mut guard = VOICE_SESSION.lock().await;
    let session = guard.as_mut()
        .ok_or_else(|| AppError::Business("语音转写会话不存在或已关闭".into()))?;
    send_payload(&mut session.sink, &session.public_key, &serde_json::json!({
        "type": "audio",
        "audio": audio_base64,
    })).await?;
    Ok(Res::ok(true))
}

/// 停止语音转写会话：提交音频段、停止转写并关闭连接
#[tauri::command(rename_all = "camelCase")]
pub async fn voice_transcribe_stop() -> Result<Res<bool>, AppError> {
    stop_voice_session().await;
    Ok(Res::ok(true))
}

async fn stop_voice_session() {
    let session = VOICE_SESSION.lock().await.take();
    if let Some(mut session) = session {
        let _ = send_payload(&mut session.sink, &session.public_key, &serde_json::json!({"type": "commit"})).await;
        let _ = send_payload(&mut session.sink, &session.public_key, &serde_json::json!({"type": "stop"})).await;
        let _ = session.sink.close().await;
        tracing::info!("[voice] 语音转写会话已停止 session_id={}", session.id);
    }
}
