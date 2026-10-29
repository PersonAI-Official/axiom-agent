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
use crab_channels::weixin::{channel_enabled, WeixinConfig};
use crab_channels::{
    attr_flag, CHANNEL_DISPLAY_CONFIG_KEY, SHOW_THINKING_SUMMARY_KEY,
    SHOW_THINKING_SUMMARY_KEY_SNAKE, SHOW_TOOL_PROGRESS_KEY, SHOW_TOOL_PROGRESS_KEY_SNAKE,
};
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
    pub verification_token_configured: Option<bool>,
    pub encrypt_key_configured: Option<bool>,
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
    pub client_running: Option<bool>,
    /// 运行期最近一次失败原因（Token 失效、客户端启动/发送失败），前端「运行异常」直接展示
    pub runtime_error: Option<String>,
    /// 会话是否已失效（需重新扫码）：Token 仍在 ≠ 会话可用，前端据此替换「已绑定」文案
    pub session_expired: Option<bool>,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct WeixinQrLoginStatusVo {
    pub status: String,
    pub uuid: Option<String>,
    pub qr_url: Option<String>,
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
    // 前端用于判断 Secret 是否已配置（留空则沿用），因此只看 secret 本身
    let configured = attrs.get("secret").map(|v| !v.is_empty()).unwrap_or(false);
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
    if let Err(e) = refresh_channel_runtime(&app, &state, "wecom", &attrs).await {
        tracing::error!("企微渠道启动失败: {e}");
    }
    Ok(Res::ok(config))
}

