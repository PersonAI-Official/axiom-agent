//! 为已存在但缺少默认配置的智能体补全配置（迁移兼容）

use crab_storage::*;

use super::AgentInitContext;

/// 为已存在但缺少默认配置的智能体补全配置（迁移兼容）
pub async fn ensure_existing_agent_default_configs(ctx: &AgentInitContext, now: &str) {
    let agent_id = &ctx.agent_id;

    let configs_to_check: Vec<(&str, &str, &str)> = vec![
        ("workspacePath", "", "工作空间路径"),
        ("apiKey", "", "API密钥"),
    ];

    for (key, default_val, desc) in &configs_to_check {
        let exists = ctx.ai_agent_config_mapper.get_by_key(agent_id, key).await.ok().flatten().is_some();
        if !exists {
            let value = if key == &"workspacePath" {
                ctx.data_dir.join("workspaces").join(agent_id).to_string_lossy().to_string()
            } else {
                default_val.to_string()
            };
            let po = AiAgentConfigPo {
                id: uuid::Uuid::new_v4().to_string(),
                agent_id: agent_id.to_string(),
                config_key: key.to_string(),
                config_value: Some(value),
                config_desc: Some(desc.to_string()),
                create_time: Some(now.to_string()),
                update_time: Some(now.to_string()),
            };
            let _ = ctx.ai_agent_config_mapper.insert(&po).await;
            tracing::info!("[init] 补全缺失配置: {} = {}", key, desc);
        }
    }

    // JSON 格式的渠道配置
    let json_configs: Vec<(&str, serde_json::Value, &str)> = vec![
        ("wecomConfig", serde_json::json!({"enabled":"false","agentId":"","secret":""}), "企业微信渠道配置"),
        ("feishuConfig", serde_json::json!({"enabled":"false","appId":"","appSecret":"","verificationToken":"","encryptKey":"","receiveIdType":"chat_id","receiveId":""}), "飞书渠道配置"),
        ("weixinConfig", serde_json::json!({"enabled":"false","baseUrl":"https://ilinkai.weixin.qq.com","botToken":"","accountId":"","userId":"","cursor":""}), "微信渠道配置"),
    ];

    for (key, default_json, desc) in &json_configs {
        let exists = ctx.ai_agent_config_mapper.get_by_key(agent_id, key).await.ok().flatten().is_some();
        if !exists {
            let po = AiAgentConfigPo {
                id: uuid::Uuid::new_v4().to_string(),
                agent_id: agent_id.to_string(),
                config_key: key.to_string(),
                config_value: Some(default_json.to_string()),
                config_desc: Some(desc.to_string()),
                create_time: Some(now.to_string()),
                update_time: Some(now.to_string()),
            };
            let _ = ctx.ai_agent_config_mapper.insert(&po).await;
            tracing::info!("[init] 补全缺失配置: {} = {}", key, desc);
        }
    }

    // A2A API Key
    let exists = ctx.ai_agent_config_mapper.get_by_key(agent_id, "a2aApiKey").await.ok().flatten().is_some();
    if !exists {
        let a2a_key = format!(
            "pa_a2a_{}{}",
            uuid::Uuid::new_v4().to_string().replace("-", ""),
            uuid::Uuid::new_v4().to_string().replace("-", "")
        );
        let po = AiAgentConfigPo {
            id: uuid::Uuid::new_v4().to_string(),
            agent_id: agent_id.to_string(),
            config_key: "a2aApiKey".to_string(),
            config_value: Some(a2a_key),
            config_desc: Some("A2A API Key".to_string()),
            create_time: Some(now.to_string()),
            update_time: Some(now.to_string()),
        };
        let _ = ctx.ai_agent_config_mapper.insert(&po).await;
        tracing::info!("[init] 补全缺失配置: a2aApiKey");
    }
}
