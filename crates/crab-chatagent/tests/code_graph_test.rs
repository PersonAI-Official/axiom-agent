mod common;

use std::sync::Arc;

use common::*;
use crab_chatagent::handler::CodeGraphSymbolVo;
use crab_chatagent::tools::*;
use crab_chatmodel::FunctionTool;
use serde_json::json;

fn make_symbol(id: &str, name: &str, start_line: i64) -> CodeGraphSymbolVo {
    CodeGraphSymbolVo {
        id: id.to_string(),
        file_path: "src/main.rs".to_string(),
        symbol_type: "function".to_string(),
        name: name.to_string(),
        qualified_name: format!("crate::{}", name),
        start_line,
        end_line: start_line + 10,
        signature: Some(format!("fn {}()", name)),
        doc: None,
    }
}

fn make_tool_ctx_with_handler(handler: MockCodeGraphHandler) -> ToolBuildContext {
    let mut ctx = build_mock_context();
    ctx.code_graph_handler = Some(Arc::new(handler));
    ctx
}

// ─── codeSearchSymbols ───────────────────────────────────────

#[tokio::test]
async fn test_search_symbols_missing_query() {
    let tool = CodeSearchSymbolsTool::new(
        Arc::new(MockCodeGraphHandler::new(vec![])),
        "ws1".to_string(),
    );
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
    assert!(result.result.contains("query"));
}

#[tokio::test]
async fn test_search_symbols_success() {
    let handler = MockCodeGraphHandler::new(vec![
        make_symbol("s1", "parse_file", 10),
        make_symbol("s2", "parse_dir", 30),
    ]);
    let tool = CodeSearchSymbolsTool::new(Arc::new(handler), "ws1".to_string());
    let result = tool
        .execute(json!({"query": "parse", "symbolType": "function", "limit": 5}))
        .await;
    assert!(result.success);
    assert!(result.result.contains("找到 2 个代码符号"));
    assert!(result.result.contains("parse_file"));
    assert!(result.result.contains("qualifiedName: crate::parse_dir"));
}

#[tokio::test]
async fn test_search_symbols_default_limit() {
    let handler = Arc::new(MockCodeGraphHandler::new(vec![]));
    let tool = CodeSearchSymbolsTool::new(handler.clone(), "ws1".to_string());
    let result = tool.execute(json!({"query": "parse"})).await;
    assert!(result.success);
    let calls = handler.recorded_calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0], "search:ws1:parse:None:20");
}

#[tokio::test]
async fn test_search_symbols_empty_hints_not_indexed() {
    let tool = CodeSearchSymbolsTool::new(
        Arc::new(MockCodeGraphHandler::new(vec![])),
        "ws1".to_string(),
    );
    let result = tool.execute(json!({"query": "nothing"})).await;
    assert!(result.success);
    assert!(result.result.contains("尚未建立代码索引"));
    assert!(result.result.contains("codeRebuildGraph"));
}

// ─── codeGetSymbol ───────────────────────────────────────────

#[tokio::test]
async fn test_get_symbol_missing_id() {
    let tool = CodeGetSymbolTool::new(
        Arc::new(MockCodeGraphHandler::new(vec![])),
        "ws1".to_string(),
    );
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
    assert!(result.result.contains("symbolId"));
}

#[tokio::test]
async fn test_get_symbol_found() {
    let mut handler = MockCodeGraphHandler::new(vec![]);
    handler.symbol = Some(make_symbol("s1", "parse_file", 10));
    let tool = CodeGetSymbolTool::new(Arc::new(handler), "ws1".to_string());
    let result = tool.execute(json!({"symbolId": "s1"})).await;
    assert!(result.success);
    assert!(result.result.contains("name: parse_file"));
    assert!(result.result.contains("lines: 10-20"));
}

#[tokio::test]
async fn test_get_symbol_not_found() {
    let tool = CodeGetSymbolTool::new(
        Arc::new(MockCodeGraphHandler::new(vec![])),
        "ws1".to_string(),
    );
    let result = tool.execute(json!({"symbolId": "missing"})).await;
    assert!(!result.success);
    assert!(result.result.contains("符号不存在"));
}

// ─── codeGetFileSymbols ──────────────────────────────────────

#[tokio::test]
async fn test_get_file_symbols_missing_path() {
    let tool = CodeGetFileSymbolsTool::new(
        Arc::new(MockCodeGraphHandler::new(vec![])),
        "ws1".to_string(),
    );
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
    assert!(result.result.contains("filePath"));
}

