//! 待办事项 Tauri 命令 — 对应 Java: `TodoItemController`

use serde::Serialize;
use tauri::State;
use crate::config::AppState;
use crate::error::{AppError, Res};

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct TodoItemPageVo {
    pub records: Vec<crab_storage::TodoItemPo>,
    pub total: i64,
    pub page: i32,
    pub size: i32,
}

#[tauri::command(rename_all = "camelCase")]
pub async fn add_todo_item(state: State<'_, AppState>, item: crab_storage::TodoItemPo) -> Result<Res<crab_storage::TodoItemPo>, AppError> {
    let mut po = item;
    if po.id.is_empty() { po.id = uuid::Uuid::new_v4().to_string().replace("-", ""); }
    let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
    if po.create_time.is_none() { po.create_time = Some(now.clone()); }
    po.update_time = Some(now);
    state.todo_item_mapper.insert(&po).await?;
    Ok(Res::ok(po))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn update_todo_item(state: State<'_, AppState>, id: String, item: crab_storage::TodoItemPo) -> Result<Res<bool>, AppError> {
    let mut po = item;
    po.id = id;
    po.update_time = Some(chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string());
    state.todo_item_mapper.update(&po).await?;
    Ok(Res::ok(true))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn delete_todo_item(state: State<'_, AppState>, id: String) -> Result<Res<bool>, AppError> {
    state.todo_item_mapper.delete(&id).await?;
    Ok(Res::ok(true))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn get_todo_item_by_id(state: State<'_, AppState>, id: String) -> Result<Res<crab_storage::TodoItemPo>, AppError> {
    let po = state.todo_item_mapper.get_by_id(&id).await?.ok_or_else(|| AppError::NotFound("待办不存在".into()))?;
    Ok(Res::ok(po))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn list_todo_items(state: State<'_, AppState>, agent_id: Option<String>) -> Result<Res<Vec<crab_storage::TodoItemPo>>, AppError> {
    let aid = agent_id.unwrap_or_else(|| "default".into());
    let items = state.todo_item_mapper.select_by_agent_id(&aid).await?;
    Ok(Res::ok(items))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn page_todo_items(state: State<'_, AppState>, agent_id: Option<String>, keyword: Option<String>, page: Option<i32>, size: Option<i32>) -> Result<Res<TodoItemPageVo>, AppError> {
    let aid = agent_id.unwrap_or_else(|| "default".into());
    let page = page.unwrap_or(1);
    let size = size.unwrap_or(20);
    let kw = keyword.unwrap_or_default();

    let offset = ((page - 1) as i64) * (size as i64);
    let limit = size as i64;

    let (records, total) = if kw.is_empty() {
        let all = state.todo_item_mapper.select_by_agent_id(&aid).await?;
        let total = all.len() as i64;
        let records = all.into_iter().skip(offset as usize).take(limit as usize).collect();
        (records, total)
    } else {
        let total = state.todo_item_mapper.count_by_condition(&aid, &kw).await?;
        let records = state.todo_item_mapper.select_page(&aid, &kw, offset, limit).await?;
        (records, total)
    };

    Ok(Res::ok(TodoItemPageVo { records, total, page, size }))
}
