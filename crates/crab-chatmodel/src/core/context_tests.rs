use super::*;
use crate::entity::AiMessage;

fn make_record(conversation_id: &str, role: &str, content: &str) -> ContextRecord {
    ContextRecord {
        conversation_id: conversation_id.to_string(),
        role: role.to_string(),
        content: content.to_string(),
        create_time: Utc::now(),
    }
}

fn make_request(
    current_id: &str,
    current: Vec<ContextRecord>,
    existing: Vec<ContextRecord>,
) -> CompressRequest {
    CompressRequest {
        current_conversation_id: current_id.to_string(),
        current_conversation_records: current,
        existing_short_memory_records: existing,
        in_loop: false,
        last_call_input_token: None,
        last_call_model: None,
    }
}

// ─── NoOpContextCompressor 测试 ────────────────────────────

#[test]
fn test_noop_compressor_empty_inputs() {
    let compressor = NoOpContextCompressor;
    let result = compressor.compress(&make_request("ctx-1", vec![], vec![]));
    assert!(result.records_to_save.is_empty());
}

#[test]
fn test_noop_compressor_only_current_records() {
    let compressor = NoOpContextCompressor;
    let current = vec![
        make_record("ctx-1", "user", "hello"),
        make_record("ctx-1", "assistant", "hi"),
    ];
    let result = compressor.compress(&make_request("ctx-1", current, vec![]));
    assert_eq!(result.records_to_save.len(), 2);
    assert_eq!(result.records_to_save[0].content, "hello");
    assert_eq!(result.records_to_save[1].content, "hi");
}

#[test]
fn test_noop_compressor_only_existing_records() {
    let compressor = NoOpContextCompressor;
    let existing = vec![
        make_record("ctx-0", "user", "old question"),
        make_record("ctx-0", "assistant", "old answer"),
    ];
    let result = compressor.compress(&make_request("ctx-1", vec![], existing));
    assert_eq!(result.records_to_save.len(), 2);
    assert_eq!(result.records_to_save[0].content, "old question");
    assert_eq!(result.records_to_save[1].content, "old answer");
}

#[test]
fn test_noop_compressor_merges_existing_before_current() {
    let compressor = NoOpContextCompressor;
    let existing = vec![make_record("ctx-0", "user", "old")];
    let current = vec![make_record("ctx-1", "user", "new")];
    let result = compressor.compress(&make_request("ctx-1", current, existing));
    assert_eq!(result.records_to_save.len(), 2);
    assert_eq!(result.records_to_save[0].content, "old");
    assert_eq!(result.records_to_save[1].content, "new");
}

#[test]
fn test_noop_compressor_preserves_record_fields() {
    let compressor = NoOpContextCompressor;
    let current = vec![make_record("ctx-1", "assistant", "reply")];
    let result = compressor.compress(&make_request("ctx-1", current, vec![]));
    assert_eq!(result.records_to_save.len(), 1);
    assert_eq!(result.records_to_save[0].conversation_id, "ctx-1");
    assert_eq!(result.records_to_save[0].role, "assistant");
}

#[test]
fn test_noop_compressor_box_clone_produces_equivalent() {
    let compressor = NoOpContextCompressor;
    let cloned = compressor.box_clone();
    let request = make_request(
        "ctx-1",
        vec![make_record("ctx-1", "user", "x")],
        vec![make_record("ctx-0", "user", "y")],
    );
    let r1 = compressor.compress(&request);
    let r2 = cloned.compress(&request);
    assert_eq!(r1.records_to_save.len(), r2.records_to_save.len());
    assert_eq!(r1.records_to_save[0].content, r2.records_to_save[0].content);
    assert_eq!(r1.records_to_save[1].content, r2.records_to_save[1].content);
}

// ─── 自定义压缩器 (验证 trait 扩展性) ─────────────────────

struct KeepLastNCompressor(usize);

