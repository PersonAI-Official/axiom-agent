//! 短期记忆整理器测试

#[cfg(test)]
mod tests {
    use chrono::Duration;

    use crab_chatmodel::context::{CompressRequest, ContextCompressor, ContextRecord};
    use crab_chatmodel::entity::{
        AiMessage, UserMessageItem, UserMessageList,
    };

    use super::super::config::ShortTermMemoryConfig;
    use super::super::organizer::ShortTermMemoryOrganizer;

    fn default_config() -> ShortTermMemoryConfig {
        ShortTermMemoryConfig::default()
    }

    fn make_user_message(cid: &str, text: &str, offset_seconds: i64) -> ContextRecord {
        let msg = AiMessage::User(crab_chatmodel::entity::UserMessage::new(text));
        ContextRecord {
            conversation_id: cid.to_string(),
            role: "user".to_string(),
            content: serde_json::to_string(&msg).unwrap(),
            create_time: chrono::Utc::now() + Duration::seconds(offset_seconds),
        }
    }

    fn make_assistant_message(cid: &str, text: &str, offset_seconds: i64) -> ContextRecord {
        let msg = AiMessage::Assistant(crab_chatmodel::entity::AssistantMessage::new(text));
        ContextRecord {
            conversation_id: cid.to_string(),
            role: "assistant".to_string(),
            content: serde_json::to_string(&msg).unwrap(),
            create_time: chrono::Utc::now() + Duration::seconds(offset_seconds),
        }
    }

    fn make_tool_result(cid: &str, text: &str, offset_seconds: i64) -> ContextRecord {
        let msg = AiMessage::ToolResult(crab_chatmodel::entity::ToolResultMessage::new(
            "call_1", text,
        ));
        ContextRecord {
            conversation_id: cid.to_string(),
            role: "tool".to_string(),
            content: serde_json::to_string(&msg).unwrap(),
            create_time: chrono::Utc::now() + Duration::seconds(offset_seconds),
        }
    }

    fn make_tool_result_with_name(
        cid: &str,
        tool_name: &str,
        text: &str,
        offset_seconds: i64,
    ) -> ContextRecord {
        let msg = AiMessage::ToolResult(crab_chatmodel::entity::ToolResultMessage {
            role: "tool".into(),
            name: Some(tool_name.to_string()),
            tool_call_id: "call_1".to_string(),
            content: text.to_string(),
        });
        ContextRecord {
            conversation_id: cid.to_string(),
            role: "tool".to_string(),
            content: serde_json::to_string(&msg).unwrap(),
            create_time: chrono::Utc::now() + Duration::seconds(offset_seconds),
        }
    }

    fn make_image_message(cid: &str, text: &str, offset_seconds: i64) -> ContextRecord {
        let msg = AiMessage::UserList(UserMessageList {
            role: "user".into(),
            content: vec![
                UserMessageItem::Text {
                    text: text.to_string(),
                },
                UserMessageItem::Image {
                    image_url: crab_chatmodel::entity::UserMessageImageUrl {
                        url: "data:image/png;base64,aGVsbG8=".to_string(),
                    },
                },
            ],
        });
        ContextRecord {
            conversation_id: cid.to_string(),
            role: "user".to_string(),
            content: serde_json::to_string(&msg).unwrap(),
            create_time: chrono::Utc::now() + Duration::seconds(offset_seconds),
        }
    }

    #[test]
    fn test_compressor_empty() {
        let organizer = ShortTermMemoryOrganizer::new(default_config());
        let request = CompressRequest {
            current_conversation_id: "ctx-1".to_string(),
            current_conversation_records: Vec::new(),
            existing_short_memory_records: Vec::new(),
            in_loop: false,
        };
        let result = organizer.compress(&request);
        assert!(result.records_to_save.is_empty());
    }

