//! AGUI 事件协议
//!
//! 对应 Java: `protocol/agui/` 包
//!
//! 定义前端通信事件模型，由 [`InternalToAguiEventAdaptor`] 将引擎内部事件
//! 转换为 AGUI 事件后推送给前端。

use chrono::{DateTime, Utc};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crab_reactmodel::{AiResultFunctionCall, InternalEvent};

// ─── 内部类型 -> JSON Value 手动转换 ─────────────────────────

/// 将 QuestionStartExecutionRequest 转为 JSON
fn question_to_value(input: &crab_reactmodel::QuestionStartExecutionRequest) -> Value {
    serde_json::json!({
        "question": input.question,
        "uploadFileList": input.upload_file_list,
    })
}

/// 将 AiResultFunctionCall 转为 JSON
fn result_to_value(result: &AiResultFunctionCall) -> Value {
    serde_json::json!({
        "content": result.content,
        "thoughtContent": result.thought_content,
        "bodyJson": result.body_json,
        "stoppedByUser": result.stopped_by_user,
        "awaitingUserInput": result.awaiting_user_input,
        "inputToken": result.input_token,
        "outputToken": result.output_token,
        "cachedInputToken": result.cached_input_token,
    })
}

/// 将 AiAnswer 转为 JSON
fn ai_answer_to_value(answer: &crab_chatmodel::AiAnswer) -> Value {
    match answer {
        crab_chatmodel::AiAnswer::Text(t) => serde_json::json!({
            "type": "text",
            "content": t.content,
            "reasoningContent": t.reasoning_content,
            "inputToken": t.input_token,
            "outputToken": t.output_token,
            "cachedInputToken": t.cached_input_token,
            "model": t.model,
        }),
        crab_chatmodel::AiAnswer::Tools(t) => serde_json::json!({
            "type": "tools",
            "content": t.content,
            "reasoningContent": t.reasoning_content,
            "toolCalls": t.tool_calls,
            "inputToken": t.input_token,
            "outputToken": t.output_token,
            "cachedInputToken": t.cached_input_token,
            "model": t.model,
        }),
    }
}

// ─── 智能体阶段 ──────────────────────────────────────────────

/// 智能体执行阶段
///
/// 对应 Java: `AgentPhase` 枚举
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum AgentPhase {
    #[serde(rename = "INPUT")]
    Input,
    #[serde(rename = "THINKING")]
    Thinking,
    #[serde(rename = "TOOL_EXECUTION")]
    ToolExecution,
    #[serde(rename = "OUTPUT")]
    Output,
}

impl AgentPhase {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Input => "INPUT",
            Self::Thinking => "THINKING",
            Self::ToolExecution => "TOOL_EXECUTION",
            Self::Output => "OUTPUT",
        }
    }
}

// ─── 事件可见性 ──────────────────────────────────────────────

/// 事件可见性
///
/// 对应 Java: `EventVisibility` 枚举
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum EventVisibility {
    #[serde(rename = "SHOW")]
    Show,
    #[serde(rename = "COLLAPSED")]
    Collapsed,
    #[serde(rename = "HIDDEN")]
    Hidden,
    #[serde(rename = "NA")]
    Na,
}

impl EventVisibility {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Show => "SHOW",
            Self::Collapsed => "COLLAPSED",
            Self::Hidden => "HIDDEN",
            Self::Na => "NA",
        }
    }
}

// ─── 子智能体标识 ────────────────────────────────────────────

/// 子智能体标识
///
/// 对应 Java: `SubAgentRef` (Java record)
///
/// 用于在事件中标识事件来源的子智能体，前端据此区分主智能体与子智能体的事件消息。
/// 为 None 表示主智能体事件。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubAgentRef {
    /// 子智能体标识
    pub sub_agent_id: String,
    /// 子智能体名称
    pub sub_agent_name: String,
    /// 调用唯一标识，每次子智能体调用生成新 UUID
    pub invocation_id: String,
    /// 父级调用的 invocationId（多级委派场景由父级传入；主智能体直接委派时为 None）
    #[serde(default)]
    pub parent_invocation_id: Option<String>,
}

impl SubAgentRef {
    /// 创建子智能体标识（自动生成 invocation_id）
    pub fn new(sub_agent_id: impl Into<String>, sub_agent_name: impl Into<String>) -> Self {
        Self {
            sub_agent_id: sub_agent_id.into(),
            sub_agent_name: sub_agent_name.into(),
            invocation_id: uuid::Uuid::new_v4().to_string(),
            parent_invocation_id: None,
        }
    }

    /// 创建子智能体标识（指定 invocation_id）
    pub fn with_invocation_id(
        sub_agent_id: impl Into<String>,
        sub_agent_name: impl Into<String>,
        invocation_id: impl Into<String>,
    ) -> Self {
        Self {
            sub_agent_id: sub_agent_id.into(),
            sub_agent_name: sub_agent_name.into(),
            invocation_id: invocation_id.into(),
            parent_invocation_id: None,
        }
    }

