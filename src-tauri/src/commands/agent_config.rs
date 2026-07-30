//! 智能体配置 Tauri 命令
//!
//! 单智能体（内置「运维助手」）配置项统一存 `system_config`：
//! - `agentInitialized`：初始化状态
//! - `workspacePath`：工作空间路径
//! - `soulContent`：灵魂内容
//! 工具权限（toolPermissions）已写死，不再提供查询/修改命令（见 `stream_chat::read_tool_permissions`）。

use tauri::State;

use crate::config::AppState;
use crate::error::{AppError, Res};

// ==================== Tauri Commands ====================

/// 获取智能体初始化状态
#[tauri::command(rename_all = "camelCase")]
pub async fn get_agent_initialized_status(state: State<'_, AppState>) -> Result<Res<bool>, AppError> {
    let initialized = state
        .system_config_mapper
        .select_by_key("agentInitialized")
        .await?
        .and_then(|c| c.config_value)
        .map(|v| v == "true")
        .unwrap_or(false);
    Ok(Res::ok(initialized))
}

/// 设置智能体初始化状态
#[tauri::command(rename_all = "camelCase")]
pub async fn set_agent_initialized(
    state: State<'_, AppState>,
    initialized: bool,
) -> Result<Res<bool>, AppError> {
    upsert_system_config(&state, "agentInitialized", &initialized.to_string()).await?;
    Ok(Res::ok(true))
}

/// 更新工作空间路径
#[tauri::command(rename_all = "camelCase")]
pub async fn update_workspace_config(
    state: State<'_, AppState>,
    workspace_path: String,
) -> Result<Res<bool>, AppError> {
    upsert_system_config(&state, "workspacePath", &workspace_path).await?;
    Ok(Res::ok(true))
}

/// 获取工作空间路径
#[tauri::command(rename_all = "camelCase")]
pub async fn get_workspace_config(state: State<'_, AppState>) -> Result<Res<String>, AppError> {
    let path = state
        .system_config_mapper
        .select_by_key("workspacePath")
        .await?
        .and_then(|c| c.config_value)
        .unwrap_or_default();
    Ok(Res::ok(path))
}

/// 获取 Soul 内容
#[tauri::command(rename_all = "camelCase")]
pub async fn get_agent_soul_content(state: State<'_, AppState>) -> Result<Res<String>, AppError> {
    let content = state
        .system_config_mapper
        .select_by_key("soulContent")
        .await?
        .and_then(|c| c.config_value)
        .unwrap_or_default();
    Ok(Res::ok(content))
}

/// 更新 Soul 内容
#[tauri::command(rename_all = "camelCase")]
pub async fn update_agent_soul_content(
    state: State<'_, AppState>,
    content: String,
) -> Result<Res<bool>, AppError> {
    upsert_system_config(&state, "soulContent", &content).await?;
    Ok(Res::ok(true))
}

// ==================== 辅助函数 ====================

/// upsert system_config 配置项（不存在则插入）；写入后刷新缓存，
/// 保证 `AppState::get_config_value` 的缓存视图一致
pub(crate) async fn upsert_system_config(
    state: &AppState,
    key: &str,
    value: &str,
) -> Result<(), AppError> {
    let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
    if let Some(mut po) = state.system_config_mapper.select_by_key(key).await? {
        po.config_value = Some(value.to_string());
        po.update_time = Some(now);
        state.system_config_mapper.update(&po).await?;
    } else {
        let po = crab_storage::SystemConfigPo {
            id: uuid::Uuid::new_v4().to_string(),
            config_key: key.to_string(),
            config_value: Some(value.to_string()),
            config_desc: None,
            create_time: Some(now.clone()),
            update_time: Some(now),
        };
        state.system_config_mapper.insert(&po).await?;
    }
    state.refresh_config_cache().await;
    Ok(())
}
