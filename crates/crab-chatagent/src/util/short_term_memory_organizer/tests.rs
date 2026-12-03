//! 短期记忆整理器测试

#[cfg(test)]
mod tests {
    use chrono::Duration;

    use crab_chatmodel::context::{CompressRequest, ContextCompressor, ContextRecord};
    use crab_chatmodel::entity::{AiMessage, UserMessageItem, UserMessageList};

    use super::super::config::{FixedModelContextWindowResolver, ShortTermMemoryConfig};
    use super::super::organizer::ShortTermMemoryOrganizer;
    use super::super::record::ShortMemoryRecord;

    use std::sync::Arc;

    fn default_config() -> ShortTermMemoryConfig {
        ShortTermMemoryConfig::default()
    }

    /// 压缩预算固定为 budget 的配置（ratio=1.0，模拟「真实窗口 = budget」的模型）
    fn config_with_budget(budget: usize) -> ShortTermMemoryConfig {
        ShortTermMemoryConfig {
            context_window_resolver: Arc::new(FixedModelContextWindowResolver(budget)),
            compress_trigger_ratio: 1.0,
            ..default_config()
        }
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
            last_call_input_token: None,
            last_call_model: None,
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
            last_call_input_token: None,
            last_call_model: None,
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
            last_call_input_token: None,
            last_call_model: None,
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
            last_call_input_token: None,
            last_call_model: None,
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
            last_call_input_token: None,
            last_call_model: None,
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
            last_call_input_token: None,
            last_call_model: None,
        };
        let result = organizer.compress(&request);
        let ids: Vec<&str> = result
            .records_to_save
            .iter()
            .map(|r| r.conversation_id.as_str())
            .collect();
        // 由于 ctx-earlier 时间更早且是当前会话，结果中应先出现 ctx-earlier 再出现 ctx-later
        let first_ctx = ids
            .iter()
            .find(|&&id| id == "ctx-earlier" || id == "ctx-later");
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
            last_call_input_token: None,
            last_call_model: None,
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
            last_call_input_token: None,
            last_call_model: None,
        };
        let r1 = organizer.compress(&request);
        let r2 = cloned.compress(&request);
        assert_eq!(r1.records_to_save.len(), r2.records_to_save.len());
    }

    #[test]
    fn test_in_loop_summarizes_old_blocks_in_current_conversation() {
        // 预算 70：摘要前总量(74)超预算触发摘要，摘要后总量(65)回落到预算内不丢块
        let config = ShortTermMemoryConfig {
            max_tool_result_and_think_length: 20,
            min_recent_original_record_count: 1,
            ..config_with_budget(70)
        };
        let organizer = ShortTermMemoryOrganizer::new(config);

        let long_tool_output = "x".repeat(100);
        let current = vec![
            make_user_message("ctx-1", "question one", 0),
            make_tool_result_with_name("ctx-1", "searchWeb", &long_tool_output, 1),
            make_assistant_message("ctx-1", "answer one", 2),
            make_user_message("ctx-1", "question two", 3),
            make_tool_result_with_name("ctx-1", "readFile", &long_tool_output, 4),
            make_assistant_message("ctx-1", "answer two", 5),
        ];

        let request = CompressRequest {
            current_conversation_id: "ctx-1".to_string(),
            current_conversation_records: current,
            existing_short_memory_records: Vec::new(),
            in_loop: true,
            last_call_input_token: None,
            last_call_model: None,
        };
        let result = organizer.compress(&request);
        assert_eq!(result.records_to_save.len(), 6, "循环内摘要只替换不删除");

        let tool_records: Vec<&ContextRecord> = result
            .records_to_save
            .iter()
            .filter(|r| r.role == "tool")
            .collect();
        assert_eq!(tool_records.len(), 2);
        // 较早交互块的工具结果被摘要为「工具名+要点」，不再出现原文与 (truncated) 标记
        assert!(tool_records[0]
            .content
            .contains("[循环摘要] 工具「searchWeb」返回："));
        assert!(tool_records[0].content.contains('…'));
        assert!(!tool_records[0].content.contains(&"x".repeat(100)));
        assert!(!tool_records[0].content.contains("...(truncated)"));
        // 最近交互块的工具结果完整保留
        assert!(!tool_records[1].content.contains("[循环摘要]"));
        assert!(tool_records[1].content.contains(&"x".repeat(100)));
        // 摘要后所有记录仍是合法 JSON（tool_call/tool_result 配对消息结构未破坏）
        for r in &result.records_to_save {
            assert!(serde_json::from_str::<AiMessage>(&r.content).is_ok());
        }
    }

    #[test]
    fn test_in_loop_summary_extracts_json_key_points() {
        let config = ShortTermMemoryConfig {
            max_tool_result_and_think_length: 200,
            min_recent_original_record_count: 1,
            ..config_with_budget(1000)
        };
        let organizer = ShortTermMemoryOrganizer::new(config);

        let json_result = r#"{"code":200,"msg":"ok","data":{"title":"后疫情时代消费趋势","conclusion":"线上消费占比持续上升，线下门店向体验式转型"}}"#;
        let current = vec![
            make_user_message("ctx-1", "q1", 0),
            make_tool_result_with_name("ctx-1", "searchWeb", json_result, 1),
            make_assistant_message("ctx-1", "a1", 2),
            make_user_message("ctx-1", "q2", 3),
            make_tool_result_with_name("ctx-1", "readFile", "short", 4),
            make_assistant_message("ctx-1", "a2", 5),
        ];

        let request = CompressRequest {
            current_conversation_id: "ctx-1".to_string(),
            current_conversation_records: current,
            existing_short_memory_records: Vec::new(),
            in_loop: true,
            // 真实 prompt_tokens 超预算触发摘要（估算口径摘要前后接近，无法稳定触发）
            last_call_input_token: Some(50000),
            last_call_model: None,
        };
        let result = organizer.compress(&request);
        let tool_records: Vec<&ContextRecord> = result
            .records_to_save
            .iter()
            .filter(|r| r.role == "tool")
            .collect();
        assert_eq!(tool_records.len(), 2);
        // 较早块的 JSON 结果被抽取为字符串值要点（键名/数字不进入摘要）
        assert!(tool_records[0].content.contains("后疫情时代消费趋势"));
        assert!(tool_records[0].content.contains("线上消费占比持续上升"));
        assert!(!tool_records[0].content.contains("\"code\""));
        // 最近交互块保持完整
        assert!(tool_records[1].content.contains("short"));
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
            last_call_input_token: None,
            last_call_model: None,
        };
        let result = organizer.compress(&request);
        assert!(
            !result
                .records_to_save
                .iter()
                .any(|r| r.content.contains("[循环摘要]")),
            "未超阈值时当前会话应保持原样"
        );
    }

    #[test]
    fn test_in_loop_real_token_overrides_estimate_below_threshold() {
        // 估算口径（仅消息内容）未超阈值，但最近一次调用的真实 prompt_tokens 已超限
        // （系统提示词与工具定义开销不计入估算），应触发循环内摘要
        let config = ShortTermMemoryConfig {
            min_recent_original_record_count: 1,
            ..config_with_budget(1000)
        };
        let organizer = ShortTermMemoryOrganizer::new(config);
        let current = vec![
            make_user_message("ctx-1", "question one", 0),
            make_tool_result_with_name("ctx-1", "searchWeb", "short output", 1),
            make_assistant_message("ctx-1", "answer one", 2),
            make_user_message("ctx-1", "question two", 3),
            make_assistant_message("ctx-1", "answer two", 4),
        ];
        let request = CompressRequest {
            current_conversation_id: "ctx-1".to_string(),
            current_conversation_records: current,
            existing_short_memory_records: Vec::new(),
            in_loop: true,
            last_call_input_token: Some(50000),
            last_call_model: None,
        };
        let result = organizer.compress(&request);
        let tool_records: Vec<&ContextRecord> = result
            .records_to_save
            .iter()
            .filter(|r| r.role == "tool")
            .collect();
        assert!(
            tool_records[0]
                .content
                .contains("[循环摘要] 工具「searchWeb」返回："),
            "真实 token 超限时应触发摘要，content={}",
            tool_records[0].content
        );
    }

    #[test]
    fn test_in_loop_real_token_below_threshold_keeps_original() {
        // 真实口径与估算口径均未超限：保持原样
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
            last_call_input_token: Some(100),
            last_call_model: None,
        };
        let result = organizer.compress(&request);
        assert!(
            !result
                .records_to_save
                .iter()
                .any(|r| r.content.contains("[循环摘要]")),
            "真实与估算均未超阈值时当前会话应保持原样"
        );
    }

    #[test]
    fn test_after_loop_keeps_current_conversation_fully() {
        let config = ShortTermMemoryConfig {
            max_tool_result_and_think_length: 20,
            ..config_with_budget(50)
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
            last_call_input_token: None,
            last_call_model: None,
        };
        let result = organizer.compress(&request);
        assert!(
            !result
                .records_to_save
                .iter()
                .any(|r| r.content.contains("...(truncated)")),
            "结束后压缩不截断内容，最近保底块内的当前会话记录保持完整"
        );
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
            make_tool_result("ctx-1", &long_result, 1),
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
            last_call_input_token: None,
            last_call_model: None,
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

    #[test]
    fn test_after_loop_current_session_over_limit_drops_oldest_blocks() {
        // D6：当前会话不再豁免总长度上限——超限时最旧交互块被整块截断（尾部优先），
        // 仅保底最近 min_recent_original_record_count 个块
        let config = ShortTermMemoryConfig {
            min_recent_original_record_count: 2,
            ..config_with_budget(40)
        };
        let organizer = ShortTermMemoryOrganizer::new(config);

        // 当前会话 4 个交互块（user+assistant），中文内容使估算 token ≈ 字数
        let mut current = Vec::new();
        for i in 0..4i64 {
            current.push(make_user_message(
                "ctx-1",
                &format!("第{}轮问题问题问题问题", i),
                i * 2,
            ));
            current.push(make_assistant_message(
                "ctx-1",
                &format!("第{}轮回答回答回答回答", i),
                i * 2 + 1,
            ));
        }

        let request = CompressRequest {
            current_conversation_id: "ctx-1".to_string(),
            current_conversation_records: current,
            existing_short_memory_records: Vec::new(),
            in_loop: false,
            last_call_input_token: None,
            last_call_model: None,
        };
        let result = organizer.compress(&request);
        let joined: String = result
            .records_to_save
            .iter()
            .map(|r| r.content.clone())
            .collect();

        assert!(joined.contains("第3轮"), "最新的交互块必须保留");
        assert!(joined.contains("第2轮"), "保底窗口内的块必须保留");
        assert!(!joined.contains("第0轮"), "最旧块应被截断丢弃");
        assert!(!joined.contains("第1轮"), "超出预算的较早块应被截断丢弃");
        // 截断后所有记录仍是合法 JSON（整块丢弃，不破坏记录完整性）
        for r in &result.records_to_save {
            assert!(serde_json::from_str::<AiMessage>(&r.content).is_ok());
        }
    }

    #[test]
    fn test_in_loop_current_session_over_limit_drops_oldest_blocks() {
        // D6：循环内压缩同样约束当前会话总长（整块丢弃最旧块，保持 tool 配对完整）
        let config = ShortTermMemoryConfig {
            min_recent_original_record_count: 2,
            ..config_with_budget(40)
        };
        let organizer = ShortTermMemoryOrganizer::new(config);

        let mut current = Vec::new();
        for i in 0..4i64 {
            current.push(make_user_message(
                "ctx-1",
                &format!("第{}轮问题问题问题问题", i),
                i * 2,
            ));
            current.push(make_assistant_message(
                "ctx-1",
                &format!("第{}轮回答回答回答回答", i),
                i * 2 + 1,
            ));
        }

        let request = CompressRequest {
            current_conversation_id: "ctx-1".to_string(),
            current_conversation_records: current,
            existing_short_memory_records: Vec::new(),
            in_loop: true,
            last_call_input_token: None,
            last_call_model: None,
        };
        let result = organizer.compress(&request);
        let joined: String = result
            .records_to_save
            .iter()
            .map(|r| r.content.clone())
            .collect();

        assert!(joined.contains("第3轮"), "最新的交互块必须保留");
        assert!(joined.contains("第2轮"), "保底窗口内的块必须保留");
        assert!(!joined.contains("第0轮"), "循环内超限时最旧块同样被截断");
    }

    #[test]
    fn test_expired_session_split_only_picks_oldest_beyond_retention() {
        let config = ShortTermMemoryConfig {
            keep_recent_session_count: 2,
            ..default_config()
        };
        let organizer = ShortTermMemoryOrganizer::new(config);

        // 3 个历史会话 + 1 个当前会话；会话按最早记录时间排序。
        // keep=2 时，最旧的 total-keep=2 个会话（s-1、s-2）是规则压缩淘汰目标 → 摘要候选；
        // s-3 与当前会话在保留窗口内，不切出。
        let mk = |cid: &str, seq: i64, offset: i64| ShortMemoryRecord {
            role: "user".to_string(),
            content: format!("{}@{}", cid, seq),
            agent_type: "main".to_string(),
            conversation_id: cid.to_string(),
            input_token: 0,
            output_token: 0,
            create_time: offset,
            sequence_no: seq,
            workspace_id: String::new(),
            quest_id: String::new(),
        };
        let records = vec![
            mk("s-1", 1, 100), // 最旧，应被切出
            mk("s-1", 2, 101),
            mk("s-2", 1, 200),     // 次旧，应被切出
            mk("s-3", 1, 300),     // 保留
            mk("current", 1, 400), // 当前会话永不切出
        ];

        let (expired_blocks, expired_records, remaining) =
            organizer.expired_session_split("current", records);

        let expired_cids: Vec<String> = expired_blocks.iter().map(|(cid, _)| cid.clone()).collect();
        assert_eq!(
            expired_cids,
            vec!["s-1", "s-2"],
            "最旧的 total-keep 个会话被切出"
        );
        let kept_ids: Vec<String> = remaining
            .iter()
            .map(|r| r.conversation_id.clone())
            .collect();
        assert_eq!(kept_ids, vec!["s-3", "current"]);
        assert_eq!(expired_records.len(), 3, "超窗会话的原始记录完整保留供恢复");
    }

    #[test]
    fn test_expired_session_split_blocks_span_tool_execution() {
        let config = ShortTermMemoryConfig {
            keep_recent_session_count: 0,
            ..default_config()
        };
        let organizer = ShortTermMemoryOrganizer::new(config);

        // 一个会话内两个交互块：第一块含 user+tool+assistant，第二块仅 user+assistant
        let records = vec![
            ShortMemoryRecord {
                role: "user".to_string(),
                content: "第一个问题".to_string(),
                agent_type: "main".to_string(),
                conversation_id: "s-1".to_string(),
                input_token: 0,
                output_token: 0,
                create_time: 100,
                sequence_no: 1,
                workspace_id: String::new(),
                quest_id: String::new(),
            },
            ShortMemoryRecord {
                role: "tool".to_string(),
                content: "工具结果".to_string(),
                agent_type: "main".to_string(),
                conversation_id: "s-1".to_string(),
                input_token: 0,
                output_token: 0,
                create_time: 101,
                sequence_no: 2,
                workspace_id: String::new(),
                quest_id: String::new(),
            },
            ShortMemoryRecord {
                role: "assistant".to_string(),
                content: "第一个回答".to_string(),
                agent_type: "main".to_string(),
                conversation_id: "s-1".to_string(),
                input_token: 0,
                output_token: 0,
                create_time: 102,
                sequence_no: 3,
                workspace_id: String::new(),
                quest_id: String::new(),
            },
            ShortMemoryRecord {
                role: "user".to_string(),
                content: "第二个问题".to_string(),
                agent_type: "main".to_string(),
                conversation_id: "s-1".to_string(),
                input_token: 0,
                output_token: 0,
                create_time: 103,
                sequence_no: 4,
                workspace_id: String::new(),
                quest_id: String::new(),
            },
            ShortMemoryRecord {
                role: "assistant".to_string(),
                content: "第二个回答".to_string(),
                agent_type: "main".to_string(),
                conversation_id: "s-1".to_string(),
                input_token: 0,
                output_token: 0,
                create_time: 104,
                sequence_no: 5,
                workspace_id: String::new(),
                quest_id: String::new(),
            },
        ];

        let (expired_blocks, _, remaining) = organizer.expired_session_split("current", records);
        assert!(remaining.is_empty());
        assert_eq!(expired_blocks.len(), 1);
        let blocks = &expired_blocks[0].1;
        assert_eq!(blocks.len(), 2, "每次 user 消息切一个新块");
        assert_eq!(blocks[0].len(), 3, "第一块: user+tool+assistant");
        assert_eq!(blocks[1].len(), 2, "第二块: user+assistant");
    }

    // ─── 搜索类工具占位替换（本项目保留 localSearchCode/grep 工具） ───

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
            make_tool_result_with_name("ctx-1", "localSearchCode", &long_result, 1),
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
            last_call_input_token: None,
            last_call_model: None,
        };
        let result = organizer.compress(&request);

        let tool_record = result
            .records_to_save
            .iter()
            .find(|r| r.role == "tool")
            .expect("应存在 tool 记录");
        assert!(
            tool_record.content.contains("已省略"),
            "localSearchCode 超长结果应被占位符替换"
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
            make_tool_result_with_name("ctx-1", "localGrep", &long_result, 1),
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
            last_call_input_token: None,
            last_call_model: None,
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
            make_tool_result_with_name("ctx-1", "localSearchCode", short_result, 1),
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
            last_call_input_token: None,
            last_call_model: None,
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

    // ─── 图片像素 token 估算 ────────────────────────────

    /// 构造最小合法 PNG 头（仅头部字段，不校验 CRC）并编码为 data URL
    fn png_data_url(width: u32, height: u32) -> String {
        let mut b = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
        b.extend_from_slice(&13u32.to_be_bytes());
        b.extend_from_slice(b"IHDR");
        b.extend_from_slice(&width.to_be_bytes());
        b.extend_from_slice(&height.to_be_bytes());
        b.extend_from_slice(&[8, 6, 0, 0, 0]);
        b.extend_from_slice(&0u32.to_be_bytes());
        use base64::Engine;
        format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(&b)
        )
    }

    fn make_image_message_with_url(
        cid: &str,
        text: &str,
        url: &str,
        offset_seconds: i64,
    ) -> ContextRecord {
        let msg = AiMessage::UserList(UserMessageList {
            role: "user".into(),
            content: vec![
                UserMessageItem::Text {
                    text: text.to_string(),
                },
                UserMessageItem::Image {
                    image_url: crab_chatmodel::entity::UserMessageImageUrl {
                        url: url.to_string(),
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
    fn test_image_dimensions_parsed_into_record() {
        let organizer = ShortTermMemoryOrganizer::new(default_config());
        let record = organizer.context_record_to_compressible(&make_image_message_with_url(
            "ctx-1",
            "看图",
            &png_data_url(800, 600),
            0,
        ));
        assert_eq!(record.image_dimensions, vec![Some((800, 600))]);
    }

    #[test]
    fn test_image_tokens_counted_in_estimated_tokens() {
        let organizer = ShortTermMemoryOrganizer::new(default_config());
        let with_image = organizer.context_record_to_compressible(&make_image_message_with_url(
            "ctx-1",
            "看图",
            &png_data_url(800, 600),
            0,
        ));
        let text_only =
            organizer.context_record_to_compressible(&make_user_message("ctx-1", "看图", 0));
        let text_est = super::super::config::estimate_tokens(&text_only.content);
        // 通用系：⌈800/32⌉×⌈600/32⌉×1.2 = 25×19×1.2 = 570
        assert_eq!(with_image.estimated_tokens(false), text_est + 570);
        // Claude 系：⌈800/28⌉×⌈600/28⌉ = 29×22 = 638
        assert_eq!(with_image.estimated_tokens(true), text_est + 638);
    }

    #[test]
    fn test_unresolvable_image_counts_fallback() {
        let organizer = ShortTermMemoryOrganizer::new(default_config());
        let record = organizer.context_record_to_compressible(&make_image_message_with_url(
            "ctx-1",
            "看图",
            "http://127.0.0.1:8080/uploads/a.png",
            0,
        ));
        assert_eq!(record.image_dimensions, vec![None]);
        let text_only =
            organizer.context_record_to_compressible(&make_user_message("ctx-1", "看图", 0));
        let text_est = super::super::config::estimate_tokens(&text_only.content);
        assert_eq!(record.estimated_tokens(false), text_est + 1500);
    }

    #[test]
    fn test_degraded_historical_image_cleared_from_estimate() {
        let organizer = ShortTermMemoryOrganizer::new(default_config());
        let mut input = Vec::new();
        // 4 个历史会话：ctx-1 超出保留窗口（keep=3，rank 1 ≤ keep_start=1 → 图片降级）
        input.push(organizer.context_record_to_compressible(&make_image_message_with_url(
            "ctx-1",
            "老图",
            &png_data_url(800, 600),
            0,
        )));
        input.push(organizer.context_record_to_compressible(&make_assistant_message(
            "ctx-1", "老答", 1,
        )));
        for i in 2..=4 {
            let cid = format!("ctx-{i}");
            input.push(organizer.context_record_to_compressible(&make_user_message(
                &cid,
                &format!("问题{i}"),
                i * 2,
            )));
            input.push(organizer.context_record_to_compressible(&make_assistant_message(
                &cid,
                &format!("回答{i}"),
                i * 2 + 1,
            )));
        }

        let out = organizer.compress_records("ctx-5", input, false, None, None);
        let degraded = out
            .iter()
            .find(|r| r.conversation_id == "ctx-1" && r.role == "user")
            .expect("应保留 ctx-1 的 user 记录");
        assert!(
            degraded.content.contains("已省略 1 张历史图片"),
            "超出保留窗口的图片应被降级: {}",
            degraded.content
        );
        assert!(
            degraded.image_dimensions.is_empty(),
            "降级后像素 token 应清零"
        );
        let text_est = super::super::config::estimate_tokens(&degraded.content);
        assert_eq!(degraded.estimated_tokens(false), text_est);
    }
}