impl ContextCompressor for KeepLastNCompressor {
    fn compress(&self, request: &CompressRequest) -> CompressResult {
        let mut records = request.existing_short_memory_records.clone();
        records.extend(request.current_conversation_records.clone());
        let len = records.len();
        if len > self.0 {
            records = records.split_off(len - self.0);
        }
        CompressResult {
            records_to_save: records,
        }
    }

    fn box_clone(&self) -> Box<dyn ContextCompressor> {
        Box::new(KeepLastNCompressor(self.0))
    }
}

struct DedupByRoleCompressor;

impl ContextCompressor for DedupByRoleCompressor {
    fn compress(&self, request: &CompressRequest) -> CompressResult {
        let mut records = request.existing_short_memory_records.clone();
        records.extend(request.current_conversation_records.clone());
        let mut seen_roles = std::collections::HashSet::new();
        let mut result = Vec::new();
        for r in records.into_iter().rev() {
            if seen_roles.insert(r.role.clone()) {
                result.push(r);
            }
        }
        result.reverse();
        CompressResult {
            records_to_save: result,
        }
    }

    fn box_clone(&self) -> Box<dyn ContextCompressor> {
        Box::new(DedupByRoleCompressor)
    }
}

struct VerifyingCompressor {
    expected_current_id: String,
    expected_current_count: usize,
    expected_existing_count: usize,
}

impl ContextCompressor for VerifyingCompressor {
    fn compress(&self, request: &CompressRequest) -> CompressResult {
        assert_eq!(request.current_conversation_id, self.expected_current_id);
        assert_eq!(
            request.current_conversation_records.len(),
            self.expected_current_count
        );
        assert_eq!(
            request.existing_short_memory_records.len(),
            self.expected_existing_count
        );
        for r in &request.current_conversation_records {
            assert_eq!(r.conversation_id, self.expected_current_id);
        }
        for r in &request.existing_short_memory_records {
            assert_ne!(r.conversation_id, self.expected_current_id);
        }
        let mut records = request.existing_short_memory_records.clone();
        records.extend(request.current_conversation_records.clone());
        CompressResult {
            records_to_save: records,
        }
    }

    fn box_clone(&self) -> Box<dyn ContextCompressor> {
        Box::new(VerifyingCompressor {
            expected_current_id: self.expected_current_id.clone(),
            expected_current_count: self.expected_current_count,
            expected_existing_count: self.expected_existing_count,
        })
    }
}

#[test]
fn test_custom_compressor_keep_last_n() {
    let compressor = KeepLastNCompressor(2);
    let existing = vec![make_record("ctx-0", "user", "e1")];
    let current = vec![
        make_record("ctx-1", "user", "c1"),
        make_record("ctx-1", "assistant", "c2"),
        make_record("ctx-1", "user", "c3"),
    ];
    let result = compressor.compress(&make_request("ctx-1", current, existing));
    assert_eq!(result.records_to_save.len(), 2);
    assert_eq!(result.records_to_save[0].content, "c2");
    assert_eq!(result.records_to_save[1].content, "c3");
}

#[test]
fn test_custom_compressor_keep_last_n_when_under_limit() {
    let compressor = KeepLastNCompressor(10);
    let current = vec![make_record("ctx-1", "user", "only")];
    let result = compressor.compress(&make_request("ctx-1", current, vec![]));
    assert_eq!(result.records_to_save.len(), 1);
    assert_eq!(result.records_to_save[0].content, "only");
}

#[test]
fn test_custom_compressor_dedup_by_role() {
    let compressor = DedupByRoleCompressor;
    let current = vec![
        make_record("ctx-1", "user", "u1"),
        make_record("ctx-1", "assistant", "a1"),
        make_record("ctx-1", "user", "u2"),
    ];
    let result = compressor.compress(&make_request("ctx-1", current, vec![]));
    assert_eq!(result.records_to_save.len(), 2);
    assert_eq!(result.records_to_save[0].content, "a1");
    assert_eq!(result.records_to_save[1].content, "u2");
}

