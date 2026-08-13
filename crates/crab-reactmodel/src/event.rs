//! 事件监听器与分发器
//!
//! 对应 Java: `event/` 包
//!
//! `EventDispatcher` 为泛型事件分发器，将同一事件分发给多个监听器。
//! `InternalEventDispatcher` 是 `EventDispatcher<InternalEvent>` 的类型别名。

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use crate::protocol::InternalEvent;

/// 事件监听器 (函数式接口)
///
/// 对应 Java: `EventListener<E>` 函数式接口
pub type EventListener<E> = Arc<dyn Fn(&E) + Send + Sync>;

/// 进程内事件分发器
///
/// 对应 Java: `EventDispatcher<E>` 类
///
/// 将同一事件分发给多个监听器，单个监听器异常不影响其他。
pub struct EventDispatcher<E> {
    listeners: Vec<EventListener<E>>,
}

impl<E> EventDispatcher<E> {
    pub fn new() -> Self {
        Self {
            listeners: Vec::new(),
        }
    }

    /// 添加监听器
    pub fn add_listener(&mut self, listener: EventListener<E>) -> &mut Self {
        self.listeners.push(listener);
        self
    }

    /// 是否有监听器
    pub fn has_listeners(&self) -> bool {
        !self.listeners.is_empty()
    }

    /// 分发事件
    ///
    /// 单个监听器异常不影响其他监听器：panic 被捕获并记录日志后继续派发
    pub fn dispatch(&self, event: &E) {
        for listener in &self.listeners {
            if catch_unwind(AssertUnwindSafe(|| listener(event))).is_err() {
                tracing::error!("事件监听器 panic，已跳过并继续派发其余监听器");
            }
        }
    }
}

impl<E> Clone for EventDispatcher<E> {
    fn clone(&self) -> Self {
        Self {
            listeners: self.listeners.clone(),
        }
    }
}

impl<E> Default for EventDispatcher<E> {
    fn default() -> Self {
        Self::new()
    }
}

// ─── InternalEvent 专用类型别名 ──────────────────────────────

/// InternalEvent 事件监听器
pub type InternalEventListener = EventListener<InternalEvent>;

/// InternalEvent 事件分发器
pub type InternalEventDispatcher = EventDispatcher<InternalEvent>;
