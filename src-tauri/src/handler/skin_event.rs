//! 皮肤事件处理器
//!
//! 实现 `crab_chatagent::handler::SkinEventHandler`，
//! 将智能体皮肤工具的安装/激活结果通过 Tauri Event 推送前端（`skin-changed`），
//! 与 `commands/skin.rs` 中 Tauri 命令层的通知行为保持一致。

use crab_chatagent::handler::SkinEventHandler;
use tauri::{AppHandle, Emitter};

/// 基于 Tauri Event 的皮肤事件处理器
pub struct TauriSkinEventHandler {
    app: AppHandle,
}

impl TauriSkinEventHandler {
    pub fn new(app: AppHandle) -> Self {
        Self { app }
    }
}

impl SkinEventHandler for TauriSkinEventHandler {
    fn notify_skin_changed(&self) {
        if let Err(e) = self.app.emit("skin-changed", ()) {
            tracing::warn!("[skin] emit skin-changed 事件失败: {}", e);
        }
    }
}
