//! 皮肤事件处理器模块
//!
//! 定义 [`SkinEventHandler`] trait，由上层模块（如 src-tauri）基于
//! Tauri Event 实现并注入，供皮肤工具在皮肤安装/激活后通知前端热更新。

/// 皮肤事件处理器
///
/// 皮肤数据操作由 `crab_skin::SkinManager` 直接完成，
/// 本接口仅负责将皮肤变更事件桥接到前端（`skin-changed`）。
pub trait SkinEventHandler: Send + Sync {
    /// 通知前端皮肤已变更（安装/激活），触发皮肤热更新
    fn notify_skin_changed(&self);
}
