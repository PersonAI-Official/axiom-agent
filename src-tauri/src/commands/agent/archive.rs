//! 智能体归档导入/导出命令
//!
//! 对应 Java: `AiAgentArchiveManager`

use std::collections::HashMap;
use tauri::State;

use crate::config::AppState;
use crate::error::{AppError, Res};

/// 导出智能体归档（对应 `POST /api/agent/export`）
#[tauri::command(rename_all = "camelCase")]
pub async fn export_agent_archive(
    state: State<'_, AppState>,
    agent_ids: Vec<String>,
) -> Result<Res<String>, AppError> {
    if agent_ids.is_empty() {
        return Err(AppError::Validation("agentIds不能为空".into()));
    }

    let agents = state.ai_agent_mapper.select_by_ids(&agent_ids).await?;
    if agents.is_empty() {
        return Err(AppError::NotFound("未找到指定的智能体".into()));
    }

    let mut buf = Vec::new();
    {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(&mut buf));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);

        // manifest.json
        let manifest = serde_json::json!({
            "version": "1.0",
            "exportedAt": chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string(),
            "agentIds": agent_ids,
        });
        zip.start_file("manifest.json", options)
            .map_err(|e| AppError::Internal(format!("ZIP写入失败: {}", e)))?;
        std::io::Write::write_all(&mut zip, serde_json::to_string_pretty(&manifest)?.as_bytes())
            .map_err(|e| AppError::Internal(format!("ZIP写入失败: {}", e)))?;

        // 每个智能体的图谱数据
        for agent in &agents {
            let entities = state.kg_entities_mapper.select_by_agent_id(
                &agent.id,
                &crab_storage::KgEntityQueryFilter { as_of: None, include_expired: true },
            ).await?;
            let relations = state.kg_relations_mapper.select_by_agent_id(&agent.id).await?;
            let contents = state.kg_entity_content_mapper.select_by_agent_id(&agent.id).await?;
            let configs = state.ai_agent_config_mapper.select_by_agent_id(&agent.id).await?;
            let skills = state.skill_mapper.select_by_agent_id(&agent.id).await?;

            let mut skill_resources_map: HashMap<String, Vec<crab_storage::SkillResourcePo>> =
                HashMap::new();
            for skill in &skills {
                let resources = state.skill_resource_mapper.select_by_skill_id(&skill.id).await?;
                skill_resources_map.insert(skill.id.clone(), resources);
            }

            let graph_data = serde_json::json!({
                "agent": agent,
                "entities": entities,
                "relations": relations,
                "configs": configs,
                "skills": skills,
                "skillResources": skill_resources_map,
            });

            let graph_path = format!("graphs/{}.json", agent.id);
            zip.start_file(graph_path, options)
                .map_err(|e| AppError::Internal(format!("ZIP写入失败: {}", e)))?;
            std::io::Write::write_all(
                &mut zip,
                serde_json::to_string_pretty(&graph_data)?.as_bytes(),
            )
            .map_err(|e| AppError::Internal(format!("ZIP写入失败: {}", e)))?;

            // 实体内容文件
            for content in &contents {
                if let Some(ref text) = content.content {
                    let content_path = format!("contents/{}/{}.txt", agent.id, content.id);
                    zip.start_file(content_path, options)
                        .map_err(|e| AppError::Internal(format!("ZIP写入失败: {}", e)))?;
                    std::io::Write::write_all(&mut zip, text.as_bytes())
                        .map_err(|e| AppError::Internal(format!("ZIP写入失败: {}", e)))?;
                }
            }
        }

        // 智能体间关系
        let all_relations = state.ai_agent_relation_mapper.list_all().await?;
        let filtered_relations: Vec<_> = all_relations
            .into_iter()
            .filter(|r| agent_ids.contains(&r.source_agent_id) && agent_ids.contains(&r.target_agent_id))
            .collect();
        let relations_path = "relations/agent-relations.json";
        zip.start_file(relations_path, options)
            .map_err(|e| AppError::Internal(format!("ZIP写入失败: {}", e)))?;
        std::io::Write::write_all(
            &mut zip,
            serde_json::to_string_pretty(&filtered_relations)?.as_bytes(),
        )
        .map_err(|e| AppError::Internal(format!("ZIP写入失败: {}", e)))?;

        zip.finish()
            .map_err(|e| AppError::Internal(format!("ZIP完成失败: {}", e)))?;
    }

    let base64_data = base64_encode(&buf);
    Ok(Res::ok(base64_data))
}

