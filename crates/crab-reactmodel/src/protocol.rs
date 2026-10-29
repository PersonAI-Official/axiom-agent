//! Agent 内部统一事件模型
//!
//! 对应 Java: `protocol/internal/` 包
//!
//! `InternalEvent` 作为引擎内部唯一事件总线载荷，负责承接：
//! 模型原始流、ReAct 推理、工具执行、结构化实体变化、最终回答以及生命周期收口事件。

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::entity::{AiResultFunctionCall, QuestionStartExecutionRequest};

/// 工具日志流类型
///
/// 对应 `crab_chatmodel::ToolOutputEmitter` 的流类型约定，
/// serde 序列化为 snake_case 小写字符串（`stdout` / `stderr` / `system`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolLogStreamType {
    Stdout,
    Stderr,
    System,
}

impl ToolLogStreamType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Stdout => "stdout",
            Self::Stderr => "stderr",
            Self::System => "system",
        }
    }
}

impl From<&str> for ToolLogStreamType {
    fn from(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "stdout" => Self::Stdout,
            "stderr" => Self::Stderr,
            _ => Self::System,
        }
    }
}

impl std::fmt::Display for ToolLogStreamType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Agent 内部统一事件
///
/// 对应 Java: `InternalEvent` sealed interface + record 子类
#[derive(Debug, Clone)]
pub enum InternalEvent {
    // ─── 生命周期事件 (LifecycleEvent) ──────────────────────
    /// 会话开始
    RunStarted {
        conversation_id: String,
        message_id: String,
        input: QuestionStartExecutionRequest,
        timestamp: DateTime<Utc>,
    },
    /// 会话结束
    RunFinished {
        conversation_id: String,
        message_id: String,
        result: AiResultFunctionCall,
        timestamp: DateTime<Utc>,
    },
    /// 会话运行失败
    RunError {
        conversation_id: String,
        message_id: String,
        message: String,
        code: Option<String>,
        timestamp: DateTime<Utc>,
    },
    /// 运行中追加发送的用户消息（ReAct 循环在下一轮请求前插入上下文时派发，
    /// 供记忆持久化与前端历史回放识别；不开启新运行）
    UserMessage {
        conversation_id: String,
        message_id: String,
        input: QuestionStartExecutionRequest,
        timestamp: DateTime<Utc>,
    },

    // ─── 模型生命周期事件 (ModelLifecycleEvent) ─────────────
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
    /// 模型运行开始
    ModelRunStarted {
        conversation_id: String,
        message_id: String,
        timestamp: DateTime<Utc>,
    },
    /// 模型运行完成
    ModelRunFinished {
        conversation_id: String,
        message_id: String,
        result: crab_chatmodel::AiAnswer,
        timestamp: DateTime<Utc>,
    },
    /// 单次模型运行失败（区别于整个 ReAct 会话失败的 RunError）
    ModelRunError {
        conversation_id: String,
        message_id: String,
        message: String,
        code: i32,
        timestamp: DateTime<Utc>,
    },

    // ─── 模型消息事件 (ModelMessageEvent) ───────────────────
    /// 模型流式开始
    ModelMessageStarted {
        conversation_id: String,
        message_id: String,
        timestamp: DateTime<Utc>,
    },
    /// 模型流式增量
    ModelMessageDelta {
        conversation_id: String,
        message_id: String,
        delta: String,
        timestamp: DateTime<Utc>,
    },
    /// 模型一次性完成
    ModelMessageCompleted {
        conversation_id: String,
        message_id: String,
        content: String,
        timestamp: DateTime<Utc>,
    },

    // ─── 模型推理事件 (ModelReasoningEvent) ─────────────────
    /// 推理开始
    ModelThought {
        conversation_id: String,
        message_id: String,
        timestamp: DateTime<Utc>,
    },
    /// 推理增量
    ModelThoughtDelta {
        conversation_id: String,
        message_id: String,
        delta: String,
        timestamp: DateTime<Utc>,
    },
    /// 推理完成
    ModelThoughtCompleted {
        conversation_id: String,
        message_id: String,
        content: String,
        input_token: Option<i64>,
        output_token: Option<i64>,
        cached_input_token: Option<i64>,
        timestamp: DateTime<Utc>,
    },

