//! 服务器运维模式 Tauri 命令 — 知识图谱查询
//!
//! 对接前端「图谱记忆」弹窗：
//! - `ops_kg_graph`：一次性返回图谱结构（节点 + 关系），支持关键字 FTS 检索
//! - `ops_kg_node_detail`：按 ID 返回节点详情（含 content 全文 + 邻居节点列表）
//!
//! 直接调用 mapper 层，不经 MemoryGraphHandler（后者面向智能体记忆检索，
//! 含向量召回/邻居扩展/字符预算等逻辑，对前端可视化场景过重）。

use serde::Serialize;
use tauri::State;

use crab_storage::{KgEntityContentMapper, KgEntitiesMapper, KgEntityQueryFilter, KgRelationsMapper};

use crate::config::AppState;
use crate::constants::OPS_AGENT_ID;
use crate::error::{AppError, Res};

// ─── 前端返回 VO ─────────────────────────────────────────────

/// 知识图谱节点 VO（PO → VO：解析 attributes JSON、剥离 embedding/fts_content）
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KgNodeVo {
    pub id: String,
    pub label: String,
    pub description: String,
    pub r#type: String,
    /// 解析后的 attributes（后端存 JSON 字符串，失败则返回空对象）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attributes: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub valid_from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub valid_to: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strength: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub access_count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_accessed_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub create_time: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub update_time: Option<String>,
}

/// 知识图谱边 VO
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KgEdgeVo {
    pub id: String,
    pub source: String,
    pub target: String,
    pub label: String,
}

/// 图谱结构（节点 + 关系）
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KgGraphVo {
    pub nodes: Vec<KgNodeVo>,
    pub edges: Vec<KgEdgeVo>,
}

/// 邻居节点（带关系标签与方向）
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KgNeighborVo {
    pub node: KgNodeVo,
    pub relation_label: String,
    /// outgoing: 当前节点为 source；incoming: 当前节点为 target
    pub direction: String,
}

/// 节点详情（节点 + 全文 content + 邻居列表）
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KgNodeDetailVo {
    pub node: KgNodeVo,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    pub neighbors: Vec<KgNeighborVo>,
}

// ─── PO → VO 转换 ────────────────────────────────────────────

fn parse_attributes(raw: &Option<String>) -> Option<serde_json::Value> {
    raw.as_ref()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
}

fn to_node_vo(po: &crab_storage::KgEntityPo) -> KgNodeVo {
    KgNodeVo {
        id: po.id.clone(),
        label: po.label.clone(),
        description: po.description.clone().unwrap_or_default(),
        r#type: po.r#type.clone().unwrap_or_else(|| "unknown".to_string()),
        attributes: parse_attributes(&po.attributes),
        source_ref: po.source_ref.clone(),
        valid_from: po.valid_from.clone(),
        valid_to: po.valid_to.clone(),
        strength: po.strength,
        access_count: po.access_count,
        last_accessed_at: po.last_accessed_at.clone(),
        create_time: po.create_time.clone(),
        update_time: po.update_time.clone(),
    }
}

fn to_edge_vo(po: &crab_storage::KgRelationPo) -> KgEdgeVo {
    KgEdgeVo {
        id: po.id.clone(),
        source: po.source_id.clone(),
        target: po.target_id.clone(),
        label: po.relation_label.clone(),
    }
}

/// 当前时间（UTC "YYYY-MM-DD HH:MM:SS"），用于 KgEntityQueryFilter 的生命周期过滤
fn now_string() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

// ─── Tauri commands ──────────────────────────────────────────

/// 查询知识图谱：
/// - `query` 为空：返回该 agent 下所有未失效、未删除的节点 + 全部关系
/// - `query` 非空：FTS 关键字检索命中节点 + 这些节点之间的关系（子图）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_kg_graph(
    state: State<'_, AppState>,
    query: Option<String>,
) -> Result<Res<KgGraphVo>, AppError> {
    let agent_id = OPS_AGENT_ID;
    let filter = KgEntityQueryFilter::default(); // 默认排除已失效/已删除
    let now = now_string();

    let entities: Vec<crab_storage::KgEntityPo> = match query {
        Some(q) if !q.trim().is_empty() => {
            state
                .kg_entities_mapper
                .search_fts(agent_id, q.trim(), 200, &filter)
                .await?
        }
        _ => {
            state
                .kg_entities_mapper
                .select_by_agent_id(agent_id, &filter)
                .await?
        }
    };

    let node_ids: std::collections::HashSet<String> = entities.iter().map(|e| e.id.clone()).collect();

    // 关系：取全量后过滤到当前节点集合（query 检索时只保留命中节点之间的边）
    let all_relations = state.kg_relations_mapper.select_by_agent_id(agent_id).await?;
    let edges: Vec<KgEdgeVo> = all_relations
        .iter()
        .filter(|r| node_ids.contains(&r.source_id) && node_ids.contains(&r.target_id))
        .map(to_edge_vo)
        .collect();

    // 命中后更新访问次数（fire-and-forget，失败不影响查询）
    let ids: Vec<String> = entities.iter().map(|e| e.id.clone()).collect();
    if !ids.is_empty() {
        let _ = state
            .kg_entities_mapper
            .record_access(agent_id, &ids, &now)
            .await;
    }

    let nodes: Vec<KgNodeVo> = entities.iter().map(to_node_vo).collect();
    Ok(Res::ok(KgGraphVo { nodes, edges }))
}

/// 查询节点详情：返回节点本身 + content 全文 + 邻居节点（带关系标签与方向）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_kg_node_detail(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<KgNodeDetailVo>, AppError> {
    let agent_id = OPS_AGENT_ID;

    let entity = state
        .kg_entities_mapper
        .get_by_id(agent_id, &id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("图谱节点 {} 不存在", id)))?;

    let content = state
        .kg_entity_content_mapper
        .get_by_id(agent_id, &id)
        .await?
        .and_then(|c| c.content);

    let node_vo = to_node_vo(&entity);

    // 邻居：遍历全量关系，找出与当前节点相连的边，再查对端节点
    let all_relations = state.kg_relations_mapper.select_by_agent_id(agent_id).await?;
    let mut edge_dirs: Vec<(String, String, String)> = Vec::new(); // (other_id, relation_label, direction)
    for r in &all_relations {
        if r.source_id == id {
            edge_dirs.push((r.target_id.clone(), r.relation_label.clone(), "outgoing".into()));
        } else if r.target_id == id {
            edge_dirs.push((r.source_id.clone(), r.relation_label.clone(), "incoming".into()));
        }
    }

    let mut neighbors: Vec<KgNeighborVo> = Vec::new();
    for (other_id, label, direction) in &edge_dirs {
        if let Some(other) = state
            .kg_entities_mapper
            .get_by_id(agent_id, other_id)
            .await?
        {
            neighbors.push(KgNeighborVo {
                node: to_node_vo(&other),
                relation_label: label.clone(),
                direction: direction.clone(),
            });
        }
    }

    Ok(Res::ok(KgNodeDetailVo {
        node: node_vo,
        content,
        neighbors,
    }))
}
