mod common;

use std::sync::Arc;
use crab_chatagent::tools::graph;
use crab_chatmodel::FunctionTool;
use common::*;
use serde_json::json;

fn build_all() -> Vec<Arc<dyn FunctionTool>> {
    let ctx = build_mock_context();
    let mut tools = graph::build_read_tools(&ctx);
    tools.extend(graph::build_write_tools(&ctx));
    tools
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

// ─── graphAddNode ─────────────────────────────────────────────

#[tokio::test]
async fn test_graph_add_node_missing_name() {
    let tools = build_all();
    let tool = find_tool(&tools, "graphAddNode");
    let result = tool.execute(json!({"type": "concept", "attributes": {}})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_graph_add_node_success() {
    let tools = build_all();
    let tool = find_tool(&tools, "graphAddNode");
    let result = tool.execute(json!({"name": "new node", "type": "concept", "attributes": {"key": "value"}})).await;
    assert!(result.success);
    assert!(result.result.contains("mock-node-id"));
}

// ─── graphUpdateNode ──────────────────────────────────────────

#[tokio::test]
async fn test_graph_update_node_missing_id() {
    let tools = build_all();
    let tool = find_tool(&tools, "graphUpdateNode");
    let result = tool.execute(json!({"name": "updated"})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_graph_update_node_success() {
    let tools = build_all();
    let tool = find_tool(&tools, "graphUpdateNode");
    let result = tool.execute(json!({"nodeId": "node-1", "name": "updated"})).await;
    assert!(result.success);
}

// ─── graphLogicDeleteNode ─────────────────────────────────────

#[tokio::test]
async fn test_graph_logic_delete_node_missing_id() {
    let tools = build_all();
    let tool = find_tool(&tools, "graphLogicDeleteNode");
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_graph_logic_delete_node_success() {
    let tools = build_all();
    let tool = find_tool(&tools, "graphLogicDeleteNode");
    let result = tool.execute(json!({"nodeId": "node-1"})).await;
    assert!(result.success);
}

// ─── graphAddEdge ─────────────────────────────────────────────

#[tokio::test]
async fn test_graph_add_edge_missing_source_id() {
    let tools = build_all();
    let tool = find_tool(&tools, "graphAddEdge");
    let result = tool.execute(json!({"targetId": "node-2", "relationName": "related"})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_graph_add_edge_success() {
    let tools = build_all();
    let tool = find_tool(&tools, "graphAddEdge");
    let result = tool.execute(json!({"sourceId": "node-1", "targetId": "node-2", "relationName": "related"})).await;
    assert!(result.success);
    assert!(result.result.contains("mock-edge-id"));
}

// ─── graphDeleteEdge ──────────────────────────────────────────

#[tokio::test]
async fn test_graph_delete_edge_missing_id() {
    let tools = build_all();
    let tool = find_tool(&tools, "graphDeleteEdge");
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_graph_delete_edge_success() {
    let tools = build_all();
    let tool = find_tool(&tools, "graphDeleteEdge");
    let result = tool.execute(json!({"edgeId": "edge-1"})).await;
    assert!(result.success);
}

// ─── graphSupersedeNode ───────────────────────────────────────

#[tokio::test]
async fn test_graph_supersede_node_missing_old_id() {
    let tools = build_all();
    let tool = find_tool(&tools, "graphSupersedeNode");
    let result = tool.execute(json!({"name": "new fact"})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_graph_supersede_node_missing_name() {
    let tools = build_all();
    let tool = find_tool(&tools, "graphSupersedeNode");
    let result = tool.execute(json!({"oldNodeId": "node-1"})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_graph_supersede_node_success() {
    let tools = build_all();
    let tool = find_tool(&tools, "graphSupersedeNode");
    let result = tool.execute(json!({"oldNodeId": "node-1", "name": "new fact", "content": "updated content"})).await;
    assert!(result.success);
    assert!(result.result.contains("mock-supersede-id"));
}

// ─── graphUpdateNodeContentById ───────────────────────────────
#[tokio::test]
async fn test_graph_update_node_content_missing_id() {
    let tools = build_all();
    let tool = find_tool(&tools, "graphUpdateNodeContentById");
    let result = tool.execute(json!({"content": "new content"})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_graph_update_node_content_success() {
    let tools = build_all();
    let tool = find_tool(&tools, "graphUpdateNodeContentById");
    let result = tool.execute(json!({"nodeId": "node-1", "content": "new content"})).await;
    assert!(result.success);
}

// ─── graphGetNodeEdges ────────────────────────────────────────

#[tokio::test]
async fn test_graph_get_node_edges_missing_id() {
    let tools = build_all();
    let tool = find_tool(&tools, "graphGetNodeEdges");
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_graph_get_node_edges_success() {
    let tools = build_all();
    let tool = find_tool(&tools, "graphGetNodeEdges");
    let result = tool.execute(json!({"nodeId": "node-1"})).await;
    assert!(result.success);
    assert!(result.result.contains("edge-1"));
    assert!(result.result.contains("出边"));
    assert!(result.result.contains("入边"));
}

#[tokio::test]
async fn test_graph_get_node_edges_empty() {
    let tools = build_all();
    let tool = find_tool(&tools, "graphGetNodeEdges");
    let result = tool.execute(json!({"nodeId": "not-found"})).await;
    assert!(result.success);
    assert!(result.result.contains("没有任何关系边"));
}

// ─── graphQueryEdges ──────────────────────────────────────────

#[tokio::test]
async fn test_graph_query_edges_missing_relation() {
    let tools = build_all();
    let tool = find_tool(&tools, "graphQueryEdges");
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_graph_query_edges_success() {
    let tools = build_all();
    let tool = find_tool(&tools, "graphQueryEdges");
    let result = tool.execute(json!({"relationName": "依赖于"})).await;
    assert!(result.success);
    assert!(result.result.contains("edge-1"));
}

#[tokio::test]
async fn test_graph_query_edges_empty() {
    let tools = build_all();
    let tool = find_tool(&tools, "graphQueryEdges");
    let result = tool.execute(json!({"relationName": "不存在"})).await;
    assert!(result.success);
    assert!(result.result.contains("未找到"));
}

// ─── graphGetRawMemory 分页 ───────────────────────────────────

#[tokio::test]
async fn test_graph_get_raw_memory_default_page_and_offset() {
    let tools = build_all();
    let tool = find_tool(&tools, "graphGetRawMemory");

    let first = tool.execute(json!({"nodeId": "raw-node"})).await;
    assert!(first.success);
    assert!(first.result.contains("关联 30 条"), "应显示总条数: {}", first.result);
    assert!(first.result.contains("r20"), "默认应返回前 20 条: {}", first.result);
    assert!(!first.result.contains("r21"), "默认页不应包含第 21 条");
    assert!(first.result.contains("offset=20"), "应提示下一页偏移: {}", first.result);

    let second = tool.execute(json!({"nodeId": "raw-node", "offset": 20})).await;
    assert!(second.success);
    assert!(second.result.contains("r30"));
    assert!(!second.result.contains("剩余"), "最后一页不应再有剩余提示: {}", second.result);
}

#[tokio::test]
async fn test_graph_get_raw_memory_offset_out_of_range() {
    let tools = build_all();
    let tool = find_tool(&tools, "graphGetRawMemory");
    let result = tool.execute(json!({"nodeId": "raw-node", "offset": 99})).await;
    assert!(result.success);
    assert!(result.result.contains("超出范围"));
}

#[tokio::test]
async fn test_graph_get_raw_memory_limit() {
    let tools = build_all();
    let tool = find_tool(&tools, "graphGetRawMemory");
    let result = tool.execute(json!({"nodeId": "raw-node", "limit": 5})).await;
    assert!(result.success);
    assert!(result.result.contains("r5"));
    assert!(!result.result.contains("r6"));
    assert!(result.result.contains("offset=5"));
}