    // ─── 工具执行事件 (ToolEvent) ───────────────────────────
    /// 工具开始执行
    ToolStarted {
        conversation_id: String,
        agent_id: Option<String>,
        tool_call_id: String,
        tool_name: String,
        arguments: Value,
        raw_expression: String,
        timestamp: DateTime<Utc>,
    },
    /// 工具执行日志增量
    ToolLogChunk {
        conversation_id: String,
        agent_id: Option<String>,
        tool_call_id: String,
        tool_name: String,
        delta: String,
        stream_type: ToolLogStreamType,
        timestamp: DateTime<Utc>,
    },
    /// 工具完成
    ToolCompleted {
        conversation_id: String,
        agent_id: Option<String>,
        tool_call_id: String,
        tool_name: String,
        arguments: Value,
        result: String,
        success: bool,
        message_id: String,
        timestamp: DateTime<Utc>,
    },
    /// 工具权限确认请求
    ToolPermissionRequest {
        conversation_id: String,
        agent_id: Option<String>,
        tool_call_id: String,
        tool_name: String,
        arguments: Value,
        raw_expression: String,
        timestamp: DateTime<Utc>,
    },
    /// 运行挂起退出（委派即挂起 / 无状态权限确认等待）
    ///
    /// 本级智能体识别到 callSubAgent 委派或（无状态模式下）ASK 工具后，
    /// 派生独立任务并优雅退出销毁对象，等待下级完成/用户确认后无状态重建续跑。
    RunSuspended {
        conversation_id: String,
        agent_id: Option<String>,
        /// 未决工具调用 ID 列表（Delegate 组 + Ask 组）
        pending_tool_call_ids: Vec<String>,
        message_id: String,
        timestamp: DateTime<Utc>,
    },
}

impl InternalEvent {
    /// 事件类型标识
    ///
    /// 对应 Java: `InternalEvent.type()`
    pub fn event_type(&self) -> &'static str {
        match self {
            Self::RunStarted { .. } => "RUN_STARTED",
            Self::RunFinished { .. } => "RUN_FINISHED",
            Self::RunError { .. } => "RUN_ERROR",
            Self::UserMessage { .. } => "USER_MESSAGE",
            Self::ModelRunStarted { .. } => "MODEL_RUN_STARTED",
            Self::ModelRunFinished { .. } => "MODEL_RUN_FINISHED",
            Self::ModelRunError { .. } => "MODEL_RUN_ERROR",
            Self::ModelRetry { .. } => "MODEL_RETRY_WAIT",
            Self::ModelMessageStarted { .. } => "MODEL_MESSAGE_STARTED",
            Self::ModelMessageDelta { .. } => "MODEL_MESSAGE_DELTA",
            Self::ModelMessageCompleted { .. } => "MODEL_MESSAGE_COMPLETED",
            Self::ModelThought { .. } => "MODEL_THOUGHT",
            Self::ModelThoughtDelta { .. } => "MODEL_THOUGHT_DELTA",
            Self::ModelThoughtCompleted { .. } => "MODEL_THOUGHT_COMPLETED",
            Self::ToolStarted { .. } => "TOOL_STARTED",
            Self::ToolLogChunk { .. } => "TOOL_LOG_CHUNK",
            Self::ToolCompleted { .. } => "TOOL_COMPLETED",
            Self::ToolPermissionRequest { .. } => "TOOL_PERMISSION_REQUEST",
            Self::RunSuspended { .. } => "RUN_SUSPENDED",
        }
    }

    /// 会话唯一标识
    ///
    /// 对应 Java: `InternalEvent.conversationId()`
    pub fn conversation_id(&self) -> &str {
        match self {
            Self::RunStarted { conversation_id, .. }
            | Self::RunFinished { conversation_id, .. }
            | Self::RunError { conversation_id, .. }
            | Self::UserMessage { conversation_id, .. }
            | Self::ModelRunStarted { conversation_id, .. }
            | Self::ModelRunFinished { conversation_id, .. }
            | Self::ModelRunError { conversation_id, .. }
            | Self::ModelRetry { conversation_id, .. }
            | Self::ModelMessageStarted { conversation_id, .. }
            | Self::ModelMessageDelta { conversation_id, .. }
            | Self::ModelMessageCompleted { conversation_id, .. }
            | Self::ModelThought { conversation_id, .. }
            | Self::ModelThoughtDelta { conversation_id, .. }
            | Self::ModelThoughtCompleted { conversation_id, .. }
            | Self::ToolStarted { conversation_id, .. }
            | Self::ToolLogChunk { conversation_id, .. }
            | Self::ToolCompleted { conversation_id, .. }
            | Self::ToolPermissionRequest { conversation_id, .. }
            | Self::RunSuspended { conversation_id, .. } => conversation_id,
        }
    }

    /// 事件时间戳
    ///
    /// 对应 Java: `InternalEvent.timestamp()`
    pub fn timestamp(&self) -> DateTime<Utc> {
        match self {
            Self::RunStarted { timestamp, .. }
            | Self::RunFinished { timestamp, .. }
            | Self::RunError { timestamp, .. }
            | Self::UserMessage { timestamp, .. }
            | Self::ModelRunStarted { timestamp, .. }
            | Self::ModelRunFinished { timestamp, .. }
            | Self::ModelRunError { timestamp, .. }
            | Self::ModelRetry { timestamp, .. }
            | Self::ModelMessageStarted { timestamp, .. }
            | Self::ModelMessageDelta { timestamp, .. }
            | Self::ModelMessageCompleted { timestamp, .. }
            | Self::ModelThought { timestamp, .. }
            | Self::ModelThoughtDelta { timestamp, .. }
            | Self::ModelThoughtCompleted { timestamp, .. }
            | Self::ToolStarted { timestamp, .. }
            | Self::ToolLogChunk { timestamp, .. }
            | Self::ToolCompleted { timestamp, .. }
            | Self::ToolPermissionRequest { timestamp, .. }
            | Self::RunSuspended { timestamp, .. } => *timestamp,
        }
    }
}