#[test]
fn test_custom_compressor_box_clone() {
    let compressor = KeepLastNCompressor(1);
    let cloned = compressor.box_clone();
    let request = make_request(
        "ctx-1",
        vec![make_record("ctx-1", "user", "a")],
        vec![make_record("ctx-0", "user", "b")],
    );
    let r1 = compressor.compress(&request);
    let r2 = cloned.compress(&request);
    assert_eq!(r1.records_to_save.len(), r2.records_to_save.len());
    assert_eq!(r1.records_to_save[0].content, r2.records_to_save[0].content);
}

// ─── ChatContextManager::compress_context 测试 ────────────

#[test]
fn test_compress_context_empty() {
    let mut manager = ChatContextManager::new();
    manager.compress_context();
    assert!(manager.context_record_list().is_empty());
    assert!(manager.chat_record_list().is_empty());
}

#[test]
fn test_compress_context_noop_preserves_all_records() {
    let mut manager = ChatContextManager::new();
    manager.add_user_message("question 1");
    manager.add_assistant_message("answer 1", None);
    manager.add_user_message("question 2");
    manager.add_assistant_message("answer 2", None);

    let before = manager.context_record_list().len();
    manager.compress_context();
    let after = manager.context_record_list().len();
    assert_eq!(before, after);
}

#[test]
fn test_compress_context_separates_conversations() {
    let mut manager = ChatContextManager::new();
    manager.add_user_message("first question");
    manager.add_assistant_message("first answer", None);

    let previous_id = manager.current_conversation_id().to_string();

    manager.add_user_message("second question");
    manager.add_assistant_message("second answer", None);

    assert_ne!(manager.current_conversation_id(), previous_id);
    assert_eq!(manager.context_record_list().len(), 4);

    manager.compress_context();
    assert_eq!(manager.context_record_list().len(), 4);
}

#[test]
fn test_compress_context_request_construction() {
    let mut manager = ChatContextManager::new();
    manager.add_user_message("q1");
    manager.add_assistant_message("a1", None);
    manager.add_user_message("q2");
    manager.add_assistant_message("a2", None);

    let current_id = manager.current_conversation_id().to_string();
    manager.set_compressor(Box::new(VerifyingCompressor {
        expected_current_id: current_id.clone(),
        expected_current_count: 2,
        expected_existing_count: 2,
    }));

    manager.compress_context();
    assert_eq!(manager.context_record_list().len(), 4);
}

#[test]
fn test_compress_context_with_keep_last_n() {
    let mut manager = ChatContextManager::new();
    manager.set_compressor(Box::new(KeepLastNCompressor(2)));

    manager.add_user_message("q1");
    manager.add_assistant_message("a1", None);
    manager.add_user_message("q2");
    manager.add_assistant_message("a2", None);

    manager.compress_context();
    assert_eq!(manager.context_record_list().len(), 2);
    assert_eq!(manager.chat_record_list().len(), 2);
}

#[test]
fn test_compress_context_rebuilds_chat_record_list() {
    let mut manager = ChatContextManager::new();
    manager.add_user_message("hello");
    manager.add_assistant_message("world", None);

    assert_eq!(manager.chat_record_list().len(), 2);

    manager.compress_context();
    assert_eq!(manager.chat_record_list().len(), 2);

    let contents: Vec<String> = manager
        .chat_record_list()
        .iter()
        .map(|m| match m {
            AiMessage::User(u) => u.content.clone(),
            AiMessage::Assistant(a) => a.content.clone(),
            _ => String::new(),
        })
        .collect();
    assert_eq!(contents, vec!["hello".to_string(), "world".to_string()]);
}

