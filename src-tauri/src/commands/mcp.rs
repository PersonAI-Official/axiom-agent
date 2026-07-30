//! MCP Server 管理 Tauri 命令

use std::collections::HashMap;

use crab_mcp::{McpServerConfig, McpTransportConfig};
use crab_storage::McpServerPo;
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::config::AppState;
use crate::error::{AppError, Res};

/// MCP Server 保存参数
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerSaveParams {
    pub id: Option<String>,
    pub name: String,
    pub description: Option<String>,
    pub transport_type: String,
    pub command: Option<String>,
    pub args: Option<Vec<String>>,
    pub env: Option<HashMap<String, String>>,
    pub url: Option<String>,
    pub headers: Option<HashMap<String, String>>,
    pub enabled: Option<bool>,
    pub oauth_enabled: Option<bool>,
    pub timeout_secs: Option<i32>,
}

/// MCP Server 视图对象（含运行时连接状态）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerVo {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub transport_type: String,
    pub command: Option<String>,
    pub args: Vec<String>,
    pub env: HashMap<String, String>,
    pub url: Option<String>,
    pub headers: HashMap<String, String>,
    pub enabled: bool,
    pub oauth_enabled: bool,
    pub timeout_secs: i32,
    pub connected: bool,
    pub tool_count: usize,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

/// MCP 工具信息视图对象
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpToolVo {
    pub name: String,
    pub description: Option<String>,
}

pub(crate) fn parse_json_object(json: &Option<String>) -> HashMap<String, String> {
    json.as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default()
}

pub(crate) fn parse_json_array(json: &Option<String>) -> Vec<String> {
    json.as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default()
}

fn po_to_vo(state: &AppState, po: &McpServerPo) -> McpServerVo {
    let connected = state.mcp_runtime.is_connected(&po.id);
    let tool_count = state
        .mcp_runtime
        .list_tools(&po.id)
        .map(|t| t.len())
        .unwrap_or(0);
    McpServerVo {
        id: po.id.clone(),
        name: po.name.clone(),
        description: po.description.clone(),
        transport_type: po.transport_type.clone(),
        command: po.command.clone(),
        args: parse_json_array(&po.args_json),
        env: parse_json_object(&po.env_json),
        url: po.url.clone(),
        headers: parse_json_object(&po.headers_json),
        enabled: po.enabled == 1,
        oauth_enabled: po.oauth_enabled == 1,
        timeout_secs: po.timeout_secs,
        connected,
        tool_count,
        create_time: po.create_time.clone(),
        update_time: po.update_time.clone(),
    }
}

pub(crate) fn params_to_config(id: &str, params: &McpServerSaveParams) -> Result<McpServerConfig, AppError> {
    let transport = match params.transport_type.as_str() {
        "stdio" => {
            let command = params.command.clone().unwrap_or_default();
            if command.trim().is_empty() {
                return Err(AppError::Validation("stdio 类型必须填写启动命令".into()));
            }
            McpTransportConfig::Stdio {
                command,
                args: params.args.clone().unwrap_or_default(),
                env: params.env.clone().unwrap_or_default(),
            }
        }
        "http" => {
            let url = params.url.clone().unwrap_or_default();
            if url.trim().is_empty() {
                return Err(AppError::Validation("http 类型必须填写服务地址".into()));
            }
            McpTransportConfig::Http {
                url,
                headers: params.headers.clone().unwrap_or_default(),
                oauth: params.oauth_enabled.unwrap_or(false),
            }
        }
        other => {
            return Err(AppError::Validation(format!(
                "不支持的传输类型: {other}，仅支持 stdio/http"
            )))
        }
    };
    Ok(McpServerConfig {
        id: id.to_string(),
        name: params.name.clone(),
        description: params.description.clone(),
        transport,
        timeout_secs: params.timeout_secs.unwrap_or(60).max(1) as u64,
    })
}

pub(crate) fn po_to_config(po: &McpServerPo) -> Result<McpServerConfig, AppError> {
    params_to_config(
        &po.id,
        &McpServerSaveParams {
            id: Some(po.id.clone()),
            name: po.name.clone(),
            description: po.description.clone(),
            transport_type: po.transport_type.clone(),
            command: po.command.clone(),
            args: Some(parse_json_array(&po.args_json)),
            env: Some(parse_json_object(&po.env_json)),
            url: po.url.clone(),
            headers: Some(parse_json_object(&po.headers_json)),
            enabled: Some(po.enabled == 1),
            oauth_enabled: Some(po.oauth_enabled == 1),
            timeout_secs: Some(po.timeout_secs),
        },
    )
}

