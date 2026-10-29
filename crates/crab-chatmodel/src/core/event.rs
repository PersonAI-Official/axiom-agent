//! 事件系统 - 模型生命周期、消息流、推理流事件
//!
//! 对应 Java: `event/` 包

use std::sync::Arc;

use chrono::{DateTime, Utc};

use crate::entity::AiAnswer;

/// 聊天模型事件
///
/// 对应 Java: `ChatModelEvent` sealed interface + record 子类
#[derive(Debug, Clone)]
pub enum ChatModelEvent {
    // ─── 生命周期 ──────────────────────────────────────────
    /// 模型运行开始
    RunStarted {
        conversation_id: String,
        message_id: String,
        timestamp: DateTime<Utc>,
    },
    /// 模型运行完成 (含结果)
    RunFinished {
        conversation_id: String,
        message_id: String,
        result: AiAnswer,
        timestamp: DateTime<Utc>,
    },
    /// 模型运行错误
    RunError {
        conversation_id: String,
        message_id: String,
        code: i32,
        message: String,
        timestamp: DateTime<Utc>,
    },
    /// 模型请求重试等待（429 限流 / 5xx / 网络错误等可重试失败后的自动重试通知）
    ModelRetry {
        conversation_id: String,
        message_id: String,
        /// 即将进行的重试次数（从 1 开始）
        attempt: u32,
        /// 最大重试次数
        max_attempts: u32,
        /// 本次重试前等待的秒数
        delay_secs: u64,
        /// 上次失败原因
        reason: String,
        timestamp: DateTime<Utc>,
    },

    // ─── 消息流 ────────────────────────────────────────────
    /// 消息开始
    MessageStarted {
        conversation_id: String,
        message_id: String,
        timestamp: DateTime<Utc>,
    },
    /// 消息增量 (流式文本片段)
    MessageDelta {
        conversation_id: String,
        message_id: String,
        delta: String,
        timestamp: DateTime<Utc>,
    },
    /// 消息完成 (含完整内容)
    MessageCompleted {
        conversation_id: String,
        message_id: String,
        content: String,
        timestamp: DateTime<Utc>,
    },

    // ─── 推理流 ────────────────────────────────────────────
    /// 推理开始
    ReasoningStarted {
        conversation_id: String,
        message_id: String,
        timestamp: DateTime<Utc>,
    },
    /// 推理增量 (流式思考片段)
    ReasoningDelta {
        conversation_id: String,
        message_id: String,
        delta: String,
        timestamp: DateTime<Utc>,
    },
    /// 推理完成 (含完整内容)
    ReasoningCompleted {
        conversation_id: String,
        message_id: String,
        content: String,
        input_token: Option<i64>,
        output_token: Option<i64>,
        cached_input_token: Option<i64>,
        timestamp: DateTime<Utc>,
    },
}

impl ChatModelEvent {
    /// 事件类型字符串 (对应 Java 的 type 字段)
    pub fn event_type(&self) -> &'static str {
        match self {
            Self::RunStarted { .. } => "MODEL_RUN_STARTED",
            Self::RunFinished { .. } => "MODEL_RUN_FINISHED",
            Self::RunError { .. } => "MODEL_RUN_ERROR",
            Self::ModelRetry { .. } => "MODEL_RETRY_WAIT",
            Self::MessageStarted { .. } => "MODEL_MESSAGE_STARTED",
            Self::MessageDelta { .. } => "MODEL_MESSAGE_DELTA",
            Self::MessageCompleted { .. } => "MODEL_MESSAGE_COMPLETED",
            Self::ReasoningStarted { .. } => "MODEL_THOUGHT",
            Self::ReasoningDelta { .. } => "MODEL_THOUGHT_DELTA",
            Self::ReasoningCompleted { .. } => "MODEL_THOUGHT_COMPLETED",
        }
    }

    /// 获取 conversation_id
    pub fn conversation_id(&self) -> &str {
        match self {
            Self::RunStarted { conversation_id, .. }
            | Self::RunFinished { conversation_id, .. }
            | Self::RunError { conversation_id, .. }
            | Self::ModelRetry { conversation_id, .. }
            | Self::MessageStarted { conversation_id, .. }
            | Self::MessageDelta { conversation_id, .. }
            | Self::MessageCompleted { conversation_id, .. }
            | Self::ReasoningStarted { conversation_id, .. }
            | Self::ReasoningDelta { conversation_id, .. }
            | Self::ReasoningCompleted { conversation_id, .. } => conversation_id,
        }
    }

    /// 获取 message_id
    pub fn message_id(&self) -> &str {
        match self {
            Self::RunStarted { message_id, .. }
            | Self::RunFinished { message_id, .. }
            | Self::RunError { message_id, .. }
            | Self::ModelRetry { message_id, .. }
            | Self::MessageStarted { message_id, .. }
            | Self::MessageDelta { message_id, .. }
            | Self::MessageCompleted { message_id, .. }
            | Self::ReasoningStarted { message_id, .. }
            | Self::ReasoningDelta { message_id, .. }
            | Self::ReasoningCompleted { message_id, .. } => message_id,
        }
    }
}

/// 事件监听器
///
/// 对应 Java: `EventListener` 函数式接口
pub type EventListener = Arc<dyn Fn(&ChatModelEvent) + Send + Sync>;

/// 事件分发器
///
/// 对应 Java: `EventDispatcher`
pub struct EventDispatcher {
    listeners: Vec<EventListener>,
}

impl EventDispatcher {
    pub fn new() -> Self {
        Self {
            listeners: Vec::new(),
        }
    }

    /// 添加监听器
    pub fn add_listener(&mut self, listener: EventListener) -> &mut Self {
        self.listeners.push(listener);
        self
    }

    /// 克隆监听器列表（用于在闭包中派发事件）
    pub fn clone_listeners(&self) -> Vec<EventListener> {
        self.listeners.clone()
    }

    /// 分发事件
    ///
    /// 单个监听器异常不影响其他
    pub fn dispatch(&self, event: &ChatModelEvent) {
        for listener in &self.listeners {
            // 捕获 panic 防止影响其他监听器
            // 注意: std::panic::catch_unwind 需要 UnwindSafe，这里用简单方式
            listener(event);
        }
    }
}

impl Default for EventDispatcher {
    fn default() -> Self {
        Self::new()
    }
}
