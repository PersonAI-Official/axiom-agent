//! 格式转换函数

use super::*;

impl ShortTermMemoryOrganizer {
    /// 把短期记忆表中的 content 解析为 `AiMessage`
    ///
    /// 短期记忆表存储格式：
    /// - user: 纯文本或 `{"question":"...","uploadFileList":[...]}`
    /// - assistant: `serde_json::to_string(AiAnswer)` 的结果
    /// - tool: `{"toolCallId":"...","toolName":"...","result":"..."}`
    pub(crate) fn parse_short_memory_content_as_ai_message(role: &str, content: &str) -> Option<AiMessage> {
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
    pub(crate) fn ai_message_to_short_memory_content(message: &AiMessage) -> String {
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
            AiMessage::Assistant(a) => serde_json::to_string(&AiAnswer::Text(
                crab_chatmodel::entity::AiTextAnswer {
                    content: a.content.clone(),
                    reasoning_content: a.reasoning_content.clone(),
                    input_token: None,
                    output_token: None,
                    cached_input_token: None,
                },
            ))
            .unwrap_or_default(),
            AiMessage::Tools(t) => serde_json::to_string(&AiAnswer::Tools(
                crab_chatmodel::entity::AiToolsAnswer {
                    content: t.content.clone(),
                    reasoning_content: t.reasoning_content.clone(),
                    tool_calls: t.tool_calls.clone(),
                    input_token: None,
                    output_token: None,
                    cached_input_token: None,
                },
            ))
            .unwrap_or_default(),
            AiMessage::ToolResult(t) => serde_json::json!({
                "toolCallId": t.tool_call_id,
                "toolName": t.name.as_deref().unwrap_or(""),
                "result": t.content,
            })
            .to_string(),
        }
    }
}