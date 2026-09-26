use std::sync::Arc;

use crab_chatagent::handler::*;
use crab_chatagent::util::hybrid_rank::{RankCandidate, ScopeBoost, hybrid_rank_scoped};
use crab_chatagent::util::memory_text::{
    adjacent_sibling_ids, apply_char_budget, merge_with_neighbors,
};
use crab_chatagent::util::vector::{cosine_distance, parse_embedding};
use crab_embedding::EmbeddingModel;
use crab_storage::*;
use chrono::Utc;

use super::block_on_async;
use crate::commands::agent_init::ensure_embedder_identity;

const QUERY_RESULT_CHAR_BUDGET: usize = 10000;
const NEIGHBOR_SIBLING_FETCH_LIMIT: i64 = 100;
const SUPERSEDE_RELATION_LABEL: &str = "替代";
const INCLUDE_RELATION_LABEL: &str = "包含";
const FIXED_NODE_IDS: [&str; 5] = ["0", "1", "2", "3", "4"];

fn is_fixed_node_id(id: &str) -> bool {
    FIXED_NODE_IDS.contains(&id)
}

/// 解析逗号分隔的 ID 列表（出处列存储口径），空值返回空列表
fn parse_id_list(value: Option<&str>) -> Vec<String> {
    value
        .map(|s| {
            s.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect()
        })
        .unwrap_or_default()
}

/// 从节点扩展属性 JSON 中提取出处兜底值（graphWrite 等 ReAct 写入路径
/// 未显式给出出处字段时，允许模型在 attributes 里带 serverIds/questIds）
fn scope_from_attributes(attributes: Option<&str>) -> (Option<Vec<String>>, Option<Vec<String>>) {
    let Some(attrs) = attributes else {
        return (None, None);
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(attrs) else {
        return (None, None);
    };
    let extract = |key: &str| -> Option<Vec<String>> {
        value.get(key).and_then(|v| v.as_array()).map(|arr| {
            arr.iter()
                .filter_map(|item| item.as_str())
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.trim().to_string())
                .collect::<Vec<_>>()
        })
    };
    (extract("serverIds"), extract("questIds"))
}

fn build_fts_content(label: &str, description: Option<&str>, attributes: Option<&str>) -> String {
    [Some(label), description, attributes]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

pub(super) fn parse_timestamp_millis(s: Option<&str>) -> i64 {
    let s = match s {
        Some(s) => s,
        None => return 0,
    };
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(s) {
        return dt.timestamp_millis();
    }
    if let Ok(dt) = chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S") {
        return dt.and_utc().timestamp_millis();
    }
    0
}

// ==================== MemoryGraphHandler ====================

pub(super) struct TauriMemoryGraphHandler {
    pub(super) kg_entities_mapper: Arc<dyn KgEntitiesMapper>,
    pub(super) kg_entity_content_mapper: Arc<dyn KgEntityContentMapper>,
    pub(super) kg_relations_mapper: Arc<dyn KgRelationsMapper>,
    pub(super) entities_vec_mapper: Option<Arc<dyn EntitiesVecMapper>>,
    pub(super) app_metadata_mapper: Option<Arc<dyn AppMetadataMapper>>,
    pub(super) embedding_model: Option<Arc<EmbeddingModel>>,
}

impl TauriMemoryGraphHandler {
    fn generate_node_embedding(&self, text: &str) -> Option<String> {
        let model = self.embedding_model.as_ref()?;
        let metadata_mapper = self.app_metadata_mapper.as_ref()?;
        if text.trim().is_empty() {
            return None;
        }
        if let Err(e) = block_on_async(ensure_embedder_identity(metadata_mapper, model)) {
            tracing::error!("embedder 身份校验失败，跳过节点向量写入: {}", e);
            return None;
        }
        match block_on_async(model.embed(text)) {
            Some(v) => Some(format!("{:?}", v)),
            None => {
                tracing::warn!("节点 embedding 生成失败，降级为无向量写入");
                None
            }
        }
    }

    fn entity_visible(entity: &KgEntityPo, as_of: Option<&str>, include_expired: bool) -> bool {
        match as_of {
            Some(t) => {
                entity.valid_from.as_deref().map_or(true, |v| v <= t)
                    && entity.valid_to.as_deref().map_or(true, |v| v > t)
            }
            None => {
                if entity.deleted_at.is_some() {
                    return false;
                }
                if include_expired {
                    return true;
                }
                let now = Utc::now().to_rfc3339();
                entity.valid_to.as_deref().map_or(true, |v| v > now.as_str())
            }
        }
    }

    fn build_new_node_po(&self, node: &GraphNodeSaveDto) -> (KgEntityPo, Option<KgEntityContentPo>) {
        let id = uuid::Uuid::new_v4().to_string();
        let content_clone = node.content.clone();
        let description = node
            .description
            .clone()
            .filter(|d| !d.is_empty())
            .or_else(|| {
                if content_clone.is_empty() {
                    None
                } else {
                    Some(content_clone.clone())
                }
            });
        let fts_content = build_fts_content(
            &node.name,
            description.as_deref(),
            node.attributes.as_deref(),
        );
        let embed_text = match &description {
            Some(d) => format!("{} {}", node.name, d),
            None => node.name.clone(),
        };
        let embedding = self.generate_node_embedding(&embed_text);
        let now = Utc::now().to_rfc3339();
        // 出处优先取 DTO 显式字段，缺失时从 attributes JSON 兜底解析
        let (attr_server_ids, attr_quest_ids) = scope_from_attributes(node.attributes.as_deref());
        let server_ids = node
            .server_ids
            .clone()
            .or(attr_server_ids)
            .filter(|v| !v.is_empty());
        let quest_ids = node
            .quest_ids
            .clone()
            .or(attr_quest_ids)
            .filter(|v| !v.is_empty());
        let po = KgEntityPo {
            id: id.clone(),
            label: node.name.clone(),
            description,
            r#type: Some(node.r#type.clone()),
            attributes: node.attributes.clone(),
            fts_content: Some(fts_content),
            embedding,
            source_ref: node.source_ref.clone(),
            server_ids: server_ids.map(|v| v.join(",")),
            quest_ids: quest_ids.map(|v| v.join(",")),
            valid_from: Some(now),
            valid_to: None,
            deleted_at: None,
            strength: None,
            access_count: None,
            last_accessed_at: None,
            create_time: None,
            update_time: None,
        };
        let content_po = if content_clone.is_empty() {
            None
        } else {
            Some(KgEntityContentPo {
                id: id.clone(),
                content: Some(content_clone),
                create_time: None,
                update_time: None,
            })
        };
        (po, content_po)
    }

