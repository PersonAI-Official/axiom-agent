//! 记忆管理 Tauri 命令 — 对应 Java 记忆相关 Controller 端点

use tauri::State;
use crate::config::AppState;
use crate::error::{AppError, Res};

/// 查询原始记忆列表
#[tauri::command(rename_all = "camelCase")]
pub async fn list_raw_memories(state: State<'_, AppState>, agent_id: String, limit: Option<i64>) -> Result<Res<Vec<crab_storage::RawMemoryPo>>, AppError> {
    let records = state.raw_memory_mapper.select_by_agent_id(&agent_id, limit.unwrap_or(50)).await?;
    Ok(Res::ok(records))
}

/// 查询短期记忆列表
#[tauri::command(rename_all = "camelCase")]
pub async fn list_short_term_memories(state: State<'_, AppState>, agent_id: String, _workspace_id: String, _quest_id: String) -> Result<Res<Vec<crab_storage::ShortTermMemoryPo>>, AppError> {
    let records = state.short_term_memory_mapper.select_by_agent_id(&agent_id, 100).await?;
    Ok(Res::ok(records))
}

/// 回填存量图谱节点的 fts_content（label + description + attributes 拼接），返回回填数量
#[tauri::command(rename_all = "camelCase")]
pub async fn backfill_fts_content(state: State<'_, AppState>, agent_id: String) -> Result<Res<i64>, AppError> {
    let count = state.kg_entities_mapper.backfill_fts_content(&agent_id).await?;
    Ok(Res::ok(count as i64))
}
