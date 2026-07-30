mod common;

use std::sync::Arc;
use crab_chatagent::tools::graph;
use crab_chatmodel::FunctionTool;
use common::*;
use serde_json::json;

fn build_all() -> Vec<Arc<dyn FunctionTool>> {
    let ctx = build_mock_context();
    graph::build_read_tools(&ctx)
}

fn find_tool<'a>(tools: &'a [Arc<dyn FunctionTool>], name: &str) -> &'a Arc<dyn FunctionTool> {
    tools.iter().find(|t| t.name() == name).expect("tool not found")
}

// ─── graphQuery ───────────────────────────────────────────────

#[tokio::test]
async fn test_graph_query_missing_query() {
    let tools = build_all();
    let tool = find_tool(&tools, "graphQuery");
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_graph_query_success() {
    let tools = build_all();
    let tool = find_tool(&tools, "graphQuery");
    let result = tool.execute(json!({"query": "test"})).await;
    assert!(result.success);
}

// ─── graphGetNodeById ─────────────────────────────────────────

#[tokio::test]
async fn test_graph_get_node_by_id_missing_id() {
    let tools = build_all();
    let tool = find_tool(&tools, "graphGetNodeById");
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_graph_get_node_by_id_success() {
    let tools = build_all();
    let tool = find_tool(&tools, "graphGetNodeById");
    let result = tool.execute(json!({"nodeId": "node-1"})).await;
    assert!(result.success);
    assert!(result.result.contains("mock node"));
}

// ─── graphGetNodeContentById ──────────────────────────────────

#[tokio::test]
async fn test_graph_get_node_content_missing_id() {
    let tools = build_all();
    let tool = find_tool(&tools, "graphGetNodeContentById");
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_graph_get_node_content_success() {
    let tools = build_all();
    let tool = find_tool(&tools, "graphGetNodeContentById");
    let result = tool.execute(json!({"nodeId": "node-1"})).await;
    assert!(result.success);
    assert!(result.result.contains("mock content"));
}

// ─── graphGetChildNodeList ────────────────────────────────────

#[tokio::test]
async fn test_graph_get_child_node_list_missing_node_id() {
    let tools = build_all();
    let tool = find_tool(&tools, "graphGetChildNodeList");
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_graph_get_child_node_list_success() {
    let tools = build_all();
    let tool = find_tool(&tools, "graphGetChildNodeList");
    let result = tool.execute(json!({"nodeId": "node-1"})).await;
    assert!(result.success);
}