    #[test]
    fn test_compressor_keeps_current_conversation() {
        let organizer = ShortTermMemoryOrganizer::new(default_config());
        let current = vec![
            make_user_message("ctx-2", "current question", 10),
            make_assistant_message("ctx-2", "current answer", 11),
        ];
        let existing = vec![
            make_user_message("ctx-1", "old question", 0),
            make_assistant_message("ctx-1", "old answer", 1),
        ];
        let request = CompressRequest {
            current_conversation_id: "ctx-2".to_string(),
            current_conversation_records: current,
            existing_short_memory_records: existing,
            in_loop: false,
        };
        let result = organizer.compress(&request);
        assert_eq!(result.records_to_save.len(), 4);
    }

    #[test]
    fn test_compressor_removes_old_tool_results() {
        let config = ShortTermMemoryConfig {
            keep_recent_session_count: 1,
            ..default_config()
        };
        let organizer = ShortTermMemoryOrganizer::new(config);

        let mut existing = vec![
            make_user_message("ctx-1", "old question", 0),
            make_assistant_message("ctx-1", "old answer", 1),
        ];
        existing.push(make_tool_result("ctx-1", "long tool output here", 2));

        let current = vec![
            make_user_message("ctx-2", "current question", 10),
            make_assistant_message("ctx-2", "current answer", 11),
        ];

        let request = CompressRequest {
            current_conversation_id: "ctx-2".to_string(),
            current_conversation_records: current,
            existing_short_memory_records: existing,
            in_loop: false,
        };
        let result = organizer.compress(&request);
        let roles: Vec<&str> = result
            .records_to_save
            .iter()
            .map(|r| r.role.as_str())
            .collect();
        assert!(!roles.contains(&"tool"), "旧会话的工具结果应被移除");
    }

    #[test]
    fn test_compressor_does_not_remove_user_messages() {
        let config = ShortTermMemoryConfig {
            keep_recent_session_count: 0,
            ..default_config()
        };
        let organizer = ShortTermMemoryOrganizer::new(config);

        let existing = vec![
            make_user_message("ctx-1", "my tool_calls example", 0),
            make_assistant_message("ctx-1", "reply", 1),
        ];
        let current = vec![make_user_message("ctx-2", "current", 10)];

        let request = CompressRequest {
            current_conversation_id: "ctx-2".to_string(),
            current_conversation_records: current,
            existing_short_memory_records: existing,
            in_loop: false,
        };
        let result = organizer.compress(&request);
        let contents: Vec<String> = result
            .records_to_save
            .iter()
            .map(|r| r.content.clone())
            .collect();
        assert!(contents.iter().any(|c| c.contains("tool_calls example")));
    }

    #[test]
    fn test_truncate_chinese_characters() {
        let config = ShortTermMemoryConfig {
            max_tool_result_and_think_length: 10,
            keep_recent_session_count: 0,
            ..default_config()
        };
        let organizer = ShortTermMemoryOrganizer::new(config);

        let long_chinese = "这是一个非常非常长的中文字符串用于测试截断逻辑";
        let tool = make_tool_result("ctx-1", long_chinese, 0);
        let request = CompressRequest {
            current_conversation_id: "ctx-1".to_string(),
            current_conversation_records: vec![tool],
            existing_short_memory_records: Vec::new(),
            in_loop: false,
        };
        let result = organizer.compress(&request);
        assert_eq!(result.records_to_save.len(), 1);
        // 验证 JSON 仍可反序列化
        let parsed: Result<AiMessage, _> = serde_json::from_str(&result.records_to_save[0].content);
        assert!(parsed.is_ok(), "截断后必须是合法 JSON");
    }

