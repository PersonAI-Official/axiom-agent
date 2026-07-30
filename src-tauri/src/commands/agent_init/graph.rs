//! 图谱初始化：创建固定节点 + 关系边 + embedding 向量生成

use crab_embedding::EmbeddingModel;
use crab_storage::*;

use super::AgentInitContext;

/// 图谱初始化：创建 5 个固定节点 + 4 条"包含"关系边，并为节点生成 embedding 向量
///
/// 对应 Java: `GraphInit.initializeGraph()`
pub async fn initialize_graph(
    ctx: &AgentInitContext,
    now: &str,
    embedding_model: Option<&EmbeddingModel>,
) {
    let agent_id = &ctx.agent_id;

    let root_exists = ctx
        .kg_entities_mapper
        .get_by_id(agent_id, "0")
        .await
        .ok()
        .flatten()
        .is_some();

    if root_exists {
        backfill_missing_fixed_nodes(ctx, now, embedding_model).await;
        return;
    }

    tracing::info!("[init] 未检测到图谱根节点，开始执行图谱初始化 agent_id={}", agent_id);

    let fixed_nodes: Vec<(&str, &str, &str, &str, Option<String>)> = vec![
        ("0", "长期记忆", "LongTermMemory", "长期记忆根节点", load_graph_node_content(ctx, "long-term-memory")),
        ("1", "对话记录", "DialogueRecord", "对话记录固定节点", load_graph_node_content(ctx, "dialogue-record")),
        ("2", "用户画像", "UserProfile", "用户画像固定节点", load_graph_node_content(ctx, "user-profile")),
        ("3", "事实记忆", "FactMemory", "事实记忆固定节点（本体论构建）", load_graph_node_content(ctx, "ontology")),
        ("4", "经验库", "ExperienceMemory", "经验库固定节点（解决方案模式与可复用处理经验）", None),
    ];

    let embedding_model = checked_embedding_model(ctx, embedding_model).await;
    let embeddings = super::embedding::generate_fixed_node_embeddings(&fixed_nodes, embedding_model).await;

    for (i, (id, label, node_type, desc, content)) in fixed_nodes.iter().enumerate() {
        let embedding_str = embeddings.get(i).and_then(|e| e.as_ref()).map(|v| format!("{:?}", v));
        let po = KgEntityPo {
            id: id.to_string(),
            agent_id: agent_id.to_string(),
            label: label.to_string(),
            description: Some(desc.to_string()),
            r#type: Some(node_type.to_string()),
            attributes: None,
            fts_content: None,
            embedding: embedding_str,
            source_ref: None,
            valid_from: Some(chrono::Utc::now().to_rfc3339()),
            valid_to: None,
            deleted_at: None,
            strength: None,
            access_count: None,
            last_accessed_at: None,
            create_time: Some(now.to_string()),
            update_time: Some(now.to_string()),
        };
        if let Err(e) = ctx.kg_entities_mapper.insert(&po).await {
            tracing::error!("[init] 插入固定节点失败 id={}: {}", id, e);
            return;
        }
        if let Some(ref content_text) = content {
            let content_po = KgEntityContentPo {
                id: id.to_string(),
                agent_id: agent_id.to_string(),
                content: Some(content_text.clone()),
                create_time: Some(now.to_string()),
                update_time: Some(now.to_string()),
            };
            let _ = ctx.kg_entity_content_mapper.insert(&content_po).await;
        }
    }

    let edges: Vec<(&str, &str)> = vec![("0", "1"), ("0", "2"), ("0", "3"), ("0", "4")];
    for (source, target) in &edges {
        let rel_po = KgRelationPo {
            id: uuid::Uuid::new_v4().to_string().replace("-", ""),
            agent_id: agent_id.to_string(),
            source_id: source.to_string(),
            target_id: target.to_string(),
            relation_label: "包含".to_string(),
            path: None,
            create_time: Some(now.to_string()),
        };
        if let Err(e) = ctx.kg_relations_mapper.insert(&rel_po).await {
            tracing::error!("[init] 插入固定关系边失败 {}->{}: {}", source, target, e);
        }
    }

    tracing::info!("[init] 图谱初始化完成 agent_id={}", agent_id);
}

