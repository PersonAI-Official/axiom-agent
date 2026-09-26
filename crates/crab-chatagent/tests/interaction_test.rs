mod common;

use std::sync::Arc;
use crab_chatagent::tools::*;
use crab_chatmodel::FunctionTool;
use common::*;
use serde_json::json;

// ─── askUser ──────────────────────────────────────────────────

#[tokio::test]
async fn test_ask_user_missing_question() {
    let tool = AskUserTool::new();
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_ask_user_success() {
    let tool = AskUserTool::new();
    let result = tool.execute(json!({"question": "What is your name?"})).await;
    assert!(result.success);
    assert!(result.result.contains("What is your name?"));
}

#[tokio::test]
async fn test_ask_user_options_multiline() {
    let tool = AskUserTool::new();
    let result = tool
        .execute(json!({"question": "Q", "options": "选项A\n选项B\n\n选项C"}))
        .await;
    assert!(result.success);
    let parsed: serde_json::Value = serde_json::from_str(&result.result).unwrap();
    assert_eq!(parsed["options"], json!(["选项A", "选项B", "选项C"]));
}

// 模型把 JSON 数组序列化成单行字符串传入（历史缺陷场景，曾导致整个数组文本变成一个选项）
#[tokio::test]
async fn test_ask_user_options_json_array_string() {
    let tool = AskUserTool::new();
    let result = tool
        .execute(json!({
            "question": "Q",
            "options": "[\"先新建会话\",\"先改桌面端\",\"暂不处理\"]"
        }))
        .await;
    assert!(result.success);
    let parsed: serde_json::Value = serde_json::from_str(&result.result).unwrap();
    assert_eq!(
        parsed["options"],
        json!(["先新建会话", "先改桌面端", "暂不处理"])
    );
}

#[tokio::test]
async fn test_ask_user_options_real_array() {
    let tool = AskUserTool::new();
    let result = tool
        .execute(json!({"question": "Q", "options": ["选项A", {"label": "选项B"}, 42]}))
        .await;
    assert!(result.success);
    let parsed: serde_json::Value = serde_json::from_str(&result.result).unwrap();
    assert_eq!(parsed["options"], json!(["选项A", "选项B"]));
}

// ─── multiChannelChat ─────────────────────────────────────────

#[tokio::test]
async fn test_multi_channel_chat_success() {
    let tool = MultiChannelChatTool::new(Arc::new(MockMultiChannelHandler));
    let result = tool.execute(json!({"channelName": "wechat", "content": "hello"})).await;
    assert!(result.success);
}
