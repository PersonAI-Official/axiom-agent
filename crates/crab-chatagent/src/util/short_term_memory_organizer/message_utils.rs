//! AiMessage 工具函数

use crab_chatmodel::entity::{
    AiAnswer, AiMessage, AssistantMessage, ToolResultMessage, ToolsMessage, UserMessage,
    UserMessageItem, UserMessageList,
};

use super::organizer::ShortTermMemoryOrganizer;

impl ShortTermMemoryOrganizer {
    /// 从 `AiMessage` 中提取纯文本内容
    pub(super) fn extract_text_content(message: &AiMessage) -> String {
        match message {
            AiMessage::User(u) => u.content.clone(),
            AiMessage::Assistant(a) => a.content.clone(),
            AiMessage::Tools(t) => t.content.clone(),
            AiMessage::ToolResult(t) => t.content.clone(),
            AiMessage::UserList(list) => list
                .content
                .iter()
                .filter_map(|item| match item {
                    UserMessageItem::Text { text } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n"),
        }
    }

    /// 从 `AiMessage` 中提取全部图片的像素尺寸（按出现顺序）
    ///
    /// 仅 data URL / 裸 base64 可从头部解析；`http(s)://` 外链与解析失败均为 `None`
    /// （估算时按保底预留计）。
    pub(super) fn extract_image_dimensions(message: &AiMessage) -> Vec<Option<(u32, u32)>> {
        match message {
            AiMessage::UserList(list) => list
                .content
                .iter()
                .filter_map(|item| match item {
                    UserMessageItem::Image { image_url } => {
                        Some(super::image_tokens::parse_image_dimensions(&image_url.url))
                    }
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    /// 设置 `AiMessage` 的文本内容
    pub(super) fn set_message_text_content(message: &mut AiMessage, content: &str) {
        match message {
            AiMessage::User(u) => u.content = content.to_string(),
            AiMessage::Assistant(a) => a.content = content.to_string(),
            AiMessage::Tools(t) => t.content = content.to_string(),
            AiMessage::ToolResult(t) => t.content = content.to_string(),
            AiMessage::UserList(list) => {
                // 简单策略：第一个文本项替换，其余清空
                let mut first = true;
                for item in &mut list.content {
                    if let UserMessageItem::Text { text } = item {
                        if first {
                            *text = content.to_string();
                            first = false;
                        } else {
                            text.clear();
                        }
                    }
                }
            }
        }
    }

    /// 把短期记忆表中的 content 解析为 `AiMessage`
    ///
    /// 短期记忆表存储格式：
    /// - user: 纯文本或 `{"question":"...","uploadFileList":[...]}`
    /// - assistant: `serde_json::to_string(AiAnswer)` 的结果
    /// - tool: `{"toolCallId":"...","toolName":"...","result":"..."}`
    pub(crate) fn parse_short_memory_content_as_ai_message(
        role: &str,
        content: &str,
    ) -> Option<AiMessage> {
        match role {
            "user" => {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(content) {
                    if let Some(obj) = v.as_object() {
                        if obj.contains_key("question") && obj.contains_key("uploadFileList") {
                            let question = obj["question"].as_str().unwrap_or_default().to_string();
                            let mut items: Vec<UserMessageItem> = Vec::new();
                            if !question.is_empty() {
                                items.push(UserMessageItem::Text { text: question });
                            }
                            return Some(AiMessage::UserList(UserMessageList {
                                role: "user".into(),
                                content: items,
                            }));
                        }
                    }
                }
                Some(AiMessage::User(UserMessage::new(content)))
            }
            "assistant" => {
                let answer: AiAnswer = serde_json::from_str(content).ok()?;
                Some(match answer {
                    AiAnswer::Text(t) => AiMessage::Assistant(AssistantMessage {
                        role: "assistant".into(),
                        content: t.content,
                        reasoning_content: t.reasoning_content,
                    }),
                    AiAnswer::Tools(t) => AiMessage::Tools(ToolsMessage {
                        role: "assistant".into(),
                        content: t.content,
                        reasoning_content: t.reasoning_content,
                        tool_calls: t.tool_calls,
                    }),
                })
            }
            "tool" => {
                let json: serde_json::Value = serde_json::from_str(content).ok()?;
                let tool_call_id = json["toolCallId"].as_str().unwrap_or_default().to_string();
                let tool_name = json["toolName"].as_str().unwrap_or_default().to_string();
                let result = json["result"].as_str().unwrap_or_default().to_string();
                Some(AiMessage::ToolResult(ToolResultMessage {
                    role: "tool".into(),
                    name: Some(tool_name),
                    tool_call_id,
                    content: result,
                }))
            }
            _ => None,
        }
    }

    /// 把 `AiMessage` 转换回短期记忆表 content 格式
    pub(super) fn ai_message_to_short_memory_content(message: &AiMessage) -> String {
        match message {
            AiMessage::User(u) => u.content.clone(),
            AiMessage::UserList(list) => {
                let question = list
                    .content
                    .iter()
                    .filter_map(|item| match item {
                        UserMessageItem::Text { text } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                let upload_files: Vec<serde_json::Value> = list
                    .content
                    .iter()
                    .filter_map(|item| match item {
                        UserMessageItem::Image { image_url } => Some(serde_json::json!({
                            "url": image_url.url,
                            "name": "",
                        })),
                        _ => None,
                    })
                    .collect();
                serde_json::json!({
                    "question": question,
                    "uploadFileList": upload_files,
                })
                .to_string()
            }
            AiMessage::Assistant(a) => {
                serde_json::to_string(&AiAnswer::Text(crab_chatmodel::entity::AiTextAnswer {
                    content: a.content.clone(),
                    reasoning_content: a.reasoning_content.clone(),
                    input_token: None,
                    output_token: None,
                    cached_input_token: None,
                    finish_reason: None,
                    model: None,
                }))
                .unwrap_or_default()
            }
            AiMessage::Tools(t) => {
                serde_json::to_string(&AiAnswer::Tools(crab_chatmodel::entity::AiToolsAnswer {
                    content: t.content.clone(),
                    reasoning_content: t.reasoning_content.clone(),
                    tool_calls: t.tool_calls.clone(),
                    input_token: None,
                    output_token: None,
                    cached_input_token: None,
                    finish_reason: None,
                    model: None,
                }))
                .unwrap_or_default()
            }
            AiMessage::ToolResult(t) => serde_json::json!({
                "toolCallId": t.tool_call_id,
                "toolName": t.name.as_deref().unwrap_or(""),
                "result": t.content,
            })
            .to_string(),
        }
    }
}
