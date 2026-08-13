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
    pub raw_config: String,
    pub enabled: Option<bool>,
}

/// MCP Server 视图对象（含运行时连接状态）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerVo {
    pub id: String,
    pub name: String,
    pub raw_config: String,
    pub transport_type: String,
    pub enabled: bool,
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

/// 从 raw JSON 中提取传输类型
fn extract_transport_type(raw_config: &str) -> String {
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(raw_config) {
        let config = val
            .get("mcpServers")
            .and_then(|v| v.as_object())
            .and_then(|m| m.values().next())
            .unwrap_or(&val);
        if config.get("url").and_then(|v| v.as_str()).is_some_and(|s| !s.is_empty()) {
            return "http".to_string();
        }
    }
    "stdio".to_string()
}

/// 将 raw JSON 解析为 McpServerConfig
pub(crate) fn parse_raw_config(id: &str, raw_config: &str) -> Result<McpServerConfig, AppError> {
    let val: serde_json::Value =
        serde_json::from_str(raw_config).map_err(|e| AppError::Validation(format!("JSON 格式错误: {e}")))?;

    // 支持 mcpServers 分组格式: { "mcpServers": { "name": { ... } } }
    // 也支持单服务器格式: { "name": "...", "command": "...", ... }
    let (name, config) = if let Some(servers) = val.get("mcpServers").and_then(|v| v.as_object()) {
        let (key, cfg) = servers
            .iter()
            .next()
            .ok_or_else(|| AppError::Validation("mcpServers 中没有服务器配置".to_string()))?;
        (key.clone(), cfg.clone())
    } else {
        let name = val
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("unnamed")
            .to_string();
        (name, val)
    };

    let name = config
        .get("name")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(&name)
        .to_string();

    let description = config.get("description").and_then(|v| v.as_str()).map(|s| s.to_string());
    let timeout_secs = config
        .get("timeoutSecs")
        .and_then(|v| v.as_i64())
        .unwrap_or(60)
        .max(1) as u64;

    let transport = if let Some(url) = config.get("url").and_then(|v| v.as_str()) {
        if url.trim().is_empty() {
            return Err(AppError::Validation("url 不能为空".to_string()));
        }
        let headers = config
            .get("headers")
            .and_then(|v| v.as_object())
            .map(|obj| {
                obj.iter()
                    .map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string()))
                    .collect::<HashMap<_, _>>()
            })
            .unwrap_or_default();
        let oauth = config
            .get("oauthEnabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        McpTransportConfig::Http { url: url.to_string(), headers, oauth }
    } else {
        let command = config
            .get("command")
            .and_then(|v| v.as_str())
            .ok_or_else(|| AppError::Validation("缺少 command 字段（stdio 类型需要启动命令）".to_string()))?;
        if command.trim().is_empty() {
            return Err(AppError::Validation("command 不能为空".to_string()));
        }
        let args = config
            .get("args")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();
        let env = config
            .get("env")
            .and_then(|v| v.as_object())
            .map(|obj| {
                obj.iter()
                    .map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string()))
                    .collect::<HashMap<_, _>>()
            })
            .unwrap_or_default();
        McpTransportConfig::Stdio { command: command.to_string(), args, env }
    };

    Ok(McpServerConfig {
        id: id.to_string(),
        name,
        description,
        transport,
        timeout_secs,
    })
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
        raw_config: po.raw_config.clone(),
        transport_type: extract_transport_type(&po.raw_config),
        enabled: po.enabled == 1,
        connected,
        tool_count,
        create_time: po.create_time.clone(),
        update_time: po.update_time.clone(),
    }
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
    if params.raw_config.trim().is_empty() {
        return Err(AppError::Validation("JSON 配置不能为空".into()));
    }
    let id = uuid::Uuid::new_v4().to_string().replace('-', "");
    let config = parse_raw_config(&id, &params.raw_config)?;
    let name = config.name.clone();
    let po = McpServerPo {
        id: id.clone(),
        name,
        raw_config: params.raw_config,
        enabled: if params.enabled.unwrap_or(true) { 1 } else { 0 },
        create_time: None,
        update_time: None,
    };
    state.mcp_server_mapper.insert(&po).await?;

    if po.enabled == 1 {
        let runtime = state.mcp_runtime.clone();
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

    let config = parse_raw_config(&id, &params.raw_config)?;
    let name = config.name.clone();
    let po = McpServerPo {
        id: id.clone(),
        name,
        raw_config: params.raw_config,
        enabled: if params.enabled.unwrap_or(old.enabled == 1) {
            1
        } else {
            0
        },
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
        let config = parse_raw_config(&id, &po.raw_config)?;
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

/// 测试连接（使用传入的 JSON 配置，不落库），返回发现的工具列表
#[tauri::command(rename_all = "camelCase")]
pub async fn test_mcp_connection(
    _state: State<'_, AppState>,
    raw_config: String,
) -> Result<Res<Vec<McpToolVo>>, AppError> {
    let config = parse_raw_config("__test__", &raw_config)?;
    if matches!(&config.transport, McpTransportConfig::Http { oauth: true, .. }) {
        return Err(AppError::Validation(
            "OAuth 服务器请使用授权流程连接".into(),
        ));
    }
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
    let config = parse_raw_config(&id, &po.raw_config)?;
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
    let config = parse_raw_config(&id, &po.raw_config)?;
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

/// 取消指定 MCP Server 进行中的 OAuth 授权流程
#[tauri::command(rename_all = "camelCase")]
pub async fn cancel_mcp_authorize(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<()>, AppError> {
    state.mcp_runtime.cancel_authorize(&id);
    Ok(Res::<()>::ok_empty())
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

/// 获取内置 MCP 运行时（node/python/npm）状态
#[tauri::command(rename_all = "camelCase")]
pub async fn get_mcp_runtime_status(
    state: State<'_, AppState>,
) -> Result<Res<crab_mcp::RuntimeStatus>, AppError> {
    let runtime_dir = state.resource_dir.join("runtime");
    let status = tauri::async_runtime::spawn_blocking(move || crab_mcp::check_runtime(&runtime_dir))
        .await
        .map_err(|e| AppError::Internal(format!("运行时状态检测任务失败: {e}")))?;
    Ok(Res::ok(status))
}

/// 安装内置 node 运行时的 npm（下载官方 tarball 解压），返回最新运行时状态
#[tauri::command(rename_all = "camelCase")]
pub async fn install_mcp_npm(
    state: State<'_, AppState>,
) -> Result<Res<crab_mcp::RuntimeStatus>, AppError> {
    let runtime_dir = state.resource_dir.join("runtime");
    crab_mcp::ensure_npm(&runtime_dir)
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?;
    let status = tauri::async_runtime::spawn_blocking(move || crab_mcp::check_runtime(&runtime_dir))
        .await
        .map_err(|e| AppError::Internal(format!("运行时状态检测任务失败: {e}")))?;
    Ok(Res::ok(status))
}

/// 安装内置 uv 运行时（下载官方发布二进制），返回最新运行时状态
#[tauri::command(rename_all = "camelCase")]
pub async fn install_mcp_uv(
    state: State<'_, AppState>,
) -> Result<Res<crab_mcp::RuntimeStatus>, AppError> {
    let runtime_dir = state.resource_dir.join("runtime");
    crab_mcp::ensure_uv(&runtime_dir)
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?;
    let status = tauri::async_runtime::spawn_blocking(move || crab_mcp::check_runtime(&runtime_dir))
        .await
        .map_err(|e| AppError::Internal(format!("运行时状态检测任务失败: {e}")))?;
    Ok(Res::ok(status))
}