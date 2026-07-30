//! 智能体配置 Tauri 命令
//!
//! 对应 Java: `AiAgentConfigController` + `AiAgentConfigManager` + `ToolPermissionController`

use tauri::State;

use crate::config::AppState;
use crate::error::{AppError, Res};

// ==================== Tauri Commands ====================

/// 获取智能体初始化状态
#[tauri::command(rename_all = "camelCase")]
pub async fn get_agent_initialized_status(
    state: State<'_, AppState>,
    agent_id: String,
) -> Result<Res<bool>, AppError> {
    let config = state
        .ai_agent_config_mapper
        .get_by_key(&agent_id, "initialized")
        .await?;
    Ok(Res::ok(config.and_then(|c| c.config_value).map(|v| v == "true").unwrap_or(false)))
}

/// 设置智能体初始化状态
#[tauri::command(rename_all = "camelCase")]
pub async fn set_agent_initialized(
    state: State<'_, AppState>,
    agent_id: String,
    initialized: bool,
) -> Result<Res<bool>, AppError> {
    upsert_agent_config(&state, &agent_id, "initialized", &initialized.to_string()).await?;
    Ok(Res::ok(true))
}

/// 更新工作空间路径
#[tauri::command(rename_all = "camelCase")]
pub async fn update_workspace_config(
    state: State<'_, AppState>,
    agent_id: String,
    workspace_path: String,
) -> Result<Res<bool>, AppError> {
    upsert_agent_config(&state, &agent_id, "workspacePath", &workspace_path).await?;
    Ok(Res::ok(true))
}

/// 获取工作空间路径
#[tauri::command(rename_all = "camelCase")]
pub async fn get_workspace_config(
    state: State<'_, AppState>,
    agent_id: String,
) -> Result<Res<String>, AppError> {
    let path = state
        .ai_agent_config_mapper
        .get_by_key(&agent_id, "workspacePath")
        .await?
        .and_then(|c| c.config_value)
        .unwrap_or_default();
    Ok(Res::ok(path))
}

/// 获取 API Key
#[tauri::command(rename_all = "camelCase")]
pub async fn get_agent_api_key(
    state: State<'_, AppState>,
    agent_id: String,
) -> Result<Res<String>, AppError> {
    let key = state
        .ai_agent_config_mapper
        .get_by_key(&agent_id, "apiKey")
        .await?
        .and_then(|c| c.config_value)
        .unwrap_or_default();
    Ok(Res::ok(key))
}

/// 更新 API Key
#[tauri::command(rename_all = "camelCase")]
pub async fn update_agent_api_key(
    state: State<'_, AppState>,
    agent_id: String,
    api_key: String,
) -> Result<Res<bool>, AppError> {
    upsert_agent_config(&state, &agent_id, "apiKey", &api_key).await?;
    Ok(Res::ok(true))
}

/// 获取 Soul 内容
#[tauri::command(rename_all = "camelCase")]
pub async fn get_agent_soul_content(
    state: State<'_, AppState>,
    agent_id: String,
) -> Result<Res<String>, AppError> {
    let content = state
        .ai_agent_config_mapper
        .get_by_key(&agent_id, "soulContent")
        .await?
        .and_then(|c| c.config_value)
        .unwrap_or_default();
    Ok(Res::ok(content))
}

/// 更新 Soul 内容
#[tauri::command(rename_all = "camelCase")]
pub async fn update_agent_soul_content(
    state: State<'_, AppState>,
    agent_id: String,
    content: String,
) -> Result<Res<bool>, AppError> {
    upsert_agent_config(&state, &agent_id, "soulContent", &content).await?;
    Ok(Res::ok(true))
}

/// 获取工具分类（对应 `GET /api/agent/toolCategories`）
///
/// 返回所有工具分类及其包含的工具列表，供前端渲染权限配置树。
/// 对应 Java: `ToolPermissionManager.getToolCategories()` -> `ToolCategoryLoader.getToolCategories()`
#[tauri::command(rename_all = "camelCase")]
pub async fn get_tool_categories(
    state: State<'_, AppState>,
    _agent_id: String,
    _workspace_id: Option<String>,
) -> Result<Res<Vec<serde_json::Value>>, AppError> {
    use crab_chatagent::tools::get_tool_categories_metadata;

    let metadata = get_tool_categories_metadata();

    let result: Vec<serde_json::Value> = metadata
        .iter()
        .map(|cat| {
            let tools: Vec<serde_json::Value> = cat
                .tools
                .iter()
                .map(|t| {
                    serde_json::json!({
                        "name": t.name,
                        "description": t.description,
                    })
                })
                .collect();
            serde_json::json!({
                "categoryId": cat.category_id,
                "categoryName": cat.category_name,
                "description": cat.description,
                "tools": tools,
            })
        })
        .collect();

    let _ = &state;
    Ok(Res::ok(result))
}

/// 获取工具权限配置
#[tauri::command(rename_all = "camelCase")]
pub async fn get_tool_permissions(
    state: State<'_, AppState>,
    agent_id: String,
) -> Result<Res<serde_json::Value>, AppError> {
    let permissions = state
        .ai_agent_config_mapper
        .get_by_key(&agent_id, "toolPermissions")
        .await?
        .and_then(|c| c.config_value)
        .unwrap_or_else(|| "{}".into());
    let mut map: serde_json::Value = serde_json::from_str(&permissions).unwrap_or(serde_json::json!({}));
    // restoreFileBackup 引擎侧默认 Run（见 read_tool_permissions），此处同步默认值以便权限面板展示一致
    if let Some(obj) = map.as_object_mut() {
        obj.entry("restoreFileBackup".to_string())
            .or_insert(serde_json::json!("allow"));
    }
    Ok(Res::ok(map))
}

/// 更新工具权限配置
#[tauri::command(rename_all = "camelCase")]
pub async fn update_tool_permissions(
    state: State<'_, AppState>,
    agent_id: String,
    permissions: serde_json::Value,
) -> Result<Res<serde_json::Value>, AppError> {
    let json = serde_json::to_string(&permissions)?;
    upsert_agent_config(&state, &agent_id, "toolPermissions", &json).await?;
    Ok(Res::ok(permissions))
}

// ==================== 辅助函数 ====================

pub(crate) async fn upsert_agent_config(
    state: &AppState,
    agent_id: &str,
    key: &str,
    value: &str,
) -> Result<(), AppError> {
    let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
    if let Some(mut po) = state
        .ai_agent_config_mapper
        .get_by_key(agent_id, key)
        .await?
    {
        po.config_value = Some(value.to_string());
        po.update_time = Some(now);
        state.ai_agent_config_mapper.update(&po).await?;
    } else {
        let po = crab_storage::AiAgentConfigPo {
            id: uuid::Uuid::new_v4().to_string(),
            agent_id: agent_id.to_string(),
            config_key: key.to_string(),
            config_value: Some(value.to_string()),
            config_desc: None,
            create_time: Some(now.clone()),
            update_time: Some(now),
        };
        state.ai_agent_config_mapper.insert(&po).await?;
    }
    Ok(())
}
