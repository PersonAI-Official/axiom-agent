//! ChatModelEvent -> InternalEvent 适配器
//!
//! 对应 Java: `protocol/adaptor/ChatModelEventAdapter`
//!
//! chatmodel 模块使用 `ChatModelEvent` 事件体系，
//! reactmodel 使用 `InternalEvent` 体系。
//! 本适配器负责将模型层事件转换为 Agent 层内部事件，
//! 并提供 `wrap` 方法将 `InternalEventDispatcher` 包装为
//! `crab_chatmodel::EventDispatcher` 供模型使用。

use std::sync::Arc;

use crab_chatmodel::{ChatModelEvent, EventDispatcher as ChatModelEventDispatcher};

use crate::event::InternalEventDispatcher;
use crate::protocol::InternalEvent;

/// ChatModelEvent -> InternalEvent 适配器
///
/// 对应 Java: `ChatModelEventAdapter`
pub struct ChatModelEventAdapter;

impl ChatModelEventAdapter {
    /// 将 reactmodel 的 `InternalEventDispatcher` 包装为
    /// chatmodel 的 `ChatModelEventDispatcher`。
    ///
    /// 模型通过包装后的 dispatcher 分发 `ChatModelEvent`，
    /// 适配器自动转换为 `InternalEvent` 并转发到目标 dispatcher。
    ///
    /// 对应 Java: `ChatModelEventAdapter.wrap(EventDispatcher<InternalEvent>)`
    pub fn wrap(target: Arc<InternalEventDispatcher>) -> ChatModelEventDispatcher {
        let mut wrapper = ChatModelEventDispatcher::new();
        wrapper.add_listener(Arc::new(move |model_event: &ChatModelEvent| {
            target.dispatch(&Self::to_internal_event(model_event));
        }));
        wrapper
    }

    /// 将单个 `ChatModelEvent` 转换为 `InternalEvent`
    ///
    /// 对应 Java: `ChatModelEventAdapter.toInternalEvent(ChatModelEvent)`
    pub fn to_internal_event(event: &ChatModelEvent) -> InternalEvent {
        match event {
            ChatModelEvent::RunStarted {
                conversation_id,
                message_id,
                timestamp,
            } => InternalEvent::ModelRunStarted {
                conversation_id: conversation_id.clone(),
                message_id: message_id.clone(),
                timestamp: *timestamp,
            },

            ChatModelEvent::RunFinished {
                conversation_id,
                message_id,
                result,
                timestamp,
            } => InternalEvent::ModelRunFinished {
                conversation_id: conversation_id.clone(),
                message_id: message_id.clone(),
                result: result.clone(),
                timestamp: *timestamp,
            },

            ChatModelEvent::RunError {
                conversation_id,
                message_id,
                code,
                message,
                timestamp,
            } => InternalEvent::ModelRunError {
                conversation_id: conversation_id.clone(),
                message_id: message_id.clone(),
                message: message.clone(),
                code: *code,
                timestamp: *timestamp,
            },

            ChatModelEvent::ModelRetry {
                conversation_id,
                message_id,
                attempt,
                max_attempts,
                delay_secs,
                reason,
                timestamp,
            } => InternalEvent::ModelRetry {
                conversation_id: conversation_id.clone(),
                message_id: message_id.clone(),
                attempt: *attempt,
                max_attempts: *max_attempts,
                delay_secs: *delay_secs,
                reason: reason.clone(),
                timestamp: *timestamp,
            },

            ChatModelEvent::MessageStarted {
                conversation_id,
                message_id,
                timestamp,
            } => InternalEvent::ModelMessageStarted {
                conversation_id: conversation_id.clone(),
                message_id: message_id.clone(),
                timestamp: *timestamp,
            },

            ChatModelEvent::MessageDelta {
                conversation_id,
                message_id,
                delta,
                timestamp,
            } => InternalEvent::ModelMessageDelta {
                conversation_id: conversation_id.clone(),
                message_id: message_id.clone(),
                delta: delta.clone(),
                timestamp: *timestamp,
            },

            ChatModelEvent::MessageCompleted {
                conversation_id,
                message_id,
                content,
                timestamp,
            } => InternalEvent::ModelMessageCompleted {
                conversation_id: conversation_id.clone(),
                message_id: message_id.clone(),
                content: content.clone(),
                timestamp: *timestamp,
            },

            ChatModelEvent::ReasoningStarted {
                conversation_id,
                message_id,
                timestamp,
            } => InternalEvent::ModelThought {
                conversation_id: conversation_id.clone(),
                message_id: message_id.clone(),
                timestamp: *timestamp,
            },

            ChatModelEvent::ReasoningDelta {
                conversation_id,
                message_id,
                delta,
                timestamp,
            } => InternalEvent::ModelThoughtDelta {
                conversation_id: conversation_id.clone(),
                message_id: message_id.clone(),
                delta: delta.clone(),
                timestamp: *timestamp,
            },

            ChatModelEvent::ReasoningCompleted {
                conversation_id,
                message_id,
                content,
                input_token,
                output_token,
                cached_input_token,
                timestamp,
            } => InternalEvent::ModelThoughtCompleted {
                conversation_id: conversation_id.clone(),
                message_id: message_id.clone(),
                content: content.clone(),
                input_token: *input_token,
                output_token: *output_token,
                cached_input_token: *cached_input_token,
                timestamp: *timestamp,
            },
        }
    }
}