/// 查询 MCP Server 列表（含连接状态与工具数）
#[tauri::command(rename_all = "camelCase")]
pub async fn list_mcp_servers(
    state: State<'_, AppState>,
) -> Result<Res<Vec<McpServerVo>>, AppError> {
    let servers = state.mcp_server_mapper.list().await?;
    let vos = servers.iter().map(|po| po_to_vo(&state, po)).collect();
    Ok(Res::ok(vos))
}

/// 新增 MCP Server
#[tauri::command(rename_all = "camelCase")]
pub async fn add_mcp_server(
    state: State<'_, AppState>,
    params: McpServerSaveParams,
) -> Result<Res<McpServerVo>, AppError> {
    if params.name.trim().is_empty() {
        return Err(AppError::Validation("服务器名称不能为空".into()));
    }
    let id = uuid::Uuid::new_v4().to_string().replace('-', "");
    let po = McpServerPo {
        id: id.clone(),
        name: params.name.clone(),
        description: params.description.clone(),
        transport_type: params.transport_type.clone(),
        command: params.command.clone(),
        args_json: Some(serde_json::to_string(&params.args.clone().unwrap_or_default())?),
        env_json: Some(serde_json::to_string(&params.env.clone().unwrap_or_default())?),
        url: params.url.clone(),
        headers_json: Some(serde_json::to_string(&params.headers.clone().unwrap_or_default())?),
        enabled: if params.enabled.unwrap_or(true) { 1 } else { 0 },
        oauth_enabled: if params.oauth_enabled.unwrap_or(false) {
            1
        } else {
            0
        },
        timeout_secs: params.timeout_secs.unwrap_or(60),
        create_time: None,
        update_time: None,
    };
    params_to_config(&id, &params)?;
    state.mcp_server_mapper.insert(&po).await?;

    if po.enabled == 1 {
        let runtime = state.mcp_runtime.clone();
        let config = po_to_config(&po)?;
        tokio::spawn(async move {
            if let Err(e) = runtime.connect(&config).await {
                tracing::warn!(server_id = %config.id, error = %e, "MCP 服务器自动连接失败");
            }
        });
    }

    let saved = state
        .mcp_server_mapper
        .get_by_id(&id)
        .await?
        .ok_or_else(|| AppError::NotFound("MCP 服务器保存失败".into()))?;
    Ok(Res::ok(po_to_vo(&state, &saved)))
}

/// 更新 MCP Server；已连接的会按新配置重连
#[tauri::command(rename_all = "camelCase")]
pub async fn update_mcp_server(
    state: State<'_, AppState>,
    params: McpServerSaveParams,
) -> Result<Res<McpServerVo>, AppError> {
    let id = params
        .id
        .clone()
        .ok_or_else(|| AppError::Validation("缺少服务器 ID".into()))?;
    let old = state
        .mcp_server_mapper
        .get_by_id(&id)
        .await?
        .ok_or_else(|| AppError::NotFound("MCP 服务器不存在".into()))?;

    let config = params_to_config(&id, &params)?;
    let po = McpServerPo {
        id: id.clone(),
        name: params.name.clone(),
        description: params.description.clone(),
        transport_type: params.transport_type.clone(),
        command: params.command.clone(),
        args_json: Some(serde_json::to_string(&params.args.clone().unwrap_or_default())?),
        env_json: Some(serde_json::to_string(&params.env.clone().unwrap_or_default())?),
        url: params.url.clone(),
        headers_json: Some(serde_json::to_string(&params.headers.clone().unwrap_or_default())?),
        enabled: if params.enabled.unwrap_or(old.enabled == 1) { 1 } else { 0 },
        oauth_enabled: if params.oauth_enabled.unwrap_or(old.oauth_enabled == 1) {
            1
        } else {
            0
        },
        timeout_secs: params.timeout_secs.unwrap_or(old.timeout_secs),
        create_time: old.create_time.clone(),
        update_time: None,
    };
    state.mcp_server_mapper.update(&po).await?;

    if po.enabled == 1 {
        let runtime = state.mcp_runtime.clone();
        tokio::spawn(async move {
            if let Err(e) = runtime.connect(&config).await {
                tracing::warn!(server_id = %config.id, error = %e, "MCP 服务器重连失败");
            }
        });
    } else {
        state.mcp_runtime.disconnect(&id).await;
    }

    let saved = state
        .mcp_server_mapper
        .get_by_id(&id)
        .await?
        .ok_or_else(|| AppError::NotFound("MCP 服务器不存在".into()))?;
    Ok(Res::ok(po_to_vo(&state, &saved)))
}

