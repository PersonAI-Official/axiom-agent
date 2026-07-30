//! 短期记忆 -> AiMessage 转换
//!
//! 用于 `answer_ask_user` 无状态恢复路径：从 `short_term_memory` 表读取记录，
//! 转换为 `AiMessage` 列表以重建 `ChatContextManager`。
//!
//! 关键点：
//! - assistant 记录的 content 是 `serde_json::to_string(AiAnswer)` 的结果，
//!   需按 `AiAnswer::Tools` / `AiAnswer::Text` 变体分发，避免丢失 `tool_calls`
//! - user 记录的 content 可能是纯文本或 `{"question":"...","uploadFileList":[...]}`
//! - tool 记录的 content 是 `{"toolCallId":"...","toolName":"...","result":"..."}`

use crab_chatmodel::{
    AiAnswer, AiMessage,
    entity::{
        AssistantMessage, ToolResultMessage, ToolsMessage, UserMessage, UserMessageItem,
        UserMessageImageUrl, UserMessageList,
    },
};
use crab_storage::ShortTermMemoryPo;

/// 将短期记忆记录转换为 AiMessage 列表
///
/// 转换失败的记录会被跳过并记录 warn 日志
pub fn convert_to_ai_messages(records: Vec<ShortTermMemoryPo>) -> Vec<AiMessage> {
    records
        .into_iter()
        .filter_map(|r| {
            let role = r.role.as_str();
            let content = r.content.unwrap_or_default();
            let result = match role {
                "user" => convert_user_record(&content),
                "assistant" => convert_assistant_record(&content),
                "tool" => convert_tool_record(&content),
                _ => {
                    tracing::warn!("[askUser] 未知角色: {}, 跳过", role);
                    return None;
                }
            };
            match result {
                Ok(msg) => Some(msg),
                Err(e) => {
                    tracing::warn!(
                        "[askUser] 消息转换失败 role={}, err={}, content_len={}",
                        role,
                        e,
                        content.len()
                    );
                    None
                }
            }
        })
        .collect()
}

