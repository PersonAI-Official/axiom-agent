mod common;

use std::sync::Arc;

use common::*;
use crab_chatagent::handler::McpServerConfigVo;
use crab_chatagent::tools::*;
use crab_chatmodel::FunctionTool;
use serde_json::json;

fn make_vo(id: &str, enabled: bool, connected: bool) -> McpServerConfigVo {
    McpServerConfigVo {
        id: id.to_string(),
        name: "filesystem".to_string(),
        description: Some("文件系统服务".to_string()),
        transport_type: "stdio".to_string(),
        command: Some("npx".to_string()),
        args: vec!["-y".to_string(), "@modelcontextprotocol/server-filesystem".to_string()],
        env: Default::default(),
        url: None,
        headers: Default::default(),
        enabled,
        timeout_secs: 60,
        connected,
        tool_count: 3,
    }
}

// ─── listMcpServers ─────────────────────────────────────────

#[tokio::test]
async fn test_list_mcp_servers_empty() {
    let tool = ListMcpServersTool::new(Arc::new(MockMcpServerConfigHandler::new(vec![])));
    let result = tool.execute(json!({})).await;
    assert!(result.success);
    assert!(result.result.contains("No MCP servers"));
}

#[tokio::test]
async fn test_list_mcp_servers_returns_json() {
    let tool = ListMcpServersTool::new(Arc::new(MockMcpServerConfigHandler::new(vec![
        make_vo("s1", true, true),
        make_vo("s2", false, false),
    ])));
    let result = tool.execute(json!({})).await;
    assert!(result.success);
    let entries: Vec<serde_json::Value> = serde_json::from_str(&result.result).unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0]["id"], "s1");
    assert_eq!(entries[0]["connected"], true);
    assert_eq!(entries[1]["enabled"], false);
}

// ─── getMcpServer ───────────────────────────────────────────

#[tokio::test]
async fn test_get_mcp_server_missing_id() {
    let tool = GetMcpServerTool::new(Arc::new(MockMcpServerConfigHandler::new(vec![])));
    assert!(!tool.execute(json!({})).await.success);
}

#[tokio::test]
async fn test_get_mcp_server_found_and_not_found() {
    let handler = Arc::new(MockMcpServerConfigHandler::new(vec![make_vo("s1", true, true)]));
    let tool = GetMcpServerTool::new(handler);
    let result = tool.execute(json!({"id": "s1"})).await;
    assert!(result.success);
    assert!(result.result.contains("\"id\": \"s1\""));
    let result = tool.execute(json!({"id": "missing"})).await;
    assert!(result.success);
    assert!(result.result.contains("not found"));
}

// ─── addMcpServer ───────────────────────────────────────────

#[tokio::test]
async fn test_add_mcp_server_validation() {
    let tool = AddMcpServerTool::new(Arc::new(MockMcpServerConfigHandler::new(vec![])));
    assert!(!tool.execute(json!({})).await.success);
    assert!(!tool
        .execute(json!({"name": "x", "transportType": "websocket"}))
        .await
        .success);
    let result = tool
        .execute(json!({"name": "x", "transportType": "stdio"}))
        .await;
    assert!(!result.success);
    assert!(result.result.contains("command"));
    let result = tool
        .execute(json!({"name": "x", "transportType": "http"}))
        .await;
    assert!(!result.success);
    assert!(result.result.contains("url"));
}

#[tokio::test]
async fn test_add_mcp_server_success_enabled_hint() {
    let tool = AddMcpServerTool::new(Arc::new(MockMcpServerConfigHandler::new(vec![])));
    let result = tool
        .execute(json!({
            "name": "fs",
            "transportType": "stdio",
            "command": "npx",
            "args": ["-y", "@modelcontextprotocol/server-filesystem"]
        }))
        .await;
    assert!(result.success);
    assert!(result.result.contains("mock-mcp-id"));
    assert!(result.result.contains("下一次会话中可用"));
}

#[tokio::test]
async fn test_add_mcp_server_disabled_no_hint() {
    let tool = AddMcpServerTool::new(Arc::new(MockMcpServerConfigHandler::new(vec![])));
    let result = tool
        .execute(json!({
            "name": "fs",
            "transportType": "stdio",
            "command": "npx",
            "enabled": false
        }))
        .await;
    assert!(result.success);
    assert!(!result.result.contains("下一次会话中可用"));
}

