//! 对话相关共享类型与业务处理
//!
//! free 模式对话命令（stream_chat_agui / answer_ask_user / 控制台等）已随前端精简移除；
//! 保留 `stream_chat`（运维对话链路 ops_chat_send 复用）、`resume`（委派完成冒泡与
//! 重启恢复）、`message_convert`（上下文重建）三个业务模块与对话请求类型。

pub mod stream_chat;
pub mod message_convert;
pub mod resume;

use serde::{Deserialize, Serialize};

/// 对话请求（对应 Java `ChatRequest`）
#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ChatRequest {
    pub agent_id: String,
    pub content: String,
    pub files: Option<Vec<AgentUploadFile>>,
    pub workspace_id: String,
    pub quest_id: String,
    pub workspace_path: Option<String>,
}

/// 上传文件信息
#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AgentUploadFile {
    pub file_name: String,
    pub file_content: String,
    pub file_type: Option<String>,
}