// ─── 便捷构造方法 ─────────────────────────────────────────────

impl InternalEvent {
    /// 创建 RunStarted 事件
    pub fn run_started(
        conversation_id: impl Into<String>,
        message_id: impl Into<String>,
        input: QuestionStartExecutionRequest,
    ) -> Self {
        Self::RunStarted {
            conversation_id: conversation_id.into(),
            message_id: message_id.into(),
            input,
            timestamp: Utc::now(),
        }
    }

    /// 创建 RunFinished 事件
    pub fn run_finished(
        conversation_id: impl Into<String>,
        message_id: impl Into<String>,
        result: AiResultFunctionCall,
    ) -> Self {
        Self::RunFinished {
            conversation_id: conversation_id.into(),
            message_id: message_id.into(),
            result,
            timestamp: Utc::now(),
        }
    }

    /// 创建 UserMessage 事件（运行中追加发送的用户消息插入上下文时派发）
    pub fn user_message(
        conversation_id: impl Into<String>,
        message_id: impl Into<String>,
        input: QuestionStartExecutionRequest,
    ) -> Self {
        Self::UserMessage {
            conversation_id: conversation_id.into(),
            message_id: message_id.into(),
            input,
            timestamp: Utc::now(),
        }
    }

    /// 创建 RunError 事件
    pub fn run_error(
        conversation_id: impl Into<String>,
        message_id: impl Into<String>,
        message: impl Into<String>,
        code: Option<String>,
    ) -> Self {
        Self::RunError {
            conversation_id: conversation_id.into(),
            message_id: message_id.into(),
            message: message.into(),
            code,
            timestamp: Utc::now(),
        }
    }

    /// 创建 ToolStarted 事件
    pub fn tool_started(
        conversation_id: impl Into<String>,
        agent_id: Option<String>,
        tool_call_id: impl Into<String>,
        tool_name: impl Into<String>,
        arguments: Value,
        raw_expression: impl Into<String>,
    ) -> Self {
        Self::ToolStarted {
            conversation_id: conversation_id.into(),
            agent_id,
            tool_call_id: tool_call_id.into(),
            tool_name: tool_name.into(),
            arguments,
            raw_expression: raw_expression.into(),
            timestamp: Utc::now(),
        }
    }

    /// 创建 ToolLogChunk 事件
    pub fn tool_log_chunk(
        conversation_id: impl Into<String>,
        agent_id: Option<String>,
        tool_call_id: impl Into<String>,
        tool_name: impl Into<String>,
        delta: impl Into<String>,
        stream_type: ToolLogStreamType,
    ) -> Self {
        Self::ToolLogChunk {
            conversation_id: conversation_id.into(),
            agent_id,
            tool_call_id: tool_call_id.into(),
            tool_name: tool_name.into(),
            delta: delta.into(),
            stream_type,
            timestamp: Utc::now(),
        }
    }

    /// 创建 ToolCompleted 事件
    pub fn tool_completed(
        conversation_id: impl Into<String>,
        agent_id: Option<String>,
        tool_call_id: impl Into<String>,
        tool_name: impl Into<String>,
        arguments: Value,
        result: impl Into<String>,
        success: bool,
        message_id: impl Into<String>,
    ) -> Self {
        Self::ToolCompleted {
            conversation_id: conversation_id.into(),
            agent_id,
            tool_call_id: tool_call_id.into(),
            tool_name: tool_name.into(),
            arguments,
            result: result.into(),
            success,
            message_id: message_id.into(),
            timestamp: Utc::now(),
        }
    }

    /// 创建 ToolPermissionRequest 事件
    pub fn tool_permission_request(
        conversation_id: impl Into<String>,
        agent_id: Option<String>,
        tool_call_id: impl Into<String>,
        tool_name: impl Into<String>,
        arguments: Value,
        raw_expression: impl Into<String>,
    ) -> Self {
        Self::ToolPermissionRequest {
            conversation_id: conversation_id.into(),
            agent_id,
            tool_call_id: tool_call_id.into(),
            tool_name: tool_name.into(),
            arguments,
            raw_expression: raw_expression.into(),
            timestamp: Utc::now(),
        }
    }

    /// 创建 RunSuspended 事件
    pub fn run_suspended(
        conversation_id: impl Into<String>,
        agent_id: Option<String>,
        pending_tool_call_ids: Vec<String>,
        message_id: impl Into<String>,
    ) -> Self {
        Self::RunSuspended {
            conversation_id: conversation_id.into(),
            agent_id,
            pending_tool_call_ids,
            message_id: message_id.into(),
            timestamp: Utc::now(),
        }
    }
}