#[tokio::test]
async fn test_add_mcp_server_handler_failure() {
    let mut handler = MockMcpServerConfigHandler::new(vec![]);
    handler.save_result = Some(Err("数据库写入失败".to_string()));
    let tool = AddMcpServerTool::new(Arc::new(handler));
    let result = tool
        .execute(json!({"name": "fs", "transportType": "stdio", "command": "npx"}))
        .await;
    assert!(!result.success);
    assert!(result.result.contains("数据库写入失败"));
}

// ─── updateMcpServer ────────────────────────────────────────

#[tokio::test]
async fn test_update_mcp_server_missing_id() {
    let tool = UpdateMcpServerTool::new(Arc::new(MockMcpServerConfigHandler::new(vec![])));
    assert!(!tool.execute(json!({})).await.success);
}

#[tokio::test]
async fn test_update_mcp_server_success() {
    let tool = UpdateMcpServerTool::new(Arc::new(MockMcpServerConfigHandler::new(vec![])));
    let result = tool
        .execute(json!({
            "id": "s1",
            "name": "fs",
            "transportType": "http",
            "url": "http://localhost:8000/mcp"
        }))
        .await;
    assert!(result.success);
    assert!(result.result.contains("s1"));
    assert!(result.result.contains("下一次会话中可用"));
}

#[tokio::test]
async fn test_update_mcp_server_disabled_hint() {
    let tool = UpdateMcpServerTool::new(Arc::new(MockMcpServerConfigHandler::new(vec![])));
    let result = tool
        .execute(json!({
            "id": "s1",
            "name": "fs",
            "transportType": "stdio",
            "command": "npx",
            "enabled": false
        }))
        .await;
    assert!(result.success);
    assert!(result.result.contains("已禁用并断开连接"));
}

// ─── deleteMcpServer ────────────────────────────────────────

#[tokio::test]
async fn test_delete_mcp_server() {
    let tool = DeleteMcpServerTool::new(Arc::new(MockMcpServerConfigHandler::new(vec![])));
    assert!(!tool.execute(json!({})).await.success);
    let result = tool.execute(json!({"id": "s1"})).await;
    assert!(result.success);
    assert!(result.result.contains("deleted successfully"));
}

#[tokio::test]
async fn test_delete_mcp_server_handler_failure() {
    let mut handler = MockMcpServerConfigHandler::new(vec![]);
    handler.delete_result = Err("删除失败".to_string());
    let tool = DeleteMcpServerTool::new(Arc::new(handler));
    let result = tool.execute(json!({"id": "s1"})).await;
    assert!(!result.success);
    assert!(result.result.contains("删除失败"));
}

// ─── 分类装配 ────────────────────────────────────────────────

#[tokio::test]
async fn test_metadata_contains_mcp_server_config_category() {
    let metadata = get_tool_categories_metadata();
    let category = metadata
        .iter()
        .find(|c| c.category_id == "mcpServerConfig")
        .expect("metadata 应包含 mcpServerConfig 分类");
    assert_eq!(category.category_name, "MCP 服务器管理");
    let names: Vec<&str> = category.tools.iter().map(|t| t.name).collect();
    assert_eq!(names.len(), 5);
    assert!(names.contains(&"listMcpServers"));
    assert!(names.contains(&"getMcpServer"));
    assert!(names.contains(&"addMcpServer"));
    assert!(names.contains(&"updateMcpServer"));
    assert!(names.contains(&"deleteMcpServer"));
}

#[tokio::test]
async fn test_mcp_server_config_forbidden_for_sub_agent() {
    assert!(ToolCategoryType::SUB_AGENT_FORBIDDEN.contains(&"mcpServerConfig"));
    assert!(ToolCategoryType::ALL
        .iter()
        .any(|c| c.category_id == "mcpServerConfig"));
}

#[tokio::test]
async fn test_build_categories_hides_mcp_server_config_without_handler() {
    let ctx = build_mock_context();
    assert!(ctx.mcp_server_config_handler.is_none());
    let categories = build_tool_categories(&ctx);
    assert!(
        !categories.iter().any(|c| c.category_id == "mcpServerConfig"),
        "mcp_server_config_handler 为 None 时不应暴露 mcpServerConfig 分类"
    );
}

#[tokio::test]
async fn test_build_categories_exposes_mcp_server_config_with_handler() {
    let mut ctx = build_mock_context();
    ctx.mcp_server_config_handler = Some(Arc::new(MockMcpServerConfigHandler::new(vec![])));
    let categories = build_tool_categories(&ctx);
    let category = categories
        .iter()
        .find(|c| c.category_id == "mcpServerConfig")
        .expect("装配 handler 后应暴露 mcpServerConfig 分类");
    assert_eq!(category.tools.len(), 5);
}