/// 转换 user 记录
///
/// 存储格式：
/// - 无文件：纯文本 question
/// - 有文件：JSON `{"question":"...","uploadFileList":[{"name":"...","url":"..."}]}`
fn convert_user_record(content: &str) -> Result<AiMessage, serde_json::Error> {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(content) {
        if let Some(obj) = v.as_object() {
            if obj.contains_key("question") && obj.contains_key("uploadFileList") {
                let question = obj["question"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                let mut items: Vec<UserMessageItem> =
                    Vec::with_capacity(1 + obj["uploadFileList"].as_array().map(|a| a.len()).unwrap_or(0));
                if !question.is_empty() {
                    items.push(UserMessageItem::Text { text: question });
                }
                if let Some(files) = obj["uploadFileList"].as_array() {
                    for file in files {
                        if let Some(url) = file.get("url").and_then(|u| u.as_str()) {
                            if !url.is_empty() {
                                items.push(UserMessageItem::Image {
                                    image_url: UserMessageImageUrl {
                                        url: url.to_string(),
                                    },
                                });
                            }
                        }
                    }
                }
                return Ok(AiMessage::UserList(UserMessageList {
                    role: "user".into(),
                    content: items,
                }));
            }
        }
    }
    Ok(AiMessage::User(UserMessage::new(content)))
}

/// 转换 assistant 记录
///
/// 存储格式：`serde_json::to_string(AiAnswer)`
/// - `AiAnswer::Text` -> `AssistantMessage`
/// - `AiAnswer::Tools` -> `ToolsMessage`（保留 `tool_calls`，askUser 场景关键）
fn convert_assistant_record(content: &str) -> Result<AiMessage, serde_json::Error> {
    let answer: AiAnswer = serde_json::from_str(content)?;
    Ok(match answer {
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

/// 转换 tool 记录
///
/// 存储格式：`{"toolCallId":"...","toolName":"...","result":"..."}`
fn convert_tool_record(content: &str) -> Result<AiMessage, serde_json::Error> {
    let json: serde_json::Value = serde_json::from_str(content)?;
    let tool_call_id = json["toolCallId"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let tool_name = json["toolName"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let result = json["result"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    Ok(AiMessage::ToolResult(ToolResultMessage {
        role: "tool".into(),
        name: Some(tool_name),
        tool_call_id,
        content: result,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crab_chatmodel::{
        AiTextAnswer, AiToolsAnswer, ToolCall,
        entity::ToolCallFunction,
    };
    use crab_storage::ShortTermMemoryPo;

    fn make_record(role: &str, content: &str) -> ShortTermMemoryPo {
        ShortTermMemoryPo {
            id: format!("id-{}", role),
            agent_id: "agent-1".into(),
            role: role.into(),
            content: Some(content.into()),
            agent_type: "main".into(),
            conversation_id: Some("conv-1".into()),
            parent_conversation_id: None,
            input_token: 0,
            cached_input_token: 0,
            output_token: 0,
            sequence_no: 0,
            workspace_id: None,
            quest_id: None,
            create_time: None,
        }
    }

    // ─── convert_user_record ─────────────────────────────────

    #[test]
    fn test_convert_user_plain_text() {
        let records = vec![make_record("user", "hello world")];
        let messages = convert_to_ai_messages(records);
        assert_eq!(messages.len(), 1);
        match &messages[0] {
            AiMessage::User(u) => assert_eq!(u.content, "hello world"),
            other => panic!("预期 User, 实际: {:?}", other),
        }
    }

    #[test]
    fn test_convert_user_with_files() {
        let content = r#"{"question":"看图","uploadFileList":[{"name":"a.png","url":"http://x/a.png"}]}"#;
        let records = vec![make_record("user", content)];
        let messages = convert_to_ai_messages(records);
        assert_eq!(messages.len(), 1);
        match &messages[0] {
            AiMessage::UserList(u) => {
                assert_eq!(u.content.len(), 2);
                match &u.content[0] {
                    UserMessageItem::Text { text } => assert_eq!(text, "看图"),
                    other => panic!("预期 Text, 实际: {:?}", other),
                }
                match &u.content[1] {
                    UserMessageItem::Image { image_url } => {
                        assert_eq!(image_url.url, "http://x/a.png")
                    }
                    other => panic!("预期 Image, 实际: {:?}", other),
                }
            }
            other => panic!("预期 UserList, 实际: {:?}", other),
        }
    }

    #[test]
    fn test_convert_user_with_files_no_question_text() {
        let content = r#"{"question":"","uploadFileList":[{"name":"a.png","url":"http://x/a.png"}]}"#;
        let records = vec![make_record("user", content)];
        let messages = convert_to_ai_messages(records);
        assert_eq!(messages.len(), 1);
        match &messages[0] {
            AiMessage::UserList(u) => {
                // 空 question 应仅保留 Image 项
                assert_eq!(u.content.len(), 1);
                assert!(matches!(u.content[0], UserMessageItem::Image { .. }));
            }
            other => panic!("预期 UserList, 实际: {:?}", other),
        }
    }

    // ─── convert_assistant_record ────────────────────────────

    #[test]
    fn test_convert_assistant_text() {
        let answer = AiAnswer::Text(AiTextAnswer {
            content: "回复内容".into(),
            reasoning_content: Some("思考".into()),
            input_token: Some(10),
            output_token: Some(5),
            cached_input_token: None,
        });
        let content = serde_json::to_string(&answer).unwrap();
        let records = vec![make_record("assistant", &content)];
        let messages = convert_to_ai_messages(records);
        assert_eq!(messages.len(), 1);
        match &messages[0] {
            AiMessage::Assistant(a) => {
                assert_eq!(a.content, "回复内容");
                assert_eq!(a.reasoning_content.as_deref(), Some("思考"));
            }
            other => panic!("预期 Assistant, 实际: {:?}", other),
        }
    }

    #[test]
    fn test_convert_assistant_tools_preserves_tool_calls() {
        let answer = AiAnswer::Tools(AiToolsAnswer {
            content: "调用工具".into(),
            reasoning_content: None,
            tool_calls: vec![ToolCall {
                id: "call_abc".into(),
                r#type: "function".into(),
                function: ToolCallFunction {
                    name: "askUser".into(),
                    arguments: r#"{"question":"q1"}"#.into(),
                },
            }],
            input_token: Some(10),
            output_token: Some(5),
            cached_input_token: None,
        });
        let content = serde_json::to_string(&answer).unwrap();
        let records = vec![make_record("assistant", &content)];
        let messages = convert_to_ai_messages(records);
        assert_eq!(messages.len(), 1);
        match &messages[0] {
            AiMessage::Tools(t) => {
                assert_eq!(t.content, "调用工具");
                assert_eq!(t.tool_calls.len(), 1);
                assert_eq!(t.tool_calls[0].id, "call_abc");
                assert_eq!(t.tool_calls[0].function.name, "askUser");
            }
            other => panic!("预期 Tools, 实际: {:?}", other),
        }
    }

    // ─── convert_tool_record ─────────────────────────────────

    #[test]
    fn test_convert_tool_record() {
        let content = r#"{"toolCallId":"call_xyz","toolName":"search","result":"命中3条"}"#;
        let records = vec![make_record("tool", content)];
        let messages = convert_to_ai_messages(records);
        assert_eq!(messages.len(), 1);
        match &messages[0] {
            AiMessage::ToolResult(t) => {
                assert_eq!(t.tool_call_id, "call_xyz");
                assert_eq!(t.name.as_deref(), Some("search"));
                assert_eq!(t.content, "命中3条");
            }
            other => panic!("预期 ToolResult, 实际: {:?}", other),
        }
    }

    #[test]
    fn test_convert_askuser_answer_round_trip() {
        // 模拟 answer_ask_user 持久化的 askUser 答案记录格式
        // 确保多轮 askUser 重建时能正确解析
        let content = r#"{"toolCallId":"call_ask1","toolName":"askUser","result":"用户的名字是张三"}"#;
        let records = vec![make_record("tool", content)];
        let messages = convert_to_ai_messages(records);
        assert_eq!(messages.len(), 1);
        match &messages[0] {
            AiMessage::ToolResult(t) => {
                assert_eq!(t.tool_call_id, "call_ask1");
                assert_eq!(t.name.as_deref(), Some("askUser"));
                assert_eq!(t.content, "用户的名字是张三");
            }
            other => panic!("预期 ToolResult, 实际: {:?}", other),
        }
    }

    // ─── 混合场景 ────────────────────────────────────────────

    #[test]
    fn test_convert_mixed_records_full_askuser_dialog() {
        // 模拟 askUser 场景：user -> assistant(Tools with askUser) 暂停
        let user_answer = AiAnswer::Text(AiTextAnswer {
            content: "用户问题".into(),
            reasoning_content: None,
            input_token: None,
            output_token: None,
            cached_input_token: None,
        });
        let assistant_tools = AiAnswer::Tools(AiToolsAnswer {
            content: "需要询问".into(),
            reasoning_content: None,
            tool_calls: vec![ToolCall {
                id: "call_ask1".into(),
                r#type: "function".into(),
                function: ToolCallFunction {
                    name: "askUser".into(),
                    arguments: r#"{"question":"你的名字?"}"#.into(),
                },
            }],
            input_token: None,
            output_token: None,
            cached_input_token: None,
        });
        let records = vec![
            make_record("user", "用户问题"),
            make_record("assistant", &serde_json::to_string(&user_answer).unwrap()),
            // 注意：实际 askUser 暂停时，askUser 工具结果不会写入 short_term_memory
            // 这里模拟 assistant 发起 askUser 工具调用后暂停
            make_record("assistant", &serde_json::to_string(&assistant_tools).unwrap()),
        ];
        let messages = convert_to_ai_messages(records);
        assert_eq!(messages.len(), 3);
        // 验证最后一条是 Tools 且包含 askUser tool_call
        match &messages[2] {
            AiMessage::Tools(t) => {
                assert_eq!(t.tool_calls[0].id, "call_ask1");
                assert_eq!(t.tool_calls[0].function.name, "askUser");
            }
            other => panic!("预期 Tools, 实际: {:?}", other),
        }
    }

    #[test]
    fn test_convert_skips_unknown_role() {
        let records = vec![
            make_record("user", "hello"),
            make_record("system", "sys msg"),
            make_record("assistant", r#"{"Text":{"content":"hi","reasoning_content":null,"input_token":null,"output_token":null,"cached_input_token":null}}"#),
        ];
        let messages = convert_to_ai_messages(records);
        // system 角色被跳过
        assert_eq!(messages.len(), 2);
    }

    #[test]
    fn test_convert_skips_invalid_json() {
        let records = vec![
            make_record("user", "valid"),
            make_record("assistant", "not-json"),
            make_record("tool", "{invalid}"),
        ];
        let messages = convert_to_ai_messages(records);
        // 只有第一条有效
        assert_eq!(messages.len(), 1);
    }

    #[test]
    fn test_convert_empty_records() {
        let messages = convert_to_ai_messages(Vec::new());
        assert!(messages.is_empty());
    }

    #[test]
    fn test_convert_none_content_treated_as_empty() {
        let mut record = make_record("user", "");
        record.content = None;
        let messages = convert_to_ai_messages(vec![record]);
        assert_eq!(messages.len(), 1);
        match &messages[0] {
            AiMessage::User(u) => assert_eq!(u.content, ""),
            other => panic!("预期 User, 实际: {:?}", other),
        }
    }
}