/// 导入智能体归档（对应 `POST /api/agent/import`）
///
/// 支持两种模式：
/// - `file_path` 模式：通过文件路径从磁盘读取
/// - `file_name` + `data` 模式：前端已读取文件内容（base64），直接传入
#[tauri::command(rename_all = "camelCase")]
pub async fn import_agent_archive(
    state: State<'_, AppState>,
    file_path: Option<String>,
    _file_name: Option<String>,
    data: Option<String>,
) -> Result<Res<serde_json::Value>, AppError> {
    let zip_bytes = if let Some(path) = &file_path {
        std::fs::read(path).map_err(|e| AppError::Io(e))?
    } else if let Some(b64) = &data {
        base64_decode(b64).map_err(|e| AppError::Internal(format!("base64解码失败: {}", e)))?
    } else {
        return Err(AppError::Validation("未提供归档文件".into()));
    };

    let cursor = std::io::Cursor::new(&zip_bytes);
    let mut archive = zip::ZipArchive::new(cursor)
        .map_err(|e| AppError::Internal(format!("ZIP解压失败: {}", e)))?;

    // 读取 manifest
    let manifest: serde_json::Value = {
        let mut file = archive
            .by_name("manifest.json")
            .map_err(|e| AppError::Internal(format!("读取manifest失败: {}", e)))?;
        let mut content = String::new();
        std::io::Read::read_to_string(&mut file, &mut content)?;
        serde_json::from_str(&content)?
    };

    let agent_ids_in_archive: Vec<String> = manifest["agentIds"]
        .as_array()
        .map(|arr| arr.iter().filter_map(|v| v.as_str().map(String::from)).collect())
        .unwrap_or_default();

    // 校验数量
    let current_count = state.ai_agent_mapper.count_all().await?;
    if current_count + agent_ids_in_archive.len() as i64 > 30 {
        return Err(AppError::Business(format!(
            "导入后智能体数量将超过上限(30个)，当前{}个，导入{}个",
            current_count,
            agent_ids_in_archive.len()
        )));
    }

    // 读取智能体间关系
    let agent_relations: Vec<crab_storage::AiAgentRelationPo> =
        match archive.by_name("relations/agent-relations.json") {
            Ok(mut file) => {
                let mut content = String::new();
                std::io::Read::read_to_string(&mut file, &mut content)?;
                serde_json::from_str(&content).unwrap_or_default()
            }
            Err(_) => vec![],
        };

    let mut imported_agent_ids: Vec<String> = Vec::new();
    let mut errors: Vec<String> = Vec::new();

    for old_agent_id in &agent_ids_in_archive {
        let graph_file = format!("graphs/{}.json", old_agent_id);
        let graph_data: serde_json::Value = match archive.by_name(&graph_file) {
            Ok(mut file) => {
                let mut content = String::new();
                std::io::Read::read_to_string(&mut file, &mut content)?;
                match serde_json::from_str(&content) {
                    Ok(v) => v,
                    Err(e) => {
                        errors.push(format!("解析{}失败: {}", old_agent_id, e));
                        continue;
                    }
                }
            }
            Err(_) => {
                errors.push(format!("未找到图谱文件: {}", graph_file));
                continue;
            }
        };

        let new_agent_id = uuid::Uuid::new_v4().to_string().replace("-", "");
        let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();

        // 解析原始 agent 数据
        let agent_data = &graph_data["agent"];
        let agent_name = agent_data["name"].as_str().unwrap_or("Imported Agent");
        let role_name = agent_data["roleName"].as_str().unwrap_or(agent_data["role_name"].as_str().unwrap_or("default"));
        let description = agent_data["description"].as_str().map(String::from);
        let create_time = agent_data["createTime"].as_str()
            .or(agent_data["create_time"].as_str())
            .map(String::from)
            .unwrap_or_else(|| now.clone());
        let update_time = agent_data["updateTime"].as_str()
            .or(agent_data["update_time"].as_str())
            .map(String::from)
            .unwrap_or_else(|| now.clone());

        // 插入 ai_agent
        let agent_po = crab_storage::AiAgentPo {
            id: new_agent_id.clone(),
            name: agent_name.to_string(),
            role_name: role_name.to_string(),
            description,
            create_time: Some(create_time),
            update_time: Some(update_time),
        };
        if let Err(e) = state.ai_agent_mapper.insert(&agent_po).await {
            errors.push(format!("插入智能体{}失败: {}", old_agent_id, e));
            continue;
        }

        // 构建 nodeId 映射: "0"/"7"/"9" 保留原 ID，其他生成新 UUID
        let mut node_id_map: HashMap<String, String> = HashMap::new();
        if let Some(entities) = graph_data["entities"].as_array() {
            for entity in entities {
                let old_id = entity["id"].as_str().unwrap_or_default().to_string();
                let new_id = if old_id == "0" || old_id == "7" || old_id == "9" {
                    old_id.clone()
                } else {
                    uuid::Uuid::new_v4().to_string().replace("-", "")
                };
                node_id_map.insert(old_id, new_id);
            }
        }

        // 插入 kg_entities
        if let Some(entities) = graph_data["entities"].as_array() {
            for entity in entities {
                let old_id = entity["id"].as_str().unwrap_or_default().to_string();
                let new_id = node_id_map.get(&old_id).cloned().unwrap_or(old_id.clone());
                let po = crab_storage::KgEntityPo {
                    id: new_id,
                    agent_id: new_agent_id.clone(),
                    label: entity["label"].as_str().unwrap_or_default().to_string(),
                    description: entity["description"].as_str().map(String::from),
                    r#type: entity["type"].as_str().or(entity["r#type"].as_str()).map(String::from),
                    attributes: entity["attributes"].as_str().map(String::from),
                    fts_content: entity["ftsContent"].as_str()
                        .or(entity["fts_content"].as_str())
                        .map(String::from),
                    embedding: entity["embedding"].as_str().map(String::from),
                    source_ref: entity["sourceRef"].as_str()
                        .or(entity["source_ref"].as_str())
                        .map(String::from),
                    valid_from: entity["validFrom"].as_str()
                        .or(entity["valid_from"].as_str())
                        .map(String::from),
                    valid_to: entity["validTo"].as_str()
                        .or(entity["valid_to"].as_str())
                        .map(String::from),
                    deleted_at: entity["deletedAt"].as_str()
                        .or(entity["deleted_at"].as_str())
                        .map(String::from),
                    strength: entity["strength"].as_f64(),
                    access_count: entity["accessCount"].as_i64()
                        .or(entity["access_count"].as_i64()),
                    last_accessed_at: entity["lastAccessedAt"].as_str()
                        .or(entity["last_accessed_at"].as_str())
                        .map(String::from),
                    create_time: entity["createTime"].as_str()
                        .or(entity["create_time"].as_str())
                        .map(String::from),
                    update_time: entity["updateTime"].as_str()
                        .or(entity["update_time"].as_str())
                        .map(String::from),
                };
                let _ = state.kg_entities_mapper.insert(&po).await;
            }
        }

        // 插入 kg_entity_content (从 contents/ 目录读取)
        if let Some(entities) = graph_data["entities"].as_array() {
            for entity in entities {
                let old_id = entity["id"].as_str().unwrap_or_default().to_string();
                let new_id = node_id_map.get(&old_id).cloned().unwrap_or(old_id.clone());
                let content_file = format!("contents/{}/{}.txt", old_agent_id, old_id);
                let content_text = match archive.by_name(&content_file) {
                    Ok(mut f) => {
                        let mut s = String::new();
                        std::io::Read::read_to_string(&mut f, &mut s).ok().map(|_| s)
                    }
                    Err(_) => None,
                };
                let po = crab_storage::KgEntityContentPo {
                    id: new_id,
                    agent_id: new_agent_id.clone(),
                    content: content_text,
                    create_time: Some(now.clone()),
                    update_time: Some(now.clone()),
                };
                let _ = state.kg_entity_content_mapper.insert(&po).await;
            }
        }

        // 插入 kg_relations
        if let Some(relations) = graph_data["relations"].as_array() {
            for rel in relations {
                let old_source = rel["sourceId"].as_str()
                    .or(rel["source_id"].as_str())
                    .unwrap_or_default()
                    .to_string();
                let old_target = rel["targetId"].as_str()
                    .or(rel["target_id"].as_str())
                    .unwrap_or_default()
                    .to_string();
                let new_source = node_id_map.get(&old_source).cloned().unwrap_or(old_source);
                let new_target = node_id_map.get(&old_target).cloned().unwrap_or(old_target);
                let po = crab_storage::KgRelationPo {
                    id: uuid::Uuid::new_v4().to_string().replace("-", ""),
                    agent_id: new_agent_id.clone(),
                    source_id: new_source,
                    target_id: new_target,
                    relation_label: rel["relationLabel"].as_str()
                        .or(rel["relation_label"].as_str())
                        .unwrap_or_default()
                        .to_string(),
                    path: rel["path"].as_str().map(String::from),
                    create_time: rel["createTime"].as_str()
                        .or(rel["create_time"].as_str())
                        .map(String::from),
                };
                let _ = state.kg_relations_mapper.insert(&po).await;
            }
        }

        // 插入 ai_agent_config (跳过 workspacePath 和 a2aApiKey)
        let skip_keys = ["workspacePath", "a2aApiKey"];
        if let Some(configs) = graph_data["configs"].as_array() {
            for config in configs {
                let key = config["configKey"].as_str()
                    .or(config["config_key"].as_str())
                    .unwrap_or_default();
                if skip_keys.contains(&key) {
                    continue;
                }
                let po = crab_storage::AiAgentConfigPo {
                    id: uuid::Uuid::new_v4().to_string().replace("-", ""),
                    agent_id: new_agent_id.clone(),
                    config_key: key.to_string(),
                    config_value: config["configValue"].as_str()
                        .or(config["config_value"].as_str())
                        .map(String::from),
                    config_desc: config["configDesc"].as_str()
                        .or(config["config_desc"].as_str())
                        .map(String::from),
                    create_time: Some(now.clone()),
                    update_time: Some(now.clone()),
                };
                let _ = state.ai_agent_config_mapper.insert(&po).await;
            }
        }

        // 插入 skill + skill_resource
        let mut skill_id_map: HashMap<String, String> = HashMap::new();
        if let Some(skills) = graph_data["skills"].as_array() {
            for skill in skills {
                let old_skill_id = skill["id"].as_str().unwrap_or_default().to_string();
                let new_skill_id = uuid::Uuid::new_v4().to_string().replace("-", "");
                skill_id_map.insert(old_skill_id.clone(), new_skill_id.clone());
                let po = crab_storage::SkillPo {
                    id: new_skill_id.clone(),
                    agent_id: new_agent_id.clone(),
                    name: skill["name"].as_str().unwrap_or_default().to_string(),
                    description: skill["description"].as_str().map(String::from),
                    content: skill["content"].as_str().map(String::from),
                    create_time: Some(now.clone()),
                    update_time: Some(now.clone()),
                };
                let _ = state.skill_mapper.insert(&po).await;

                // 插入 skill_resource
                if let Some(resources_map) = graph_data["skillResources"].as_object() {
                    if let Some(resources) = resources_map.get(&old_skill_id).and_then(|v| v.as_array()) {
                        for res in resources {
                            let res_po = crab_storage::SkillResourcePo {
                                id: uuid::Uuid::new_v4().to_string().replace("-", ""),
                                skill_id: new_skill_id.clone(),
                                name: res["name"].as_str().unwrap_or_default().to_string(),
                                r#type: res["type"].as_i64().unwrap_or(0) as i32,
                                content: res["content"].as_str().map(String::from),
                                create_time: Some(now.clone()),
                                update_time: Some(now.clone()),
                            };
                            let _ = state.skill_resource_mapper.insert(&res_po).await;
                        }
                    }
                }
            }
        }

        imported_agent_ids.push(new_agent_id);
    }

    // 导入智能体间关系 (映射到新 ID)
    let old_to_new: HashMap<String, String> = agent_ids_in_archive
        .iter()
        .zip(imported_agent_ids.iter())
        .map(|(o, n)| (o.clone(), n.clone()))
        .collect();

    let mut new_relations: Vec<crab_storage::AiAgentRelationPo> = Vec::new();
    for rel in &agent_relations {
        if let (Some(new_source), Some(new_target)) = (
            old_to_new.get(&rel.source_agent_id),
            old_to_new.get(&rel.target_agent_id),
        ) {
            new_relations.push(crab_storage::AiAgentRelationPo {
                id: uuid::Uuid::new_v4().to_string().replace("-", ""),
                source_agent_id: new_source.clone(),
                target_agent_id: new_target.clone(),
                create_time: Some(chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string()),
            });
        }
    }
    if !new_relations.is_empty() {
        let _ = state.ai_agent_relation_mapper.insert_batch(&new_relations).await;
    }

    Ok(Res::ok(serde_json::json!({
        "importedCount": imported_agent_ids.len(),
        "importedAgentIds": imported_agent_ids,
        "errors": errors,
    })))
}

