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

// ─── multiChannelChat ─────────────────────────────────────────

#[tokio::test]
async fn test_multi_channel_chat_success() {
    let tool = MultiChannelChatTool::new(Arc::new(MockMultiChannelHandler));
    let result = tool.execute(json!({"channelName": "wechat", "content": "hello"})).await;
    assert!(result.success);
}