    #[test]
    fn test_session_order_by_time() {
        let organizer = ShortTermMemoryOrganizer::new(default_config());
        let existing = vec![
            make_user_message("ctx-later", "later", 100),
            make_assistant_message("ctx-later", "later answer", 101),
        ];
        let current = vec![
            make_user_message("ctx-earlier", "earlier", 0),
            make_assistant_message("ctx-earlier", "earlier answer", 1),
        ];
        let request = CompressRequest {
            current_conversation_id: "ctx-earlier".to_string(),
            current_conversation_records: current,
            existing_short_memory_records: existing,
            in_loop: false,
        };
        let result = organizer.compress(&request);
        let ids: Vec<&str> = result
            .records_to_save
            .iter()
            .map(|r| r.conversation_id.as_str())
            .collect();
        // 由于 ctx-earlier 时间更早且是当前会话，结果中应先出现 ctx-earlier 再出现 ctx-later
        let first_ctx = ids.iter().find(|&&id| id == "ctx-earlier" || id == "ctx-later");
        assert_eq!(first_ctx, Some(&"ctx-earlier"));
    }

    #[test]
    fn test_degrades_images_in_old_sessions() {
        let config = ShortTermMemoryConfig {
            keep_recent_session_count: 2,
            ..default_config()
        };
        let organizer = ShortTermMemoryOrganizer::new(config);

        // 三个会话：ctx-1 超出保留窗口（图片降级），ctx-2 在保留窗口内（图片保留），ctx-3 当前会话（图片保留）
        let existing = vec![
            make_image_message("ctx-1", "old with image", 0),
            make_assistant_message("ctx-1", "old answer", 1),
            make_image_message("ctx-2", "recent with image", 10),
            make_assistant_message("ctx-2", "recent answer", 11),
        ];
        let current = vec![
            make_image_message("ctx-3", "current with image", 20),
            make_assistant_message("ctx-3", "current answer", 21),
        ];

        let request = CompressRequest {
            current_conversation_id: "ctx-3".to_string(),
            current_conversation_records: current,
            existing_short_memory_records: existing,
            in_loop: false,
        };
        let result = organizer.compress(&request);

        let find_user = |cid: &str| {
            result
                .records_to_save
                .iter()
                .find(|r| r.conversation_id == cid && r.role == "user")
                .unwrap()
                .content
                .clone()
        };

        let old = find_user("ctx-1");
        assert!(!old.contains("base64"), "超出保留窗口的会话图片应被降级");
        assert!(old.contains("已省略 1 张历史图片"));
        assert!(
            serde_json::from_str::<AiMessage>(&old).is_ok(),
            "降级后必须是合法 JSON"
        );

        for cid in ["ctx-2", "ctx-3"] {
            let content = find_user(cid);
            assert!(
                content.contains("base64"),
                "保留窗口内的会话图片应保持不变: {}",
                cid
            );
        }
    }

    #[test]
    fn test_box_clone() {
        let organizer = ShortTermMemoryOrganizer::new(default_config());
        let cloned = organizer.box_clone();
        let request = CompressRequest {
            current_conversation_id: "ctx-1".to_string(),
            current_conversation_records: vec![make_user_message("ctx-1", "hello", 0)],
            existing_short_memory_records: Vec::new(),
            in_loop: false,
        };
        let r1 = organizer.compress(&request);
        let r2 = cloned.compress(&request);
        assert_eq!(r1.records_to_save.len(), r2.records_to_save.len());
    }

