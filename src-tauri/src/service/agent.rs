//! Agent 共享业务逻辑
//!
//! 桌面端 Tauri 命令与 CLI 均调用此模块，确保核心逻辑一致。

use crate::config::AppState;
use crate::error::AppError;

pub async fn create_agent(
    state: &AppState,
    role_name: String,
    description: Option<String>,
    is_custom: Option<bool>,
    skip_init: Option<bool>,
    name_override: Option<String>,
    agent_id_override: Option<String>,
) -> Result<String, AppError> {
    let role_name = role_name.trim().to_string();
    if role_name.is_empty() {
        return Err(AppError::Validation("角色名不能为空".into()));
    }

    let count = state.ai_agent_mapper.count_all().await?;
    if count >= 30 {
        return Err(AppError::Business("智能体数量已达上限(30个)".into()));
    }

    let is_custom = is_custom.unwrap_or(false);
    let skip_init = !is_custom && skip_init.unwrap_or(false);

    let agent_name = if let Some(n) = name_override {
        n
    } else if skip_init {
        generate_random_name_with_role(&state, &role_name).await?
    } else {
        String::new()
    };

    let agent_id = agent_id_override.unwrap_or_else(|| uuid::Uuid::new_v4().to_string().replace("-", ""));
    let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();

    let po = crab_storage::AiAgentPo {
        id: agent_id.clone(),
        name: agent_name,
        role_name: role_name.clone(),
        description: description.clone(),
        create_time: Some(now.clone()),
        update_time: Some(now.clone()),
    };
    state.ai_agent_mapper.insert(&po).await?;

    let workspace_dir = state.data_dir.join("workspaces").join(&agent_id);
    std::fs::create_dir_all(&workspace_dir)?;
    if cfg!(debug_assertions) {
        let chat_log_dir = state.data_dir.join("chatLog");
        std::fs::create_dir_all(&chat_log_dir)?;
    }
    let workspace_path = workspace_dir.to_string_lossy().to_string();

    let ws_po = crab_storage::WorkspaceInfoPo {
        id: uuid::Uuid::new_v4().to_string().replace("-", ""),
        agent_id: agent_id.clone(),
        name: "默认工作空间".to_string(),
        absolute_path: Some(workspace_path.clone()),
        create_time: Some(now.clone()),
    };
    state.workspace_info_mapper.insert(&ws_po).await?;

    ensure_agent_default_configs(&state, &agent_id, &workspace_path, &now).await?;

    let soul_path = state.resource_dir.join("ai").join("soul.txt");
    if let Ok(default_soul) = std::fs::read_to_string(&soul_path) {
        if !default_soul.trim().is_empty() {
            crate::commands::agent_config::upsert_agent_config(&state, &agent_id, "soulContent", &default_soul).await?;
        }
    }

    if skip_init {
        crate::commands::agent_config::upsert_agent_config(&state, &agent_id, "initialized", "true").await?;
    }

    Ok(agent_id)
}

pub async fn update_agent(
    state: &AppState,
    id: String,
    name: Option<String>,
    role_name: Option<String>,
    description: Option<String>,
) -> Result<crab_storage::AiAgentPo, AppError> {
    if id.is_empty() {
        return Err(AppError::Validation("id不能为空".into()));
    }

    let mut po = state
        .ai_agent_mapper
        .get_by_id(&id)
        .await?
        .ok_or_else(|| AppError::NotFound("智能体不存在".into()))?;

    if let Some(n) = name {
        po.name = n;
    }
    if let Some(r) = role_name {
        po.role_name = r;
    }
    if let Some(d) = description {
        po.description = Some(d);
    }
    po.update_time = Some(chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string());
    state.ai_agent_mapper.update(&po).await?;

    Ok(po)
}

pub async fn delete_agent(state: &AppState, id: String) -> Result<(), AppError> {
    if id.is_empty() {
        return Err(AppError::Validation("id不能为空".into()));
    }

    let data_dir = state.data_dir.to_string_lossy().to_string();
    if let Ok(workspaces) = state.workspace_info_mapper.select_by_agent_id(&id).await {
        for ws in workspaces {
            if let Ok(quests) = state.quest_info_mapper.select_by_workspace_id(&ws.id).await {
                for quest in quests {
                    if let Err(e) = crate::config::file_backup::remove_quest_backup_dir(&data_dir, &quest.id) {
                        tracing::warn!(quest_id = %quest.id, error = %e, "删除 quest 备份目录失败");
                    }
                }
            }
        }
    }

    state.ai_agent_mapper.delete_cascade(&id).await?;
    Ok(())
}

async fn generate_random_name_with_role(
    state: &AppState,
    role_name: &str,
) -> Result<String, AppError> {
    for _ in 0..10 {
        let suffix = uuid::Uuid::new_v4()
            .to_string()
            .replace("-", "")
            .chars()
            .take(6)
            .collect::<String>()
            .to_uppercase();
        let candidate = format!("{}-智能体-{}", role_name, suffix);
        let all_agents = state.ai_agent_mapper.select_all().await?;
        if !all_agents.iter().any(|a| a.name == candidate) {
            return Ok(candidate);
        }
    }
    Err(AppError::Business("生成随机智能体名称失败，请重试".into()))
}