    /// 设置父级调用标识（多级委派场景：父级把自己的 invocation_id 传给下级）
    pub fn with_parent_invocation_id(mut self, parent_invocation_id: impl Into<String>) -> Self {
        self.parent_invocation_id = Some(parent_invocation_id.into());
        self
    }
}

// ─── AGUI 事件 ───────────────────────────────────────────────

/// AGUI 事件协议
///
/// 对应 Java: `AguiEvent` sealed interface + record 子类
///
/// 前端通过 Tauri 事件接收此类型，按 `type` 字段分发处理。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
#[serde(rename_all = "camelCase")]
#[serde(rename_all_fields = "camelCase")]
pub enum AguiEvent {
    // ─── 生命周期事件 ──────────────────────────────────────
    #[serde(rename = "RUN_STARTED")]
    RunStarted {
        conversation_id: String,
        agent_id: String,
        timestamp: DateTime<Utc>,
        phase: AgentPhase,
        visibility: EventVisibility,
        #[serde(skip_serializing_if = "Option::is_none")]
        sub_agent: Option<SubAgentRef>,
        input: Value,
    },

    #[serde(rename = "RUN_FINISHED")]
    RunFinished {
        conversation_id: String,
        agent_id: String,
        timestamp: DateTime<Utc>,
        phase: AgentPhase,
        visibility: EventVisibility,
        #[serde(skip_serializing_if = "Option::is_none")]
        sub_agent: Option<SubAgentRef>,
        result: Value,
    },

    #[serde(rename = "RUN_ERROR")]
    RunError {
        conversation_id: String,
        agent_id: String,
        timestamp: DateTime<Utc>,
        phase: AgentPhase,
        visibility: EventVisibility,
        #[serde(skip_serializing_if = "Option::is_none")]
        sub_agent: Option<SubAgentRef>,
        message: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        code: Option<String>,
    },

    #[serde(rename = "MODEL_RUN_STARTED")]
    ModelRunStarted {
        conversation_id: String,
        agent_id: String,
        timestamp: DateTime<Utc>,
        phase: AgentPhase,
        visibility: EventVisibility,
        #[serde(skip_serializing_if = "Option::is_none")]
        sub_agent: Option<SubAgentRef>,
    },

    #[serde(rename = "MODEL_RUN_FINISHED")]
    ModelRunFinished {
        conversation_id: String,
        agent_id: String,
        timestamp: DateTime<Utc>,
        phase: AgentPhase,
        visibility: EventVisibility,
        #[serde(skip_serializing_if = "Option::is_none")]
        sub_agent: Option<SubAgentRef>,
        result: Value,
    },

    // ─── 文本消息事件 ──────────────────────────────────────
    #[serde(rename = "TEXT_MESSAGE_START")]
    TextMessageStart {
        conversation_id: String,
        agent_id: String,
        timestamp: DateTime<Utc>,
        phase: AgentPhase,
        visibility: EventVisibility,
        #[serde(skip_serializing_if = "Option::is_none")]
        sub_agent: Option<SubAgentRef>,
        message_id: String,
        #[serde(default = "default_assistant_role")]
        role: String,
    },

    #[serde(rename = "TEXT_MESSAGE_CONTENT")]
    TextMessageContent {
        conversation_id: String,
        agent_id: String,
        timestamp: DateTime<Utc>,
        phase: AgentPhase,
        visibility: EventVisibility,
        #[serde(skip_serializing_if = "Option::is_none")]
        sub_agent: Option<SubAgentRef>,
        message_id: String,
        content: String,
    },

    #[serde(rename = "TEXT_MESSAGE_END")]
    TextMessageEnd {
        conversation_id: String,
        agent_id: String,
        timestamp: DateTime<Utc>,
        phase: AgentPhase,
        visibility: EventVisibility,
        #[serde(skip_serializing_if = "Option::is_none")]
        sub_agent: Option<SubAgentRef>,
        message_id: String,
    },

    #[serde(rename = "TEXT_MESSAGE_CHUNK")]
    TextMessageChunk {
        conversation_id: String,
        agent_id: String,
        timestamp: DateTime<Utc>,
        phase: AgentPhase,
        visibility: EventVisibility,
        #[serde(skip_serializing_if = "Option::is_none")]
        sub_agent: Option<SubAgentRef>,
        message_id: String,
        #[serde(default = "default_assistant_role")]
        role: String,
        delta: String,
    },

    // ─── 工具调用事件 ──────────────────────────────────────
    #[serde(rename = "TOOL_CALL_START")]
    ToolCallStart {
        conversation_id: String,
        agent_id: String,
        timestamp: DateTime<Utc>,
        phase: AgentPhase,
        visibility: EventVisibility,
        #[serde(skip_serializing_if = "Option::is_none")]
        sub_agent: Option<SubAgentRef>,
        tool_call_id: String,
        tool_call_name: String,
        tool_args: Value,
    },