    #[test]
    fn test_in_loop_truncates_old_blocks_in_current_conversation() {
        let config = ShortTermMemoryConfig {
            max_in_loop_content_length: 50,
            max_tool_result_and_think_length: 20,
            min_recent_original_record_count: 1,
            ..default_config()
        };
        let organizer = ShortTermMemoryOrganizer::new(config);

        let long_tool_output = "x".repeat(100);
        let current = vec![
            make_user_message("ctx-1", "question one", 0),
            make_tool_result("ctx-1", &long_tool_output, 1),
            make_assistant_message("ctx-1", "answer one", 2),
            make_user_message("ctx-1", "question two", 3),
            make_tool_result("ctx-1", &long_tool_output, 4),
            make_assistant_message("ctx-1", "answer two", 5),
        ];

        let request = CompressRequest {
            current_conversation_id: "ctx-1".to_string(),
            current_conversation_records: current,
            existing_short_memory_records: Vec::new(),
            in_loop: true,
        };
        let result = organizer.compress(&request);
        assert_eq!(result.records_to_save.len(), 6, "循环内只截断不删除");

        let tool_records: Vec<&ContextRecord> = result
            .records_to_save
            .iter()
            .filter(|r| r.role == "tool")
            .collect();
        assert_eq!(tool_records.len(), 2);
        // 较早交互块的工具结果被截断
        assert!(tool_records[0].content.contains("...(truncated)"));
        assert!(!tool_records[0].content.contains(&"x".repeat(100)));
        // 最近交互块的工具结果完整保留
        assert!(!tool_records[1].content.contains("...(truncated)"));
        assert!(tool_records[1].content.contains(&"x".repeat(100)));
        // 截断后所有记录仍是合法 JSON
        for r in &result.records_to_save {
            assert!(serde_json::from_str::<AiMessage>(&r.content).is_ok());
        }
    }

    #[test]
    fn test_in_loop_keeps_current_conversation_below_threshold() {
        let organizer = ShortTermMemoryOrganizer::new(default_config());
        let current = vec![
            make_user_message("ctx-1", "q", 0),
            make_tool_result("ctx-1", "short output", 1),
            make_assistant_message("ctx-1", "a", 2),
        ];
        let request = CompressRequest {
            current_conversation_id: "ctx-1".to_string(),
            current_conversation_records: current,
            existing_short_memory_records: Vec::new(),
            in_loop: true,
        };
        let result = organizer.compress(&request);
        assert!(
            !result
                .records_to_save
                .iter()
                .any(|r| r.content.contains("...(truncated)")),
            "未超阈值时当前会话应保持原样"
        );
    }

    #[test]
    fn test_after_loop_keeps_current_conversation_fully() {
        let config = ShortTermMemoryConfig {
            max_short_term_content_length: 50,
            max_tool_result_and_think_length: 20,
            ..default_config()
        };
        let organizer = ShortTermMemoryOrganizer::new(config);

        let long_tool_output = "x".repeat(100);
        let current = vec![
            make_user_message("ctx-1", "question", 0),
            make_tool_result("ctx-1", &long_tool_output, 1),
            make_assistant_message("ctx-1", "answer", 2),
        ];
        let request = CompressRequest {
            current_conversation_id: "ctx-1".to_string(),
            current_conversation_records: current,
            existing_short_memory_records: Vec::new(),
            in_loop: false,
        };
        let result = organizer.compress(&request);
        assert!(
            !result
                .records_to_save
                .iter()
                .any(|r| r.content.contains("...(truncated)")),
            "结束后压缩应保持当前会话完整"
        );
    }

    #[test]
    fn test_search_tool_result_replaced_with_placeholder() {
        let config = ShortTermMemoryConfig {
            max_tool_result_and_think_length: 50,
            keep_recent_session_count: 3,
            remove_tool_and_think_session_count_when_five: 0,
            ..default_config()
        };
        let organizer = ShortTermMemoryOrganizer::new(config);

        let long_result = "x".repeat(200);
        let existing = vec![
            make_user_message("ctx-1", "q1", 0),
            make_tool_result_with_name("ctx-1", "searchCode", &long_result, 1),
            make_assistant_message("ctx-1", "a1", 2),
            make_user_message("ctx-2", "q2", 3),
            make_assistant_message("ctx-2", "a2", 4),
            make_user_message("ctx-3", "q3", 5),
            make_assistant_message("ctx-3", "a3", 6),
            make_user_message("ctx-4", "q4", 7),
            make_assistant_message("ctx-4", "a4", 8),
        ];
        let current = vec![
            make_user_message("ctx-5", "current", 10),
            make_assistant_message("ctx-5", "current answer", 11),
        ];

        let request = CompressRequest {
            current_conversation_id: "ctx-5".to_string(),
            current_conversation_records: current,
            existing_short_memory_records: existing,
            in_loop: false,
        };
        let result = organizer.compress(&request);

        let tool_record = result
            .records_to_save
            .iter()
            .find(|r| r.role == "tool")
            .expect("应存在 tool 记录");
        assert!(
            tool_record.content.contains("已省略"),
            "searchCode 超长结果应被占位符替换"
        );
        assert!(
            !tool_record.content.contains(&"x".repeat(200)),
            "不应包含原始内容"
        );
        assert!(
            serde_json::from_str::<AiMessage>(&tool_record.content).is_ok(),
            "占位符替换后必须是合法 JSON"
        );
    }