    fn list_child_nodes(&self, parent_id: &str, limit: usize) -> Vec<GraphNodeVo> {
        let relations = block_on_async(
            self.kg_relations_mapper.select_child_nodes(parent_id, limit as i64, 0),
        ).unwrap_or_default();
        relations
            .into_iter()
            .filter_map(|r| {
                let entity = block_on_async(
                    self.kg_entities_mapper.get_by_id(&r.target_id),
                )
                .ok()??;
                if !Self::entity_visible(&entity, None, false) {
                    return None;
                }
                self.get_node_by_id(&r.target_id)
            })
            .collect()
    }

    fn expand_with_neighbors(&self, hit_ids: Vec<String>) -> Vec<String> {
        let mut neighbor_ids = Vec::new();
        for hit_id in &hit_ids {
            let parent = block_on_async(
                self.kg_relations_mapper.select_parent_relation(hit_id),
            )
            .ok()
            .flatten();
            let Some(parent) = parent else { continue };
            let siblings = block_on_async(
                self.kg_relations_mapper.select_child_nodes(
                    &parent.source_id,
                    NEIGHBOR_SIBLING_FETCH_LIMIT,
                    0,
                ),
            )
            .unwrap_or_default();
            let sibling_ids: Vec<String> = siblings.into_iter().map(|r| r.target_id).collect();
            neighbor_ids.extend(adjacent_sibling_ids(&sibling_ids, hit_id));
        }
        merge_with_neighbors(&hit_ids, &neighbor_ids)
    }

    /// 节点存在且未被逻辑删除时返回 true
    fn node_live(&self, id: &str) -> bool {
        matches!(
            block_on_async(self.kg_entities_mapper.get_by_id(id)),
            Ok(Some(e)) if e.deleted_at.is_none()
        )
    }

    /// 收集指定节点的子树 ID 集合（含自身），沿出边逐层下钻
    fn collect_subtree_ids(&self, root_id: &str) -> std::collections::HashSet<String> {
        let mut visited = std::collections::HashSet::new();
        let mut queue = vec![root_id.to_string()];
        while let Some(current) = queue.pop() {
            if !visited.insert(current.clone()) {
                continue;
            }
            let children = block_on_async(
                self.kg_relations_mapper.select_child_nodes(
                    &current,
                    NEIGHBOR_SIBLING_FETCH_LIMIT,
                    0,
                ),
            )
            .unwrap_or_default();
            for child in children {
                if !visited.contains(&child.target_id) {
                    queue.push(child.target_id);
                }
            }
        }
        visited
    }
}

impl MemoryGraphHandler for TauriMemoryGraphHandler {
    fn add_node(&self, node: GraphNodeSaveDto) -> String {
        let parent_id = node.parent_id.clone().filter(|p| !p.is_empty());
        if let Some(parent_id) = &parent_id {
            if !self.node_live(parent_id) {
                tracing::error!("图谱节点写入失败：父节点不存在或已删除: parent_id={}", parent_id);
                return String::new();
            }
        }
        let (po, content_po) = self.build_new_node_po(&node);
        let id = po.id.clone();
        // 先写实体再写内容：kg_entity_content 有指向 kg_entities 的外键，
        // 顺序颠倒会触发 FOREIGN KEY constraint failed（rusqlite 默认启用外键）
        if let Err(e) = block_on_async(self.kg_entities_mapper.insert(&po)) {
            tracing::error!("图谱节点写入失败: id={}, 错误: {}", id, e);
            return String::new();
        }
        if let Some(content_po) = content_po {
            if let Err(e) = block_on_async(self.kg_entity_content_mapper.insert(&content_po)) {
                tracing::error!("图谱节点内容写入失败: id={}, 错误: {}", id, e);
            }
        }
        if let Some(parent_id) = parent_id {
            let edge = KgRelationPo {
                id: uuid::Uuid::new_v4().to_string(),
                source_id: parent_id,
                target_id: id.clone(),
                relation_label: INCLUDE_RELATION_LABEL.to_string(),
                path: None,
                create_time: None,
            };
            if let Err(e) = block_on_async(self.kg_relations_mapper.insert(&edge)) {
                tracing::error!("图谱父边写入失败: node_id={}, 错误: {}", id, e);
            }
        }
        id
    }