    #[serde(rename = "TOOL_CALL_END")]
    ToolCallEnd {
        conversation_id: String,
        agent_id: String,
        timestamp: DateTime<Utc>,
        phase: AgentPhase,
        visibility: EventVisibility,
        #[serde(skip_serializing_if = "Option::is_none")]
        sub_agent: Option<SubAgentRef>,
        tool_call_id: String,
        result: String,
        success: bool,
    },

    #[serde(rename = "TOOL_CALL_CHUNK")]
    ToolCallChunk {
        conversation_id: String,
        agent_id: String,
        timestamp: DateTime<Utc>,
        phase: AgentPhase,
        visibility: EventVisibility,
        #[serde(skip_serializing_if = "Option::is_none")]
        sub_agent: Option<SubAgentRef>,
        tool_call_id: String,
        tool_call_name: String,
        delta: String,
        stream_type: crab_reactmodel::ToolLogStreamType,
    },

    // ─── 推理事件 ──────────────────────────────────────────
    #[serde(rename = "REASONING_START")]
    ReasoningStart {
        conversation_id: String,
        agent_id: String,
        timestamp: DateTime<Utc>,
        phase: AgentPhase,
        visibility: EventVisibility,
        #[serde(skip_serializing_if = "Option::is_none")]
        sub_agent: Option<SubAgentRef>,
        message_id: String,
    },

    #[serde(rename = "REASONING_MESSAGE_CHUNK")]
    ReasoningMessageChunk {
        conversation_id: String,
        agent_id: String,
        timestamp: DateTime<Utc>,
        phase: AgentPhase,
        visibility: EventVisibility,
        #[serde(skip_serializing_if = "Option::is_none")]
        sub_agent: Option<SubAgentRef>,
        message_id: String,
        delta: String,
    },

    #[serde(rename = "REASONING_END")]
    ReasoningEnd {
        conversation_id: String,
        agent_id: String,
        timestamp: DateTime<Utc>,
        phase: AgentPhase,
        visibility: EventVisibility,
        #[serde(skip_serializing_if = "Option::is_none")]
        sub_agent: Option<SubAgentRef>,
        message_id: String,
        content: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        input_token: Option<i64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        output_token: Option<i64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        cached_input_token: Option<i64>,
    },

    // ─── 特殊事件 ──────────────────────────────────────────
    #[serde(rename = "RAW")]
    Raw {
        conversation_id: String,
        agent_id: String,
        timestamp: DateTime<Utc>,
        event: Value,
        source: String,
    },

    #[serde(rename = "CUSTOM")]
    Custom {
        conversation_id: String,
        agent_id: String,
        timestamp: DateTime<Utc>,
        name: String,
        value: Value,
    },
}

fn default_assistant_role() -> String {
    "assistant".to_string()
}

