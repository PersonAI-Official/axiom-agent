//! 技能管理 Tauri 命令
//! 对应 Java: `SkillController`

use serde::Serialize;
use tauri::State;

use crate::config::AppState;
use crate::error::{AppError, Res};

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct SkillPageVo {
    pub records: Vec<crab_storage::SkillPo>,
    pub total: i64,
    pub page: i32,
    pub size: i32,
}

/// 按 ID 查询技能
#[tauri::command(rename_all = "camelCase")]
pub async fn get_skill_by_id(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<crab_storage::SkillPo>, AppError> {
    let po = state.skill_mapper.get_by_id(&id).await?
        .ok_or_else(|| AppError::NotFound("技能不存在".into()))?;
    Ok(Res::ok(po))
}

/// 查询技能列表
#[tauri::command(rename_all = "camelCase")]
pub async fn list_skills(
    state: State<'_, AppState>,
    agent_id: Option<String>,
) -> Result<Res<Vec<crab_storage::SkillPo>>, AppError> {
    let aid = agent_id.unwrap_or_else(|| "default".into());
    let skills = state.skill_mapper.select_by_agent_id(&aid).await?;
    Ok(Res::ok(skills))
}

/// 分页搜索技能
#[tauri::command(rename_all = "camelCase")]
pub async fn page_skills(
    state: State<'_, AppState>,
    agent_id: Option<String>,
    keyword: Option<String>,
    page: Option<i32>,
    size: Option<i32>,
) -> Result<Res<SkillPageVo>, AppError> {
    let aid = agent_id.unwrap_or_else(|| "default".into());
    let page = page.unwrap_or(1);
    let size = size.unwrap_or(20);
    let kw = keyword.unwrap_or_default();

    let offset = ((page - 1) as i64) * (size as i64);
    let limit = size as i64;

    let (records, total) = if kw.is_empty() {
        let all = state.skill_mapper.select_by_agent_id(&aid).await?;
        let total = all.len() as i64;
        let records = all.into_iter().skip(offset as usize).take(limit as usize).collect();
        (records, total)
    } else {
        let total = state.skill_mapper.count_by_condition(&aid, &kw).await?;
        let records = state.skill_mapper.select_page(&aid, &kw, offset, limit).await?;
        (records, total)
    };

    Ok(Res::ok(SkillPageVo { records, total, page, size }))
}
