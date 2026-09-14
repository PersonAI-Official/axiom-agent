//! 数据模型 - 消息、回答、配置
//!
//! 对应 Java: `entity/` 包

use serde::{Deserialize, Serialize};

// ─── 消息模型 ──────────────────────────────────────────────

/// AI 消息 (多角色多模态)
///
/// 对应 Java: `AiMessage` 类层次
#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum AiMessage {
    /// 简单文本用户消息
    User(UserMessage),
    /// 多模态用户消息 (文本+图片)
    UserList(UserMessageList),
    /// 助手文本回复
    Assistant(AssistantMessage),
    /// 助手工具调用请求
    Tools(ToolsMessage),
    /// 工具执行结果
    ToolResult(ToolResultMessage),
}

impl<'de> Deserialize<'de> for AiMessage {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        let role = value
            .get("role")
            .and_then(|v| v.as_str())
            .unwrap_or("user")
            .to_string();
        let convert = |value: serde_json::Value| -> Result<AiMessage, D::Error> {
            match role.as_str() {
                "assistant" => {
                    if value.get("tool_calls").map_or(false, |v| v.is_array()) {
                        serde_json::from_value(value).map(AiMessage::Tools)
                    } else {
                        serde_json::from_value(value).map(AiMessage::Assistant)
                    }
                }
                "tool" => serde_json::from_value(value).map(AiMessage::ToolResult),
                _ => {
                    if value.get("content").map_or(false, |v| v.is_array()) {
                        serde_json::from_value(value).map(AiMessage::UserList)
                    } else {
                        serde_json::from_value(value).map(AiMessage::User)
                    }
                }
            }
            .map_err(serde::de::Error::custom)
        };
        convert(value)
    }
}

/// 简单文本用户消息
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserMessage {
    pub role: String,
    pub content: String,
}

impl UserMessage {
    pub fn new(content: impl Into<String>) -> Self {
        Self {
            role: "user".into(),
            content: content.into(),
        }
    }
}

/// 多模态用户消息
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserMessageList {
    pub role: String,
    pub content: Vec<UserMessageItem>,
}

/// 用户消息内容片段
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum UserMessageItem {
    #[serde(rename = "text")]
    Text { text: String },
    #[serde(rename = "image_url")]
    Image { image_url: UserMessageImageUrl },
}

/// 图片 URL 包装
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserMessageImageUrl {
    pub url: String,
}

/// 助手文本回复
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssistantMessage {
    pub role: String,
    #[serde(default)]
    pub content: String,
    #[serde(rename = "reasoning_content", default, skip_serializing_if = "Option::is_none")]
    pub reasoning_content: Option<String>,
}

impl AssistantMessage {
    pub fn new(content: impl Into<String>) -> Self {
        Self {
            role: "assistant".into(),
            content: content.into(),
            reasoning_content: None,
        }
    }
}

/// 助手工具调用请求
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolsMessage {
    pub role: String,
    #[serde(default)]
    pub content: String,
    #[serde(rename = "reasoning_content", default, skip_serializing_if = "Option::is_none")]
    pub reasoning_content: Option<String>,
    #[serde(rename = "tool_calls")]
    pub tool_calls: Vec<ToolCall>,
}

/// 工具调用
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    #[serde(default = "default_function_type")]
    pub r#type: String,
    pub function: ToolCallFunction,
}

fn default_function_type() -> String {
    "function".to_string()
}

/// 工具调用函数
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCallFunction {
    pub name: String,
    pub arguments: String,
}

/// 工具执行结果
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolResultMessage {
    pub role: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(rename = "tool_call_id")]
    pub tool_call_id: String,
    pub content: String,
}

impl ToolResultMessage {
    pub fn new(tool_call_id: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            role: "tool".into(),
            name: None,
            tool_call_id: tool_call_id.into(),
            content: content.into(),
        }
    }
}