    fn update_node(&self, id: &str, dto: GraphNodeUpdateDto) -> bool {
        if is_fixed_node_id(id) {
            tracing::error!("固定骨架节点禁止更新: id={}", id);
            return false;
        }
        let existing = block_on_async(self.kg_entities_mapper.get_by_id(id));
        let mut po = match existing {
            Ok(Some(p)) => p,
            _ => return false,
        };
        if let Some(name) = dto.name {
            po.label = name;
        }
        if let Some(desc) = dto.content {
            po.description = Some(desc.clone());
            let content_po = KgEntityContentPo {
                id: id.to_string(),
                content: Some(desc),
                create_time: None,
                update_time: None,
            };
            if let Err(e) = block_on_async(self.kg_entity_content_mapper.update(&content_po)) {
                tracing::error!("图谱节点内容更新失败: id={}, 错误: {}", id, e);
            }
        }
        if let Some(t) = dto.r#type {
            po.r#type = Some(t);
        }
        if let Some(pid) = dto.parent_id {
            po.attributes = Some(format!("{{\"parentId\":\"{}\"}}", pid));
        }
        po.fts_content = Some(build_fts_content(
            &po.label,
            po.description.as_deref(),
            po.attributes.as_deref(),
        ));
        let embed_text = match &po.description {
            Some(d) => format!("{} {}", po.label, d),
            None => po.label.clone(),
        };
        po.embedding = self.generate_node_embedding(&embed_text);
        block_on_async(self.kg_entities_mapper.update(&po)).is_ok()
    }

    fn delete_node(&self, id: &str) -> bool {
        if is_fixed_node_id(id) {
            tracing::error!("固定骨架节点禁止删除: id={}", id);
            return false;
        }
        block_on_async(self.kg_entities_mapper.delete(id)).is_ok()
            && block_on_async(self.kg_entity_content_mapper.delete(id)).is_ok()
    }

    fn logic_delete_node(&self, id: &str) -> bool {
        if is_fixed_node_id(id) {
            tracing::error!("固定骨架节点禁止逻辑删除: id={}", id);
            return false;
        }
        let now = Utc::now().to_rfc3339();
        let deleted = block_on_async(self.kg_entities_mapper.logic_delete(id, &now))
            .unwrap_or(false);
        if !deleted {
            return false;
        }
        // 接续替代链：若被删节点是某个「替代」边的新节点，恢复旧节点的有效期，
        // 避免旧节点永远失效却没有有效替代者
        let edges = block_on_async(
            self.kg_relations_mapper.select_by_node_id(id),
        )
        .unwrap_or_default();
        for edge in edges {
            if edge.source_id != id || edge.relation_label != SUPERSEDE_RELATION_LABEL {
                continue;
            }
            let restored = block_on_async(
                self.kg_entities_mapper.restore_validity(&edge.target_id, &now),
            )
            .unwrap_or(false);
            if restored {
                tracing::info!(
                    "替代链接续：删除节点 {} 后恢复旧节点 {} 的有效期",
                    id,
                    edge.target_id
                );
            }
        }
        true
    }

    fn supersede_node(&self, old_id: &str, node: GraphNodeSaveDto) -> std::result::Result<String, String> {
        if is_fixed_node_id(old_id) {
            return Err(format!("固定骨架节点禁止替代: id={}", old_id));
        }
        let old = block_on_async(self.kg_entities_mapper.get_by_id(old_id))
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("旧节点不存在: id={}", old_id))?;
        let mut node = node;
        if node.r#type.is_empty() {
            node.r#type = old.r#type.clone().unwrap_or_default();
        }
        // 未显式给出新内容时继承旧节点的完整内容，避免替代后原文丢失
        if node.content.is_empty() {
            node.content = block_on_async(
                self.kg_entity_content_mapper.get_by_id(old_id),
            )
            .ok()
            .flatten()
            .and_then(|c| c.content)
            .unwrap_or_default();
        }
        // 出处未显式给出时继承旧节点，保持替代链上的资源归属不变
        if node.server_ids.is_none() {
            node.server_ids = Some(parse_id_list(old.server_ids.as_deref())).filter(|v| !v.is_empty());
        }
        if node.quest_ids.is_none() {
            node.quest_ids = Some(parse_id_list(old.quest_ids.as_deref())).filter(|v| !v.is_empty());
        }
        let (new_po, content_po) = self.build_new_node_po(&node);
        let new_id = new_po.id.clone();
        let now = Utc::now().to_rfc3339();

        let mut edges = Vec::new();
        let parent = block_on_async(
            self.kg_relations_mapper.select_parent_relation(old_id),
        )
        .ok()
        .flatten();
        if let Some(parent) = parent {
            edges.push(KgRelationPo {
                id: uuid::Uuid::new_v4().to_string(),
                source_id: parent.source_id,
                target_id: new_id.clone(),
                relation_label: INCLUDE_RELATION_LABEL.to_string(),
                path: None,
                create_time: None,
            });
        }
        edges.push(KgRelationPo {
            id: uuid::Uuid::new_v4().to_string(),
            source_id: new_id.clone(),
            target_id: old_id.to_string(),
            relation_label: SUPERSEDE_RELATION_LABEL.to_string(),
            path: None,
            create_time: None,
        });

        block_on_async(self.kg_entities_mapper.supersede(
            old_id,
            &now,
            &new_po,
            content_po,
            edges,
        ))
        .map_err(|e| e.to_string())?;
        Ok(new_id)
    }

    fn near_duplicates(&self, node_id: &str, max_distance: f64) -> Vec<GraphNearDuplicateVo> {
        let entity = match block_on_async(
            self.kg_entities_mapper.get_by_id(node_id),
        ) {
            Ok(Some(e)) => e,
            _ => return Vec::new(),
        };
        let base_embedding = entity
            .embedding
            .as_deref()
            .and_then(parse_embedding)
            .unwrap_or_default();
        if base_embedding.is_empty() {
            return Vec::new();
        }
        let parent = block_on_async(
            self.kg_relations_mapper.select_parent_relation(node_id),
        )
        .ok()
        .flatten();
        let Some(parent) = parent else { return Vec::new() };
        let siblings = block_on_async(
            self.kg_relations_mapper.select_child_nodes(
                &parent.source_id,
                NEIGHBOR_SIBLING_FETCH_LIMIT,
                0,
            ),
        )
        .unwrap_or_default();

        let mut result = Vec::new();
        for sibling in siblings {
            if sibling.target_id == node_id {
                continue;
            }
            let other = block_on_async(
                self.kg_entities_mapper.get_by_id(&sibling.target_id),
            );
            let Ok(Some(other)) = other else { continue };
            if !Self::entity_visible(&other, None, false) {
                continue;
            }
            let Some(embedding) = other.embedding.as_deref().and_then(parse_embedding) else {
                continue;
            };
            let Some(distance) = cosine_distance(&base_embedding, &embedding) else {
                continue;
            };
            if distance < max_distance {
                result.push(GraphNearDuplicateVo {
                    id: other.id,
                    name: other.label,
                    distance,
                });
            }
        }
        result
    }

    fn get_node_by_id(&self, id: &str) -> Option<GraphNodeVo> {
        let entity = block_on_async(self.kg_entities_mapper.get_by_id(id)).ok()??;
        if entity.deleted_at.is_some() {
            return None;
        }
        let content = block_on_async(self.kg_entity_content_mapper.get_by_id(id))
            .ok()
            .flatten()
            .and_then(|c| c.content)
            .unwrap_or_default();
        Some(GraphNodeVo {
            id: entity.id,
            name: entity.label,
            content,
            parent_id: entity.attributes.as_deref().and_then(|a| {
                serde_json::from_str::<serde_json::Value>(a)
                    .ok()
                    .and_then(|v| v.get("parentId").and_then(|p| p.as_str()).map(String::from))
            }),
            r#type: entity.r#type.unwrap_or_default(),
            source_ref: entity.source_ref,
            server_ids: parse_id_list(entity.server_ids.as_deref()),
            quest_ids: parse_id_list(entity.quest_ids.as_deref()),
            valid_from: entity.valid_from,
            valid_to: entity.valid_to,
        })
    }

    fn query_nodes(&self, query: &GraphQueryDto) -> Vec<GraphNodeVo> {
        let filter = KgEntityQueryFilter {
            as_of: query.as_of.clone(),
            include_expired: query.include_expired.unwrap_or(false),
        };
        if let Some(q) = &query.query {
            let limit = query.limit.unwrap_or(10) as i64;
            let fetch = limit.saturating_mul(3).max(limit);
            // 传入 parentNodeId 时把检索范围限定在该节点的子树内
            let scope = query
                .parent_id
                .as_deref()
                .map(|pid| self.collect_subtree_ids(pid));
            let fts_entities = match &scope {
                Some(ids) => block_on_async(self.kg_entities_mapper.search_fts_in_scope(
                    q,
                    &ids.iter().cloned().collect::<Vec<_>>(),
                    fetch,
                ))
                .unwrap_or_default(),
                None => block_on_async(
                    self.kg_entities_mapper.search_fts(q, fetch, &filter),
                )
                .unwrap_or_default(),
            };
            let vec_results = match (&query.query_embedding, &self.entities_vec_mapper) {
                (Some(embedding), Some(vec_mapper)) => match block_on_async(
                    vec_mapper.knn_search(embedding, fetch),
                ) {
                    Ok(results) => results,
                    Err(e) => {
                        tracing::warn!("向量召回失败，降级为纯 FTS 检索: {}", e);
                        Vec::new()
                    }
                },
                _ => Vec::new(),
            };

            let mut candidates: std::collections::HashMap<String, RankCandidate> =
                std::collections::HashMap::new();
            for e in fts_entities {
                // search_fts_in_scope 不支持 as_of 过滤，子树检索时在此补齐可见性判断
                if scope.is_some()
                    && !Self::entity_visible(
                        &e,
                        filter.as_of.as_deref(),
                        filter.include_expired,
                    )
                {
                    continue;
                }
                let text = e.fts_content.clone().unwrap_or_else(|| {
                    build_fts_content(&e.label, e.description.as_deref(), e.attributes.as_deref())
                });
                candidates.insert(
                    e.id.clone(),
                    RankCandidate {
                        id: e.id,
                        text,
                        vector_distance: None,
                        timestamp: parse_timestamp_millis(e.create_time.as_deref()),
                        strength: e.strength,
                        server_ids: parse_id_list(e.server_ids.as_deref()),
                        quest_ids: parse_id_list(e.quest_ids.as_deref()),
                    },
                );
            }
            for r in vec_results {
                let entity_id = r.id.clone();
                if let Some(ids) = &scope {
                    if !ids.contains(&entity_id) {
                        continue;
                    }
                }
                if let Some(entry) = candidates.get_mut(&entity_id) {
                    entry.vector_distance = Some(r.distance);
                    continue;
                }
                let entity = block_on_async(
                    self.kg_entities_mapper.get_by_id(&entity_id),
                );
                if let Ok(Some(e)) = entity {
                    if !Self::entity_visible(
                        &e,
                        filter.as_of.as_deref(),
                        filter.include_expired,
                    ) {
                        continue;
                    }
                    let text = e.fts_content.clone().unwrap_or_else(|| {
                        build_fts_content(
                            &e.label,
                            e.description.as_deref(),
                            e.attributes.as_deref(),
                        )
                    });
                    candidates.insert(
                        entity_id.clone(),
                        RankCandidate {
                            id: entity_id,
                            text,
                            vector_distance: Some(r.distance),
                            timestamp: parse_timestamp_millis(e.create_time.as_deref()),
                            strength: e.strength,
                            server_ids: parse_id_list(e.server_ids.as_deref()),
                            quest_ids: parse_id_list(e.quest_ids.as_deref()),
                        },
                    );
                }
            }

            // 按当前会话绑定的资源加权：同资源优先、跨资源降权不丢弃
            let scope_server_ids = query.server_ids.clone().unwrap_or_default();
            let scope = ScopeBoost {
                server_ids: &scope_server_ids,
                quest_id: "",
            };
            let mut ranked_ids = hybrid_rank_scoped(
                q,
                candidates.into_values().collect(),
                limit as usize,
                Some(&scope),
            );
            if ranked_ids.is_empty() {
                if let Some(parent_id) = &query.parent_id {
                    return self.list_child_nodes(parent_id, query.limit.unwrap_or(20));
                }
                return Vec::new();
            }
            {
                let mapper = self.kg_entities_mapper.clone();
                let hit_ids = ranked_ids.clone();
                tokio::spawn(async move {
                    let now = Utc::now().to_rfc3339();
                    if let Err(e) = mapper.record_access(&hit_ids, &now).await {
                        tracing::warn!("检索命中强化失败: {}", e);
                    }
                });
            }
            if query.expand_neighbors.unwrap_or(false) {
                ranked_ids = self.expand_with_neighbors(ranked_ids);
            }
            let mut nodes: Vec<GraphNodeVo> = ranked_ids
                .iter()
                .filter_map(|id| self.get_node_by_id(id))
                .collect();
            apply_char_budget(&mut nodes, QUERY_RESULT_CHAR_BUDGET);
            nodes
        } else if let Some(parent_id) = &query.parent_id {
            self.list_child_nodes(parent_id, query.limit.unwrap_or(20))
        } else {
            let entities = block_on_async(
                self.kg_entities_mapper.select_all(&filter),
            )
            .unwrap_or_default();
            entities.into_iter().filter_map(|e| self.get_node_by_id(&e.id)).collect()
        }
    }

    fn add_edge(&self, edge: GraphEdgeSaveDto) -> String {
        // kg_relations 表无外键约束，写入前必须校验两端节点，防止产生孤儿边
        for node_id in [&edge.source_id, &edge.target_id] {
            if !self.node_live(node_id) {
                tracing::error!("图谱边写入失败：节点不存在或已删除: id={}", node_id);
                return String::new();
            }
        }
        let id = uuid::Uuid::new_v4().to_string();
        let po = KgRelationPo {
            id: id.clone(),
            source_id: edge.source_id,
            target_id: edge.target_id,
            relation_label: edge.relation_label,
            path: None,
            create_time: None,
        };
        if let Err(e) = block_on_async(self.kg_relations_mapper.insert(&po)) {
            tracing::error!("图谱边写入失败: id={}, 错误: {}", id, e);
            return String::new();
        }
        id
    }

    fn delete_edge(&self, id: &str) -> bool {
        block_on_async(self.kg_relations_mapper.delete(id)).is_ok()
    }

    fn get_node_edges(&self, node_id: &str) -> Vec<GraphEdgeVo> {
        block_on_async(self.kg_relations_mapper.select_by_node_id(node_id))
            .unwrap_or_default()
            .into_iter()
            .map(|r| GraphEdgeVo {
                id: r.id,
                source_id: r.source_id,
                target_id: r.target_id,
                relation_label: r.relation_label,
            })
            .collect()
    }

    fn query_edges(&self, relation_label: &str, limit: Option<usize>) -> Vec<GraphEdgeVo> {
        block_on_async(self.kg_relations_mapper.select_by_relation_label(
            relation_label,
            limit.unwrap_or(50) as i64,
        ))
        .unwrap_or_default()
        .into_iter()
        .map(|r| GraphEdgeVo {
            id: r.id,
            source_id: r.source_id,
            target_id: r.target_id,
            relation_label: r.relation_label,
        })
        .collect()
    }
}

