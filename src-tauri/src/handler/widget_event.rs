//! 看板组件事件处理器
//!
//! 实现 `crab_chatagent::handler::WidgetEventHandler`，
//! 将看板组件的创建/修改/删除通过 Tauri Event 推送前端（`ops-widget-changed`），
//! 触发看板页即时刷新。

use crab_chatagent::handler::WidgetEventHandler;
use tauri::{AppHandle, Emitter};

/// 基于 Tauri Event 的看板组件事件处理器
pub struct TauriWidgetEventHandler {
    app: AppHandle,
}

impl TauriWidgetEventHandler {
    pub fn new(app: AppHandle) -> Self {
        Self { app }
    }
}

impl WidgetEventHandler for TauriWidgetEventHandler {
    fn notify_widget_changed(&self) {
        if let Err(e) = self.app.emit("ops-widget-changed", ()) {
            tracing::warn!("[widget] emit ops-widget-changed 事件失败: {}", e);
        }
    }
}