impl AiMessage {
    /// 获取消息角色
    pub fn role(&self) -> &str {
        match self {
            Self::User(_) | Self::UserList(_) => "user",
            Self::Assistant(_) | Self::Tools(_) => "assistant",
            Self::ToolResult(_) => "tool",
        }
    }

    /// 创建简单用户消息
    pub fn user(content: impl Into<String>) -> Self {
        Self::User(UserMessage::new(content))
    }

    /// 创建助手消息
    pub fn assistant(content: impl Into<String>) -> Self {
        Self::Assistant(AssistantMessage::new(content))
    }

    /// 创建工具结果消息
    pub fn tool_result(tool_call_id: impl Into<String>, content: impl Into<String>) -> Self {
        Self::ToolResult(ToolResultMessage::new(tool_call_id, content))
    }
}

// ─── 回答模型 ──────────────────────────────────────────────

/// AI 回答 (文本或工具调用)
///
/// 对应 Java: `AiAnswer` 类层次
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum AiAnswer {
    /// 文本回答
    Text(AiTextAnswer),
    /// 工具调用回答
    Tools(AiToolsAnswer),
}

/// 文本回答
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiTextAnswer {
    pub content: String,
    pub reasoning_content: Option<String>,
    pub input_token: Option<i64>,
    pub output_token: Option<i64>,
    pub cached_input_token: Option<i64>,
    /// 模型结束原因（stop/length 等），None 表示上游未上报
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish_reason: Option<String>,
    /// 实际生成本次回答的模型编码（响应 chunk 的 model 字段），
    /// 自动选型时由网关路由决定，None 表示上游未上报
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

/// 工具调用回答
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiToolsAnswer {
    pub content: String,
    pub reasoning_content: Option<String>,
    pub tool_calls: Vec<ToolCall>,
    pub input_token: Option<i64>,
    pub output_token: Option<i64>,
    pub cached_input_token: Option<i64>,
    /// 模型结束原因（stop/length 等），None 表示上游未上报
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish_reason: Option<String>,
    /// 实际生成本次回答的模型编码（响应 chunk 的 model 字段），
    /// 自动选型时由网关路由决定，None 表示上游未上报
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

impl AiAnswer {
    /// 回答是否因输出长度上限被截断（finish_reason == "length"）
    pub fn is_truncated(&self) -> bool {
        let finish_reason = match self {
            Self::Text(a) => &a.finish_reason,
            Self::Tools(a) => &a.finish_reason,
        };
        finish_reason.as_deref() == Some("length")
    }

    /// 获取文本内容
    pub fn text_content(&self) -> &str {
        match self {
            Self::Text(a) => &a.content,
            Self::Tools(a) => &a.content,
        }
    }

    /// 获取推理内容
    pub fn reasoning_content(&self) -> Option<&str> {
        match self {
            Self::Text(a) => a.reasoning_content.as_deref(),
            Self::Tools(a) => a.reasoning_content.as_deref(),
        }
    }

    /// 是否为工具调用
    pub fn is_tool_call(&self) -> bool {
        matches!(self, Self::Tools(_))
    }

    /// 获取工具调用列表
    pub fn tool_calls(&self) -> Option<&[ToolCall]> {
        match self {
            Self::Tools(a) => Some(&a.tool_calls),
            Self::Text(_) => None,
        }
    }

    /// 获取输入 token 数
    pub fn input_token(&self) -> Option<i64> {
        match self {
            Self::Text(a) => a.input_token,
            Self::Tools(a) => a.input_token,
        }
    }

    /// 获取输出 token 数
    pub fn output_token(&self) -> Option<i64> {
        match self {
            Self::Text(a) => a.output_token,
            Self::Tools(a) => a.output_token,
        }
    }

    /// 获取缓存命中输入 token 数
    pub fn cached_input_token(&self) -> Option<i64> {
        match self {
            Self::Text(a) => a.cached_input_token,
            Self::Tools(a) => a.cached_input_token,
        }
    }

    /// 获取实际生成模型编码（响应上报的 model 字段）
    pub fn model(&self) -> Option<&str> {
        match self {
            Self::Text(a) => a.model.as_deref(),
            Self::Tools(a) => a.model.as_deref(),
        }
    }
}

// ─── 配置模型 ──────────────────────────────────────────────

/// 对话模型配置
///
/// 对应 Java: `ChatAiModelConfig`
#[derive(Debug, Clone, Default)]
pub struct ChatAiModelConfig {
    /// 厂商编码
    pub vendor: Option<String>,
    /// 模型编码
    pub model_code: Option<String>,
    /// API 密钥
    pub api_key: Option<String>,
    /// 模型 API 地址
    pub model_url: Option<String>,
    /// 远程服务 API 密钥 (SERVER_REMOTE 模式)
    pub remote_server_api_key: Option<String>,
    /// 远程服务客户端 ID
    pub client_id: Option<String>,
    /// 远程服务公钥
    pub public_key: Option<String>,
    /// 是否支持多模态（图片理解等）
    pub multimodal: Option<bool>,
}

/// 上传文件业务对象
///
/// 对应 Java: `AgentUploadFileBo`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentUploadFile {
    pub name: String,
    pub content: Option<String>,
    pub url: Option<String>,
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_deserialize_user_message() {
        let msg: AiMessage =
            serde_json::from_str(r#"{"role":"user","content":"你好"}"#).unwrap();
        match msg {
            AiMessage::User(u) => assert_eq!(u.content, "你好"),
            other => panic!("预期 User, 实际: {:?}", other),
        }
    }

    #[test]
    fn test_deserialize_assistant_message_not_swallowed_as_user() {
        let msg: AiMessage = serde_json::from_str(
            r#"{"role":"assistant","content":"我是助手","reasoning_content":"思考"}"#,
        )
        .unwrap();
        match msg {
            AiMessage::Assistant(a) => {
                assert_eq!(a.content, "我是助手");
                assert_eq!(a.reasoning_content.as_deref(), Some("思考"));
            }
            other => panic!("预期 Assistant, 实际: {:?}", other),
        }
    }

    #[test]
    fn test_deserialize_tools_message() {
        let msg: AiMessage = serde_json::from_str(
            r#"{"role":"assistant","content":"调用工具","tool_calls":[{"id":"call_1","type":"function","function":{"name":"search","arguments":"{}"}}]}"#,
        )
        .unwrap();
        match msg {
            AiMessage::Tools(t) => {
                assert_eq!(t.tool_calls.len(), 1);
                assert_eq!(t.tool_calls[0].function.name, "search");
            }
            other => panic!("预期 Tools, 实际: {:?}", other),
        }
    }

    #[test]
    fn test_deserialize_tool_result_message() {
        let msg: AiMessage = serde_json::from_str(
            r#"{"role":"tool","name":"search","tool_call_id":"call_1","content":"结果"}"#,
        )
        .unwrap();
        match msg {
            AiMessage::ToolResult(t) => {
                assert_eq!(t.tool_call_id, "call_1");
                assert_eq!(t.content, "结果");
            }
            other => panic!("预期 ToolResult, 实际: {:?}", other),
        }
    }

    #[test]
    fn test_deserialize_user_list_message() {
        let msg: AiMessage = serde_json::from_str(
            r#"{"role":"user","content":[{"type":"text","text":"看图"},{"type":"image_url","image_url":{"url":"http://x/a.png"}}]}"#,
        )
        .unwrap();
        match msg {
            AiMessage::UserList(u) => assert_eq!(u.content.len(), 2),
            other => panic!("预期 UserList, 实际: {:?}", other),
        }
    }

    #[test]
    fn test_serialize_round_trip_preserves_role() {
        let original = AiMessage::assistant("回复内容");
        let json = serde_json::to_string(&original).unwrap();
        let parsed: AiMessage = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.role(), "assistant");
        match parsed {
            AiMessage::Assistant(a) => assert_eq!(a.content, "回复内容"),
            other => panic!("预期 Assistant, 实际: {:?}", other),
        }
    }
}