// ==================== MemoryOriHandler ====================

/// 将原始记忆 PO 转为 VO，content 解析为人类可读格式
fn raw_po_to_vo(r: RawMemoryPo) -> OriChatRecordVo {
    let readable_content = match r.role.as_str() {
        "user" => {
            if let Some(content) = &r.content {
                if let Ok(json_val) = serde_json::from_str::<serde_json::Value>(content) {
                    if let Some(question) = json_val["question"].as_str() {
                        if json_val.get("uploadFileList").and_then(|arr| arr.as_array()).map(|arr| !arr.is_empty()).unwrap_or(false) {
                            format!("用户提问：{}（含上传文件）", question)
                        } else {
                            format!("用户提问：{}", question)
                        }
                    } else {
                        format!("用户提问：{}", content)
                    }
                } else {
                    format!("用户提问：{}", content)
                }
            } else {
                "用户提问".to_string()
            }
        }
        "tool" => {
            if let Some(content) = &r.content {
                if let Ok(json_val) = serde_json::from_str::<serde_json::Value>(content) {
                    let tool_name = json_val["toolName"].as_str().unwrap_or("未知工具");
                    let result = json_val["result"].as_str().unwrap_or(content);
                    format!("执行工具：{}\n执行结果：{}", tool_name, result)
                } else {
                    format!("执行工具：{}", content)
                }
            } else {
                "执行工具".to_string()
            }
        }
        "assistant" => {
            if let Some(content) = &r.content {
                if let Ok(json_val) = serde_json::from_str::<serde_json::Value>(content) {
                    if let Some(assistant_content) = json_val["content"].as_str() {
                        format!("最终回答：{}", assistant_content)
                    } else {
                        format!("最终回答：{}", content)
                    }
                } else {
                    format!("最终回答：{}", content)
                }
            } else {
                "最终回答".to_string()
            }
        }
        _ => r.content.clone().unwrap_or_default(),
    };

    OriChatRecordVo {
        id: r.id,
        role: r.role,
        content: readable_content,
        agent_type: r.agent_type,
        conversation_id: r.conversation_id.unwrap_or_default(),
        is_summary: r.is_summary != 0,
        upload_file_list: Vec::new(),
        input_token: Some(r.input_token as i64),
        output_token: Some(r.output_token as i64),
        cached_input_token: Some(r.cached_input_token as i64),
        create_time: r
            .create_time
            .as_deref()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.with_timezone(&Utc))
            .unwrap_or_else(Utc::now),
        sequence_no: r.sequence_no as i64,
        workspace_id: None,
        quest_id: r.quest_id,
    }
}

