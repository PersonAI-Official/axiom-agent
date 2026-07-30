mod common;

use std::sync::Arc;
use crab_chatagent::tools::*;
use crab_chatmodel::FunctionTool;
use common::*;
use serde_json::json;

// ─── callSubAgent ─────────────────────────────────────────────

#[tokio::test]
async fn test_call_sub_agent_missing_sub_agent_id() {
    let tool = CallSubAgentTool::new(Arc::new(MockSubAgentChatHandler));
    let result = tool.execute(json!({"content": "hello"})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_call_sub_agent_missing_content() {
    let tool = CallSubAgentTool::new(Arc::new(MockSubAgentChatHandler));
    let result = tool.execute(json!({"sub_agent_id": "sub-1"})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_call_sub_agent_success() {
    let tool = CallSubAgentTool::new(Arc::new(MockSubAgentChatHandler));
    let result = tool.execute(json!({"sub_agent_id": "sub-1", "content": "hello"})).await;
    assert!(result.success);
    assert!(result.result.contains("mock sub agent reply"));
}

// ─── searchContext ────────────────────────────────────────────

#[tokio::test]
async fn test_search_context_missing_task_content() {
    let tool = SearchContextTool::new(Arc::new(MockSubAgentChatHandler));
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_search_context_success() {
    let tool = SearchContextTool::new(Arc::new(MockSubAgentChatHandler));
    let result = tool.execute(json!({"task_content": "research topic"})).await;
    assert!(result.success);
    assert!(result.result.contains("mock context"));
}
