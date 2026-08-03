use std::sync::Arc;

use crab_chatagent::handler::*;
use crab_chatagent::util::hybrid_rank::{RankCandidate, hybrid_rank};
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
    pub(super) agent_id: String,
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
        let po = KgEntityPo {
            id: id.clone(),
            agent_id: self.agent_id.clone(),
            label: node.name.clone(),
            description,
            r#type: Some(node.r#type.clone()),
            attributes: node.attributes.clone(),
            fts_content: Some(fts_content),
            embedding,
            source_ref: node.source_ref.clone(),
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
                agent_id: self.agent_id.clone(),
                content: Some(content_clone),
                create_time: None,
                update_time: None,
            })
        };
        (po, content_po)
    }

    fn list_child_nodes(&self, parent_id: &str, limit: usize) -> Vec<GraphNodeVo> {
        let _count = block_on_async(self.kg_relations_mapper.count_child_nodes(&self.agent_id, parent_id))
            .unwrap_or(0);
        let relations = block_on_async(
            self.kg_relations_mapper.select_child_nodes(&self.agent_id, parent_id, limit as i64, 0),
        ).unwrap_or_default();
        relations
            .into_iter()
            .filter_map(|r| {
                let entity = block_on_async(
                    self.kg_entities_mapper.get_by_id(&self.agent_id, &r.target_id),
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
                self.kg_relations_mapper.select_parent_relation(&self.agent_id, hit_id),
            )
            .ok()
            .flatten();
            let Some(parent) = parent else { continue };
            let siblings = block_on_async(
                self.kg_relations_mapper.select_child_nodes(
                    &self.agent_id,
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
}

impl MemoryGraphHandler for TauriMemoryGraphHandler {
    fn add_node(&self, node: GraphNodeSaveDto) -> String {
        let (po, content_po) = self.build_new_node_po(&node);
        let id = po.id.clone();
        if let Some(content_po) = content_po {
            let _ = block_on_async(self.kg_entity_content_mapper.insert(&content_po));
        }
        let _ = block_on_async(self.kg_entities_mapper.insert(&po));
        id
    }

    fn update_node(&self, id: &str, dto: GraphNodeUpdateDto) -> bool {
        if is_fixed_node_id(id) {
            tracing::error!("固定骨架节点禁止更新: id={}", id);
            return false;
        }
        let existing = block_on_async(self.kg_entities_mapper.get_by_id(&self.agent_id, id));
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
                agent_id: self.agent_id.clone(),
                content: Some(desc),
                create_time: None,
                update_time: None,
            };
            let _ = block_on_async(self.kg_entity_content_mapper.update(&content_po));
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
        block_on_async(self.kg_entities_mapper.delete(&self.agent_id, id)).is_ok()
            && block_on_async(self.kg_entity_content_mapper.delete(&self.agent_id, id)).is_ok()
    }

    fn logic_delete_node(&self, id: &str) -> bool {
        if is_fixed_node_id(id) {
            tracing::error!("固定骨架节点禁止逻辑删除: id={}", id);
            return false;
        }
        let now = Utc::now().to_rfc3339();
        block_on_async(self.kg_entities_mapper.logic_delete(&self.agent_id, id, &now))
            .unwrap_or(false)
    }

    fn supersede_node(&self, old_id: &str, node: GraphNodeSaveDto) -> std::result::Result<String, String> {
        if is_fixed_node_id(old_id) {
            return Err(format!("固定骨架节点禁止替代: id={}", old_id));
        }
        let old = block_on_async(self.kg_entities_mapper.get_by_id(&self.agent_id, old_id))
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("旧节点不存在: id={}", old_id))?;
        let mut node = node;
        if node.r#type.is_empty() {
            node.r#type = old.r#type.clone().unwrap_or_default();
        }
        let (new_po, content_po) = self.build_new_node_po(&node);
        let new_id = new_po.id.clone();
        let now = Utc::now().to_rfc3339();

        let mut edges = Vec::new();
        let parent = block_on_async(
            self.kg_relations_mapper.select_parent_relation(&self.agent_id, old_id),
        )
        .ok()
        .flatten();
        if let Some(parent) = parent {
            edges.push(KgRelationPo {
                id: uuid::Uuid::new_v4().to_string(),
                agent_id: self.agent_id.clone(),
                source_id: parent.source_id,
                target_id: new_id.clone(),
                relation_label: INCLUDE_RELATION_LABEL.to_string(),
                path: None,
                create_time: None,
            });
        }
        edges.push(KgRelationPo {
            id: uuid::Uuid::new_v4().to_string(),
            agent_id: self.agent_id.clone(),
            source_id: new_id.clone(),
            target_id: old_id.to_string(),
            relation_label: SUPERSEDE_RELATION_LABEL.to_string(),
            path: None,
            create_time: None,
        });

        block_on_async(self.kg_entities_mapper.supersede(
            &self.agent_id,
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
            self.kg_entities_mapper.get_by_id(&self.agent_id, node_id),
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
            self.kg_relations_mapper.select_parent_relation(&self.agent_id, node_id),
        )
        .ok()
        .flatten();
        let Some(parent) = parent else { return Vec::new() };
        let siblings = block_on_async(
            self.kg_relations_mapper.select_child_nodes(
                &self.agent_id,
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
                self.kg_entities_mapper.get_by_id(&self.agent_id, &sibling.target_id),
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
        let entity = block_on_async(self.kg_entities_mapper.get_by_id(&self.agent_id, id)).ok()??;
        if entity.deleted_at.is_some() {
            return None;
        }
        let content = block_on_async(self.kg_entity_content_mapper.get_by_id(&self.agent_id, id))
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
            attributes: entity.attributes,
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
            let fts_entities = block_on_async(
                self.kg_entities_mapper.search_fts(&self.agent_id, q, fetch, &filter),
            )
            .unwrap_or_default();
            let vec_results = match (&query.query_embedding, &self.entities_vec_mapper) {
                (Some(embedding), Some(vec_mapper)) => match block_on_async(
                    vec_mapper.knn_search(&self.agent_id, embedding, fetch),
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
                    },
                );
            }
            let id_prefix = format!("{}:", self.agent_id);
            for r in vec_results {
                let entity_id = r.id.strip_prefix(&id_prefix).unwrap_or(&r.id).to_string();
                if let Some(entry) = candidates.get_mut(&entity_id) {
                    entry.vector_distance = Some(r.distance);
                    continue;
                }
                let entity = block_on_async(
                    self.kg_entities_mapper.get_by_id(&self.agent_id, &entity_id),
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
                        },
                    );
                }
            }

            let mut ranked_ids = hybrid_rank(q, candidates.into_values().collect(), limit as usize);
            if ranked_ids.is_empty() {
                if let Some(parent_id) = &query.parent_id {
                    return self.list_child_nodes(parent_id, query.limit.unwrap_or(20));
                }
                return Vec::new();
            }
            {
                let mapper = self.kg_entities_mapper.clone();
                let agent_id = self.agent_id.clone();
                let hit_ids = ranked_ids.clone();
                tokio::spawn(async move {
                    let now = Utc::now().to_rfc3339();
                    if let Err(e) = mapper.record_access(&agent_id, &hit_ids, &now).await {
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
                self.kg_entities_mapper.select_by_agent_id(&self.agent_id, &filter),
            )
            .unwrap_or_default();
            entities.into_iter().filter_map(|e| self.get_node_by_id(&e.id)).collect()
        }
    }

    fn add_edge(&self, edge: GraphEdgeSaveDto) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        let po = KgRelationPo {
            id: id.clone(),
            agent_id: self.agent_id.clone(),
            source_id: edge.source_id,
            target_id: edge.target_id,
            relation_label: edge.relation_label,
            path: None,
            create_time: None,
        };
        let _ = block_on_async(self.kg_relations_mapper.insert(&po));
        id
    }

    fn delete_edge(&self, id: &str) -> bool {
        block_on_async(self.kg_relations_mapper.delete(id)).is_ok()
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
        workspace_id: r.workspace_id,
        quest_id: r.quest_id,
    }
}

pub(super) struct TauriMemoryOriHandler {
    pub(super) agent_id: String,
    pub(super) workspace_id: String,
    pub(super) quest_id: String,
    pub(super) raw_memory_mapper: Arc<dyn RawMemoryMapper>,
    pub(super) event_record_mapper: Arc<dyn EventRecordMapper>,
}

impl MemoryOriHandler for TauriMemoryOriHandler {
    fn add(&self, request: OriChatRecordSaveDto) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        let po = RawMemoryPo {
            id: id.clone(),
            agent_id: self.agent_id.clone(),
            role: request.role,
            content: Some(request.content),
            agent_type: request.agent_type,
            conversation_id: Some(request.conversation_id),
            input_token: request.input_token.unwrap_or(0),
            cached_input_token: request.cached_input_token.unwrap_or(0),
            output_token: request.output_token.unwrap_or(0),
            is_summary: 0,
            sequence_no: request.sequence_no,
            workspace_id: request.workspace_id.or(Some(self.workspace_id.clone())),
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

    fn get_by_id(&self, _id: &str) -> Option<OriChatRecordVo> {
        None
    }

    fn get_by_ids(&self, ids: &[String]) -> Vec<OriChatRecordVo> {
        let records = block_on_async(self.raw_memory_mapper.select_by_ids(&self.agent_id, ids))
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
                .select_not_summary(&self.agent_id, agent_type, 1000),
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
            agent_id: self.agent_id.clone(),
            event_type: request.event_type,
            agent_type: request.agent_type,
            conversation_id: Some(request.conversation_id),
            agent_phase: request.agent_phase,
            visibility: request.visibility,
            payload: Some(request.payload),
            sequence_no: request.sequence_no,
            workspace_id: request.workspace_id.or(Some(self.workspace_id.clone())),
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
    pub(super) agent_id: String,
    pub(super) quest_id: String,
    pub(super) short_term_memory_mapper: Arc<dyn ShortTermMemoryMapper>,
}

impl MemoryShortHandler for TauriMemoryShortHandler {
    fn get_short_term_memory_list(&self, agent_type: Option<&str>) -> Vec<ShortChatRecordVo> {
        // 按 quest 隔离短期记忆，避免串入其他任务的历史记录；
        // quest_id 为空（如定时任务场景）时回退到按 agent 查询
        let query_result = if self.quest_id.is_empty() {
            block_on_async(self.short_term_memory_mapper.select_by_agent_id(&self.agent_id, 100))
        } else {
            block_on_async(self.short_term_memory_mapper.select_by_agent_id_and_quest_id(
                &self.agent_id,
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
                workspace_id: r.workspace_id,
                quest_id: r.quest_id,
            })
            .collect()
    }

    fn save_instance_memory(&self, dtos: &[ShortChatRecordSaveDto]) {
        for dto in dtos {
            let po = ShortTermMemoryPo {
                id: uuid::Uuid::new_v4().to_string(),
                agent_id: self.agent_id.clone(),
                role: dto.role.clone(),
                content: Some(dto.content.clone()),
                agent_type: dto.agent_type.clone(),
                conversation_id: Some(dto.conversation_id.clone()),
                parent_conversation_id: dto.parent_conversation_id.clone(),
                input_token: dto.input_token.map(|v| v as i32).unwrap_or(0),
                cached_input_token: dto.cached_input_token.map(|v| v as i32).unwrap_or(0),
                output_token: dto.output_token.map(|v| v as i32).unwrap_or(0),
                sequence_no: dto.sequence_no as i32,
                workspace_id: dto.workspace_id.clone(),
                quest_id: dto.quest_id.clone(),
                create_time: Some(dto.create_time.to_rfc3339()),
            };
            let _ = block_on_async(self.short_term_memory_mapper.insert(&po));
        }
    }

    fn delete_sub_agent_memory(&self) {
        let _ = block_on_async(
            self.short_term_memory_mapper.delete_sub_agent_memory(&self.agent_id, "main"),
        );
    }

    fn delete_by_agent_type(&self, agent_type: &str) {
        // 压缩回写前的整批删除必须按 quest 限定范围，否则会误删其他任务的短期记忆
        if self.quest_id.is_empty() {
            let _ = block_on_async(
                self.short_term_memory_mapper.delete_sub_agent_memory(&self.agent_id, agent_type),
            );
        } else {
            let _ = block_on_async(self.short_term_memory_mapper.delete_by_agent_type_and_quest_id(
                &self.agent_id,
                agent_type,
                &self.quest_id,
            ));
        }
    }

    fn replace_short_term_memory(&self, agent_type: &str, dtos: &[ShortChatRecordSaveDto]) -> bool {
        let quest_id = if self.quest_id.is_empty() {
            None
        } else {
            Some(self.quest_id.as_str())
        };
        let pos: Vec<crab_storage::entity::ShortTermMemoryPo> = dtos
            .iter()
            .map(|dto| crab_storage::entity::ShortTermMemoryPo {
                id: uuid::Uuid::new_v4().to_string(),
                agent_id: self.agent_id.clone(),
                role: dto.role.clone(),
                content: Some(dto.content.clone()),
                agent_type: dto.agent_type.clone(),
                conversation_id: Some(dto.conversation_id.clone()),
                parent_conversation_id: dto.parent_conversation_id.clone(),
                input_token: dto.input_token.map(|v| v as i32).unwrap_or(0),
                cached_input_token: dto.cached_input_token.map(|v| v as i32).unwrap_or(0),
                output_token: dto.output_token.map(|v| v as i32).unwrap_or(0),
                sequence_no: dto.sequence_no as i32,
                workspace_id: dto.workspace_id.clone(),
                quest_id: dto.quest_id.clone(),
                create_time: Some(dto.create_time.to_rfc3339()),
            })
            .collect();
        block_on_async(
            self.short_term_memory_mapper
                .replace_by_agent_type(&self.agent_id, quest_id, agent_type, &pos),
        )
        .is_ok()
    }
}