pub(super) struct TauriMemoryOriHandler {
    pub(super) quest_id: String,
    pub(super) raw_memory_mapper: Arc<dyn RawMemoryMapper>,
    pub(super) event_record_mapper: Arc<dyn EventRecordMapper>,
}

impl MemoryOriHandler for TauriMemoryOriHandler {
    fn add(&self, request: OriChatRecordSaveDto) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        let po = RawMemoryPo {
            id: id.clone(),
            upload_file_content: None,
            role: request.role,
            content: Some(request.content),
            agent_type: request.agent_type,
            conversation_id: Some(request.conversation_id),
            input_token: request.input_token.unwrap_or(0),
            cached_input_token: request.cached_input_token.unwrap_or(0),
            output_token: request.output_token.unwrap_or(0),
            is_summary: 0,
            sequence_no: request.sequence_no,
            quest_id: request.quest_id.or(Some(self.quest_id.clone())),
            create_time: Some(request.create_time.to_rfc3339()),
        };
        let _ = block_on_async(self.raw_memory_mapper.insert(&po));
        id
    }

    fn add_batch(&self, requests: Vec<OriChatRecordSaveDto>) -> bool {
        for req in requests {
            self.add(req);
        }
        true
    }

    fn get_by_id(&self, id: &str) -> Option<OriChatRecordVo> {
        let records = block_on_async(
            self.raw_memory_mapper
                .select_by_ids(&[id.to_string()]),
        )
        .unwrap_or_default();
        records.into_iter().next().map(raw_po_to_vo)
    }

    fn get_by_ids(&self, ids: &[String]) -> Vec<OriChatRecordVo> {
        let records = block_on_async(self.raw_memory_mapper.select_by_ids(ids))
            .unwrap_or_default();
        records.into_iter().map(raw_po_to_vo).collect()
    }

    fn get_by_conversation_id(&self, agent_type: &str, conversation_id: &str) -> Vec<OriChatRecordVo> {
        let records = block_on_async(
            self.raw_memory_mapper
                .select_by_conversation_id(conversation_id, agent_type),
        )
        .unwrap_or_default();
        records.into_iter().map(raw_po_to_vo).collect()
    }

    fn get_not_summary_records(&self, agent_type: &str) -> Vec<OriChatRecordVo> {
        let records = block_on_async(
            self.raw_memory_mapper
                .select_not_summary(agent_type, 1000),
        )
        .unwrap_or_default();
        records.into_iter().map(raw_po_to_vo).collect()
    }

    fn update_summary_status(&self, ids: &[String]) {
        for id in ids {
            let _ = block_on_async(self.raw_memory_mapper.update_summary_status(id, 1));
        }
    }

    fn add_event(&self, request: EventRecordSaveDto) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        let po = EventRecordPo {
            id: id.clone(),
            event_type: request.event_type,
            agent_type: request.agent_type,
            conversation_id: Some(request.conversation_id),
            agent_phase: request.agent_phase,
            visibility: request.visibility,
            payload: Some(request.payload),
            sequence_no: request.sequence_no,
            quest_id: request.quest_id.or(Some(self.quest_id.clone())),
            create_time: Some(request.create_time.to_rfc3339()),
        };
        let _ = block_on_async(self.event_record_mapper.insert(&po));
        id
    }

    fn add_events(&self, requests: Vec<EventRecordSaveDto>) -> bool {
        for req in requests {
            self.add_event(req);
        }
        true
    }
}

