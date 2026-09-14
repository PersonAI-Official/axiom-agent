//! 智能体配置 Tauri 命令
//!
//! 对应 Java: `AiAgentConfigController` + `AiAgentConfigManager` + `ToolPermissionController`
//!
//! 单运维智能体收敛后：配置统一读写 system_config 表（SystemConfigMapper），
//! 不再区分 agentId。

use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tauri::State;

use crate::config::channel_handler::AgentChannelHandler;
use crate::config::{AppState, DEFAULT_AGENT_ID};
use crate::error::{AppError, Res};

use crab_channels::feishu::FeishuConfig;
use crab_channels::wecom::WeComConfig;
use crab_channels::weixin::WeixinConfig;
use crab_channels::{ChannelConfig, ChannelHandler};

// ==================== 请求/响应类型 ====================

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct WeComConfigVo {
    pub enabled: Option<bool>,
    pub corp_id: Option<String>,
    pub agent_id: Option<String>,
    pub secret: Option<String>,
    pub configured: Option<bool>,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FeishuConfigVo {
    pub enabled: Option<bool>,
    pub app_id: Option<String>,
    pub app_secret: Option<String>,
    pub verification_token: Option<String>,
    pub encrypt_key: Option<String>,
    pub receive_id_type: Option<String>,
    pub receive_id: Option<String>,
    pub configured: Option<bool>,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct WeixinConfigVo {
    pub enabled: Option<bool>,
    pub app_id: Option<String>,
    pub app_secret: Option<String>,
    pub base_url: Option<String>,
    pub account_id: Option<String>,
    pub user_id: Option<String>,
    pub configured: Option<bool>,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct WeixinQrLoginStatusVo {
    pub status: String,
    pub uuid: Option<String>,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct WeixinQrLoginVo {
    pub uuid: String,
    pub qr_url: String,
}

// ==================== Tauri Commands ====================

/// 获取智能体初始化状态
#[tauri::command(rename_all = "camelCase")]
pub async fn get_agent_initialized_status(
    state: State<'_, AppState>,
) -> Result<Res<bool>, AppError> {
    let initialized = get_config_str(&state, "initialized")
        .await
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
    upsert_agent_config(&state, "initialized", &initialized.to_string()).await?;
    Ok(Res::ok(true))
}

/// 更新工作空间路径
#[tauri::command(rename_all = "camelCase")]
pub async fn update_workspace_config(
    state: State<'_, AppState>,
    workspace_path: String,
) -> Result<Res<bool>, AppError> {
    upsert_agent_config(&state, "workspacePath", &workspace_path).await?;
    Ok(Res::ok(true))
}

/// 获取工作空间路径
#[tauri::command(rename_all = "camelCase")]
pub async fn get_workspace_config(
    state: State<'_, AppState>,
) -> Result<Res<String>, AppError> {
    let path = get_config_str(&state, "workspacePath").await.unwrap_or_default();
    Ok(Res::ok(path))
}

/// 获取 API Key
#[tauri::command(rename_all = "camelCase")]
pub async fn get_agent_api_key(
    state: State<'_, AppState>,
) -> Result<Res<String>, AppError> {
    let key = get_config_str(&state, "apiKey").await.unwrap_or_default();
    Ok(Res::ok(key))
}

/// 更新 API Key
#[tauri::command(rename_all = "camelCase")]
pub async fn update_agent_api_key(
    state: State<'_, AppState>,
    api_key: String,
) -> Result<Res<bool>, AppError> {
    upsert_agent_config(&state, "apiKey", &api_key).await?;
    Ok(Res::ok(true))
}

/// 获取 Soul 内容
#[tauri::command(rename_all = "camelCase")]
pub async fn get_agent_soul_content(
    state: State<'_, AppState>,
) -> Result<Res<String>, AppError> {
    let content = get_config_str(&state, "soulContent").await.unwrap_or_default();
    Ok(Res::ok(content))
}

/// 更新 Soul 内容
#[tauri::command(rename_all = "camelCase")]
pub async fn update_agent_soul_content(
    state: State<'_, AppState>,
    content: String,
) -> Result<Res<bool>, AppError> {
    upsert_agent_config(&state, "soulContent", &content).await?;
    Ok(Res::ok(true))
}

/// 获取企微配置
#[tauri::command(rename_all = "camelCase")]
pub async fn get_wecom_config(
    state: State<'_, AppState>,
) -> Result<Res<WeComConfigVo>, AppError> {
    let attrs = get_channel_attributes(&state, "wecom").await;
    let configured = attrs.get("agentId").map(|v| !v.is_empty()).unwrap_or(false)
        || attrs.get("secret").map(|v| !v.is_empty()).unwrap_or(false);
    Ok(Res::ok(WeComConfigVo {
        enabled: attrs.get("enabled").map(|v| v == "true"),
        corp_id: attrs.get("corpId").cloned(),
        agent_id: attrs.get("agentId").cloned(),
        secret: Some(String::new()), // 敏感字段不返回
        configured: Some(configured),
    }))
}

/// 更新企微配置
#[tauri::command(rename_all = "camelCase")]
pub async fn update_wecom_config(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    config: WeComConfigVo,
) -> Result<Res<WeComConfigVo>, AppError> {
    let mut attrs = get_channel_attributes(&state, "wecom").await;
    if let Some(v) = &config.enabled { attrs.insert("enabled".into(), v.to_string()); }
    if let Some(v) = &config.corp_id { attrs.insert("corpId".into(), v.clone()); }
    if let Some(v) = &config.agent_id { attrs.insert("agentId".into(), v.clone()); }
    if let Some(v) = &config.secret {
        if !v.is_empty() { attrs.insert("secret".into(), v.clone()); }
    }
    let json = serde_json::to_string(&attrs)?;
    upsert_agent_config(&state, "wecomConfig", &json).await?;
    refresh_channel_runtime(&app, &state, "wecom", &attrs).await;
    Ok(Res::ok(config))
}

/// 获取飞书配置
#[tauri::command(rename_all = "camelCase")]
pub async fn get_feishu_config(
    state: State<'_, AppState>,
) -> Result<Res<FeishuConfigVo>, AppError> {
    let attrs = get_channel_attributes(&state, "feishu").await;
    let configured = attrs.get("appId").map(|v| !v.is_empty()).unwrap_or(false);
    Ok(Res::ok(FeishuConfigVo {
        enabled: attrs.get("enabled").map(|v| v == "true"),
        app_id: attrs.get("appId").cloned(),
        app_secret: Some(String::new()), // 敏感字段不返回
        verification_token: Some(String::new()), // 敏感字段不返回
        encrypt_key: Some(String::new()), // 敏感字段不返回
        receive_id_type: attrs.get("receiveIdType").cloned(),
        receive_id: attrs.get("receiveId").cloned(),
        configured: Some(configured),
    }))
}

/// 更新飞书配置
#[tauri::command(rename_all = "camelCase")]
pub async fn update_feishu_config(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    config: FeishuConfigVo,
) -> Result<Res<FeishuConfigVo>, AppError> {
    let mut attrs = get_channel_attributes(&state, "feishu").await;
    if let Some(v) = &config.enabled { attrs.insert("enabled".into(), v.to_string()); }
    if let Some(v) = &config.app_id { attrs.insert("appId".into(), v.clone()); }
    if let Some(v) = &config.app_secret {
        if !v.is_empty() { attrs.insert("appSecret".into(), v.clone()); }
    }
    if let Some(v) = &config.verification_token {
        if !v.is_empty() { attrs.insert("verificationToken".into(), v.clone()); }
    }
    if let Some(v) = &config.encrypt_key {
        if !v.is_empty() { attrs.insert("encryptKey".into(), v.clone()); }
    }
    if let Some(v) = &config.receive_id_type { attrs.insert("receiveIdType".into(), v.clone()); }
    if let Some(v) = &config.receive_id { attrs.insert("receiveId".into(), v.clone()); }
    let json = serde_json::to_string(&attrs)?;
    upsert_agent_config(&state, "feishuConfig", &json).await?;
    refresh_channel_runtime(&app, &state, "feishu", &attrs).await;
    Ok(Res::ok(config))
}

/// 获取微信配置
#[tauri::command(rename_all = "camelCase")]
pub async fn get_weixin_config(
    state: State<'_, AppState>,
) -> Result<Res<WeixinConfigVo>, AppError> {
    let attrs = get_channel_attributes(&state, "weixin").await;
    // 微信凭证由扫码登录写入 channel 表（snake_case），此处回读 account_id/user_id 与配置状态
    let channel_config = state
        .channel_mapper
        .select_by_type("weixin")
        .await
        .ok()
        .flatten()
        .and_then(|po| po.config)
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok());
    let get_str = |key: &str| {
        channel_config
            .as_ref()
            .and_then(|c| c.get(key))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(String::from)
    };
    let configured = get_str("bot_token").is_some();
    Ok(Res::ok(WeixinConfigVo {
        enabled: attrs.get("enabled").map(|v| v == "true"),
        app_id: attrs.get("appId").cloned(),
        app_secret: Some(String::new()),
        base_url: attrs
            .get("baseUrl")
            .or_else(|| attrs.get("base_url"))
            .cloned(),
        account_id: get_str("account_id"),
        user_id: get_str("user_id"),
        configured: Some(configured),
    }))
}

/// 更新微信配置
#[tauri::command(rename_all = "camelCase")]
pub async fn update_weixin_config(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    config: WeixinConfigVo,
) -> Result<Res<WeixinConfigVo>, AppError> {
    let mut attrs = get_channel_attributes(&state, "weixin").await;
    if let Some(v) = &config.enabled { attrs.insert("enabled".into(), v.to_string()); }
    if let Some(v) = &config.app_id { attrs.insert("appId".into(), v.clone()); }
    if let Some(v) = &config.app_secret {
        if !v.is_empty() { attrs.insert("appSecret".into(), v.clone()); }
    }
    if let Some(v) = &config.base_url {
        attrs.insert("baseUrl".into(), v.clone());
        if !v.is_empty() {
            attrs.insert("base_url".into(), v.clone());
        }
    }
    let json = serde_json::to_string(&attrs)?;
    upsert_agent_config(&state, "weixinConfig", &json).await?;
    refresh_channel_runtime(&app, &state, "weixin", &attrs).await;
    Ok(Res::ok(config))
}

/// 获取工具分类（对应 `GET /api/agent/toolCategories`）
///
/// 返回所有工具分类及其包含的工具列表，供前端渲染权限配置树。
/// 对应 Java: `ToolPermissionManager.getToolCategories()` -> `ToolCategoryLoader.getToolCategories()`
#[tauri::command(rename_all = "camelCase")]
pub async fn get_tool_categories(
    state: State<'_, AppState>,
) -> Result<Res<Vec<serde_json::Value>>, AppError> {
    use crab_chatagent::tools::get_tool_categories_metadata;

    let metadata = get_tool_categories_metadata();

    let mut result: Vec<serde_json::Value> = metadata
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

    // 动态追加已连接 MCP Server 的工具分类（category_id = mcp:<serverId>）
    // 工具名去重逻辑与运行时（crab-chatagent build_categories）保持一致，
    // 保证权限树中的 DENY/ASK 配置能对上实际注册的工具名
    let mut seen_names = std::collections::HashSet::new();
    for server in state.mcp_runtime.list_connected_servers() {
        let tools: Vec<serde_json::Value> = state
            .mcp_runtime
            .list_tools(&server.id)
            .unwrap_or_default()
            .iter()
            .map(|t| {
                let display_name = crab_chatagent::tools::dedup_display_name(
                    &mut seen_names,
                    &server.id,
                    crab_chatagent::tools::mcp_display_name(&server.id, &server.name, &t.name),
                );
                serde_json::json!({
                    "name": display_name,
                    "description": t.description.clone().unwrap_or_default(),
                })
            })
            .collect();
        if tools.is_empty() {
            continue;
        }
        result.push(serde_json::json!({
            "categoryId": format!("mcp:{}", server.id),
            "categoryName": format!("MCP: {}", server.name),
            "description": server.description.clone().unwrap_or_default(),
            "tools": tools,
        }));
    }

    Ok(Res::ok(result))
}

/// 获取工具权限配置
#[tauri::command(rename_all = "camelCase")]
pub async fn get_tool_permissions(
    state: State<'_, AppState>,
) -> Result<Res<serde_json::Value>, AppError> {
    let permissions = get_config_str(&state, "toolPermissions")
        .await
        .unwrap_or_else(|| "{}".into());
    let map: serde_json::Value = serde_json::from_str(&permissions).unwrap_or(serde_json::json!({}));
    // 旧工具名 key 迁移（replaceFileContent→editFileByReplace，writeFileRange 残留删除）
    let map = crate::config::handler_context::ops_handlers::migrate_tool_permissions_value(map);
    Ok(Res::ok(map))
}

/// 更新工具权限配置
#[tauri::command(rename_all = "camelCase")]
pub async fn update_tool_permissions(
    state: State<'_, AppState>,
    permissions: serde_json::Value,
) -> Result<Res<serde_json::Value>, AppError> {
    let json = serde_json::to_string(&permissions)?;
    upsert_agent_config(&state, "toolPermissions", &json).await?;
    Ok(Res::ok(permissions))
}

/// 启动微信扫码登录
#[tauri::command(rename_all = "camelCase")]
pub async fn start_weixin_qr_login(
    state: State<'_, AppState>,
) -> Result<Res<WeixinQrLoginVo>, AppError> {
    let attrs = get_channel_attributes(&state, "weixin").await;
    let base_url = attrs
        .get("baseUrl")
        .cloned()
        .or_else(|| attrs.get("base_url").cloned())
        .unwrap_or_default();

    // baseUrl 未配置时使用 SDK 官方默认协议服务地址（ilinkai.weixin.qq.com），
    // 如需连接自建微信协议网关再在微信渠道配置中填写
    if base_url.is_empty() {
        tracing::info!("[agent_config] 微信渠道未配置 baseUrl，使用 SDK 官方默认协议服务地址");
    }

    let existing_config = state
        .channel_mapper
        .select_by_type("weixin")
        .await
        .ok()
        .flatten()
        .and_then(|po| po.config)
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok());

    let (bot_token, account_id, user_id, get_updates_buf) = match &existing_config {
        Some(cfg) => (
            cfg.get("bot_token").and_then(|v| v.as_str()).map(String::from),
            cfg.get("account_id").and_then(|v| v.as_str()).map(String::from),
            cfg.get("user_id").and_then(|v| v.as_str()).map(String::from),
            cfg.get("get_updates_buf").and_then(|v| v.as_str()).map(String::from),
        ),
        None => (None, None, None, None),
    };

    let weixin_config = crab_channels::weixin::WeixinConfig {
        base_url,
        bot_token,
        account_id,
        user_id,
        get_updates_buf,
    };

    let (uuid, qr_url) = state
        .weixin_qr_login_manager
        .start_login(DEFAULT_AGENT_ID, weixin_config)
        .await
        .map_err(AppError::Business)?;

    Ok(Res::ok(WeixinQrLoginVo { uuid, qr_url }))
}

/// 获取微信扫码登录状态
#[tauri::command(rename_all = "camelCase")]
pub async fn get_weixin_qr_login_status(
    state: State<'_, AppState>,
) -> Result<Res<WeixinQrLoginStatusVo>, AppError> {
    let (status, uuid) = match state
        .weixin_qr_login_manager
        .get_status(DEFAULT_AGENT_ID)
        .await
    {
        Some((s, u)) => (s, Some(u)),
        None => return Ok(Res::ok(WeixinQrLoginStatusVo {
            status: "not_started".into(),
            uuid: None,
        })),
    };

    let status_str = match status {
        crab_channels::weixin::qr_login::QrLoginStatus::Idle => "not_started",
        crab_channels::weixin::qr_login::QrLoginStatus::WaitingForScan(_) => "waiting",
        crab_channels::weixin::qr_login::QrLoginStatus::Scanned => "scanned",
        crab_channels::weixin::qr_login::QrLoginStatus::Success => "success",
        crab_channels::weixin::qr_login::QrLoginStatus::Failed(_) => "failed",
        crab_channels::weixin::qr_login::QrLoginStatus::Cancelled => "cancelled",
    };

    Ok(Res::ok(WeixinQrLoginStatusVo {
        status: status_str.into(),
        uuid,
    }))
}

/// 获取微信扫码登录二维码图片（对应 Java `GET /api/agentConfig/weixin/qr-login/image`）
///
/// 返回 base64 编码的 PNG 图片数据
#[tauri::command(rename_all = "camelCase")]
pub async fn get_weixin_qr_login_image(
    state: State<'_, AppState>,
) -> Result<Res<String>, AppError> {
    let (status, _uuid) = match state
        .weixin_qr_login_manager
        .get_status(DEFAULT_AGENT_ID)
        .await
    {
        Some((s, u)) => (s, u),
        None => return Err(AppError::Business("扫码登录尚未启动".into())),
    };

    let qr_url = match status {
        crab_channels::weixin::qr_login::QrLoginStatus::WaitingForScan(url) => url,
        crab_channels::weixin::qr_login::QrLoginStatus::Idle => {
            return Err(AppError::Business("扫码登录尚未启动".into()));
        }
        crab_channels::weixin::qr_login::QrLoginStatus::Scanned => {
            return Err(AppError::Business("二维码已扫描，等待确认".into()));
        }
        crab_channels::weixin::qr_login::QrLoginStatus::Success => {
            return Err(AppError::Business("已登录成功".into()));
        }
        crab_channels::weixin::qr_login::QrLoginStatus::Failed(msg) => {
            return Err(AppError::Business(format!("扫码登录失败: {msg}")));
        }
        crab_channels::weixin::qr_login::QrLoginStatus::Cancelled => {
            return Err(AppError::Business("扫码登录已取消".into()));
        }
    };

    if qr_url.is_empty() {
        return Err(AppError::Business("二维码内容为空".into()));
    }

    let qr_image = crab_channels::weixin::qr_decode::extract_qr_image(&qr_url)
        .await
        .map_err(|e| AppError::Business(format!("解析二维码图片失败: {e}")))?;

    let data_uri = crab_channels::weixin::qr_decode::to_data_uri(&qr_image);

    Ok(Res::ok(data_uri))
}

// ==================== 辅助函数 ====================

/// 读取 system_config 配置值
pub(crate) async fn get_config_str(state: &AppState, key: &str) -> Option<String> {
    state
        .system_config_mapper
        .select_by_key(key)
        .await
        .ok()
        .flatten()
        .and_then(|c| c.config_value)
}

/// upsert system_config 配置项（原 ai_agent_config 的等价能力并入系统配置）
pub(crate) async fn upsert_agent_config(
    state: &AppState,
    key: &str,
    value: &str,
) -> Result<(), AppError> {
    let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
    if let Some(mut po) = state
        .system_config_mapper
        .select_by_key(key)
        .await?
    {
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
    // 同步刷新缓存，避免读到旧值
    state.refresh_config_cache().await;
    Ok(())
}

async fn get_channel_attributes(
    state: &AppState,
    channel_type: &str,
) -> std::collections::HashMap<String, String> {
    let key = format!("{}Config", channel_type);
    get_config_str(state, &key)
        .await
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or_default()
}

/// 刷新渠道运行时
///
/// 对应 Java: `ChannelRuntime.refreshWecom/refreshFeishu/refreshWeixin(agentId)`
///
/// 配置更新后调用：
/// - 如果渠道未启用，停止运行中的实例
/// - 如果渠道已启用，停止旧实例并用新配置创建并启动新实例
async fn refresh_channel_runtime(
    app: &tauri::AppHandle,
    state: &AppState,
    channel_type: &str,
    attrs: &std::collections::HashMap<String, String>,
) {
    let agent_id = DEFAULT_AGENT_ID;
    let enabled = attrs
        .get("enabled")
        .map(|v| v == "true")
        .unwrap_or(false);

    if !enabled {
        if state
            .channel_runtime
            .is_running(agent_id, channel_type)
            .await
        {
            if let Err(e) = state
                .channel_runtime
                .stop_channel(agent_id, channel_type)
                .await
            {
                tracing::error!(
                    "停止渠道失败: type={}, error={}",
                    channel_type,
                    e
                );
            }
        }
        return;
    }

    let config = match channel_type {
        "wecom" => {
            let bot_id = attrs
                .get("agentId")
                .or_else(|| attrs.get("botId"))
                .cloned()
                .unwrap_or_default();
            let secret = attrs.get("secret").cloned().unwrap_or_default();
            ChannelConfig::WeCom(WeComConfig {
                bot_id,
                secret,
                scene: None,
                plug_version: None,
                ws_url: None,
                welcome_text: None,
                reconnect_interval: None,
                max_reconnect_attempts: None,
                heartbeat_interval: None,
                request_timeout: None,
            })
        }
        "feishu" => {
            let app_id = attrs.get("appId").cloned().unwrap_or_default();
            let app_secret = attrs.get("appSecret").cloned().unwrap_or_default();
            let verification_token = attrs
                .get("verificationToken")
                .cloned()
                .unwrap_or_default();
            let encrypt_key = attrs.get("encryptKey").cloned().unwrap_or_default();
            let receive_id_type = attrs.get("receiveIdType").cloned();
            let receive_id = attrs.get("receiveId").cloned();
            ChannelConfig::Feishu(FeishuConfig {
                app_id,
                app_secret,
                verification_token,
                encrypt_key,
                receive_id_type,
                receive_id,
            })
        }
        "weixin" => {
            let base_url = attrs.get("baseUrl").cloned().unwrap_or_default();
            let (bot_token, account_id, user_id, get_updates_buf) = match state
                .channel_mapper
                .select_by_type("weixin")
                .await
                .ok()
                .flatten()
                .and_then(|po| po.config)
                .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
            {
                Some(cfg) => (
                    cfg.get("bot_token").and_then(|v| v.as_str()).map(String::from),
                    cfg.get("account_id").and_then(|v| v.as_str()).map(String::from),
                    cfg.get("user_id").and_then(|v| v.as_str()).map(String::from),
                    cfg.get("get_updates_buf").and_then(|v| v.as_str()).map(String::from),
                ),
                None => (None, None, None, None),
            };
            ChannelConfig::Weixin(WeixinConfig {
                base_url,
                bot_token,
                account_id,
                user_id,
                get_updates_buf,
            })
        }
        _ => return,
    };

    let handler: Arc<dyn ChannelHandler> =
        Arc::new(AgentChannelHandler::new(app.clone(), state.extract_run_data()));
    if let Err(e) = state
        .channel_runtime
        .restart_channel(agent_id, &config, handler)
        .await
    {
        tracing::error!(
            "重启渠道失败: type={}, error={}",
            channel_type,
            e
        );
    }
}