fn base64_encode(data: &[u8]) -> String {
    let chars = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut result = String::new();
    let chunks = data.chunks(3);
    for chunk in chunks {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        result.push(chars[((triple >> 18) & 0x3F) as usize] as char);
        result.push(chars[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            result.push(chars[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            result.push('=');
        }
        if chunk.len() > 2 {
            result.push(chars[(triple & 0x3F) as usize] as char);
        } else {
            result.push('=');
        }
    }
    result
}

fn base64_decode(input: &str) -> std::result::Result<Vec<u8>, String> {
    let input = input.trim().trim_end_matches('=');
    let chars = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut result = Vec::new();
    let bytes: Vec<u8> = input
        .bytes()
        .filter_map(|b| {
            chars.iter().position(|&c| c == b).map(|p| p as u8)
        })
        .collect();
    let chunks = bytes.chunks(4);
    for chunk in chunks {
        let len = chunk.len();
        let b0 = if len > 0 { chunk[0] as u32 } else { 0 };
        let b1 = if len > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if len > 2 { chunk[2] as u32 } else { 0 };
        let b3 = if len > 3 { chunk[3] as u32 } else { 0 };
        let triple = (b0 << 18) | (b1 << 12) | (b2 << 6) | b3;
        result.push(((triple >> 16) & 0xFF) as u8);
        if len > 2 {
            result.push(((triple >> 8) & 0xFF) as u8);
        }
        if len > 3 {
            result.push((triple & 0xFF) as u8);
        }
    }
    Ok(result)
}
