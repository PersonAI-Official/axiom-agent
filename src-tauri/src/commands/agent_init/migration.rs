//! 默认配置补全：确保 system_config 的 workspacePath 存在

use crab_storage::*;

use super::AgentInitContext;

/// 确保 `system_config` 的 `workspacePath` 存在（值为 data_dir/workspaces/ops-assistant）
pub async fn ensure_existing_agent_default_configs(ctx: &AgentInitContext, now: &str) {
    let existing = ctx
        .system_config_mapper
        .select_by_key("workspacePath")
        .await
        .ok()
        .flatten()
        .and_then(|c| c.config_value)
        .unwrap_or_default();
    if !existing.is_empty() {
        return;
    }
    let workspace_path = ctx
        .data_dir
        .join("workspaces")
        .join(&ctx.agent_id)
        .to_string_lossy()
        .to_string();
    // 基线迁移已种子空值，存在则更新，否则插入
    let existing_po = ctx
        .system_config_mapper
        .select_by_key("workspacePath")
        .await
        .ok()
        .flatten();
    let result = match existing_po {
        Some(mut po) => {
            po.config_value = Some(workspace_path);
            po.update_time = Some(now.to_string());
            ctx.system_config_mapper.update(&po).await
        }
        None => {
            let po = SystemConfigPo {
                id: uuid::Uuid::new_v4().to_string(),
                config_key: "workspacePath".to_string(),
                config_value: Some(workspace_path),
                config_desc: Some("工作空间路径".to_string()),
                create_time: Some(now.to_string()),
                update_time: Some(now.to_string()),
            };
            ctx.system_config_mapper.insert(&po).await
        }
    };
    if result.is_ok() {
        tracing::info!("[init] 补全缺失配置: workspacePath = 工作空间路径");
    }
}