// ==================== MemoryShortHandler ====================

pub(super) struct TauriMemoryShortHandler {
    pub(super) quest_id: String,
    pub(super) short_term_memory_mapper: Arc<dyn ShortTermMemoryMapper>,
}

impl MemoryShortHandler for TauriMemoryShortHandler {
    fn get_short_term_memory_list(&self, agent_type: Option<&str>) -> Vec<ShortChatRecordVo> {
        // 按 quest 隔离短期记忆，避免串入其他任务的历史记录；
        // quest_id 为空（如定时任务场景）时回退到全量最近记录
        let query_result = if self.quest_id.is_empty() {
            block_on_async(self.short_term_memory_mapper.select_recent(100))
        } else {
            block_on_async(self.short_term_memory_mapper.select_by_quest_id(
                &self.quest_id,
                100,
            ))
        };
        let mut records = query_result.unwrap_or_default();
        records.reverse();
        records.into_iter()
            .filter(|r| agent_type.map_or(true, |at| r.agent_type == at))
            .map(|r| ShortChatRecordVo {
                id: r.id,
                role: r.role,
                content: r.content.unwrap_or_default(),
                agent_type: r.agent_type,
                conversation_id: r.conversation_id.unwrap_or_default(),
                input_token: Some(r.input_token as i64),
                output_token: Some(r.output_token as i64),
                cached_input_token: Some(r.cached_input_token as i64),
                upload_file_bo_list: Vec::new(),
                create_time: r.create_time
                    .as_deref()
                    .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                    .map(|dt| dt.with_timezone(&Utc))
                    .unwrap_or_else(Utc::now),
                sequence_no: r.sequence_no as i64,
                workspace_id: None,
                quest_id: r.quest_id,
            })
            .collect()
    }

