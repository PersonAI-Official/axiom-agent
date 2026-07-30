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
    pub agent_id: Option<String>,
    pub name: String,
    pub description: Option<String>,
    pub cron_expression: String,
    pub task_content: Option<String>,
    pub workspace_id: Option<String>,
    pub quest_id: Option<String>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateScheduleTaskRequest {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub cron_expression: String,
    pub task_content: Option<String>,
    pub workspace_id: Option<String>,
    pub quest_id: Option<String>,
}

#[tauri::command(rename_all = "camelCase")]
pub async fn get_schedule_task_by_id(state: State<'_, AppState>, id: String) -> Result<Res<crab_storage::ScheduleTaskPo>, AppError> {
    let po = state.schedule_task_mapper.get_by_id(&id).await?.ok_or_else(|| AppError::NotFound("定时任务不存在".into()))?;
    Ok(Res::ok(po))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn list_schedule_tasks(state: State<'_, AppState>, agent_id: Option<String>) -> Result<Res<Vec<crab_storage::ScheduleTaskPo>>, AppError> {
    let aid = agent_id.unwrap_or_else(|| "default".into());
    let tasks = state.schedule_task_mapper.select_by_agent_id(&aid).await?;
    Ok(Res::ok(tasks))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn page_schedule_tasks(state: State<'_, AppState>, agent_id: Option<String>, keyword: Option<String>, page: Option<i32>, size: Option<i32>) -> Result<Res<ScheduleTaskPageVo>, AppError> {
    let aid = agent_id.unwrap_or_else(|| "default".into());
    let page = page.unwrap_or(1);
    let size = size.unwrap_or(20);
    let kw = keyword.unwrap_or_default();

    let offset = ((page - 1) as i64) * (size as i64);
    let limit = size as i64;

    let (records, total) = if kw.is_empty() {
        let all = state.schedule_task_mapper.select_by_agent_id(&aid).await?;
        let total = all.len() as i64;
        let records = all.into_iter().skip(offset as usize).take(limit as usize).collect();
        (records, total)
    } else {
        let total = state.schedule_task_mapper.count_by_condition(&aid, &kw).await?;
        let records = state.schedule_task_mapper.select_page(&aid, &kw, offset, limit).await?;
        (records, total)
    };

    Ok(Res::ok(ScheduleTaskPageVo { records, total, page, size }))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn create_schedule_task(
    state: State<'_, AppState>,
    req: CreateScheduleTaskRequest,
) -> Result<Res<String>, AppError> {
    let id = uuid::Uuid::new_v4().to_string();
    let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let agent_id = req.agent_id.unwrap_or_else(|| "default".into());

    let po = crab_storage::ScheduleTaskPo {
        id: id.clone(),
        agent_id,
        name: req.name,
        description: req.description,
        cron_expression: req.cron_expression.clone(),
        task_content: req.task_content,
        workspace_id: req.workspace_id.clone(),
        quest_id: req.quest_id.clone(),
        create_time: Some(now.clone()),
        update_time: Some(now),
    };
    state.schedule_task_mapper.insert(&po).await?;

    // 同步到调度引擎
    let engine_task = crab_chatagent::ScheduleTask {
        id: id.clone(),
        cron: req.cron_expression,
        description: po.name.clone(),
        task_type: 2,
        agent_id: po.agent_id,
        workspace_id: req.workspace_id.unwrap_or_default(),
        quest_id: req.quest_id.unwrap_or_default(),
    };
    state.schedule_engine.add_task(engine_task);

    Ok(Res::ok(id))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn update_schedule_task(
    state: State<'_, AppState>,
    req: UpdateScheduleTaskRequest,
) -> Result<Res<bool>, AppError> {
    let existing = state.schedule_task_mapper.get_by_id(&req.id).await?.ok_or_else(|| AppError::NotFound("定时任务不存在".into()))?;
    let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();

    let po = crab_storage::ScheduleTaskPo {
        id: req.id.clone(),
        agent_id: existing.agent_id,
        name: req.name,
        description: req.description,
        cron_expression: req.cron_expression.clone(),
        task_content: req.task_content,
        workspace_id: req.workspace_id.clone().or(existing.workspace_id),
        quest_id: req.quest_id.clone().or(existing.quest_id),
        create_time: existing.create_time,
        update_time: Some(now),
    };
    state.schedule_task_mapper.update(&po).await?;

    // 同步到调度引擎：先移除再添加
    state.schedule_engine.remove_task(&req.id);
    let engine_task = crab_chatagent::ScheduleTask {
        id: req.id.clone(),
        cron: req.cron_expression,
        description: po.name.clone(),
        task_type: 2,
        agent_id: po.agent_id,
        workspace_id: req.workspace_id.unwrap_or_default(),
        quest_id: req.quest_id.unwrap_or_default(),
    };
    state.schedule_engine.add_task(engine_task);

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
