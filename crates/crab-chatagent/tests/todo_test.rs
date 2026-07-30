mod common;

use std::sync::Arc;
use crab_chatagent::tools::*;
use crab_chatmodel::FunctionTool;
use common::*;
use serde_json::json;

// ─── addTodoItem ──────────────────────────────────────────────

#[tokio::test]
async fn test_add_todo_item_missing_title() {
    let tool = AddTodoItemTool::new(Arc::new(MockTodoHandler));
    let result = tool.execute(json!({"description": "desc"})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_add_todo_item_success() {
    let tool = AddTodoItemTool::new(Arc::new(MockTodoHandler));
    let result = tool.execute(json!({"title": "test todo", "description": "desc"})).await;
    assert!(result.success);
    assert!(result.result.contains("mock-todo-id"));
}

// ─── updateTodoItem ───────────────────────────────────────────

#[tokio::test]
async fn test_update_todo_item_missing_id() {
    let tool = UpdateTodoItemTool::new(Arc::new(MockTodoHandler));
    let result = tool.execute(json!({"title": "new title", "description": "new desc"})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_update_todo_item_success() {
    let tool = UpdateTodoItemTool::new(Arc::new(MockTodoHandler));
    let result = tool.execute(json!({"id": "todo-1", "title": "new title", "description": "new desc"})).await;
    assert!(result.success);
}

// ─── deleteTodoItem ───────────────────────────────────────────

#[tokio::test]
async fn test_delete_todo_item_missing_id() {
    let tool = DeleteTodoItemTool::new(Arc::new(MockTodoHandler));
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_delete_todo_item_success() {
    let tool = DeleteTodoItemTool::new(Arc::new(MockTodoHandler));
    let result = tool.execute(json!({"id": "todo-1"})).await;
    assert!(result.success);
}

// ─── getTodoItem ──────────────────────────────────────────────

#[tokio::test]
async fn test_get_todo_item_found() {
    let tool = GetTodoItemTool::new(Arc::new(MockTodoHandler));
    let result = tool.execute(json!({"id": "todo-1"})).await;
    assert!(result.success);
    assert!(result.result.contains("mock todo"));
}

#[tokio::test]
async fn test_get_todo_item_not_found() {
    let tool = GetTodoItemTool::new(Arc::new(MockTodoHandler));
    let result = tool.execute(json!({"id": "not-found"})).await;
    assert!(result.success);
    assert!(result.result.contains("not found"));
}

// ─── listTodoItem ─────────────────────────────────────────────

#[tokio::test]
async fn test_list_todo_item_success() {
    let tool = ListTodoItemTool::new(Arc::new(MockTodoHandler));
    let result = tool.execute(json!({})).await;
    assert!(result.success);
    assert!(result.result.contains("mock todo"));
}

// ─── completeTodoItem ─────────────────────────────────────────

#[tokio::test]
async fn test_complete_todo_item_missing_id() {
    let tool = CompleteTodoItemTool::new(Arc::new(MockTodoHandler));
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_complete_todo_item_success() {
    let tool = CompleteTodoItemTool::new(Arc::new(MockTodoHandler));
    let result = tool.execute(json!({"id": "todo-1"})).await;
    assert!(result.success);
}