    fn save_instance_memory(&self, dtos: &[ShortChatRecordSaveDto]) {
        for dto in dtos {
            let po = ShortTermMemoryPo {
                id: uuid::Uuid::new_v4().to_string(),
                upload_file_content: None,
                role: dto.role.clone(),
                content: Some(dto.content.clone()),
                agent_type: dto.agent_type.clone(),
                conversation_id: Some(dto.conversation_id.clone()),
                parent_conversation_id: dto.parent_conversation_id.clone(),
                input_token: dto.input_token.map(|v| v as i32).unwrap_or(0),
                cached_input_token: dto.cached_input_token.map(|v| v as i32).unwrap_or(0),
                output_token: dto.output_token.map(|v| v as i32).unwrap_or(0),
                answer_score: None,
                sequence_no: dto.sequence_no as i32,
                quest_id: dto.quest_id.clone(),
                create_time: Some(dto.create_time.to_rfc3339()),
            };
            let _ = block_on_async(self.short_term_memory_mapper.insert(&po));
        }
    }

    fn delete_sub_agent_memory(&self) {
        let _ = block_on_async(
            self.short_term_memory_mapper.delete_sub_agent_memory("main"),
        );
    }

    fn delete_by_agent_type(&self, agent_type: &str) {
        // 压缩回写前的整批删除必须按 quest 限定范围，否则会误删其他任务的短期记忆
        if self.quest_id.is_empty() {
            let _ = block_on_async(
                self.short_term_memory_mapper.delete_sub_agent_memory(agent_type),
            );
        } else {
            let _ = block_on_async(self.short_term_memory_mapper.delete_by_agent_type_and_quest_id(
                agent_type,
                &self.quest_id,
            ));
        }
    }