#[test]
fn test_compress_context_preserves_message_content() {
    let mut manager = ChatContextManager::new();
    manager.add_user_message("unique question text");
    manager.add_assistant_message("unique answer text", None);

    manager.compress_context();

    let messages = manager.chat_record_list();
    assert_eq!(messages.len(), 2);
    let contents: Vec<String> = messages
        .iter()
        .map(|m| match m {
            AiMessage::User(u) => u.content.clone(),
            AiMessage::Assistant(a) => a.content.clone(),
            _ => String::new(),
        })
        .collect();
    assert_eq!(contents[0], "unique question text");
    assert_eq!(contents[1], "unique answer text");
}

#[test]
fn test_compress_context_across_multiple_conversations() {
    let mut manager = ChatContextManager::new();
    manager.set_compressor(Box::new(KeepLastNCompressor(3)));

    manager.add_user_message("c1 q");
    manager.add_assistant_message("c1 a", None);
    manager.add_user_message("c2 q");
    manager.add_assistant_message("c2 a", None);
    manager.add_user_message("c3 q");
    manager.add_assistant_message("c3 a", None);

    assert_eq!(manager.context_record_list().len(), 6);

    manager.compress_context();
    assert_eq!(manager.context_record_list().len(), 3);
    assert_eq!(manager.chat_record_list().len(), 3);
}

#[test]
fn test_compress_context_idempotent_noop() {
    let mut manager = ChatContextManager::new();
    manager.add_user_message("q1");
    manager.add_assistant_message("a1", None);
    manager.add_user_message("q2");
    manager.add_assistant_message("a2", None);

    manager.compress_context();
    let after_first = manager.context_record_list().len();
    manager.compress_context();
    let after_second = manager.context_record_list().len();
    assert_eq!(after_first, after_second);
}

#[test]
fn test_compress_context_single_conversation() {
    let mut manager = ChatContextManager::new();
    manager.add_user_message_to_current("q1");
    manager.add_assistant_message("a1", None);
    manager.add_user_message_to_current("q2");
    manager.add_assistant_message("a2", None);

    let current_id = manager.current_conversation_id().to_string();
    manager.set_compressor(Box::new(VerifyingCompressor {
        expected_current_id: current_id.clone(),
        expected_current_count: 4,
        expected_existing_count: 0,
    }));

    manager.compress_context();
    assert_eq!(manager.context_record_list().len(), 4);
}

// ─── from_messages_with_conversation 测试 ──────────────────

#[test]
fn test_from_messages_with_conversation_preserves_id() {
    let messages = vec![
        AiMessage::user("hello"),
        AiMessage::assistant("world"),
    ];
    let manager = ChatContextManager::from_messages_with_conversation(messages, "conv-123");
    assert_eq!(manager.current_conversation_id(), "conv-123");
    assert_eq!(manager.chat_record_list().len(), 2);
}

#[test]
fn test_from_messages_with_conversation_populates_context_records() {
    let messages = vec![
        AiMessage::user("q1"),
        AiMessage::assistant("a1"),
        AiMessage::user("q2"),
    ];
    let manager = ChatContextManager::from_messages_with_conversation(messages, "conv-abc");
    assert_eq!(manager.context_record_list().len(), 3);
    for record in manager.context_record_list() {
        assert_eq!(record.conversation_id, "conv-abc");
    }
    let roles: Vec<String> = manager.context_record_list().iter().map(|r| r.role.clone()).collect();
    assert_eq!(roles, vec!["user", "assistant", "user"]);
}

#[test]
fn test_from_messages_with_conversation_supports_compress_context() {
    let messages = vec![
        AiMessage::user("q1"),
        AiMessage::assistant("a1"),
    ];
    let mut manager = ChatContextManager::from_messages_with_conversation(messages, "conv-x");
    manager.set_compressor(Box::new(VerifyingCompressor {
        expected_current_id: "conv-x".to_string(),
        expected_current_count: 2,
        expected_existing_count: 0,
    }));
    manager.compress_context();
    assert_eq!(manager.context_record_list().len(), 2);
    assert_eq!(manager.chat_record_list().len(), 2);
}