impl AguiEvent {
    /// 事件类型标识
    pub fn event_type(&self) -> &'static str {
        match self {
            Self::RunStarted { .. } => "RUN_STARTED",
            Self::RunFinished { .. } => "RUN_FINISHED",
            Self::RunError { .. } => "RUN_ERROR",
            Self::ModelRunStarted { .. } => "MODEL_RUN_STARTED",
            Self::ModelRunFinished { .. } => "MODEL_RUN_FINISHED",
            Self::TextMessageStart { .. } => "TEXT_MESSAGE_START",
            Self::TextMessageContent { .. } => "TEXT_MESSAGE_CONTENT",
            Self::TextMessageEnd { .. } => "TEXT_MESSAGE_END",
            Self::TextMessageChunk { .. } => "TEXT_MESSAGE_CHUNK",
            Self::ToolCallStart { .. } => "TOOL_CALL_START",
            Self::ToolCallEnd { .. } => "TOOL_CALL_END",
            Self::ToolCallChunk { .. } => "TOOL_CALL_CHUNK",
            Self::ReasoningStart { .. } => "REASONING_START",
            Self::ReasoningMessageChunk { .. } => "REASONING_MESSAGE_CHUNK",
            Self::ReasoningEnd { .. } => "REASONING_END",
            Self::Raw { .. } => "RAW",
            Self::Custom { .. } => "CUSTOM",
        }
    }

    /// 会话唯一标识
    pub fn conversation_id(&self) -> &str {
        match self {
            Self::RunStarted { conversation_id, .. }
            | Self::RunFinished { conversation_id, .. }
            | Self::RunError { conversation_id, .. }
            | Self::ModelRunStarted { conversation_id, .. }
            | Self::ModelRunFinished { conversation_id, .. }
            | Self::TextMessageStart { conversation_id, .. }
            | Self::TextMessageContent { conversation_id, .. }
            | Self::TextMessageEnd { conversation_id, .. }
            | Self::TextMessageChunk { conversation_id, .. }
            | Self::ToolCallStart { conversation_id, .. }
            | Self::ToolCallEnd { conversation_id, .. }
            | Self::ToolCallChunk { conversation_id, .. }
            | Self::ReasoningStart { conversation_id, .. }
            | Self::ReasoningMessageChunk { conversation_id, .. }
            | Self::ReasoningEnd { conversation_id, .. }
            | Self::Raw { conversation_id, .. }
            | Self::Custom { conversation_id, .. } => conversation_id,
        }
    }

    /// 智能体标识
    pub fn agent_id(&self) -> &str {
        match self {
            Self::RunStarted { agent_id, .. }
            | Self::RunFinished { agent_id, .. }
            | Self::RunError { agent_id, .. }
            | Self::ModelRunStarted { agent_id, .. }
            | Self::ModelRunFinished { agent_id, .. }
            | Self::TextMessageStart { agent_id, .. }
            | Self::TextMessageContent { agent_id, .. }
            | Self::TextMessageEnd { agent_id, .. }
            | Self::TextMessageChunk { agent_id, .. }
            | Self::ToolCallStart { agent_id, .. }
            | Self::ToolCallEnd { agent_id, .. }
            | Self::ToolCallChunk { agent_id, .. }
            | Self::ReasoningStart { agent_id, .. }
            | Self::ReasoningMessageChunk { agent_id, .. }
            | Self::ReasoningEnd { agent_id, .. }
            | Self::Raw { agent_id, .. }
            | Self::Custom { agent_id, .. } => agent_id,
        }
    }

    /// 事件时间戳
    pub fn timestamp(&self) -> DateTime<Utc> {
        match self {
            Self::RunStarted { timestamp, .. }
            | Self::RunFinished { timestamp, .. }
            | Self::RunError { timestamp, .. }
            | Self::ModelRunStarted { timestamp, .. }
            | Self::ModelRunFinished { timestamp, .. }
            | Self::TextMessageStart { timestamp, .. }
            | Self::TextMessageContent { timestamp, .. }
            | Self::TextMessageEnd { timestamp, .. }
            | Self::TextMessageChunk { timestamp, .. }
            | Self::ToolCallStart { timestamp, .. }
            | Self::ToolCallEnd { timestamp, .. }
            | Self::ToolCallChunk { timestamp, .. }
            | Self::ReasoningStart { timestamp, .. }
            | Self::ReasoningMessageChunk { timestamp, .. }
            | Self::ReasoningEnd { timestamp, .. }
            | Self::Raw { timestamp, .. }
            | Self::Custom { timestamp, .. } => *timestamp,
        }
    }

    /// 智能体执行阶段
    pub fn phase(&self) -> Option<&AgentPhase> {
        match self {
            Self::RunStarted { phase, .. }
            | Self::RunFinished { phase, .. }
            | Self::RunError { phase, .. }
            | Self::ModelRunStarted { phase, .. }
            | Self::ModelRunFinished { phase, .. }
            | Self::TextMessageStart { phase, .. }
            | Self::TextMessageContent { phase, .. }
            | Self::TextMessageEnd { phase, .. }
            | Self::TextMessageChunk { phase, .. }
            | Self::ToolCallStart { phase, .. }
            | Self::ToolCallEnd { phase, .. }
            | Self::ToolCallChunk { phase, .. }
            | Self::ReasoningStart { phase, .. }
            | Self::ReasoningMessageChunk { phase, .. }
            | Self::ReasoningEnd { phase, .. } => Some(phase),
            Self::Raw { .. } | Self::Custom { .. } => None,
        }
    }

    /// 事件可见性
    pub fn visibility(&self) -> Option<&EventVisibility> {
        match self {
            Self::RunStarted { visibility, .. }
            | Self::RunFinished { visibility, .. }
            | Self::RunError { visibility, .. }
            | Self::ModelRunStarted { visibility, .. }
            | Self::ModelRunFinished { visibility, .. }
            | Self::TextMessageStart { visibility, .. }
            | Self::TextMessageContent { visibility, .. }
            | Self::TextMessageEnd { visibility, .. }
            | Self::TextMessageChunk { visibility, .. }
            | Self::ToolCallStart { visibility, .. }
            | Self::ToolCallEnd { visibility, .. }
            | Self::ToolCallChunk { visibility, .. }
            | Self::ReasoningStart { visibility, .. }
            | Self::ReasoningMessageChunk { visibility, .. }
            | Self::ReasoningEnd { visibility, .. } => Some(visibility),
            Self::Raw { .. } | Self::Custom { .. } => None,
        }
    }
}

// ─── 事件适配器 trait ─────────────────────────────────────────

/// 协议事件适配器接口
///
/// 对应 Java: `ProtocolEventAdaptor<S, T>` 接口
pub trait ProtocolEventAdaptor<S>: Send + Sync {
    /// 将源事件转换为目标事件列表
    ///
    /// 一个源事件可能产生多个目标事件（如 MessageCompleted -> Content + End）
    fn adapt(&self, source: &S) -> Vec<AguiEvent>;