/// 补齐缺失的固定节点（根节点已存在时调用）
async fn backfill_missing_fixed_nodes(
    ctx: &AgentInitContext,
    now: &str,
    embedding_model: Option<&EmbeddingModel>,
) {
    let agent_id = &ctx.agent_id;
    let fixed_defs: Vec<(&str, &str, &str, &str, Option<String>)> = vec![
        ("0", "长期记忆", "LongTermMemory", "长期记忆根节点", load_graph_node_content(ctx, "long-term-memory")),
        ("1", "对话记录", "DialogueRecord", "对话记录固定节点", load_graph_node_content(ctx, "dialogue-record")),
        ("2", "用户画像", "UserProfile", "用户画像固定节点", load_graph_node_content(ctx, "user-profile")),
        ("3", "事实记忆", "FactMemory", "事实记忆固定节点", load_graph_node_content(ctx, "ontology")),
        ("4", "经验库", "ExperienceMemory", "经验库固定节点", None),
    ];

    let mut missing: Vec<(&str, &str, &str, &str, Option<String>)> = Vec::new();
    for &(id, label, node_type, desc, ref content) in &fixed_defs {
        let exists = ctx.kg_entities_mapper.get_by_id(agent_id, id).await.ok().flatten().is_some();
        if !exists {
            missing.push((id, label, node_type, desc, content.clone()));
        }
    }
    if missing.is_empty() {
        return;
    }

    let embedding_model = checked_embedding_model(ctx, embedding_model).await;
    let embeddings = super::embedding::generate_fixed_node_embeddings(&missing, embedding_model).await;

    let mut inserted_ids: Vec<String> = Vec::new();
    for (i, (id, label, node_type, desc, content)) in missing.iter().enumerate() {
        let embedding_str = embeddings.get(i).and_then(|e| e.as_ref()).map(|v| format!("{:?}", v));
        let po = KgEntityPo {
            id: id.to_string(),
            agent_id: agent_id.to_string(),
            label: label.to_string(),
            description: Some(desc.to_string()),
            r#type: Some(node_type.to_string()),
            attributes: None,
            fts_content: None,
            embedding: embedding_str,
            source_ref: None,
            valid_from: Some(chrono::Utc::now().to_rfc3339()),
            valid_to: None,
            deleted_at: None,
            strength: None,
            access_count: None,
            last_accessed_at: None,
            create_time: Some(now.to_string()),
            update_time: Some(now.to_string()),
        };
        if ctx.kg_entities_mapper.insert(&po).await.is_ok() {
            if let Some(ref content_text) = content {
                let content_po = KgEntityContentPo {
                    id: id.to_string(),
                    agent_id: agent_id.to_string(),
                    content: Some(content_text.clone()),
                    create_time: Some(now.to_string()),
                    update_time: Some(now.to_string()),
                };
                let _ = ctx.kg_entity_content_mapper.insert(&content_po).await;
            }
            inserted_ids.push(id.to_string());
            tracing::info!("[init] 补齐缺失固定节点: {} - {}", id, label);
        }
    }

    if !inserted_ids.is_empty() {
        let all_edges: Vec<(&str, &str)> = vec![("0", "1"), ("0", "2"), ("0", "3"), ("0", "4")];
        for (source, target) in &all_edges {
            if !inserted_ids.contains(&source.to_string()) && !inserted_ids.contains(&target.to_string()) {
                continue;
            }
            let rel_po = KgRelationPo {
                id: uuid::Uuid::new_v4().to_string().replace("-", ""),
                agent_id: agent_id.to_string(),
                source_id: source.to_string(),
                target_id: target.to_string(),
                relation_label: "包含".to_string(),
                path: None,
                create_time: Some(now.to_string()),
            };
            let _ = ctx.kg_relations_mapper.insert(&rel_po).await;
        }
    }
}

/// embedder 身份校验：模型与库中记录不一致时跳过向量生成（不写不同维度的向量）
async fn checked_embedding_model<'a>(
    ctx: &AgentInitContext,
    embedding_model: Option<&'a EmbeddingModel>,
) -> Option<&'a EmbeddingModel> {
    let model = embedding_model?;
    match super::embedding::ensure_embedder_identity(&ctx.app_metadata_mapper, model).await {
        Ok(()) => Some(model),
        Err(e) => {
            tracing::error!("[init] embedder 身份校验失败，跳过向量生成: {}", e);
            None
        }
    }
}

/// 从 `resources/graphNode/{name}.md` 加载节点内容
fn load_graph_node_content(ctx: &AgentInitContext, name: &str) -> Option<String> {
    let path = ctx.resource_dir.join("graphNode").join(format!("{}.md", name));
    std::fs::read_to_string(&path).ok()
}
