//! 技能管理 Tauri 命令

use serde::Serialize;
use tauri::State;
use crate::config::AppState;
use crate::error::{AppError, Res};
use crate::constants::OPS_AGENT_ID;

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct SkillPageVo {
    pub records: Vec<SkillListItem>,
    pub total: i64,
    pub page: i32,
    pub size: i32,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct SkillListItem {
    pub id: String,
    pub name: String,
    pub description: String,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct SkillDetailVo {
    pub id: String,
    pub name: String,
    pub description: String,
    pub content: String,
    pub resources: Vec<String>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateSkillRequest {
    pub name: String,
    pub description: Option<String>,
    pub content: Option<String>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSkillRequest {
    pub id: String,
    pub name: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSkillContentRequest {
    pub id: String,
    pub content: String,
}

fn po_to_list_item(po: &crab_storage::SkillPo) -> SkillListItem {
    SkillListItem {
        id: po.id.clone(),
        name: po.name.clone(),
        description: po.description.clone().unwrap_or_default(),
        create_time: po.create_time.clone(),
        update_time: po.update_time.clone(),
    }
}

#[tauri::command(rename_all = "camelCase")]
pub async fn page_skills(
    state: State<'_, AppState>,
    keyword: Option<String>,
    page: Option<i32>,
    size: Option<i32>,
) -> Result<Res<SkillPageVo>, AppError> {
    let agent_id = OPS_AGENT_ID;
    let kw = keyword.unwrap_or_default();
    let page = page.unwrap_or(1).max(1);
    let size = size.unwrap_or(20).clamp(1, 100).min(100);
    let offset = (page as i64 - 1) * size as i64;

    let total = state
        .skill_mapper
        .count_by_condition(agent_id, &kw)
        .await?;
    let records = state
        .skill_mapper
        .select_page(agent_id, &kw, offset, size as i64)
        .await?;

    Ok(Res::ok(SkillPageVo {
        records: records.iter().map(po_to_list_item).collect(),
        total,
        page,
        size,
    }))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn list_skills(state: State<'_, AppState>) -> Result<Res<Vec<SkillListItem>>, AppError> {
    let agent_id = OPS_AGENT_ID;
    let skills = state.skill_mapper.select_by_agent_id(agent_id).await?;
    Ok(Res::ok(
        skills.iter().map(po_to_list_item).collect(),
    ))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn get_skill_by_id(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<SkillDetailVo>, AppError> {
    let po = state
        .skill_mapper
        .get_by_id(&id)
        .await?
        .ok_or_else(|| AppError::NotFound("技能不存在".into()))?;
    let resources = state
        .skill_resource_mapper
        .select_by_skill_id(&id)
        .await?;
    Ok(Res::ok(SkillDetailVo {
        id: po.id,
        name: po.name,
        description: po.description.unwrap_or_default(),
        content: po.content.unwrap_or_default(),
        resources: resources.into_iter().map(|r| r.name).collect(),
        create_time: po.create_time,
        update_time: po.update_time,
    }))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn create_skill(
    state: State<'_, AppState>,
    req: CreateSkillRequest,
) -> Result<Res<String>, AppError> {
    let id = uuid::Uuid::new_v4().to_string();
    let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let po = crab_storage::SkillPo {
        id: id.clone(),
        agent_id: OPS_AGENT_ID.to_string(),
        name: req.name,
        description: req.description,
        content: req.content,
        create_time: Some(now.clone()),
        update_time: Some(now),
    };
    state.skill_mapper.insert(&po).await?;
    Ok(Res::ok(id))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn update_skill(
    state: State<'_, AppState>,
    req: UpdateSkillRequest,
) -> Result<Res<()>, AppError> {
    let existing = state
        .skill_mapper
        .get_by_id(&req.id)
        .await?
        .ok_or_else(|| AppError::NotFound("技能不存在".into()))?;
    let po = crab_storage::SkillPo {
        name: req.name.unwrap_or(existing.name),
        description: req.description.map(Some).unwrap_or(existing.description),
        update_time: Some(chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()),
        ..existing
    };
    state.skill_mapper.update(&po).await?;
    Ok(Res::<()>::ok_empty())
}

#[tauri::command(rename_all = "camelCase")]
pub async fn update_skill_content(
    state: State<'_, AppState>,
    req: UpdateSkillContentRequest,
) -> Result<Res<()>, AppError> {
    let existing = state
        .skill_mapper
        .get_by_id(&req.id)
        .await?
        .ok_or_else(|| AppError::NotFound("技能不存在".into()))?;
    let po = crab_storage::SkillPo {
        content: Some(req.content),
        update_time: Some(chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()),
        ..existing
    };
    state.skill_mapper.update(&po).await?;
    Ok(Res::<()>::ok_empty())
}

#[tauri::command(rename_all = "camelCase")]
pub async fn delete_skill(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<()>, AppError> {
    state.skill_resource_mapper.delete_by_skill_id(&id).await?;
    state.skill_mapper.delete(&id).await?;
    Ok(Res::<()>::ok_empty())
}