    /// 设置子智能体标识（子智能体事件携带 subAgent 字段，前端按嵌套卡片路由）
    fn set_sub_agent_ref(&self, _sub_agent_ref: Option<SubAgentRef>) {}
}

// ─── InternalEvent -> AguiEvent 适配器 ───────────────────────

/// InternalEvent 到 AguiEvent 的适配器
///
/// 对应 Java: `InternalToAguiEventAdaptor`
pub struct InternalToAguiEventAdaptor {
    /// 子智能体标识（None 表示主智能体事件）
    sub_agent_ref: RwLock<Option<SubAgentRef>>,
}

impl InternalToAguiEventAdaptor {
    pub fn new() -> Self {
        Self {
            sub_agent_ref: RwLock::new(None),
        }
    }

    /// 解析事件可见性
    ///
    /// 对应 Java: `AgentVisibilityResolver.resolve(agentId, phase)`
    fn resolve_visibility(phase: AgentPhase) -> EventVisibility {
        match phase {
            AgentPhase::Thinking | AgentPhase::ToolExecution => EventVisibility::Collapsed,
            AgentPhase::Input | AgentPhase::Output => EventVisibility::Show,
        }
    }

    /// 获取智能体标识
    fn resolve_agent_id(internal_agent_id: Option<&str>) -> String {
        internal_agent_id.map(|s| s.to_string()).unwrap_or_else(|| "main".to_string())
    }

    /// 创建携带公共字段的生命周期事件
    fn make_event_meta(
        conversation_id: &str,
        agent_id: &str,
        timestamp: DateTime<Utc>,
        phase: AgentPhase,
        sub_agent: &Option<SubAgentRef>,
    ) -> (String, String, DateTime<Utc>, AgentPhase, EventVisibility, Option<SubAgentRef>) {
        let visibility = Self::resolve_visibility(phase.clone());
        (
            conversation_id.to_string(),
            agent_id.to_string(),
            timestamp,
            phase,
            visibility,
            sub_agent.clone(),
        )
    }
}

impl Default for InternalToAguiEventAdaptor {
    fn default() -> Self {
        Self::new()
    }
}

