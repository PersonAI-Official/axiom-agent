//! 已存在库的系统配置补全（迁移兼容）

use super::AgentInitContext;

/// 为缺少默认配置的系统补全配置（迁移兼容，system_config 按 key 幂等补齐）
pub async fn ensure_existing_agent_default_configs(ctx: &AgentInitContext, now: &str) {
    let _ = now;

    // JSON 格式的渠道配置
    let json_configs: Vec<(&str, serde_json::Value, &str)> = vec![
        ("wecomConfig", serde_json::json!({"enabled":"false","agentId":"","secret":""}), "企业微信渠道配置"),
        ("feishuConfig", serde_json::json!({"enabled":"false","appId":"","appSecret":"","verificationToken":"","encryptKey":"","receiveIdType":"chat_id","receiveId":""}), "飞书渠道配置"),
        ("weixinConfig", serde_json::json!({"enabled":"false","baseUrl":"https://ilinkai.weixin.qq.com","botToken":"","accountId":"","userId":"","cursor":""}), "微信渠道配置"),
    ];

    for (key, default_json, desc) in &json_configs {
        let exists = ctx
            .get_system_config(key)
            .await
            .map(|v| !v.trim().is_empty())
            .unwrap_or(false);
        if !exists {
            ctx.upsert_system_config(key, &default_json.to_string(), desc).await;
            tracing::info!("[init] 补全缺失配置: {} = {}", key, desc);
        }
    }
}