pub(crate) async fn ensure_agent_default_configs(
    state: &AppState,
    agent_id: &str,
    workspace_path: &str,
    now: &str,
) -> Result<(), AppError> {
    ensure_config_entry(state, agent_id, "workspacePath", workspace_path, "工作空间路径", now).await?;
    ensure_config_entry(state, agent_id, "apiKey", "", "API密钥", now).await?;

    if state.ai_agent_config_mapper.get_by_key(agent_id, "wecomConfig").await?.is_none() {
        let default_wecom = serde_json::json!({
            "enabled": "false",
            "agentId": "",
            "secret": ""
        });
        let po = crab_storage::AiAgentConfigPo {
            id: uuid::Uuid::new_v4().to_string(),
            agent_id: agent_id.to_string(),
            config_key: "wecomConfig".to_string(),
            config_value: Some(default_wecom.to_string()),
            config_desc: Some("企业微信渠道配置".to_string()),
            create_time: Some(now.to_string()),
            update_time: Some(now.to_string()),
        };
        state.ai_agent_config_mapper.insert(&po).await?;
    }

    if state.ai_agent_config_mapper.get_by_key(agent_id, "feishuConfig").await?.is_none() {
        let default_feishu = serde_json::json!({
            "enabled": "false",
            "appId": "",
            "appSecret": "",
            "verificationToken": "",
            "encryptKey": "",
            "receiveIdType": "chat_id",
            "receiveId": ""
        });
        let po = crab_storage::AiAgentConfigPo {
            id: uuid::Uuid::new_v4().to_string(),
            agent_id: agent_id.to_string(),
            config_key: "feishuConfig".to_string(),
            config_value: Some(default_feishu.to_string()),
            config_desc: Some("飞书渠道配置".to_string()),
            create_time: Some(now.to_string()),
            update_time: Some(now.to_string()),
        };
        state.ai_agent_config_mapper.insert(&po).await?;
    }

    if state.ai_agent_config_mapper.get_by_key(agent_id, "weixinConfig").await?.is_none() {
        let default_weixin = serde_json::json!({
            "enabled": "false",
            "baseUrl": "https://ilinkai.weixin.qq.com",
            "botToken": "",
            "accountId": "",
            "userId": "",
            "cursor": ""
        });
        let po = crab_storage::AiAgentConfigPo {
            id: uuid::Uuid::new_v4().to_string(),
            agent_id: agent_id.to_string(),
            config_key: "weixinConfig".to_string(),
            config_value: Some(default_weixin.to_string()),
            config_desc: Some("微信渠道配置".to_string()),
            create_time: Some(now.to_string()),
            update_time: Some(now.to_string()),
        };
        state.ai_agent_config_mapper.insert(&po).await?;
    }

    if state.ai_agent_config_mapper.get_by_key(agent_id, "a2aApiKey").await?.is_none() {
        let a2a_key = format!(
            "pa_a2a_{}{}",
            uuid::Uuid::new_v4().to_string().replace("-", ""),
            uuid::Uuid::new_v4().to_string().replace("-", "")
        );
        let po = crab_storage::AiAgentConfigPo {
            id: uuid::Uuid::new_v4().to_string(),
            agent_id: agent_id.to_string(),
            config_key: "a2aApiKey".to_string(),
            config_value: Some(a2a_key),
            config_desc: Some("A2A API Key".to_string()),
            create_time: Some(now.to_string()),
            update_time: Some(now.to_string()),
        };
        state.ai_agent_config_mapper.insert(&po).await?;
    }

    Ok(())
}

async fn ensure_config_entry(
    state: &AppState,
    agent_id: &str,
    key: &str,
    value: &str,
    desc: &str,
    now: &str,
) -> Result<(), AppError> {
    if state.ai_agent_config_mapper.get_by_key(agent_id, key).await?.is_none() {
        let po = crab_storage::AiAgentConfigPo {
            id: uuid::Uuid::new_v4().to_string(),
            agent_id: agent_id.to_string(),
            config_key: key.to_string(),
            config_value: Some(value.to_string()),
            config_desc: Some(desc.to_string()),
            create_time: Some(now.to_string()),
            update_time: Some(now.to_string()),
        };
        state.ai_agent_config_mapper.insert(&po).await?;
    }
    Ok(())
}

/// 列出所有智能体关系
pub async fn list_relations(
    state: &AppState,
) -> Result<Vec<crab_storage::AiAgentRelationPo>, AppError> {
    let relations = state.ai_agent_relation_mapper.list_all().await?;
    Ok(relations)
}

/// 批量保存智能体关系（全量替换：先清空再插入）
///
/// local 子智能体信息由 ai_agent_relation JOIN ai_agent 实时查询，
/// 不再向 sub_agent 表同步镜像记录。
pub async fn batch_save_relations(
    state: &AppState,
    relations: Vec<crab_storage::AiAgentRelationPo>,
) -> Result<usize, AppError> {
    state.ai_agent_relation_mapper.delete_all().await?;
    let count = relations.len();
    if !relations.is_empty() {
        state.ai_agent_relation_mapper.insert_batch(&relations).await?;
    }
    Ok(count)
}