impl ProtocolEventAdaptor<InternalEvent> for InternalToAguiEventAdaptor {
    fn adapt(&self, source: &InternalEvent) -> Vec<AguiEvent> {
        let sub_agent = self.sub_agent_ref.read().clone();
        let agent_id = sub_agent
            .as_ref()
            .map(|sa| sa.sub_agent_id.clone())
            .unwrap_or_else(|| "main".to_string());

        match source {
            // ─── 生命周期事件 ──────────────────────────────────
            InternalEvent::RunStarted {
                conversation_id,
                input,
                timestamp,
                ..
            } => {
                let (cid, aid, ts, phase, vis, sa) = Self::make_event_meta(
                    conversation_id, &agent_id, *timestamp, AgentPhase::Input, &sub_agent,
                );
                let input_val = question_to_value(input);
                vec![AguiEvent::RunStarted {
                    conversation_id: cid,
                    agent_id: aid,
                    timestamp: ts,
                    phase,
                    visibility: vis,
                    sub_agent: sa.clone(),
                    input: input_val,
                }]
            }

            InternalEvent::RunFinished {
                conversation_id,
                result,
                timestamp,
                ..
            } => {
                let (cid, aid, ts, phase, vis, sa) = Self::make_event_meta(
                    conversation_id, &agent_id, *timestamp, AgentPhase::Output, &sub_agent,
                );
                let result_val = result_to_value(result);
                vec![AguiEvent::RunFinished {
                    conversation_id: cid,
                    agent_id: aid,
                    timestamp: ts,
                    phase,
                    visibility: vis,
                    sub_agent: sa.clone(),
                    result: result_val,
                }]
            }

            InternalEvent::RunError {
                conversation_id,
                message,
                code,
                timestamp,
                ..
            } => {
                let (cid, aid, ts, phase, vis, sa) = Self::make_event_meta(
                    conversation_id, &agent_id, *timestamp, AgentPhase::Output, &sub_agent,
                );
                vec![AguiEvent::RunError {
                    conversation_id: cid,
                    agent_id: aid,
                    timestamp: ts,
                    phase,
                    visibility: vis,
                    sub_agent: sa.clone(),
                    message: message.clone(),
                    code: code.clone(),
                }]
            }

            // 运行中追加发送的用户消息：转 CUSTOM(USER_MESSAGE) 持久化，
            // 前端历史回放据此重建该条用户消息（live 路径发送时已乐观渲染，不重复建消息）
            InternalEvent::UserMessage {
                conversation_id,
                message_id,
                input,
                timestamp,
            } => {
                let aid = Self::resolve_agent_id(Some(agent_id.as_str()));
                let value = serde_json::json!({
                    "conversationId": conversation_id,
                    "agentId": aid,
                    "messageId": message_id,
                    "question": input.question,
                    "uploadFileList": input.upload_file_list.iter().map(|f| f.name.clone()).collect::<Vec<_>>(),
                });
                vec![AguiEvent::Custom {
                    conversation_id: conversation_id.clone(),
                    agent_id: aid,
                    timestamp: *timestamp,
                    name: "USER_MESSAGE".to_string(),
                    value,
                }]
            }

            // ─── 模型生命周期事件 ──────────────────────────────
            InternalEvent::ModelRunStarted {
                conversation_id,
                timestamp,
                ..
            } => {
                let (cid, aid, ts, phase, vis, sa) = Self::make_event_meta(
                    conversation_id, &agent_id, *timestamp, AgentPhase::Output, &sub_agent,
                );
                vec![AguiEvent::ModelRunStarted {
                    conversation_id: cid, agent_id: aid, timestamp: ts, phase, visibility: vis, sub_agent: sa.clone(),
                }]
            }

            InternalEvent::ModelRunFinished {
                conversation_id,
                result,
                timestamp,
                ..
            } => {
                let (cid, aid, ts, phase, vis, sa) = Self::make_event_meta(
                    conversation_id, &agent_id, *timestamp, AgentPhase::Output, &sub_agent,
                );
                let result_val = ai_answer_to_value(result);
                vec![AguiEvent::ModelRunFinished {
                    conversation_id: cid, agent_id: aid, timestamp: ts, phase, visibility: vis, sub_agent: sa.clone(), result: result_val,
                }]
            }

            // 单次模型运行失败：区别于整会话失败的 RUN_ERROR，以 Custom 事件透传，
            // 保留模型层 i32 错误码；整会话失败由引擎另行派发 RunError
            InternalEvent::ModelRunError {
                conversation_id,
                message_id,
                message,
                code,
                timestamp,
            } => {
                let aid = agent_id.clone();
                let value = serde_json::json!({
                    "conversationId": conversation_id,
                    "agentId": aid,
                    "messageId": message_id,
                    "message": message,
                    "code": code,
                });
                vec![AguiEvent::Custom {
                    conversation_id: conversation_id.clone(),
                    agent_id: aid,
                    timestamp: *timestamp,
                    name: "MODEL_RUN_ERROR".to_string(),
                    value,
                }]
            }

            // 模型请求重试等待：以 Custom 事件透传给前端展示失败原因与重试进度
            InternalEvent::ModelRetry {
                conversation_id,
                message_id,
                attempt,
                max_attempts,
                delay_secs,
                reason,
                timestamp,
            } => {
                let aid = agent_id.clone();
                let value = serde_json::json!({
                    "conversationId": conversation_id,
                    "agentId": aid,
                    "messageId": message_id,
                    "attempt": attempt,
                    "maxAttempts": max_attempts,
                    "delaySecs": delay_secs,
                    "reason": reason,
                });
                vec![AguiEvent::Custom {
                    conversation_id: conversation_id.clone(),
                    agent_id: aid,
                    timestamp: *timestamp,
                    name: "MODEL_RETRY_WAIT".to_string(),
                    value,
                }]
            }

            // ─── 模型消息事件 ──────────────────────────────────
            InternalEvent::ModelMessageStarted {
                conversation_id,
                message_id,
                timestamp,
                ..
            } => {
                let (cid, aid, ts, phase, vis, sa) = Self::make_event_meta(
                    conversation_id, &agent_id, *timestamp, AgentPhase::Output, &sub_agent,
                );
                vec![AguiEvent::TextMessageStart {
                    conversation_id: cid, agent_id: aid, timestamp: ts, phase, visibility: vis, sub_agent: sa.clone(),
                    message_id: message_id.clone(),
                    role: "assistant".to_string(),
                }]
            }

            InternalEvent::ModelMessageDelta {
                conversation_id,
                message_id,
                delta,
                timestamp,
                ..
            } => {
                let (cid, aid, ts, phase, vis, sa) = Self::make_event_meta(
                    conversation_id, &agent_id, *timestamp, AgentPhase::Output, &sub_agent,
                );
                vec![AguiEvent::TextMessageChunk {
                    conversation_id: cid, agent_id: aid, timestamp: ts, phase, visibility: vis, sub_agent: sa.clone(),
                    message_id: message_id.clone(),
                    role: "assistant".to_string(),
                    delta: delta.clone(),
                }]
            }

            InternalEvent::ModelMessageCompleted {
                conversation_id,
                message_id,
                content,
                timestamp,
                ..
            } => {
                let (cid, aid, ts, phase, vis, sa) = Self::make_event_meta(
                    conversation_id, &agent_id, *timestamp, AgentPhase::Output, &sub_agent,
                );
                // Completed 产生两个事件: Content + End
                vec![
                    AguiEvent::TextMessageContent {
                        conversation_id: cid.clone(), agent_id: aid.clone(), timestamp: ts, phase: phase.clone(), visibility: vis.clone(), sub_agent: sa.clone(),
                        message_id: message_id.clone(),
                        content: content.clone(),
                    },
                    AguiEvent::TextMessageEnd {
                        conversation_id: cid, agent_id: aid, timestamp: ts, phase, visibility: vis, sub_agent: sa.clone(),
                        message_id: message_id.clone(),
                    },
                ]
            }

            // ─── 模型推理事件 ──────────────────────────────────
            InternalEvent::ModelThought {
                conversation_id,
                message_id,
                timestamp,
                ..
            } => {
                let (cid, aid, ts, phase, vis, sa) = Self::make_event_meta(
                    conversation_id, &agent_id, *timestamp, AgentPhase::Thinking, &sub_agent,
                );
                vec![AguiEvent::ReasoningStart {
                    conversation_id: cid, agent_id: aid, timestamp: ts, phase, visibility: vis, sub_agent: sa.clone(),
                    message_id: message_id.clone(),
                }]
            }

            InternalEvent::ModelThoughtDelta {
                conversation_id,
                message_id,
                delta,
                timestamp,
                ..
            } => {
                let (cid, aid, ts, phase, vis, sa) = Self::make_event_meta(
                    conversation_id, &agent_id, *timestamp, AgentPhase::Thinking, &sub_agent,
                );
                vec![AguiEvent::ReasoningMessageChunk {
                    conversation_id: cid, agent_id: aid, timestamp: ts, phase, visibility: vis, sub_agent: sa.clone(),
                    message_id: message_id.clone(),
                    delta: delta.clone(),
                }]
            }

            InternalEvent::ModelThoughtCompleted {
                conversation_id,
                message_id,
                content,
                input_token,
                output_token,
                cached_input_token,
                timestamp,
                ..
            } => {
                let (cid, aid, ts, phase, vis, sa) = Self::make_event_meta(
                    conversation_id, &agent_id, *timestamp, AgentPhase::Thinking, &sub_agent,
                );
                vec![AguiEvent::ReasoningEnd {
                    conversation_id: cid, agent_id: aid, timestamp: ts, phase, visibility: vis, sub_agent: sa.clone(),
                    message_id: message_id.clone(),
                    content: content.clone(),
                    input_token: *input_token,
                    output_token: *output_token,
                    cached_input_token: *cached_input_token,
                }]
            }

            // ─── 工具执行事件 ──────────────────────────────────
            InternalEvent::ToolStarted {
                conversation_id,
                agent_id,
                tool_call_id,
                tool_name,
                arguments,
                raw_expression,
                timestamp,
                ..
            } => {
                let aid = Self::resolve_agent_id(agent_id.as_deref());
                let (cid, aid2, ts, phase, vis, sa) = Self::make_event_meta(
                    conversation_id, &aid, *timestamp, AgentPhase::ToolExecution, &sub_agent,
                );
                let _ = raw_expression;
                vec![AguiEvent::ToolCallStart {
                    conversation_id: cid, agent_id: aid2, timestamp: ts, phase, visibility: vis, sub_agent: sa.clone(),
                    tool_call_id: tool_call_id.clone(),
                    tool_call_name: tool_name.clone(),
                    tool_args: arguments.clone(),
                }]
            }

            InternalEvent::ToolLogChunk {
                conversation_id,
                agent_id,
                tool_call_id,
                tool_name,
                delta,
                stream_type,
                timestamp,
                ..
            } => {
                let aid = Self::resolve_agent_id(agent_id.as_deref());
                let (cid, aid2, ts, phase, vis, sa) = Self::make_event_meta(
                    conversation_id, &aid, *timestamp, AgentPhase::ToolExecution, &sub_agent,
                );
                vec![AguiEvent::ToolCallChunk {
                    conversation_id: cid, agent_id: aid2, timestamp: ts, phase, visibility: vis, sub_agent: sa.clone(),
                    tool_call_id: tool_call_id.clone(),
                    tool_call_name: tool_name.clone(),
                    delta: delta.clone(),
                    stream_type: *stream_type,
                }]
            }

            InternalEvent::ToolCompleted {
                conversation_id,
                agent_id,
                tool_call_id,
                tool_name,
                result,
                success,
                timestamp,
                ..
            } => {
                let aid = Self::resolve_agent_id(agent_id.as_deref());
                let (cid, aid2, ts, phase, vis, sa) = Self::make_event_meta(
                    conversation_id, &aid, *timestamp, AgentPhase::ToolExecution, &sub_agent,
                );
                let _ = tool_name;
                vec![AguiEvent::ToolCallEnd {
                    conversation_id: cid, agent_id: aid2, timestamp: ts, phase, visibility: vis, sub_agent: sa.clone(),
                    tool_call_id: tool_call_id.clone(),
                    result: result.clone(),
                    success: *success,
                }]
            }

            InternalEvent::ToolPermissionRequest {
                conversation_id,
                agent_id,
                tool_call_id,
                tool_name,
                arguments,
                raw_expression,
                timestamp,
                ..
            } => {
                let aid = Self::resolve_agent_id(agent_id.as_deref());
                let mut value = serde_json::json!({
                    "conversationId": conversation_id,
                    "agentId": aid,
                    "toolCallId": tool_call_id,
                    "toolName": tool_name,
                    "arguments": arguments,
                    "rawExpression": raw_expression,
                });
                // 子智能体上下文注入 subAgent 字段，前端与生命周期事件一样按 subAgent 路由
                if let Some(sa) = &sub_agent {
                    if let Ok(sa_value) = serde_json::to_value(sa) {
                        value["subAgent"] = sa_value;
                    }
                }
                vec![AguiEvent::Custom {
                    conversation_id: conversation_id.clone(),
                    agent_id: aid,
                    timestamp: *timestamp,
                    name: "TOOL_PERMISSION_REQUEST".to_string(),
                    value,
                }]
            }

            InternalEvent::RunSuspended {
                conversation_id,
                agent_id,
                pending_tool_call_ids,
                timestamp,
                ..
            } => {
                let aid = Self::resolve_agent_id(agent_id.as_deref());
                let mut value = serde_json::json!({
                    "conversationId": conversation_id,
                    "agentId": aid,
                    "pendingToolCallIds": pending_tool_call_ids,
                });
                // 子智能体挂起同样注入 subAgent 字段，前端据此把挂起态挂到对应嵌套卡片
                if let Some(sa) = &sub_agent {
                    if let Ok(sa_value) = serde_json::to_value(sa) {
                        value["subAgent"] = sa_value;
                    }
                }
                vec![AguiEvent::Custom {
                    conversation_id: conversation_id.clone(),
                    agent_id: aid,
                    timestamp: *timestamp,
                    name: "RUN_SUSPENDED".to_string(),
                    value,
                }]
            }
        }
    }