#[tokio::test]
async fn test_get_file_symbols_sorted_by_line() {
    let mut handler = MockCodeGraphHandler::new(vec![]);
    handler.file_symbols = vec![
        make_symbol("s2", "second_fn", 50),
        make_symbol("s1", "first_fn", 10),
    ];
    let tool = CodeGetFileSymbolsTool::new(Arc::new(handler), "ws1".to_string());
    let result = tool.execute(json!({"filePath": "src/main.rs"})).await;
    assert!(result.success);
    let first_pos = result.result.find("first_fn").unwrap();
    let second_pos = result.result.find("second_fn").unwrap();
    assert!(first_pos < second_pos, "符号应按行号有序输出");
}

#[tokio::test]
async fn test_get_file_symbols_empty() {
    let tool = CodeGetFileSymbolsTool::new(
        Arc::new(MockCodeGraphHandler::new(vec![])),
        "ws1".to_string(),
    );
    let result = tool.execute(json!({"filePath": "src/main.rs"})).await;
    assert!(result.success);
    assert!(result.result.contains("无已索引的代码符号"));
}

// ─── codeRebuildGraph ────────────────────────────────────────

#[tokio::test]
async fn test_rebuild_graph_default_workspace() {
    let handler = Arc::new(MockCodeGraphHandler::new(vec![]));
    let tool = CodeRebuildGraphTool::new(handler.clone(), "ws-current".to_string());
    let result = tool.execute(json!({})).await;
    assert!(result.success);
    assert!(result.result.contains("ws-current"));
    assert_eq!(handler.recorded_calls(), vec!["rebuild:ws-current"]);
}

#[tokio::test]
async fn test_rebuild_graph_explicit_workspace() {
    let handler = Arc::new(MockCodeGraphHandler::new(vec![]));
    let tool = CodeRebuildGraphTool::new(handler.clone(), "ws-current".to_string());
    let result = tool.execute(json!({"workspaceId": "ws-other"})).await;
    assert!(result.success);
    assert_eq!(handler.recorded_calls(), vec!["rebuild:ws-other"]);
}

#[tokio::test]
async fn test_rebuild_graph_handler_error() {
    let mut handler = MockCodeGraphHandler::new(vec![]);
    handler.rebuild_result = Err("已有索引任务进行中".to_string());
    let tool = CodeRebuildGraphTool::new(Arc::new(handler), "ws1".to_string());
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
    assert!(result.result.contains("已有索引任务进行中"));
}

// ─── 工具构建 ────────────────────────────────────────────────

#[test]
fn test_build_code_graph_tools_without_handler_returns_empty() {
    let ctx = build_mock_context();
    let tools = code_graph::build_code_graph_tools(&ctx);
    assert!(tools.is_empty());
}

#[test]
fn test_build_code_graph_tools_with_handler() {
    let ctx = make_tool_ctx_with_handler(MockCodeGraphHandler::new(vec![]));
    let tools = code_graph::build_code_graph_tools(&ctx);
    let names: Vec<&str> = tools.iter().map(|t| t.name()).collect();
    assert_eq!(
        names,
        vec![
            "codeSearchSymbols",
            "codeGetSymbol",
            "codeGetFileSymbols",
            "codeRebuildGraph"
        ]
    );
}

#[test]
fn test_build_tool_categories_hides_code_graph_without_handler() {
    let ctx = build_mock_context();
    let categories = build_tool_categories(&ctx);
    assert!(!categories.iter().any(|c| c.category_id == "codeGraph"));
}

#[test]
fn test_build_tool_categories_shows_code_graph_with_handler() {
    let ctx = make_tool_ctx_with_handler(MockCodeGraphHandler::new(vec![]));
    let categories = build_tool_categories(&ctx);
    let category = categories
        .iter()
        .find(|c| c.category_id == "codeGraph")
        .expect("codeGraph 分类应存在");
    assert_eq!(category.tools.len(), 4);
}

#[test]
fn test_code_graph_category_metadata_registered() {
    let metadata = get_tool_categories_metadata();
    let category = metadata
        .iter()
        .find(|c| c.category_id == "codeGraph")
        .expect("codeGraph 分类元数据应存在");
    assert_eq!(category.category_name, "代码图谱");
    assert_eq!(category.tools.len(), 4);
}

#[test]
fn test_code_graph_category_in_all() {
    assert!(
        ToolCategoryType::ALL
            .iter()
            .any(|c| c.category_id == "codeGraph")
    );
}