/// 获取飞书配置
#[tauri::command(rename_all = "camelCase")]
pub async fn get_feishu_config(
    state: State<'_, AppState>,
) -> Result<Res<FeishuConfigVo>, AppError> {
    let attrs = get_channel_attributes(&state, "feishu").await;
    // 敏感值不回显明文，但需回传"是否已配置"，否则前端会误判为未配置而强制重新输入
    let non_empty = |key: &str| attrs.get(key).map(|v| !v.is_empty()).unwrap_or(false);
    Ok(Res::ok(FeishuConfigVo {
        enabled: attrs.get("enabled").map(|v| v == "true"),
        app_id: attrs.get("appId").cloned(),
        app_secret: Some(String::new()), // 敏感字段不返回
        verification_token: Some(String::new()), // 敏感字段不返回
        encrypt_key: Some(String::new()), // 敏感字段不返回
        receive_id_type: attrs.get("receiveIdType").cloned(),
        receive_id: attrs.get("receiveId").cloned(),
        configured: Some(non_empty("appSecret")),
        verification_token_configured: Some(non_empty("verificationToken")),
        encrypt_key_configured: Some(non_empty("encryptKey")),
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
    if let Err(e) = refresh_channel_runtime(&app, &state, "feishu", &attrs).await {
        tracing::error!("飞书渠道启动失败: {e}");
    }
    Ok(Res::ok(config))
}

/// 获取微信配置
#[tauri::command(rename_all = "camelCase")]
pub async fn get_weixin_config(
    state: State<'_, AppState>,
) -> Result<Res<WeixinConfigVo>, AppError> {
    let attrs = get_channel_attributes(&state, "weixin").await;
    let configured = !get_weixin_attr(&attrs, "botToken", "bot_token").is_empty();
    let client_running = state
        .channel_runtime
        .is_running(DEFAULT_AGENT_ID, "weixin")
        .await;
    let runtime_error = state
        .channel_runtime
        .last_error(DEFAULT_AGENT_ID, "weixin")
        .await;
    let session_expired = state
        .channel_runtime
        .session_expired(DEFAULT_AGENT_ID, "weixin")
        .await;
    Ok(Res::ok(WeixinConfigVo {
        enabled: Some(channel_enabled(&attrs)),
        app_id: attrs.get("appId").cloned(),
        app_secret: Some(String::new()),
        base_url: Some(get_weixin_base_url(&attrs)),
        account_id: Some(get_weixin_attr(&attrs, "accountId", "account_id")),
        user_id: Some(get_weixin_attr(&attrs, "userId", "user_id")),
        configured: Some(configured),
        client_running: Some(client_running),
        runtime_error,
        session_expired: Some(session_expired),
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
    // 启用时若客户端起不来（缺 bot_token、Token 失效等），必须让调用方拿到失败，
    // 否则前端只看到「配置已保存」而渠道一直不运行 —— 这正是「配置正确却收发不了」的观感来源
    if let Err(e) = refresh_channel_runtime(&app, &state, "weixin", &attrs).await {
        return Err(AppError::Business(format!(
            "微信配置已保存，但渠道客户端启动失败：{e}"
        )));
    }
    // 回读运行期真实状态再返回：入参 VO 里这几个字段可能是 null/旧值，
    // 若原样回显会让前端在「刚保存」的瞬间显示错误的绑定/失效状态
    let mut vo = config;
    vo.client_running = Some(
        state
            .channel_runtime
            .is_running(DEFAULT_AGENT_ID, "weixin")
            .await,
    );
    vo.session_expired = Some(
        state
            .channel_runtime
            .session_expired(DEFAULT_AGENT_ID, "weixin")
            .await,
    );
    vo.runtime_error = state
        .channel_runtime
        .last_error(DEFAULT_AGENT_ID, "weixin")
        .await;
    Ok(Res::ok(vo))
}

// ==================== 渠道通用「消息展示」配置（与具体渠道无关） ====================

/// 渠道通用展示配置 VO：`Option<bool>` 语义 —— 缺失不覆盖 / 按 false 回读
///
/// `serde(default)` 让**线上缺字段**也解析成功（缺失 ⇒ `None` ⇒ 不覆盖），
/// 与契约「缺失不覆盖」一致。
#[derive(Debug, Deserialize, Serialize, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ChannelDisplayConfigVo {
    /// 「展示思考摘要」（**默认 false**）
    pub show_thinking_summary: Option<bool>,
    /// 「展示工具调用过程」（**默认 false**，与摘要开关相互独立）
    pub show_tool_progress: Option<bool>,
}

/// 读 `system_config.channelDisplayConfig` 属性表
async fn get_display_config_attributes(
    state: &AppState,
) -> std::collections::HashMap<String, String> {
    get_config_str(state, CHANNEL_DISPLAY_CONFIG_KEY)
        .await
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or_default()
}

/// 属性表 → VO（缺失/非法一律 false）
fn display_config_vo(attrs: &std::collections::HashMap<String, String>) -> ChannelDisplayConfigVo {
    ChannelDisplayConfigVo {
        show_thinking_summary: Some(attr_flag(
            attrs,
            SHOW_THINKING_SUMMARY_KEY,
            SHOW_THINKING_SUMMARY_KEY_SNAKE,
        )),
        show_tool_progress: Some(attr_flag(
            attrs,
            SHOW_TOOL_PROGRESS_KEY,
            SHOW_TOOL_PROGRESS_KEY_SNAKE,
        )),
    }
}

/// 获取渠道通用展示配置（所有渠道共享：展示思考摘要 / 展示工具调用过程）
#[tauri::command(rename_all = "camelCase")]
pub async fn get_channel_display_config(
    state: State<'_, AppState>,
) -> Result<Res<ChannelDisplayConfigVo>, AppError> {
    let attrs = get_display_config_attributes(&state).await;
    Ok(Res::ok(display_config_vo(&attrs)))
}

/// 更新渠道通用展示配置
///
/// 两个键**相互独立**，只写调用方明确给值的那个（`None` 不覆盖）；
/// **无需重启渠道运行时**：各渠道在**每条入站消息**前实时读
/// `system_config.channelDisplayConfig`（见 `crab_channels::channel_display_config`），
/// 故保存后下一轮回复即生效。
#[tauri::command(rename_all = "camelCase")]
pub async fn update_channel_display_config(
    state: State<'_, AppState>,
    config: ChannelDisplayConfigVo,
) -> Result<Res<ChannelDisplayConfigVo>, AppError> {
    let mut attrs = get_display_config_attributes(&state).await;
    if let Some(v) = &config.show_thinking_summary {
        attrs.insert(SHOW_THINKING_SUMMARY_KEY.into(), v.to_string());
    }
    if let Some(v) = &config.show_tool_progress {
        attrs.insert(SHOW_TOOL_PROGRESS_KEY.into(), v.to_string());
    }
    let json = serde_json::to_string(&attrs)?;
    upsert_agent_config(&state, CHANNEL_DISPLAY_CONFIG_KEY, &json).await?;
    // 回读真实落库态：未传的键返回既有值（而不是调用方传进来的 None）
    let attrs = get_display_config_attributes(&state).await;
    Ok(Res::ok(display_config_vo(&attrs)))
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
    // 旧工具名 key 迁移（replaceFileContent→localEditFileByReplace，writeFileRange 残留删除）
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
    let base_url = get_weixin_base_url(&attrs);

    // baseUrl 未配置时使用 SDK 官方默认协议服务地址（ilinkai.weixin.qq.com），
    // 如需连接自建微信协议网关再在微信渠道配置中填写
    if base_url.is_empty() {
        tracing::info!("[agent_config] 微信渠道未配置 baseUrl，使用 SDK 官方默认协议服务地址");
    }

    let weixin_config = build_weixin_config(&attrs);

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
    app: tauri::AppHandle,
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
            qr_url: None,
        })),
    };

    let (status_str, qr_url) = match status {
        crab_channels::weixin::qr_login::QrLoginStatus::Idle => ("not_started", None),
        crab_channels::weixin::qr_login::QrLoginStatus::WaitingForScan { content, .. } => {
            ("waiting", Some(content))
        }
        crab_channels::weixin::qr_login::QrLoginStatus::Scanned => ("scanned", None),
        crab_channels::weixin::qr_login::QrLoginStatus::Success => ("success", None),
        crab_channels::weixin::qr_login::QrLoginStatus::Failed(_) => ("failed", None),
        crab_channels::weixin::qr_login::QrLoginStatus::Cancelled => ("cancelled", None),
    };

    // 扫码成功后必须把「已绑定」落实成「启用 + 渠道实例在跑」：
    // QrLoginManager 只把 botToken/accountId/userId 落库（qr_login.rs:182/262），
    // `enabled` 仍是扫码前的旧值，且不会创建任何渠道实例 —— 用户看到「已绑定」却始终收不到消息。
    // 重建判据：实例不存在 / 实例用的还是旧 token / 实例已因失效退出后残留（last_error 非空）。
    // 最后一条很关键：botToken 可能是账号级凭据，重新扫码后字符串不变，
    // 若只比 token 就会把「已死的实例」误判为健康，用户重新扫码后依旧收不到消息。
    if status_str == "success" {
        let attrs = get_channel_attributes(&state, "weixin").await;
        let persisted_token = get_weixin_attr(&attrs, "botToken", "bot_token");
        let running_token = state
            .channel_runtime
            .credential_fingerprint(DEFAULT_AGENT_ID, "weixin")
            .await;
        let has_runtime_error = state
            .channel_runtime
            .last_error(DEFAULT_AGENT_ID, "weixin")
            .await
            .is_some();
        if weixin_qr_login_needs_restart(
            &persisted_token,
            running_token.as_deref(),
            has_runtime_error,
        ) {
            if let Err(e) = enable_and_start_weixin(&app, &state).await {
                // 不打断状态轮询：失败原因已由 ChannelRuntime::last_error 记录，
                // 前端在 confirmed 后紧接着的 get_weixin_config 会把它显示为「运行异常」
                tracing::error!("扫码成功后启用微信渠道失败: {e}");
            }
        }
    }

    Ok(Res::ok(WeixinQrLoginStatusVo {
        status: status_str.into(),
        uuid,
        qr_url,
    }))
}

/// 运行中的微信实例是否已使用最新落库的 bot_token
///
/// `running` 为 `None`（没有实例）或与 `persisted` 不一致（旧 token）时返回 `false`。
fn weixin_qr_login_token_matches(persisted: &str, running: Option<&str>) -> bool {
    match running {
        Some(token) => !persisted.is_empty() && token == persisted,
        None => false,
    }
}

/// 扫码成功后是否需要（重新）启用并启动微信渠道
///
/// - 落库 token 为空 → 没有可用凭据，不启动；
/// - 实例不存在 / 实例用旧 token → 需要启动；
/// - 实例凭据一致但**已记录运行期错误**（Token 失效后长轮询已退出，实例残留在表中）→ 仍需重建，
///   否则「重新扫码后依旧收不到消息」。
fn weixin_qr_login_needs_restart(
    persisted: &str,
    running: Option<&str>,
    has_runtime_error: bool,
) -> bool {
    if persisted.is_empty() {
        return false;
    }
    !weixin_qr_login_token_matches(persisted, running) || has_runtime_error
}

/// 落库 `enabled=true` 并按最新配置启动微信渠道
async fn enable_and_start_weixin(
    app: &tauri::AppHandle,
    state: &AppState,
) -> std::result::Result<(), String> {
    let mut attrs = get_channel_attributes(state, "weixin").await;
    attrs.insert("enabled".into(), "true".into());
    let json = serde_json::to_string(&attrs).map_err(|e| e.to_string())?;
    upsert_agent_config(state, "weixinConfig", &json)
        .await
        .map_err(|e| e.to_string())?;
    refresh_channel_runtime(app, state, "weixin", &attrs).await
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
        crab_channels::weixin::qr_login::QrLoginStatus::WaitingForScan { content, .. } => content,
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

fn get_weixin_attr(
    attrs: &std::collections::HashMap<String, String>,
    camel: &str,
    snake: &str,
) -> String {
    attrs
        .get(camel)
        .or_else(|| attrs.get(snake))
        .cloned()
        .unwrap_or_default()
}

fn get_weixin_base_url(attrs: &std::collections::HashMap<String, String>) -> String {
    get_weixin_attr(attrs, "baseUrl", "base_url")
}

/// 渠道配置（`system_config.{channel}Config`）→ 微信配置
///
/// 口径统一收敛到 `crab_channels::weixin::WeixinConfig::from_attrs`
/// （camelCase 优先、蛇形兜底、游标兼容历史键 `cursor`），避免两侧解析分叉。
fn build_weixin_config(attrs: &std::collections::HashMap<String, String>) -> WeixinConfig {
    WeixinConfig::from_attrs(attrs)
}

/// 刷新渠道运行时
///
/// 对应 Java: `ChannelRuntime.refreshWecom/refreshFeishu/refreshWeixin(agentId)`
///
/// 配置更新后调用：
/// - 如果渠道未启用，停止运行中的实例
/// - 如果渠道已启用，停止旧实例并用新配置创建并启动新实例
///
/// 返回 `Err` 表示「已启用但渠道实例启动失败」，调用方必须让用户看见，
/// 否则表现为「配置已保存成功、实际没有任何渠道在跑」。
async fn refresh_channel_runtime(
    app: &tauri::AppHandle,
    state: &AppState,
    channel_type: &str,
    attrs: &std::collections::HashMap<String, String>,
) -> std::result::Result<(), String> {
    let agent_id = DEFAULT_AGENT_ID;
    // `enabled` 以字符串存库（bool::to_string()），兼容 1/yes/on 等历史写法
    let enabled = channel_enabled(attrs);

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
        return Ok(());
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
        "weixin" => ChannelConfig::Weixin(build_weixin_config(attrs)),
        _ => return Ok(()),
    };

    let handler: Arc<dyn ChannelHandler> =
        Arc::new(AgentChannelHandler::new(app.clone(), state.extract_run_data()));
    state
        .channel_runtime
        .restart_channel(agent_id, &config, handler)
        .await
        .map_err(|e| {
            tracing::error!(
                "重启渠道失败: type={}, error={}",
                channel_type,
                e
            );
            e.to_string()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// task-84：渠道通用展示开关走 `system_config.channelDisplayConfig`，两个键互不联动，
    /// 且 `Option` 语义正确（**未传的键不被覆盖**）
    ///
    /// **必须 multi_thread**：`AppState::new` 内部用 `block_in_place`（见 `config/app_state.rs`），
    /// current_thread 运行时下会 panic —— 与 chat_commands / app_state 既有用例同款写法。
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn channel_display_switches_persist_and_stay_independent() {
        use tauri::Manager;

        let db = crab_storage::DbPool::open_in_memory().unwrap();
        db.query(|conn| {
            conn.execute_batch(
                "CREATE TABLE system_config (\
                     id VARCHAR(60) PRIMARY KEY,\
                     config_key VARCHAR(300) NOT NULL UNIQUE,\
                     config_value TEXT,\
                     config_desc VARCHAR(500),\
                     create_time DATETIME DEFAULT CURRENT_TIMESTAMP,\
                     update_time DATETIME DEFAULT CURRENT_TIMESTAMP\
                 );",
            )?;
            Ok(())
        })
        .await
        .unwrap();
        let dir = std::env::temp_dir().join("axiom-channel-display-config-test");
        std::fs::create_dir_all(&dir).unwrap();
        let app = tauri::test::mock_builder()
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .unwrap();
        app.manage(AppState::new(db, dir.clone(), dir));

        // 1) 配置段缺失 ⇒ 两个开关都按 false 回读（不得当 true）
        let defaults = get_channel_display_config(app.state::<AppState>())
            .await
            .unwrap()
            .data
            .unwrap();
        assert_eq!(defaults.show_thinking_summary, Some(false), "摘要开关默认关闭");
        assert_eq!(defaults.show_tool_progress, Some(false), "进度开关默认关闭");

        // 2) 只开摘要（进度字段不传）⇒ 摘要 true、进度不受影响
        let updated = update_channel_display_config(
            app.state::<AppState>(),
            ChannelDisplayConfigVo {
                show_thinking_summary: Some(true),
                show_tool_progress: None,
            },
        )
        .await
        .unwrap()
        .data
        .unwrap();
        assert_eq!(updated.show_thinking_summary, Some(true), "摘要开关已持久化为 true");
        assert_eq!(updated.show_tool_progress, Some(false), "进度开关不受影响");

        // 3) 只开进度（摘要字段不传）⇒ 进度 true、**摘要保持 true（缺失不覆盖）**
        let updated = update_channel_display_config(
            app.state::<AppState>(),
            ChannelDisplayConfigVo {
                show_thinking_summary: None,
                show_tool_progress: Some(true),
            },
        )
        .await
        .unwrap()
        .data
        .unwrap();
        assert_eq!(updated.show_thinking_summary, Some(true), "未传的键不得被覆盖");
        assert_eq!(updated.show_tool_progress, Some(true), "进度开关已持久化为 true");

        // 4) 只关摘要 ⇒ 摘要 false、进度仍 true（互不联动）
        let updated = update_channel_display_config(
            app.state::<AppState>(),
            ChannelDisplayConfigVo {
                show_thinking_summary: Some(false),
                show_tool_progress: None,
            },
        )
        .await
        .unwrap()
        .data
        .unwrap();
        assert_eq!(updated.show_thinking_summary, Some(false), "摘要开关已关闭");
        assert_eq!(updated.show_tool_progress, Some(true), "进度开关不受影响");

        // 5) 再读一次（不靠回显）⇒ 与上面一致，确认真落库
        let reread = get_channel_display_config(app.state::<AppState>())
            .await
            .unwrap()
            .data
            .unwrap();
        assert_eq!(reread.show_thinking_summary, Some(false));
        assert_eq!(reread.show_tool_progress, Some(true));
    }

    /// 扫码成功后是否需要（重建）渠道实例
    #[test]
    fn qr_login_success_triggers_channel_start() {
        // 没有任何实例：必须启动（否则「已绑定」但没有任何轮询在跑）
        assert!(weixin_qr_login_needs_restart("tok-new", None, false));
        // 实例持有旧 token（重新扫码换 token）：必须用新凭据重建
        assert!(weixin_qr_login_needs_restart("tok-new", Some("tok-old"), false));
        // 实例已用最新 token 且健康：幂等跳过，避免每次状态轮询都重启渠道
        assert!(!weixin_qr_login_needs_restart("tok-new", Some("tok-new"), false));
        // 落库 token 为空：没有可用凭据，不启动
        assert!(!weixin_qr_login_needs_restart("", None, false));
        assert!(!weixin_qr_login_needs_restart("", Some(""), false));
        // 关键回归：botToken 可能是账号级凭据，重新扫码后字符串不变；
        // 此时实例因 Token 失效已退出但残留在表中，只看 token 会误判为健康
        assert!(weixin_qr_login_needs_restart("tok-new", Some("tok-new"), true));
        assert!(weixin_qr_login_needs_restart("tok-new", Some("tok-old"), true));
    }

    /// `enabled` 以字符串落库：只有 true/1/yes/on 视为启用
    #[test]
    fn enabled_attribute_gate() {
        let mut attrs = std::collections::HashMap::new();
        assert!(!channel_enabled(&attrs));
        attrs.insert("enabled".into(), "false".into());
        assert!(!channel_enabled(&attrs));
        attrs.insert("enabled".into(), "true".into());
        assert!(channel_enabled(&attrs));
    }

    /// `get_weixin_config` 返回体必须带 `sessionExpired` 字段（前端据此替换「已绑定」文案）
    ///
    /// 契约测试：字段名走 camelCase，且 false 也必须出现（前端按 `Boolean(res?.sessionExpired)`
    /// 读取；字段缺失与 false 在 JS 侧等价，但显式返回可避免前端改动时误判）。
    #[test]
    fn weixin_config_vo_exposes_session_expired_as_camel_case() {
        let vo = WeixinConfigVo {
            enabled: Some(true),
            app_id: None,
            app_secret: None,
            base_url: None,
            account_id: None,
            user_id: None,
            configured: Some(true),
            client_running: Some(true),
            runtime_error: None,
            session_expired: Some(false),
        };
        let value = serde_json::to_value(&vo).expect("序列化 WeixinConfigVo");
        assert_eq!(value["sessionExpired"], serde_json::json!(false));
        assert!(
            value.get("sessionExpired").is_some(),
            "sessionExpired 字段必须存在: {value}"
        );
    }
}
