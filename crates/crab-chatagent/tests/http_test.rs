mod common;

use std::sync::Arc;
use crab_chatagent::tools::*;
use crab_chatmodel::FunctionTool;
use common::*;
use serde_json::json;

// ─── httpRequest ──────────────────────────────────────────────

#[tokio::test]
async fn test_http_request_missing_url() {
    let tool = HttpRequestTool::new(Arc::new(MockHttpExecHandler));
    let result = tool.execute(json!({"method": "GET"})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_http_request_success() {
    let tool = HttpRequestTool::new(Arc::new(MockHttpExecHandler));
    let result = tool.execute(json!({"method": "GET", "url": "https://example.com"})).await;
    assert!(result.success);
    assert!(result.result.contains("200"));
}

// ─── fetchWebPage ─────────────────────────────────────────────

#[tokio::test]
async fn test_fetch_web_page_missing_url() {
    let tool = FetchWebPageTool::new(Arc::new(MockWebFetchHandler));
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_fetch_web_page_success() {
    let tool = FetchWebPageTool::new(Arc::new(MockWebFetchHandler));
    let result = tool.execute(json!({"url": "https://example.com"})).await;
    assert!(result.success);
    assert!(result.result.contains("mock page content"));
}

// ─── searchWeb ────────────────────────────────────────────────

#[tokio::test]
async fn test_search_web_missing_query() {
    let tool = SearchWebTool::new(Arc::new(MockSearchClient));
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_search_web_success() {
    let tool = SearchWebTool::new(Arc::new(MockSearchClient));
    let result = tool.execute(json!({"query": "rust programming"})).await;
    assert!(result.success);
    assert!(result.result.contains("mock result"));
}
