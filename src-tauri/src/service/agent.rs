//! Agent 共享业务逻辑
//!
//! 仅保留内置「运维助手」创建时的默认配置补全（`ops::ensure_ops_assistant` 调用）；
//! free 模式的智能体 CRUD 已随非运维功能移除。

use crate::config::AppState;
use crate::error::AppError;

pub(crate) async fn ensure_agent_default_configs(
    state: &AppState,
    agent_id: &str,
    workspace_path: &str,
    now: &str,
) -> Result<(), AppError> {
    ensure_config_entry(state, agent_id, "workspacePath", workspace_path, "工作空间路径", now).await?;
    ensure_config_entry(state, agent_id, "apiKey", "", "API密钥", now).await?;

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