/// 删除 MCP Server（先断开连接）
#[tauri::command(rename_all = "camelCase")]
pub async fn delete_mcp_server(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<()>, AppError> {
    state.mcp_runtime.disconnect(&id).await;
    state.mcp_server_mapper.delete(&id).await?;
    Ok(Res::ok(()))
}

/// 启用/禁用 MCP Server
#[tauri::command(rename_all = "camelCase")]
pub async fn set_mcp_server_enabled(
    state: State<'_, AppState>,
    id: String,
    enabled: bool,
) -> Result<Res<McpServerVo>, AppError> {
    let mut po = state
        .mcp_server_mapper
        .get_by_id(&id)
        .await?
        .ok_or_else(|| AppError::NotFound("MCP 服务器不存在".into()))?;
    po.enabled = if enabled { 1 } else { 0 };
    state.mcp_server_mapper.update(&po).await?;

    if enabled {
        let runtime = state.mcp_runtime.clone();
        let config = po_to_config(&po)?;
        tokio::spawn(async move {
            if let Err(e) = runtime.connect(&config).await {
                tracing::warn!(server_id = %config.id, error = %e, "MCP 服务器连接失败");
            }
        });
    } else {
        state.mcp_runtime.disconnect(&id).await;
    }

    Ok(Res::ok(po_to_vo(&state, &po)))
}

/// 测试连接（使用表单中的临时配置，不落库），返回发现的工具列表
#[tauri::command(rename_all = "camelCase")]
pub async fn test_mcp_connection(
    _state: State<'_, AppState>,
    params: McpServerSaveParams,
) -> Result<Res<Vec<McpToolVo>>, AppError> {
    let config = params_to_config("__test__", &params)?;
    let runtime = crab_mcp::McpRuntime::new();
    let tools = runtime
        .connect(&config)
        .await
        .map_err(|e| AppError::Validation(format!("连接失败: {e}")))?;
    runtime.disconnect(&config.id).await;
    Ok(Res::ok(
        tools
            .into_iter()
            .map(|t| McpToolVo {
                name: t.name,
                description: t.description,
            })
            .collect(),
    ))
}

/// 刷新 MCP Server（重连并重新拉取工具列表）
#[tauri::command(rename_all = "camelCase")]
pub async fn refresh_mcp_server(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<Vec<McpToolVo>>, AppError> {
    let po = state
        .mcp_server_mapper
        .get_by_id(&id)
        .await?
        .ok_or_else(|| AppError::NotFound("MCP 服务器不存在".into()))?;
    let config = po_to_config(&po)?;
    let tools = state
        .mcp_runtime
        .connect(&config)
        .await
        .map_err(|e| AppError::Validation(format!("连接失败: {e}")))?;
    Ok(Res::ok(
        tools
            .into_iter()
            .map(|t| McpToolVo {
                name: t.name,
                description: t.description,
            })
            .collect(),
    ))
}

/// OAuth 授权连接 MCP Server（交互模式：无凭据时拉起浏览器授权流程）
#[tauri::command(rename_all = "camelCase")]
pub async fn authorize_mcp_server(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<Vec<McpToolVo>>, AppError> {
    let po = state
        .mcp_server_mapper
        .get_by_id(&id)
        .await?
        .ok_or_else(|| AppError::NotFound("MCP 服务器不存在".into()))?;
    let config = po_to_config(&po)?;
    let tools = state
        .mcp_runtime
        .connect_interactive(&config)
        .await
        .map_err(|e| AppError::Validation(format!("授权连接失败: {e}")))?;
    Ok(Res::ok(
        tools
            .into_iter()
            .map(|t| McpToolVo {
                name: t.name,
                description: t.description,
            })
            .collect(),
    ))
}

/// 查询指定 MCP Server 的工具列表（来自连接缓存）
#[tauri::command(rename_all = "camelCase")]
pub async fn list_mcp_server_tools(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<Vec<McpToolVo>>, AppError> {
    let tools = state.mcp_runtime.list_tools(&id).unwrap_or_default();
    Ok(Res::ok(
        tools
            .into_iter()
            .map(|t| McpToolVo {
                name: t.name,
                description: t.description,
            })
            .collect(),
    ))
}