#[test]
fn test_from_messages_with_conversation_empty() {
    let manager = ChatContextManager::from_messages_with_conversation(Vec::new(), "conv-empty");
    assert_eq!(manager.current_conversation_id(), "conv-empty");
    assert!(manager.chat_record_list().is_empty());
    assert!(manager.context_record_list().is_empty());
}

#[test]
fn test_from_messages_with_conversation_serializes_tool_messages() {
    use crate::entity::{ToolResultMessage, ToolsMessage, ToolCall, ToolCallFunction};
    let messages = vec![
        AiMessage::Tools(ToolsMessage {
            role: "assistant".into(),
            content: "calling tool".into(),
            reasoning_content: None,
            tool_calls: vec![ToolCall {
                id: "call_1".into(),
                r#type: "function".into(),
                function: ToolCallFunction {
                    name: "askUser".into(),
                    arguments: "{\"question\":\"q\"}".into(),
                },
            }],
        }),
        AiMessage::ToolResult(ToolResultMessage {
            role: "tool".into(),
            name: Some("askUser".into()),
            tool_call_id: "call_1".into(),
            content: "user answer".into(),
        }),
    ];
    let manager = ChatContextManager::from_messages_with_conversation(messages, "conv-tools");
    assert_eq!(manager.context_record_list().len(), 2);
    // 确保序列化后可反序列化回 AiMessage
    for record in manager.context_record_list() {
        let parsed: Result<AiMessage, _> = serde_json::from_str(&record.content);
        assert!(parsed.is_ok(), "记录反序列化失败: {:?}", record.content);
    }
}

// ─── 工具图片结果消息测试 ──────────────────────────────────

#[test]
fn test_add_tool_result_images_builds_user_list_message() {
    let mut manager = ChatContextManager::new();
    manager.add_tool_result_images("takeScreenshot", &["aGVsbG8=".to_string()]);

    let records = manager.chat_record_list();
    assert_eq!(records.len(), 1);
    match &records[0] {
        AiMessage::UserList(m) => {
            assert_eq!(m.content.len(), 2);
            match &m.content[0] {
                crate::entity::UserMessageItem::Text { text } => {
                    assert!(text.contains("takeScreenshot"));
                }
                other => panic!("预期 Text, 实际: {:?}", other),
            }
            match &m.content[1] {
                crate::entity::UserMessageItem::Image { image_url } => {
                    assert_eq!(image_url.url, "data:image/png;base64,aGVsbG8=");
                }
                other => panic!("预期 Image, 实际: {:?}", other),
            }
        }
        other => panic!("预期 UserList, 实际: {:?}", other),
    }
}

#[test]
fn test_add_tool_result_images_keeps_full_url() {
    let mut manager = ChatContextManager::new();
    manager.add_tool_result_images(
        "takeScreenshot",
        &["https://example.com/a.png".to_string(), "data:image/jpeg;base64,xxx".to_string()],
    );

    let records = manager.chat_record_list();
    match &records[0] {
        AiMessage::UserList(m) => {
            assert_eq!(m.content.len(), 3);
            match &m.content[1] {
                crate::entity::UserMessageItem::Image { image_url } => {
                    assert_eq!(image_url.url, "https://example.com/a.png");
                }
                other => panic!("预期 Image, 实际: {:?}", other),
            }
            match &m.content[2] {
                crate::entity::UserMessageItem::Image { image_url } => {
                    assert_eq!(image_url.url, "data:image/jpeg;base64,xxx");
                }
                other => panic!("预期 Image, 实际: {:?}", other),
            }
        }
        other => panic!("预期 UserList, 实际: {:?}", other),
    }
}

#[test]
fn test_add_tool_result_images_empty_is_noop() {
    let mut manager = ChatContextManager::new();
    manager.add_tool_result_images("takeScreenshot", &[]);
    manager.add_tool_result_images("takeScreenshot", &["".to_string()]);
    assert!(manager.chat_record_list().is_empty());
}