    fn set_sub_agent_ref(&self, sub_agent_ref: Option<SubAgentRef>) {
        *self.sub_agent_ref.write() = sub_agent_ref;
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sub_agent_event_wire_format_uses_camel_case_fields() {
        let tool_call = AguiEvent::ToolCallStart {
            conversation_id: "conv-1".to_string(),
            agent_id: "search_context".to_string(),
            timestamp: Utc::now(),
            phase: AgentPhase::ToolExecution,
            visibility: EventVisibility::Collapsed,
            sub_agent: Some(SubAgentRef::with_invocation_id(
                "search_context",
                "背景知识检索",
                "inv-1",
            )),
            tool_call_id: "call-1".to_string(),
            tool_call_name: "localRunCommand".to_string(),
            tool_args: serde_json::json!({"command": "ls"}),
        };
        let value = serde_json::to_value(&tool_call).unwrap();
        println!("TOOL_CALL_START => {}", serde_json::to_string(&value).unwrap());
        assert_eq!(value["type"], "TOOL_CALL_START");
        assert!(value.get("subAgent").is_some(), "前端按 camelCase subAgent 路由子智能体事件,实际键: {:?}", value.as_object().unwrap().keys().collect::<Vec<_>>());
        assert!(value.get("conversationId").is_some(), "conversationId 应为 camelCase");
        assert!(value.get("agentId").is_some(), "agentId 应为 camelCase");
        assert!(value.get("toolCallId").is_some(), "toolCallId 应为 camelCase");
        assert!(value.get("toolCallName").is_some(), "toolCallName 应为 camelCase");

        let text = AguiEvent::TextMessageContent {
            conversation_id: "conv-1".to_string(),
            agent_id: "search_context".to_string(),
            timestamp: Utc::now(),
            phase: AgentPhase::Output,
            visibility: EventVisibility::Show,
            sub_agent: Some(SubAgentRef::new("search_context", "背景知识检索")),
            message_id: "msg-1".to_string(),
            content: "你好".to_string(),
        };
        let value = serde_json::to_value(&text).unwrap();
        println!("TEXT_MESSAGE_CONTENT => {}", serde_json::to_string(&value).unwrap());
        assert!(value.get("subAgent").is_some(), "文本事件同样应携带 camelCase subAgent");
        assert!(value.get("messageId").is_some(), "messageId 应为 camelCase");
    }

    #[test]
    fn custom_event_omits_sub_agent_for_main_agent() {
        let adaptor = InternalToAguiEventAdaptor::new();
        let event = crab_reactmodel::InternalEvent::tool_permission_request(
            "conv-1",
            None,
            "tc-1",
            "localRunCommand",
            serde_json::json!({}),
            "raw",
        );
        let events = adaptor.adapt(&event);
        match &events[0] {
            AguiEvent::Custom { value, .. } => {
                assert!(
                    value.get("subAgent").is_none(),
                    "主智能体 Custom 事件不应携带 subAgent 字段"
                );
            }
            other => panic!("应为 Custom 事件: {:?}", other.event_type()),
        }
    }
}