    #[test]
    fn test_grep_tool_result_replaced_with_placeholder() {
        let config = ShortTermMemoryConfig {
            max_tool_result_and_think_length: 50,
            keep_recent_session_count: 3,
            remove_tool_and_think_session_count_when_five: 0,
            ..default_config()
        };
        let organizer = ShortTermMemoryOrganizer::new(config);

        let long_result = "y".repeat(200);
        let existing = vec![
            make_user_message("ctx-1", "q1", 0),
            make_tool_result_with_name("ctx-1", "grep", &long_result, 1),
            make_assistant_message("ctx-1", "a1", 2),
            make_user_message("ctx-2", "q2", 3),
            make_assistant_message("ctx-2", "a2", 4),
            make_user_message("ctx-3", "q3", 5),
            make_assistant_message("ctx-3", "a3", 6),
            make_user_message("ctx-4", "q4", 7),
            make_assistant_message("ctx-4", "a4", 8),
        ];
        let current = vec![
            make_user_message("ctx-5", "current", 10),
            make_assistant_message("ctx-5", "current answer", 11),
        ];

        let request = CompressRequest {
            current_conversation_id: "ctx-5".to_string(),
            current_conversation_records: current,
            existing_short_memory_records: existing,
            in_loop: false,
        };
        let result = organizer.compress(&request);

        let tool_record = result
            .records_to_save
            .iter()
            .find(|r| r.role == "tool")
            .expect("应存在 tool 记录");
        assert!(
            tool_record.content.contains("已省略"),
            "grep 超长结果应被占位符替换"
        );
    }

    #[test]
    fn test_short_search_tool_result_not_replaced() {
        let config = ShortTermMemoryConfig {
            max_tool_result_and_think_length: 500,
            keep_recent_session_count: 3,
            remove_tool_and_think_session_count_when_five: 0,
            ..default_config()
        };
        let organizer = ShortTermMemoryOrganizer::new(config);

        let short_result = "short result";
        let existing = vec![
            make_user_message("ctx-1", "q1", 0),
            make_tool_result_with_name("ctx-1", "searchCode", short_result, 1),
            make_assistant_message("ctx-1", "a1", 2),
            make_user_message("ctx-2", "q2", 3),
            make_assistant_message("ctx-2", "a2", 4),
            make_user_message("ctx-3", "q3", 5),
            make_assistant_message("ctx-3", "a3", 6),
            make_user_message("ctx-4", "q4", 7),
            make_assistant_message("ctx-4", "a4", 8),
        ];
        let current = vec![
            make_user_message("ctx-5", "current", 10),
            make_assistant_message("ctx-5", "current answer", 11),
        ];

        let request = CompressRequest {
            current_conversation_id: "ctx-5".to_string(),
            current_conversation_records: current,
            existing_short_memory_records: existing,
            in_loop: false,
        };
        let result = organizer.compress(&request);

        let tool_record = result
            .records_to_save
            .iter()
            .find(|r| r.role == "tool")
            .expect("应存在 tool 记录");
        assert!(
            tool_record.content.contains("short result"),
            "短结果不应被替换"
        );
        assert!(
            !tool_record.content.contains("已省略"),
            "短结果不应包含占位符"
        );
    }

