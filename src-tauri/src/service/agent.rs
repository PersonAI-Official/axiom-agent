//! Agent 共享业务逻辑
//!
//! 仅保留内置「运维助手」的默认配置补全（`ops::ensure_ops_assistant` 调用）；
//! free 模式的智能体 CRUD 已随非运维功能移除。
//!
//! 单智能体配置项存于 `system_config`（ai_agent_config 表已移除）。

use crate::config::AppState;
use crate::error::AppError;

/// 确保 `system_config` 的 `workspacePath` 存在（值为 data_dir/workspaces/ops-assistant）
pub(crate) async fn ensure_agent_default_configs(state: &AppState) -> Result<(), AppError> {
    let existing = state
        .system_config_mapper
        .select_by_key("workspacePath")
        .await?
        .and_then(|c| c.config_value)
        .unwrap_or_default();
    if existing.is_empty() {
        let workspace_path = state
            .data_dir
            .join("workspaces")
            .join(crate::constants::OPS_AGENT_ID)
            .to_string_lossy()
            .to_string();
        crate::commands::agent_config::upsert_system_config(state, "workspacePath", &workspace_path).await?;
    }
    Ok(())
}
