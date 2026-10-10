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

// ─── cron 最小触发间隔校验（最快每半小时一次） ─────────────────

#[test]
fn test_validate_cron_rejects_high_frequency() {
    assert!(crab_chatagent::validate_cron_interval("* * * * *").is_err());
    assert!(crab_chatagent::validate_cron_interval("*/5 * * * *").is_err());
    assert!(crab_chatagent::validate_cron_interval("*/10 * * * *").is_err());
    assert!(crab_chatagent::validate_cron_interval("*/15 * * * *").is_err());
    // 同小时内最小间隔 25 分钟
    assert!(crab_chatagent::validate_cron_interval("0,25 * * * *").is_err());
    // 跨小时组合：23:55 与次日 0:20 仅隔 25 分钟
    assert!(crab_chatagent::validate_cron_interval("55,20 23,0 * * *").is_err());
}

#[test]
fn test_validate_cron_accepts_min_interval_and_above() {
    // 恰好 30 分钟（25→55 与 55→25 均为 30 分钟）
    assert!(crab_chatagent::validate_cron_interval("*/30 * * * *").is_ok());
    assert!(crab_chatagent::validate_cron_interval("25,55 * * * *").is_ok());
    assert!(crab_chatagent::validate_cron_interval("0 * * * *").is_ok());
    assert!(crab_chatagent::validate_cron_interval("0 9 * * 1-5").is_ok());
    // 低频稀疏表达式：扫描窗口内无触发也应通过
    assert!(crab_chatagent::validate_cron_interval("0 0 29 2 *").is_ok());
}

#[test]
fn test_validate_cron_rejects_invalid_syntax() {
    assert!(crab_chatagent::validate_cron_interval("* * * *").is_err());
    assert!(crab_chatagent::validate_cron_interval("61 * * * *").is_err());
    assert!(crab_chatagent::validate_cron_interval("").is_err());
}

#[test]
fn test_validate_cron_custom_min_interval() {
    assert!(crab_chatagent::validate_cron_min_interval("*/10 * * * *", 10).is_ok());
    assert!(crab_chatagent::validate_cron_min_interval("*/10 * * * *", 11).is_err());
}

// ─── 工具层：高频任务创建被拒绝 ───────────────────────────────

#[tokio::test]
async fn test_add_schedule_task_rejects_high_frequency_cron() {
    let tool = AddScheduleTaskTool::new(Arc::new(MockScheduleHandler), "mock-workspace-id".to_string());
    let result = tool.execute(json!({
        "name": "high freq task",
        "cronExpression": "*/5 * * * *",
        "taskContent": "do something"
    })).await;
    assert!(!result.success);
    assert!(result.result.contains("30"), "失败原因应说明最小间隔 30 分钟: {}", result.result);
}

#[tokio::test]
async fn test_update_schedule_task_cron_rejects_high_frequency() {
    let tool = UpdateScheduleTaskCronTool::new(Arc::new(MockScheduleHandler));
    let result = tool.execute(json!({"id": "schedule-1", "cronExpression": "* * * * *"})).await;
    assert!(!result.success);
}

// ─── 引擎层：高频任务注册兜底拦截 ─────────────────────────────

#[test]
fn test_engine_add_task_rejects_high_frequency() {
    let engine = crab_chatagent::ScheduleEngine::new();
    engine.add_task(crab_chatagent::ScheduleTask {
        id: "high-freq".to_string(),
        cron: "*/10 * * * *".to_string(),
        ..Default::default()
    });
    assert!(engine.get_tasks().is_empty(), "高频任务不应注册进引擎");

    engine.add_task(crab_chatagent::ScheduleTask {
        id: "ok-freq".to_string(),
        cron: "*/30 * * * *".to_string(),
        ..Default::default()
    });
    assert_eq!(engine.get_tasks().len(), 1, "满足最小间隔的任务应正常注册");
}
