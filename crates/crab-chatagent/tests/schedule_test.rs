mod common;

use std::sync::Arc;
use crab_chatagent::tools::*;
use crab_chatmodel::FunctionTool;
use common::*;
use serde_json::json;

// ─── addScheduleTask ──────────────────────────────────────────

#[tokio::test]
async fn test_add_schedule_task_missing_name() {
    let tool = AddScheduleTaskTool::new(Arc::new(MockScheduleHandler), "mock-workspace-id".to_string());
    let result = tool.execute(json!({"cronExpression": "0 0 * * *", "taskContent": "task"})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_add_schedule_task_success() {
    let tool = AddScheduleTaskTool::new(Arc::new(MockScheduleHandler), "mock-workspace-id".to_string());
    let result = tool.execute(json!({
        "name": "test task",
        "cronExpression": "0 0 * * *",
        "taskContent": "do something"
    })).await;
    assert!(result.success);
    assert!(result.result.contains("mock-schedule-id"));
}

// ─── updateScheduleTask ───────────────────────────────────────

#[tokio::test]
async fn test_update_schedule_task_missing_id() {
    let tool = UpdateScheduleTaskTool::new(Arc::new(MockScheduleHandler));
    let result = tool.execute(json!({"name": "new name"})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_update_schedule_task_success() {
    let tool = UpdateScheduleTaskTool::new(Arc::new(MockScheduleHandler));
    let result = tool.execute(json!({"id": "schedule-1", "name": "new name", "taskContent": "new content"})).await;
    assert!(result.success);
}

// ─── updateScheduleTaskCron ───────────────────────────────────

#[tokio::test]
async fn test_update_schedule_task_cron_missing_id() {
    let tool = UpdateScheduleTaskCronTool::new(Arc::new(MockScheduleHandler));
    let result = tool.execute(json!({"cronExpression": "0 0 * * *"})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_update_schedule_task_cron_missing_cron() {
    let tool = UpdateScheduleTaskCronTool::new(Arc::new(MockScheduleHandler));
    let result = tool.execute(json!({"id": "schedule-1"})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_update_schedule_task_cron_success() {
    let tool = UpdateScheduleTaskCronTool::new(Arc::new(MockScheduleHandler));
    let result = tool.execute(json!({"id": "schedule-1", "cronExpression": "0 12 * * *"})).await;
    assert!(result.success);
}

// ─── deleteScheduleTask ───────────────────────────────────────

#[tokio::test]
async fn test_delete_schedule_task_missing_id() {
    let tool = DeleteScheduleTaskTool::new(Arc::new(MockScheduleHandler));
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_delete_schedule_task_success() {
    let tool = DeleteScheduleTaskTool::new(Arc::new(MockScheduleHandler));
    let result = tool.execute(json!({"id": "schedule-1"})).await;
    assert!(result.success);
}

// ─── getScheduleTask ──────────────────────────────────────────

#[tokio::test]
async fn test_get_schedule_task_found() {
    let tool = GetScheduleTaskTool::new(Arc::new(MockScheduleHandler));
    let result = tool.execute(json!({"id": "schedule-1"})).await;
    assert!(result.success);
    assert!(result.result.contains("mock task"));
}

#[tokio::test]
async fn test_get_schedule_task_not_found() {
    let tool = GetScheduleTaskTool::new(Arc::new(MockScheduleHandler));
    let result = tool.execute(json!({"id": "not-found"})).await;
    assert!(result.success);
    assert!(result.result.contains("not found"));
}

// ─── listScheduleTask ─────────────────────────────────────────

#[tokio::test]
async fn test_list_schedule_task_success() {
    let tool = ListScheduleTaskTool::new(Arc::new(MockScheduleHandler));
    let result = tool.execute(json!({})).await;
    assert!(result.success);
    assert!(result.result.contains("mock task"));
}