    #[test]
    fn test_in_loop_search_tool_result_replaced_with_placeholder() {
        let config = ShortTermMemoryConfig {
            max_in_loop_content_length: 50,
            max_tool_result_and_think_length: 20,
            min_recent_original_record_count: 1,
            ..default_config()
        };
        let organizer = ShortTermMemoryOrganizer::new(config);

        let long_search_result = "x".repeat(100);
        let current = vec![
            make_user_message("ctx-1", "question one", 0),
            make_tool_result_with_name("ctx-1", "searchCode", &long_search_result, 1),
            make_assistant_message("ctx-1", "answer one", 2),
            make_user_message("ctx-1", "question two", 3),
            make_tool_result_with_name("ctx-1", "grep", &long_search_result, 4),
            make_assistant_message("ctx-1", "answer two", 5),
        ];

        let request = CompressRequest {
            current_conversation_id: "ctx-1".to_string(),
            current_conversation_records: current,
            existing_short_memory_records: Vec::new(),
            in_loop: true,
        };
        let result = organizer.compress(&request);
        assert_eq!(result.records_to_save.len(), 6, "循环内只截断不删除");

        let tool_records: Vec<&ContextRecord> = result
            .records_to_save
            .iter()
            .filter(|r| r.role == "tool")
            .collect();
        assert_eq!(tool_records.len(), 2);
        assert!(
            tool_records[0].content.contains("已省略"),
            "较早块的搜索工具结果应被占位符替换"
        );
        assert!(
            !tool_records[0].content.contains(&"x".repeat(100)),
            "较早块不应包含原始内容"
        );
        assert!(
            !tool_records[1].content.contains("已省略"),
            "最近块的工具结果应完整保留"
        );
        assert!(
            tool_records[1].content.contains(&"x".repeat(100)),
            "最近块应包含原始内容"
        );
        for r in &result.records_to_save {
            assert!(
                serde_json::from_str::<AiMessage>(&r.content).is_ok(),
                "替换后所有记录必须是合法 JSON"
            );
        }
    }

    #[test]
    fn test_non_search_tool_result_still_truncated() {
        let config = ShortTermMemoryConfig {
            max_tool_result_and_think_length: 50,
            keep_recent_session_count: 3,
            remove_tool_and_think_session_count_when_five: 0,
            ..default_config()
        };
        let organizer = ShortTermMemoryOrganizer::new(config);

        let long_result = "z".repeat(200);
        let existing = vec![
            make_user_message("ctx-1", "q1", 0),
            make_tool_result_with_name("ctx-1", "readFileRange", &long_result, 1),
            make_assistant_message("ctx-1", "a1", 2),
            make_user_message("ctx-2", "q2", 3),
            make_assistant_message("ctx-2", "a2", 4),
            make_user_message("ctx-3", "q3", 5),
            make_assistant_message("ctx-3", "a3", 6),
            make_user_message("ctx-4", "q4", 7),
            make_assistant_message("ctx-4", "a4", 8),
        ];
        let current = vec![
            make_user_message("ctx-5", "current", 10),
            make_assistant_message("ctx-5", "current answer", 11),
        ];

        let request = CompressRequest {
            current_conversation_id: "ctx-5".to_string(),
            current_conversation_records: current,
            existing_short_memory_records: existing,
            in_loop: false,
        };
        let result = organizer.compress(&request);

        let tool_record = result
            .records_to_save
            .iter()
            .find(|r| r.role == "tool")
            .expect("应存在 tool 记录");
        assert!(
            tool_record.content.contains("...(truncated)"),
            "非搜索类工具的超长结果应被截断而非占位符替换"
        );
        assert!(
            !tool_record.content.contains("已省略"),
            "非搜索类工具不应使用占位符"
        );
    }
}