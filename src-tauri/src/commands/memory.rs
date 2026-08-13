//! 记忆管理 Tauri 命令 — 对应 Java 记忆相关 Controller 端点

use std::collections::HashMap;
use tauri::State;
use crate::config::AppState;
use crate::error::{AppError, Res};

/// 查询原始记忆列表
#[tauri::command(rename_all = "camelCase")]
pub async fn list_raw_memories(state: State<'_, AppState>, limit: Option<i64>) -> Result<Res<Vec<crab_storage::RawMemoryPo>>, AppError> {
    let records = state.raw_memory_mapper.select_latest(limit.unwrap_or(50)).await?;
    Ok(Res::ok(records))
}

/// 查询短期记忆列表
#[tauri::command(rename_all = "camelCase")]
pub async fn list_short_term_memories(state: State<'_, AppState>) -> Result<Res<Vec<crab_storage::ShortTermMemoryPo>>, AppError> {
    let records = state.short_term_memory_mapper.select_recent(100).await?;
    Ok(Res::ok(records))
}

/// 回填存量图谱节点的 fts_content（label + description + attributes 拼接），返回回填数量
#[tauri::command(rename_all = "camelCase")]
pub async fn backfill_fts_content(state: State<'_, AppState>) -> Result<Res<i64>, AppError> {
    let count = state.kg_entities_mapper.backfill_fts_content().await?;
    Ok(Res::ok(count as i64))
}

/// 记忆图谱全量数据
#[derive(Debug, serde::Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct MemoryGraphAllVo {
    pub nodes: Vec<serde_json::Value>,
    pub edges: Vec<serde_json::Value>,
    pub root_node_id: Option<String>,
}

/// 获取记忆图谱全量数据（所有节点 + 所有关系，仅渲染必要字段，详情按需查询）
#[tauri::command(rename_all = "camelCase")]
pub async fn get_memory_graph_all(
    state: State<'_, AppState>,
) -> Result<Res<MemoryGraphAllVo>, AppError> {
    // 并行查询轻量实体行与轻量关系行（不含 embedding/attributes/content 等详情字段）
    let entity_filter = crab_storage::KgEntityQueryFilter::default();
    let (entities, relations) = tokio::try_join!(
        state.kg_entities_mapper.select_slim(&entity_filter),
        state.kg_relations_mapper.select_slim(),
    )?;

    // 过滤悬空关系：实体查询会排除已删除/已失效节点，关系未过滤，
    // 两端任一节点不在返回集合中的关系会导致前端图渲染报错
    let entity_ids: std::collections::HashSet<&str> =
        entities.iter().map(|e| e.id.as_str()).collect();
    let relations: Vec<_> = relations
        .into_iter()
        .filter(|r| entity_ids.contains(r.source_id.as_str()) && entity_ids.contains(r.target_id.as_str()))
        .collect();

    // 统计每个节点的子节点数量
    let mut child_count_map: HashMap<String, i64> = HashMap::new();
    for rel in &relations {
        *child_count_map.entry(rel.source_id.clone()).or_insert(0) += 1;
    }

    // 组装节点列表
    let nodes: Vec<serde_json::Value> = entities
        .iter()
        .map(|e| {
            serde_json::json!({
                "id": e.id,
                "name": e.label,
                "type": e.r#type,
                "childCount": child_count_map.get(&e.id).copied().unwrap_or(0),
            })
        })
        .collect();

    // 组装边列表
    let edges: Vec<serde_json::Value> = relations
        .iter()
        .map(|r| {
            serde_json::json!({
                "id": r.id,
                "source": r.source_id,
                "target": r.target_id,
                "relationLabel": r.relation_label,
            })
        })
        .collect();

    // 解析根节点 ID
    let root_node_id = resolve_root_node(&state).await.ok();

    Ok(Res::ok(MemoryGraphAllVo {
        nodes,
        edges,
        root_node_id,
    }))
}

/// 获取记忆图谱节点详情（点击节点时按需查询）
#[tauri::command(rename_all = "camelCase")]
pub async fn get_memory_graph_node_detail(
    state: State<'_, AppState>,
    node_id: String,
) -> Result<Res<serde_json::Value>, AppError> {
    if node_id.is_empty() {
        return Err(AppError::Validation("nodeId不能为空".into()));
    }

    let node_entity = state
        .kg_entities_mapper
        .get_by_id(&node_id)
        .await?
        .ok_or_else(|| AppError::NotFound("图谱节点不存在".into()))?;

    let node_content = state
        .kg_entity_content_mapper
        .get_by_id(&node_id)
        .await?
        .and_then(|c| c.content)
        .unwrap_or_default();

    Ok(Res::ok(serde_json::json!({
        "id": node_entity.id,
        "name": node_entity.label,
        "description": node_entity.description,
        "type": node_entity.r#type,
        "attributes": node_entity.attributes,
        "content": node_content,
        "createTime": node_entity.create_time,
        "updateTime": node_entity.update_time,
    })))
}

/// 解析记忆图谱根节点 ID
///
/// 优先检查 id="0"（根节点），其次 id="7"（当前智能体节点），都不存在则报错
async fn resolve_root_node(state: &AppState) -> Result<String, AppError> {
    // 尝试根节点 "0"
    if state.kg_entities_mapper.get_by_id("0").await?.is_some() {
        return Ok("0".into());
    }
    // 尝试当前智能体节点 "7"
    if state.kg_entities_mapper.get_by_id("7").await?.is_some() {
        return Ok("7".into());
    }
    Err(AppError::NotFound("图谱根节点不存在".into()))
}
