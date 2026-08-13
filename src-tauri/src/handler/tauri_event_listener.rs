//! Tauri 事件监听器
//!
//! 将 AGUI 事件协议桥接到 Tauri Event 系统，替代原 Java SSE/WebSocket 推送。
//!
//! 事件流路径：
//! `InternalEvent` → `InternalToAguiEventAdaptor` → `AguiEvent` → `app.emit("agui-event", ...)`

use crab_chatagent::protocol::{AguiEvent, InternalToAguiEventAdaptor, ProtocolEventAdaptor};
use crab_reactmodel::InternalEvent;
use std::sync::Arc;
use tauri::Emitter;

/// 创建 Tauri 事件监听器闭包
///
/// 将 `InternalEvent` 转换为 `AguiEvent` 并通过 Tauri Event 推送给前端。
/// 对应 Java 层的 `SseEmitter.send()` / `WebSocket.send()`。
///
/// # 参数
/// - `app`: Tauri AppHandle，用于 `emit()` 事件
/// - `adaptor`: AGUI 协议适配器（InternalEvent → AguiEvent）
///
/// # 返回
/// 可直接注册到 `InternalEventDispatcher` 的闭包
#[allow(dead_code)]
pub fn create_tauri_event_listener(
    app: tauri::AppHandle,
    adaptor: Arc<InternalToAguiEventAdaptor>,
) -> Arc<dyn Fn(&InternalEvent) + Send + Sync> {
    Arc::new(move |event: &InternalEvent| {
        let agui_events = adaptor.adapt(event);
        for agui_event in agui_events {
            // 通过 Tauri Event 推送前端，替代 SseEmitter.send()
            if let Err(e) = app.emit("agui-event", &agui_event) {
                eprintln!("[TauriEventListener] emit 事件失败: {}", e);
            }
        }
    })
}

/// 创建 Tauri 事件监听器（带事件持久化回调）
///
/// 除了推送前端，还会将事件持久化到 event_record 表。
/// 对应 Java 层的 `ChatEventListener`（SSE 推送 + DB 持久化）。
#[allow(dead_code)]
pub fn create_tauri_event_listener_with_persist<F>(
    app: tauri::AppHandle,
    adaptor: Arc<InternalToAguiEventAdaptor>,
    persist_callback: F,
) -> Arc<dyn Fn(&InternalEvent) + Send + Sync>
where
    F: Fn(&AguiEvent) + Send + Sync + 'static,
{
    Arc::new(move |event: &InternalEvent| {
        let agui_events = adaptor.adapt(event);
        for agui_event in agui_events {
            // 推送前端
            if let Err(e) = app.emit("agui-event", &agui_event) {
                eprintln!("[TauriEventListener] emit 事件失败: {}", e);
            }
            // 异步持久化
            persist_callback(&agui_event);
        }
    })
}
