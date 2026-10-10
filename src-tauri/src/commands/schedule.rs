//! 定时任务 Tauri 命令 — 对应 Java: `ScheduleTaskController`

use serde::Serialize;
use tauri::State;
use crate::config::AppState;
use crate::error::{AppError, Res};

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleTaskPageVo {
    pub records: Vec<crab_storage::ScheduleTaskPo>,
    pub total: i64,
    pub page: i32,
    pub size: i32,
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateScheduleTaskRequest {
    pub name: String,
    pub description: Option<String>,
    pub cron_expression: String,
    pub task_content: Option<String>,
    pub quest_id: Option<String>,
    /// 巡检目标类型：server/database（缺省 server）
    pub target_type: Option<String>,
    /// 巡检目标ID列表（逗号分隔，空=该类型全部目标）
    pub target_ids: Option<String>,
    /// 任务类型：dialog-对话任务（缺省）/ script-脚本任务（先执行脚本，输出命中匹配值才触发）
    pub task_type: Option<String>,
    /// 脚本内容（仅脚本任务）
    pub script_content: Option<String>,
    /// 脚本输出匹配值（仅脚本任务）
    pub match_value: Option<String>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateScheduleTaskRequest {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub cron_expression: String,
    pub task_content: Option<String>,
    pub quest_id: Option<String>,
    pub target_type: Option<String>,
    pub target_ids: Option<String>,
    /// 任务类型：dialog-对话任务（缺省）/ script-脚本任务（先执行脚本，输出命中匹配值才触发）
    pub task_type: Option<String>,
    /// 脚本内容（仅脚本任务）
    pub script_content: Option<String>,
    /// 脚本输出匹配值（仅脚本任务）
    pub match_value: Option<String>,
}

/// 归一化目标类型：仅接受 server/database，其余（含缺省）一律按 server 处理
fn normalize_target_type(target_type: Option<String>) -> String {
    match target_type.as_deref().map(|s| s.trim()) {
        Some("database") => "database".to_string(),
        _ => "server".to_string(),
    }
}

/// 归一化任务类型：仅接受 script，其余（含缺省）一律按 dialog 处理
fn normalize_task_type(task_type: Option<String>) -> String {
    match task_type.as_deref().map(|s| s.trim()) {
        Some("script") => "script".to_string(),
        _ => "dialog".to_string(),
    }
}

#[tauri::command(rename_all = "camelCase")]
pub async fn get_schedule_task_by_id(state: State<'_, AppState>, id: String) -> Result<Res<crab_storage::ScheduleTaskPo>, AppError> {
    let po = state.schedule_task_mapper.get_by_id(&id).await?.ok_or_else(|| AppError::NotFound("定时任务不存在".into()))?;
    Ok(Res::ok(po))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn list_schedule_tasks(state: State<'_, AppState>) -> Result<Res<Vec<crab_storage::ScheduleTaskPo>>, AppError> {
    let tasks = state.schedule_task_mapper.select_all().await?;
    Ok(Res::ok(tasks))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn page_schedule_tasks(state: State<'_, AppState>, keyword: Option<String>, page: Option<i32>, size: Option<i32>) -> Result<Res<ScheduleTaskPageVo>, AppError> {
    let page = page.unwrap_or(1);
    let size = size.unwrap_or(20);
    let kw = keyword.unwrap_or_default();

    let offset = ((page - 1) as i64) * (size as i64);
    let limit = size as i64;

    let (records, total) = if kw.is_empty() {
        let all = state.schedule_task_mapper.select_all().await?;
        let total = all.len() as i64;
        let records = all.into_iter().skip(offset as usize).take(limit as usize).collect();
        (records, total)
    } else {
        let total = state.schedule_task_mapper.count_by_condition(&kw).await?;
        let records = state.schedule_task_mapper.select_page(&kw, offset, limit).await?;
        (records, total)
    };

    Ok(Res::ok(ScheduleTaskPageVo { records, total, page, size }))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn create_schedule_task(
    state: State<'_, AppState>,
    req: CreateScheduleTaskRequest,
) -> Result<Res<String>, AppError> {
    // 语法 + 最小触发间隔（30 分钟）校验：拒绝高频任务
    crab_chatagent::schedule::validate_cron_interval(&req.cron_expression)
        .map_err(AppError::Validation)?;

    let id = uuid::Uuid::new_v4().to_string();
    let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();

    let po = crab_storage::ScheduleTaskPo {
        id: id.clone(),
        name: req.name,
        description: req.description,
        cron_expression: req.cron_expression.clone(),
        task_content: req.task_content,
        quest_id: req.quest_id.clone(),
        target_type: Some(normalize_target_type(req.target_type)),
        target_ids: Some(req.target_ids.unwrap_or_default()),
        task_type: Some(normalize_task_type(req.task_type)),
        script_content: req.script_content,
        match_value: req.match_value,
        create_time: Some(now.clone()),
        update_time: Some(now),
    };
    state.schedule_task_mapper.insert(&po).await?;

    // 同步到调度引擎
    state.schedule_engine.add_task(crate::config::handler_context::schedule_po_to_engine_task(&po));

    Ok(Res::ok(id))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn update_schedule_task(
    state: State<'_, AppState>,
    req: UpdateScheduleTaskRequest,
) -> Result<Res<bool>, AppError> {
    // 语法 + 最小触发间隔（30 分钟）校验：拒绝高频任务
    crab_chatagent::schedule::validate_cron_interval(&req.cron_expression)
        .map_err(AppError::Validation)?;

    let existing = state.schedule_task_mapper.get_by_id(&req.id).await?.ok_or_else(|| AppError::NotFound("定时任务不存在".into()))?;
    let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();

    let po = crab_storage::ScheduleTaskPo {
        id: req.id.clone(),
        name: req.name,
        description: req.description,
        cron_expression: req.cron_expression.clone(),
        task_content: req.task_content,
        quest_id: req.quest_id.clone().or(existing.quest_id),
        target_type: req.target_type.map(|t| normalize_target_type(Some(t))).or(existing.target_type),
        target_ids: req.target_ids.or(existing.target_ids),
        task_type: req.task_type.map(|t| normalize_task_type(Some(t))).or(existing.task_type),
        script_content: req.script_content.or(existing.script_content),
        match_value: req.match_value.or(existing.match_value),
        create_time: existing.create_time,
        update_time: Some(now),
    };
    state.schedule_task_mapper.update(&po).await?;

    // 同步到调度引擎：先移除再添加
    state.schedule_engine.remove_task(&req.id);
    state.schedule_engine.add_task(crate::config::handler_context::schedule_po_to_engine_task(&po));

    Ok(Res::ok(true))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn delete_schedule_task(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<bool>, AppError> {
    state.schedule_task_mapper.delete(&id).await?;
    state.schedule_engine.remove_task(&id);
    Ok(Res::ok(true))
}
