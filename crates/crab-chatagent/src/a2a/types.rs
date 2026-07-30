//! A2A 协议类型定义
//!
//! 对应 Java: `a2a-java-sdk` 中的 AgentCard, Message, Task, Artifact 等类型

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 消息发送参数 (message/send, message/stream)
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct MessageSendParams {
    pub message: A2aMessage,
    #[serde(default, rename = "configuration")]
    pub config: Option<Value>,
}

/// 任务查询参数 (tasks/get)
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct TaskQueryParams {
    #[serde(rename = "taskId")]  
    pub task_id: String,
    #[serde(default)]
    pub history_length: Option<i32>,
}

/// 任务 ID 参数 (tasks/cancel)
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct TaskIdParams {
    #[serde(rename = "taskId")]
    pub task_id: String,
}

/// A2A 消息
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct A2aMessage {
    pub role: String,
    pub parts: Vec<A2aPart>,
    #[serde(default)]
    pub message_id: Option<String>,
    #[serde(default)]
    pub metadata: Option<Value>,
}

/// A2A 消息部分
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "type")]
pub enum A2aPart {
    #[serde(rename = "text")]
    Text { text: String, #[serde(default)] metadata: Option<Value> },
    #[serde(rename = "file")]
    File { file: Option<FileContent>, uri: Option<String>, #[serde(default)] metadata: Option<Value> },
    #[serde(rename = "data")]
    Data { data: Value, #[serde(default)] metadata: Option<Value> },
}

/// 文件内容
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct FileContent {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub mime_type: Option<String>,
    #[serde(default)]
    pub bytes: Option<String>,
}

/// A2A 任务
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct A2aTask {
    pub id: String,
    #[serde(default)]
    pub context_id: Option<String>,
    pub status: A2aTaskStatus,
    #[serde(default)]
    pub artifacts: Vec<A2aArtifact>,
    #[serde(default)]
    pub history: Vec<A2aMessage>,
    #[serde(default)]
    pub metadata: Option<Value>,
}

/// 任务状态
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct A2aTaskStatus {
    pub state: TaskState,
    #[serde(default)]
    pub message: Option<A2aMessage>,
    #[serde(default)]
    pub timestamp: Option<String>,
}

/// 任务状态枚举
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum TaskState {
    Submitted,
    Working,
    InputRequired,
    Completed,
    Canceled,
    Failed,
}

impl TaskState {
    pub fn is_final(&self) -> bool {
        matches!(self, Self::Completed | Self::Canceled | Self::Failed)
    }
}

/// 任务产物
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct A2aArtifact {
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    pub parts: Vec<A2aPart>,
    pub index: i32,
    #[serde(default)]
    pub metadata: Option<Value>,
}

/// 流式事件类型
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type")]
pub enum StreamingEventKind {
    #[serde(rename = "status-update")]
    TaskStatusUpdate {
        #[serde(rename = "taskId")]
        task_id: String,
        status: A2aTaskStatus,
        #[serde(default)]
        final_event: bool,
    },
    #[serde(rename = "artifact-update")]
    TaskArtifactUpdate {
        #[serde(rename = "taskId")]
        task_id: String,
        artifact: A2aArtifact,
    },
}

/// Agent Card (智能体名片)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentCard {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    pub url: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub capabilities: AgentCapabilities,
    #[serde(default)]
    pub default_input_modes: Vec<String>,
    #[serde(default)]
    pub default_output_modes: Vec<String>,
    #[serde(default)]
    pub skills: Vec<AgentSkill>,
    #[serde(default)]
    pub security_schemes: Value,
    #[serde(default)]
    pub security: Value,
    #[serde(default)]
    pub protocol_version: String,
    #[serde(default)]
    pub preferred_transport: String,
    #[serde(default)]
    pub additional_interfaces: Vec<Value>,
}

/// Agent 能力声明
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AgentCapabilities {
    #[serde(default)]
    pub streaming: bool,
    #[serde(default)]
    pub push_notifications: bool,
    #[serde(default)]
    pub state_transition: bool,
}

/// Agent 技能描述
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentSkill {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
}

/// 从 A2A 消息中提取纯文本
pub fn extract_text_from_message(message: &A2aMessage) -> String {
    message.parts.iter().filter_map(|part| {
        match part {
            A2aPart::Text { text, .. } => Some(text.as_str()),
            _ => None,
        }
    }).collect::<Vec<_>>().join("\n")
}
