//! 智能体管理 Tauri 命令
//!
//! 对应 Java: `AiAgentController` + `AiAgentManager` + `AiAgentMemoryGraphManager` + `AiAgentArchiveManager`

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use tauri::State;

use crab_chatmodel::ChatAiModel;
use crab_serverapi::agent_role::{AgentRoleListQuery, AgentRoleRepositoryClient};
use crab_serverapi::AuthorizedClientContext;

use crate::config::AppState;
use crate::error::{AppError, Res};

pub(crate) mod create;
pub(crate) mod archive;

// ==================== 请求/响应类型 ====================

/// 创建智能体请求
#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct CreateAgentRequest {
    pub role_name: String,
    pub description: Option<String>,
    pub role_id: Option<String>,
    pub is_custom: Option<bool>,
    pub skip_init: Option<bool>,
}

/// 智能体详情
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AiAgentDetailVo {
    pub id: String,
    pub name: String,
    pub role_name: String,
    pub description: Option<String>,
    pub api_key: Option<String>,
    pub workspace: Option<String>,
    pub create_time: Option<String>,
}

/// 智能体列表项
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AiAgentListVo {
    pub id: String,
    pub name: String,
    pub role_name: String,
    pub description: Option<String>,
    pub api_key: Option<String>,
    pub workspace: Option<String>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

/// 记忆图谱节点
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct MemoryGraphNodeBundleVo {
    pub node: Option<serde_json::Value>,
    pub children: Vec<serde_json::Value>,
    pub total: i64,
    pub current_page: i64,
    pub page_size: i64,
    pub total_pages: i64,
}

/// 记忆图谱全量数据
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct MemoryGraphAllVo {
    pub nodes: Vec<serde_json::Value>,
    pub edges: Vec<serde_json::Value>,
    pub root_node_id: Option<String>,
}

/// 扩展角色分组
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ExtendRoleGroupVo {
    #[serde(rename = "industry")]
    pub group_name: String,
    pub roles: Vec<ExtendRoleDetailVo>,
}

/// 扩展角色详情
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ExtendRoleDetailVo {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub soul_content: Option<String>,
}

// ==================== Tauri Commands ====================

/// 更新智能体（对应 `POST /api/agent/update`）
#[tauri::command(rename_all = "camelCase")]
pub async fn update_agent(
    state: State<'_, AppState>,
    id: String,
    name: Option<String>,
    role_name: Option<String>,
    description: Option<String>,
) -> Result<Res<bool>, AppError> {
    crate::service::agent::update_agent(&state, id, name, role_name, description).await?;
    Ok(Res::ok(true))
}

/// 删除智能体（对应 `DELETE /api/agent/delete`）
#[tauri::command(rename_all = "camelCase")]
pub async fn delete_agent(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<bool>, AppError> {
    crate::service::agent::delete_agent(&state, id).await?;
    Ok(Res::ok(true))
}

/// 获取智能体详情（对应 `GET /api/agent/get`）
#[tauri::command(rename_all = "camelCase")]
pub async fn get_agent(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<AiAgentDetailVo>, AppError> {
    let po = state
        .ai_agent_mapper
        .get_by_id(&id)
        .await?
        .ok_or_else(|| AppError::NotFound("智能体不存在".into()))?;

    let api_key = state
        .ai_agent_config_mapper
        .get_by_key(&id, "apiKey")
        .await
        .ok()
        .flatten()
        .and_then(|c| c.config_value);

    let workspace = state
        .ai_agent_config_mapper
        .get_by_key(&id, "workspacePath")
        .await
        .ok()
        .flatten()
        .and_then(|c| c.config_value);

    Ok(Res::ok(AiAgentDetailVo {
        id: po.id,
        name: po.name,
        role_name: po.role_name,
        description: po.description,
        api_key,
        workspace,
        create_time: po.create_time,
    }))
}

/// 查询智能体列表（对应 `GET /api/agent/list`）
#[tauri::command(rename_all = "camelCase")]
pub async fn list_agents(
    state: State<'_, AppState>,
    keyword: Option<String>,
) -> Result<Res<Vec<AiAgentListVo>>, AppError> {
    let agents = if let Some(kw) = &keyword {
        if kw.is_empty() {
            state.ai_agent_mapper.select_all().await?
        } else {
            state.ai_agent_mapper.select_by_keyword(kw).await?
        }
    } else {
        state.ai_agent_mapper.select_all().await?
    };

    let list: Vec<AiAgentListVo> = agents
        .into_iter()
        .map(|po| AiAgentListVo {
            id: po.id,
            name: po.name,
            role_name: po.role_name,
            description: po.description,
            api_key: None,
            workspace: None,
            create_time: po.create_time,
            update_time: po.update_time,
        })
        .collect();

    // 异步补充每个智能体的 apiKey 和 workspace 配置
    let mut result = list;
    for item in &mut result {
        if let Ok(Some(config)) = state.ai_agent_config_mapper.get_by_key(&item.id, "apiKey").await {
            item.api_key = config.config_value;
        }
        if let Ok(Some(config)) = state.ai_agent_config_mapper.get_by_key(&item.id, "workspacePath").await {
            item.workspace = config.config_value;
        }
    }

    Ok(Res::ok(result))
}

/// 获取记忆图谱节点（对应 `GET /api/agent/memory-graph/node`）
#[tauri::command(rename_all = "camelCase")]
pub async fn get_memory_graph_node(
    state: State<'_, AppState>,
    agent_id: String,
    node_id: Option<String>,
    page_num: Option<i64>,
    page_size: Option<i64>,
) -> Result<Res<MemoryGraphNodeBundleVo>, AppError> {
    if agent_id.is_empty() {
        return Err(AppError::Validation("agentId不能为空".into()));
    }

    let page_num = page_num.unwrap_or(1).max(1);
    let page_size = page_size.unwrap_or(200).clamp(1, 500);
    let offset = (page_num - 1) * page_size;

    // 解析 nodeId：优先使用传入值，否则尝试根节点 "0"，再尝试 "7"
    let resolved_node_id = if let Some(id) = &node_id {
        if !id.is_empty() {
            id.clone()
        } else {
            resolve_root_node(&state, &agent_id).await?
        }
    } else {
        resolve_root_node(&state, &agent_id).await?
    };

    // 查询当前节点实体
    let node_entity = state
        .kg_entities_mapper
        .get_by_id(&agent_id, &resolved_node_id)
        .await?
        .ok_or_else(|| AppError::NotFound("图谱节点不存在".into()))?;

    // 获取当前节点内容
    let node_content = state
        .kg_entity_content_mapper
        .get_by_id(&agent_id, &resolved_node_id)
        .await?
        .and_then(|c| c.content)
        .unwrap_or_default();

    // 统计子节点总数
    let total_children = state
        .kg_relations_mapper
        .count_child_nodes(&agent_id, &resolved_node_id)
        .await?;

    let total_pages = if total_children == 0 {
        0
    } else {
        (total_children + page_size - 1) / page_size
    };

    // 查询子节点关系（分页）
    let relations = state
        .kg_relations_mapper
        .select_child_nodes(&agent_id, &resolved_node_id, page_size, offset)
        .await?;

    // 查询子节点实体和内容
    let mut children: Vec<serde_json::Value> = Vec::new();
    for rel in &relations {
        let child_entity = state.kg_entities_mapper.get_by_id(&agent_id, &rel.target_id).await?;
        let child_content = state.kg_entity_content_mapper.get_by_id(&agent_id, &rel.target_id).await?
            .and_then(|c| c.content)
            .unwrap_or_default();
        let child_count = state.kg_relations_mapper.count_child_nodes(&agent_id, &rel.target_id).await?;

        if let Some(entity) = child_entity {
            children.push(serde_json::json!({
                "relationId": rel.id,
                "relationLabel": rel.relation_label,
                "id": entity.id,
                "name": entity.label,
                "description": entity.description,
                "type": entity.r#type,
                "attributes": entity.attributes,
                "content": child_content,
                "childCount": child_count,
                "createTime": entity.create_time,
            }));
        }
    }

    // 组装当前节点
    let node = serde_json::json!({
        "id": node_entity.id,
        "name": node_entity.label,
        "description": node_entity.description,
        "type": node_entity.r#type,
        "attributes": node_entity.attributes,
        "content": node_content,
        "childCount": total_children,
        "createTime": node_entity.create_time,
    });

    Ok(Res::ok(MemoryGraphNodeBundleVo {
        node: Some(node),
        children,
        total: total_children,
        current_page: page_num,
        page_size,
        total_pages,
    }))
}

/// 获取记忆图谱全量数据（所有节点 + 所有关系）
#[tauri::command(rename_all = "camelCase")]
pub async fn get_memory_graph_all(
    state: State<'_, AppState>,
    agent_id: String,
) -> Result<Res<MemoryGraphAllVo>, AppError> {
    if agent_id.is_empty() {
        return Err(AppError::Validation("agentId不能为空".into()));
    }

    // 并行查询全部实体、内容、关系
    let entity_filter = crab_storage::KgEntityQueryFilter::default();
    let (entities, contents, relations) = tokio::try_join!(
        state.kg_entities_mapper.select_by_agent_id(&agent_id, &entity_filter),
        state.kg_entity_content_mapper.select_by_agent_id(&agent_id),
        state.kg_relations_mapper.select_by_agent_id(&agent_id),
    )?;

    // 构建内容映射
    let content_map: HashMap<String, String> = contents
        .into_iter()
        .map(|c| (c.id, c.content.unwrap_or_default()))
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
                "description": e.description,
                "type": e.r#type,
                "attributes": e.attributes,
                "content": content_map.get(&e.id).cloned().unwrap_or_default(),
                "childCount": child_count_map.get(&e.id).copied().unwrap_or(0),
                "createTime": e.create_time,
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
    let root_node_id = resolve_root_node(&state, &agent_id).await.ok();

    Ok(Res::ok(MemoryGraphAllVo {
        nodes,
        edges,
        root_node_id,
    }))
}

/// 获取扩展角色列表（对应 `GET /api/agent/getExtendRoles`）
#[tauri::command(rename_all = "camelCase")]
pub async fn list_extend_roles(
    state: State<'_, AppState>,
) -> Result<Res<Vec<ExtendRoleGroupVo>>, AppError> {
    let server_url = state.get_config_value("serverurl").await.unwrap_or_default();
    let token = state.get_config_value("serverAuthToken").await.unwrap_or_default();
    let client_id = state.get_config_value("serverAuthClientId").await.unwrap_or_default();
    let public_key = state.get_config_value("serverAuthPublicKey").await.unwrap_or_default();

    if server_url.is_empty() || token.is_empty() {
        return Ok(Res::ok(vec![]));
    }

    let context = AuthorizedClientContext::new()
        .with_token(token)
        .with_client_id(client_id)
        .with_public_key(public_key);

    let client = AgentRoleRepositoryClient::new(&server_url)
        .map_err(|e| AppError::Business(format!("创建角色仓库客户端失败: {}", e)))?;

    let page_result = client
        .list(&context, &AgentRoleListQuery::of(1, 1000))
        .await?;

    let items = page_result.items.unwrap_or_default();

    let mut group_map: HashMap<String, Vec<ExtendRoleDetailVo>> = HashMap::new();
    for item in items {
        let industry = item.industry.unwrap_or_else(|| "其他".to_string());
        let role = ExtendRoleDetailVo {
            id: item.id.unwrap_or_default(),
            name: item.role_name.unwrap_or_default(),
            description: item.description,
            soul_content: None,
        };
        group_map.entry(industry).or_default().push(role);
    }

    let groups: Vec<ExtendRoleGroupVo> = group_map
        .into_iter()
        .map(|(group_name, roles)| ExtendRoleGroupVo { group_name, roles })
        .collect();

    Ok(Res::ok(groups))
}

/// 获取扩展角色详情（对应 `GET /api/agent/getExtendRoleDetail`）
#[tauri::command(rename_all = "camelCase")]
pub async fn get_extend_role_detail(
    state: State<'_, AppState>,
    role_id: String,
) -> Result<Res<ExtendRoleDetailVo>, AppError> {
    if role_id.is_empty() {
        return Err(AppError::Validation("roleId不能为空".into()));
    }

    let server_url = state.get_config_value("serverurl").await.unwrap_or_default();
    let token = state.get_config_value("serverAuthToken").await.unwrap_or_default();
    let client_id = state.get_config_value("serverAuthClientId").await.unwrap_or_default();
    let public_key = state.get_config_value("serverAuthPublicKey").await.unwrap_or_default();

    if server_url.is_empty() || token.is_empty() {
        return Err(AppError::Business("未配置服务端连接信息".into()));
    }

    let context = AuthorizedClientContext::new()
        .with_token(token)
        .with_client_id(client_id)
        .with_public_key(public_key);

    let client = AgentRoleRepositoryClient::new(&server_url)
        .map_err(|e| AppError::Business(format!("创建角色仓库客户端失败: {}", e)))?;

    let detail = client.detail(&context, &role_id).await?;

    Ok(Res::ok(ExtendRoleDetailVo {
        id: detail.base.id.unwrap_or_default(),
        name: detail.base.role_name.unwrap_or_default(),
        description: detail.base.description,
        soul_content: detail.content,
    }))
}

/// AI 生成智能体描述（对应 `POST /api/agent/generateDescription`）
#[tauri::command(rename_all = "camelCase")]
pub async fn generate_description(
    state: State<'_, AppState>,
    role_name: String,
) -> Result<Res<String>, AppError> {
    let role_name = role_name.trim().to_string();
    if role_name.is_empty() {
        return Err(AppError::Validation("roleName不能为空".into()));
    }

    // 从 system_config 读取模型配置
    let model_vendor = state.get_config_value("modelVendor").await.unwrap_or_default();
    let model_url = state.get_config_value("modelUrl").await.unwrap_or_default();
    let model_name = state.get_config_value("modelName").await.unwrap_or_default();
    let api_key = state.get_config_value("apiKey").await.unwrap_or_default();

    if model_name.is_empty() || (api_key.is_empty() && model_url.is_empty()) {
        return Err(AppError::Business("请先配置AI模型".into()));
    }

    // 构建对话模型
    let mut ctx = crab_chatmodel::ChatContextManager::new();
    let prompt = format!(
        "请为智能体角色【{}】生成一段简短的描述，要求：\n1. 突出该角色的职责和能力\n2. 使用中文\n3. 不超过100字\n4. 直接输出描述内容，不要加引号或其他格式",
        role_name
    );
    ctx.add_user_message(&prompt);

    let mut builder = crab_chatmodel::ChatAiModelBuilder::new()
        .vendor(&model_vendor)
        .model_code(&model_name)
        .api_key(&api_key)
        .model_url(&model_url)
        .quality(crab_serverapi::gateway::QualityType::Middle)
        .context_manager(ctx);
    if cfg!(debug_assertions) {
        builder = builder.chat_log_dir(format!("{}/chatLog/system", state.data_dir.display()));
    }
    let instance = builder
        .build()
        .map_err(|e| AppError::AiModel(format!("构建AI模型失败: {}", e)))?;

    let answer = match instance {
        crab_chatmodel::builder::ChatModelInstance::OpenAi(m) => {
            m.send_to_ai("generate_description").await
        }
        crab_chatmodel::builder::ChatModelInstance::ServerRemote(m) => {
            m.send_to_ai("generate_description").await
        }
        _ => {
            return Err(AppError::Business("该模型类型不支持用于描述生成".into()));
        }
    }
    .map_err(|e| AppError::AiModel(format!("调用AI模型失败: {}", e)))?;

    let description = answer.text_content().trim().to_string();
    if description.is_empty() {
        return Err(AppError::Business("AI生成描述为空".into()));
    }

    Ok(Res::ok(description))
}

/// 获取智能体关系列表（对应 `GET /api/agent/relation/list`）
#[tauri::command(rename_all = "camelCase")]
pub async fn list_agent_relations(
    state: State<'_, AppState>,
) -> Result<Res<Vec<crab_storage::AiAgentRelationPo>>, AppError> {
    let relations = crate::service::agent::list_relations(&state).await?;
    Ok(Res::ok(relations))
}

/// 批量保存智能体关系请求 DTO（前端不传 id，后端自动生成）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentRelationDto {
    pub source_agent_id: String,
    pub target_agent_id: String,
}

/// 批量保存智能体关系（对应 `POST /api/agent/relation/batchSave`）
#[tauri::command(rename_all = "camelCase")]
pub async fn batch_save_agent_relations(
    state: State<'_, AppState>,
    relations: Vec<AgentRelationDto>,
) -> Result<Res<bool>, AppError> {
    let pos: Vec<crab_storage::AiAgentRelationPo> = relations
        .into_iter()
        .map(|r| crab_storage::AiAgentRelationPo {
            id: uuid::Uuid::new_v4().to_string().replace("-", ""),
            source_agent_id: r.source_agent_id,
            target_agent_id: r.target_agent_id,
            create_time: Some(chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string()),
        })
        .collect();
    crate::service::agent::batch_save_relations(&state, pos).await?;
    Ok(Res::ok(true))
}

// ==================== 辅助函数 ====================

/// 解析记忆图谱根节点 ID
///
/// 优先检查 id="0"（根节点），其次 id="7"（当前智能体节点），都不存在则报错
async fn resolve_root_node(
    state: &AppState,
    agent_id: &str,
) -> Result<String, AppError> {
    // 尝试根节点 "0"
    if state.kg_entities_mapper.get_by_id(agent_id, "0").await?.is_some() {
        return Ok("0".into());
    }
    // 尝试当前智能体节点 "7"
    if state.kg_entities_mapper.get_by_id(agent_id, "7").await?.is_some() {
        return Ok("7".into());
    }
    Err(AppError::NotFound("图谱根节点不存在".into()))
}