    fn delete_by_conversation_ids(&self, _agent_type: &str, conversation_ids: &[String]) {
        // D7：压缩回写前只删除本次读到的会话，压缩期间并发写入的新会话记录不受影响
        for conversation_id in conversation_ids {
            let _ = block_on_async(
                self.short_term_memory_mapper
                    .delete_by_conversation_id(conversation_id),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crab_storage::{KgEntitiesMapperImpl, KgEntityContentMapperImpl, KgRelationsMapperImpl};

    async fn test_handler() -> TauriMemoryGraphHandler {
        let resource_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../resources")
            .canonicalize()
            .unwrap();
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.initialize(resource_root, crate::run_migrations).await.unwrap();
        TauriMemoryGraphHandler {
            kg_entities_mapper: Arc::new(KgEntitiesMapperImpl::new(db.clone())),
            kg_entity_content_mapper: Arc::new(KgEntityContentMapperImpl::new(db.clone())),
            kg_relations_mapper: Arc::new(KgRelationsMapperImpl::new(db)),
            entities_vec_mapper: None,
            app_metadata_mapper: None,
            embedding_model: None,
        }
    }

    fn save_dto(name: &str, content: &str) -> GraphNodeSaveDto {
        GraphNodeSaveDto {
            name: name.to_string(),
            content: content.to_string(),
            description: None,
            attributes: None,
            parent_id: None,
            r#type: "FactMemory".to_string(),
            source_ref: None,
            server_ids: None,
            quest_ids: None,
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn add_edge_rejects_missing_nodes() {
        let h = test_handler().await;
        let edge = GraphEdgeSaveDto {
            source_id: "ghost-1".to_string(),
            target_id: "ghost-2".to_string(),
            relation_label: "依赖于".to_string(),
        };
        assert!(h.add_edge(edge).is_empty(), "不存在的节点不允许建边");

        let n1 = h.add_node(save_dto("节点甲", "内容甲"));
        let n2 = h.add_node(save_dto("节点乙", "内容乙"));
        let edge = GraphEdgeSaveDto {
            source_id: n1.clone(),
            target_id: n2.clone(),
            relation_label: "依赖于".to_string(),
        };
        assert!(!h.add_edge(edge).is_empty(), "真实节点应允许建边");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn add_node_creates_parent_edge() {
        let h = test_handler().await;
        let parent = h.add_node(save_dto("父节点", "父内容"));
        let mut child_dto = save_dto("子节点", "子内容");
        child_dto.parent_id = Some(parent.clone());
        let child = h.add_node(child_dto);
        assert!(!child.is_empty());

        let edges = h.get_node_edges(&child);
        assert!(edges.iter().any(|e| e.source_id == parent
            && e.target_id == child
            && e.relation_label == INCLUDE_RELATION_LABEL));

        let mut orphan_dto = save_dto("孤儿", "内容");
        orphan_dto.parent_id = Some("ghost".to_string());
        assert!(h.add_node(orphan_dto).is_empty(), "父节点不存在应拒绝写入");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn query_nodes_respects_parent_scope() {
        let h = test_handler().await;
        let root = h.add_node(save_dto("饮食偏好", "根"));
        let mut child_dto = save_dto("喜欢吃西红柿", "子树内命中");
        child_dto.parent_id = Some(root.clone());
        let in_tree = h.add_node(child_dto);
        let outside = h.add_node(save_dto("西红柿炒鸡蛋做法", "子树外节点"));

        let dto = GraphQueryDto {
            parent_id: Some(root.clone()),
            query: Some("西红柿".to_string()),
            query_embedding: None,
            limit: None,
            expand_neighbors: None,
            include_expired: None,
            as_of: None,
            server_ids: None,
        };
        let results = h.query_nodes(&dto);
        let ids: Vec<&str> = results.iter().map(|n| n.id.as_str()).collect();
        assert!(ids.contains(&in_tree.as_str()), "子树内节点应命中: {:?}", ids);
        assert!(!ids.contains(&outside.as_str()), "子树外节点应被过滤: {:?}", ids);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn supersede_inherits_old_content_and_marks_expired() {
        let h = test_handler().await;
        let old_id = h.add_node(save_dto("用户偏好", "用户最喜欢的语言是 Rust"));
        let new_id = h
            .supersede_node(&old_id, save_dto("用户偏好", ""))
            .expect("替代应成功");

        let new_node = h.get_node_by_id(&new_id).expect("新节点应存在");
        assert_eq!(new_node.content, "用户最喜欢的语言是 Rust", "未传内容时应继承旧节点内容");

        let old_node = h.get_node_by_id(&old_id).expect("旧节点应保留");
        assert!(old_node.valid_to.is_some(), "旧节点应标记失效时间");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn logic_delete_restores_superseded_old_node() {
        let h = test_handler().await;
        let old_id = h.add_node(save_dto("用户偏好", "旧事实"));
        let new_id = h.supersede_node(&old_id, save_dto("用户偏好", "新事实")).unwrap();
        assert!(h.get_node_by_id(&old_id).unwrap().valid_to.is_some());

        assert!(h.logic_delete_node(&new_id), "新节点应可删除");
        let old_node = h.get_node_by_id(&old_id).expect("旧节点应保留");
        assert!(old_node.valid_to.is_none(), "替代者被删后旧节点应恢复有效期");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn scoped_query_ranks_same_server_first() {
        let h = test_handler().await;
        // 两个节点文本同质（都含"内存告警"），分别属于本机与其它主机；
        // 修复前：纯相关性排序，跨机摘要可能排在本机之前（跨机串台）
        let mut same_dto = save_dto("本机内存告警", "内存告警排查结论 86%");
        same_dto.server_ids = Some(vec!["srv-a".to_string()]);
        let mut other_dto = save_dto("别机内存告警", "内存告警排查结论 95%");
        other_dto.server_ids = Some(vec!["srv-b".to_string()]);
        h.add_node(same_dto);
        h.add_node(other_dto);

        let dto = GraphQueryDto {
            parent_id: None,
            query: Some("内存告警".to_string()),
            query_embedding: None,
            limit: None,
            expand_neighbors: None,
            include_expired: None,
            as_of: None,
            server_ids: Some(vec!["srv-a".to_string()]),
        };
        let results = h.query_nodes(&dto);
        let ids: Vec<&str> = results.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(ids.len(), 2, "两个节点都应命中: {:?}", ids);

        // 出处应透出到 VO
        let same = results.iter().find(|n| n.server_ids.contains(&"srv-a".to_string())).unwrap();
        let other = results.iter().find(|n| n.server_ids.contains(&"srv-b".to_string())).unwrap();
        assert!(same.quest_ids.is_empty());

        // 同资源命中应排在跨资源之前（降权不丢弃）
        let same_idx = ids.iter().position(|i| *i == same.id).unwrap();
        let other_idx = ids.iter().position(|i| *i == other.id).unwrap();
        assert!(same_idx < other_idx, "同资源节点应排在跨资源节点之前: {:?}", ids);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn add_node_persists_scope_and_roundtrips() {
        let h = test_handler().await;
        let mut dto = save_dto("主机相关记忆", "journal 日志超 1GB");
        dto.server_ids = Some(vec!["srv-a".to_string(), "srv-b".to_string()]);
        dto.quest_ids = Some(vec!["q-1".to_string()]);
        let id = h.add_node(dto);
        assert!(!id.is_empty());

        let node = h.get_node_by_id(&id).unwrap();
        assert_eq!(node.server_ids, vec!["srv-a".to_string(), "srv-b".to_string()]);
        assert_eq!(node.quest_ids, vec!["q-1".to_string()]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn add_node_parses_scope_from_attributes_json() {
        let h = test_handler().await;
        // graphWrite 等 ReAct 路径未显式给出出处字段时，从 attributes JSON 兜底解析
        let mut dto = save_dto("主机相关经验", "排障经验");
        dto.attributes = Some(r#"{"serverIds":["srv-x"],"note":"备注"}"#.to_string());
        let id = h.add_node(dto);
        let node = h.get_node_by_id(&id).unwrap();
        assert_eq!(node.server_ids, vec!["srv-x".to_string()]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn query_edges_by_relation_label() {
        let h = test_handler().await;
        let n1 = h.add_node(save_dto("节点甲", "内容甲"));
        let n2 = h.add_node(save_dto("节点乙", "内容乙"));
        let n3 = h.add_node(save_dto("节点丙", "内容丙"));
        h.add_edge(GraphEdgeSaveDto {
            source_id: n1.clone(),
            target_id: n2.clone(),
            relation_label: "依赖于".to_string(),
        });
        h.add_edge(GraphEdgeSaveDto {
            source_id: n2.clone(),
            target_id: n3.clone(),
            relation_label: "包含".to_string(),
        });

        let edges = h.query_edges("依赖于", None);
        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0].source_id, n1);
        assert_eq!(edges[0].target_id, n2);

        let node_edges = h.get_node_edges(&n2);
        assert_eq!(node_edges.len(), 2, "节点乙应有一出一入两条边");
    }
}
