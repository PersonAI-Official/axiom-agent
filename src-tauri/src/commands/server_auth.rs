//! 授权认证 Tauri 命令 — 对应 Java: `ServerAuthController`

use serde::{Deserialize, Serialize};
use tauri::State;
use crab_serverapi::auth::{LoginClient, SessionRequest};
use crate::config::AppState;
use crate::error::{AppError, Res};

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ServerAuthConfigVo {
    pub configured: bool,
    pub logged_in: bool,
    pub base_url: Option<String>,
    pub client_name: Option<String>,
    pub authorized_client_id: Option<String>,
    pub authorized_client_name: Option<String>,
}
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ServerAuthTokenStatusVo { pub has_token: bool, pub valid: bool, pub expired: bool }

/// 首屏引导聚合状态：一次 IPC 返回 systemId + 登录态 + token 状态，
/// 替代 get_system_id / get_server_auth_status / get_token_status 的首屏串行调用
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapStatusVo {
    pub system_id: String,
    pub logged_in: bool,
    pub has_token: bool,
    pub token_valid: bool,
    pub expired: bool,
}
#[derive(Debug, Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct ServerAuthSessionVo {
    pub session_id: String,
    pub client_id: Option<String>,
    pub client_name: Option<String>,
    pub status: String,
    pub login_url: Option<String>,
    pub token: Option<String>,
    pub refresh_token: Option<String>,
    pub public_key: Option<String>,
    pub expires_at: Option<String>,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ServerAuthAccountInfoVo { pub username: String, pub vip_level: i32, pub remaining_tokens: i64 }
#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct SaveServerAuthResultVo {
    pub token: Option<String>,
    pub refresh_token: Option<String>,
    pub public_key: Option<String>,
    pub base_url: Option<String>,
    pub client_id: Option<String>,
    pub client_name: Option<String>,
}

#[tauri::command(rename_all = "camelCase")]
pub async fn get_server_auth_status(state: State<'_, AppState>) -> Result<Res<ServerAuthConfigVo>, AppError> {
    let base_url = state.get_config_value("serverurl").await;
    let configured = base_url.as_ref().map(|v| !v.is_empty()).unwrap_or(false);
    let token = state.get_config_value("serverAuthToken").await;
    let logged_in = token.as_ref().map(|v| !v.is_empty()).unwrap_or(false);
    let client_name = state.get_config_value("serverAuthClientName").await;
    let authorized_client_id = state.get_config_value("serverAuthClientId").await;
    let authorized_client_name = state.get_config_value("serverAuthClientName").await;
    Ok(Res::ok(ServerAuthConfigVo {
        configured,
        logged_in,
        base_url,
        client_name,
        authorized_client_id,
        authorized_client_name,
    }))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn get_token_status(state: State<'_, AppState>) -> Result<Res<ServerAuthTokenStatusVo>, AppError> {
    let token = state.get_config_value("serverAuthToken").await;
    let has_token = token.as_ref().map(|v| !v.is_empty()).unwrap_or(false);
    let valid = has_token;
    Ok(Res::ok(ServerAuthTokenStatusVo { has_token, valid, expired: false }))
}

/// 首屏引导聚合状态（对应前端启动链路：systemId + 登录态 + token 状态一次返回）
#[tauri::command(rename_all = "camelCase")]
pub async fn get_bootstrap_status(state: State<'_, AppState>) -> Result<Res<BootstrapStatusVo>, AppError> {
    let system_id = crate::commands::config::resolve_system_id(&state).await;
    let token = state.get_config_value("serverAuthToken").await;
    let has_token = token.as_ref().map(|v| !v.is_empty()).unwrap_or(false);
    Ok(Res::ok(BootstrapStatusVo {
        system_id,
        logged_in: has_token,
        has_token,
        token_valid: has_token,
        expired: false,
    }))
}

/// 从 system_config 读取 serverurl，构建 LoginClient
async fn build_login_client(state: &AppState) -> Result<LoginClient, AppError> {
    let server_url = state.get_config_value("serverurl").await
        .ok_or_else(|| AppError::Validation("服务端基础地址未配置".into()))?;
    let login_client = LoginClient::new(&server_url)
        .map_err(|e| AppError::Validation(format!("创建登录客户端失败: {}", e)))?;
    Ok(login_client)
}

/// 将 crab-serverapi Session 转换为 VO
fn session_to_vo(session: &crab_serverapi::auth::Session, login_url: Option<String>) -> ServerAuthSessionVo {
    ServerAuthSessionVo {
        session_id: session.session_id.clone(),
        client_id: session.client_id.clone(),
        client_name: session.client_name.clone(),
        status: session.status.clone(),
        login_url,
        token: session.token.clone(),
        refresh_token: session.refresh_token.clone(),
        public_key: session.public_key.clone(),
        expires_at: session.expires_at.clone(),
    }
}

#[tauri::command(rename_all = "camelCase")]
pub async fn create_auth_session(state: State<'_, AppState>) -> Result<Res<ServerAuthSessionVo>, AppError> {
    let login_client = build_login_client(&state).await?;

    let system_id = crate::commands::config::resolve_system_id(&state).await;
    let req = SessionRequest {
        client_id: None,
        client_name: format!("axiom-agent-desktop-{system_id}"),
        callback_url: None,
    };

    let session = login_client.create_session(&req).await
        .map_err(|e| AppError::Validation(format!("创建登录会话失败: {}", e)))?;

    let login_url = login_client.build_login_url(
        &session.session_id,
        Some(LoginClient::detect_os_type()),
        Some(&LoginClient::detect_computer_name()),
    );

    tracing::info!("[server_auth] create_auth_session session_id={}, login_url={}", session.session_id, login_url);
    Ok(Res::ok(session_to_vo(&session, Some(login_url))))
}

/// 查询登录会话状态
#[tauri::command(rename_all = "camelCase")]
pub async fn get_auth_session(
    state: State<'_, AppState>,
    session_id: String,
) -> Result<Res<ServerAuthSessionVo>, AppError> {
    let login_client = build_login_client(&state).await?;

    let session = login_client.get_session(&session_id).await
        .map_err(|e| AppError::Validation(format!("查询登录会话失败: {}", e)))?;

    tracing::info!("[server_auth] get_auth_session session_id={}, status={}, client_id={:?}", session.session_id, session.status, session.client_id);
    Ok(Res::ok(session_to_vo(&session, None)))
}

/// 取消登录会话
#[tauri::command(rename_all = "camelCase")]
pub async fn cancel_auth_session(
    state: State<'_, AppState>,
    session_id: String,
) -> Result<Res<bool>, AppError> {
    let login_client = build_login_client(&state).await?;

    login_client.cancel_session(&session_id).await
        .map_err(|e| AppError::Validation(format!("取消登录会话失败: {}", e)))?;

    tracing::info!("[server_auth] cancel_auth_session session_id={}", session_id);
    Ok(Res::ok(true))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn save_auth_result(state: State<'_, AppState>, req: SaveServerAuthResultVo) -> Result<Res<bool>, AppError> {
    tracing::info!("[server_auth] save_auth_result token={}, refresh_token={}, public_key={}, client_id={:?}, client_name={:?}, base_url={}",
        req.token.as_ref().map(|t| if t.is_empty() { "<empty>" } else { "***" }).unwrap_or("<none>"),
        req.refresh_token.as_ref().map(|_| "***").unwrap_or("<none>"),
        req.public_key.as_ref().map(|k| if k.is_empty() { "<empty>" } else { "***" }).unwrap_or("<none>"),
        req.client_id,
        req.client_name,
        req.base_url.as_deref().unwrap_or("<none>"),
    );
    if let Some(t) = req.token { upsert_sys_config(&state, "serverAuthToken", &t).await?; }
    if let Some(r) = req.refresh_token { upsert_sys_config(&state, "serverAuthRefreshToken", &r).await?; }
    if let Some(p) = req.public_key { upsert_sys_config(&state, "serverAuthPublicKey", &p).await?; }
    if let Some(u) = req.base_url { upsert_sys_config(&state, "serverAuthBaseUrl", &u).await?; }
    if let Some(id) = req.client_id { upsert_sys_config(&state, "serverAuthClientId", &id).await?; }
    if let Some(n) = req.client_name { upsert_sys_config(&state, "serverAuthClientName", &n).await?; }
    state.refresh_config_cache().await;
    Ok(Res::ok(true))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn logout_server_auth(state: State<'_, AppState>) -> Result<Res<bool>, AppError> {
    // 删除授权相关的 system_config
    state.system_config_mapper.delete_by_key("serverAuthToken").await?;
    state.system_config_mapper.delete_by_key("serverAuthRefreshToken").await?;
    state.system_config_mapper.delete_by_key("serverAuthPublicKey").await?;
    state.system_config_mapper.delete_by_key("serverAuthClientId").await?;

    // 删除 secret_key 中的 clientName
    state.secret_key_mapper.delete_by_name("ServerClientName").await?;

    state.refresh_config_cache().await;
    tracing::info!("[server_auth] logout completed");
    Ok(Res::ok(true))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn refresh_auth_token(state: State<'_, AppState>) -> Result<Res<bool>, AppError> {
    let login_client = build_login_client(&state).await?;

    let refresh_token = state.get_config_value("serverAuthRefreshToken").await
        .ok_or_else(|| AppError::Business("refresh_token不存在".into()))?;

    let result = login_client.refresh_token(&refresh_token).await
        .map_err(|e| AppError::Business(format!("刷新Token失败: {}", e)))?;

    // 保存新的 token 和 refresh_token
    upsert_sys_config(&state, "serverAuthToken", &result.token).await?;
    if let Some(rt) = &result.refresh_token {
        upsert_sys_config(&state, "serverAuthRefreshToken", rt).await?;
    }
    state.refresh_config_cache().await;

    tracing::info!("[server_auth] token refreshed successfully");
    Ok(Res::ok(true))
}

/// 获取账户信息
#[tauri::command(rename_all = "camelCase")]
pub async fn get_account_info(state: State<'_, AppState>) -> Result<Res<ServerAuthAccountInfoVo>, AppError> {
    let base_url = state.get_config_value("serverurl").await
        .ok_or_else(|| AppError::Business("服务端基础地址未配置".into()))?;

    let token = state.get_config_value("serverAuthToken").await
        .ok_or_else(|| AppError::Business("客户端授权token不存在".into()))?;
    let client_id = state.get_config_value("serverAuthClientId").await
        .ok_or_else(|| AppError::Business("客户端授权client_id不存在".into()))?;

    // 网关返回 remaining_tokens 为浮点数（如 99834077.2466）时，
    // SDK AccountClient 的 i64 严格反序列化会失败，这里直接请求并做宽松数值解析
    //（请求路径与 SDK build_api_url 一致：{serverBaseUrl}/api/v1/account/info）
    let url = format!("{}/api/v1/account/info", base_url.trim().trim_end_matches('/'));
    let resp = reqwest::Client::new()
        .get(&url)
        .bearer_auth(&token)
        .header("X-Client-Id", &client_id)
        .header("X-Product-Code", crate::updater::PRODUCT_CODE)
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await
        .map_err(|e| AppError::Business(format!("获取账户信息失败: {e}")))?;

    let body: serde_json::Value = resp.json().await
        .map_err(|e| AppError::Business(format!("获取账户信息响应解析失败: {e}")))?;

    let code = body.get("code").and_then(|v| v.as_i64()).unwrap_or(-1);
    if code != 0 && code != 200 {
        let msg = body.get("message").and_then(|v| v.as_str()).unwrap_or("获取账户信息失败");
        return Err(AppError::Business(msg.to_string()));
    }
    let info = match body.get("data") {
        Some(data) => parse_account_info(data),
        None => return Err(AppError::Business("获取账户信息响应缺少 data 字段".into())),
    };
    Ok(Res::ok(info))
}

/// 宽松解析网关账户信息 data 段：
/// `remaining_tokens`/`vip_level` 服务端可能返回浮点数，SDK 的 i64 严格反序列化会失败，
/// 这里按数字类型宽松取值（浮点截断取整）
fn parse_account_info(data: &serde_json::Value) -> ServerAuthAccountInfoVo {
    fn as_i64_lax(v: Option<&serde_json::Value>) -> i64 {
        match v {
            Some(v) => v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)).unwrap_or(0),
            None => 0,
        }
    }
    ServerAuthAccountInfoVo {
        username: data.get("username").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
        vip_level: as_i64_lax(data.get("vip_level")) as i32,
        remaining_tokens: as_i64_lax(data.get("remaining_tokens")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 服务端 remaining_tokens 返回浮点数时仍能正确解析（回归）
    #[test]
    fn parse_account_info_tolerates_float_tokens() {
        let data = serde_json::json!({
            "username": "testuser",
            "vip_level": 1,
            "remaining_tokens": 99834077.2466
        });
        let vo = parse_account_info(&data);
        assert_eq!(vo.username, "testuser");
        assert_eq!(vo.vip_level, 1);
        assert_eq!(vo.remaining_tokens, 99834077);
    }

    /// 缺失字段保持默认值
    #[test]
    fn parse_account_info_missing_fields_default() {
        let vo = parse_account_info(&serde_json::json!({ "username": "u" }));
        assert_eq!(vo.username, "u");
        assert_eq!(vo.vip_level, 0);
        assert_eq!(vo.remaining_tokens, 0);
    }
}

async fn upsert_sys_config(state: &AppState, key: &str, value: &str) -> Result<(), AppError> {
    let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
    if let Some(mut po) = state.system_config_mapper.select_by_key(key).await? {
        po.config_value = Some(value.to_string()); po.update_time = Some(now); state.system_config_mapper.update(&po).await?;
    } else {
        let po = crab_storage::SystemConfigPo { id: uuid::Uuid::new_v4().to_string(), config_key: key.to_string(), config_value: Some(value.to_string()), config_desc: None, create_time: Some(now.clone()), update_time: Some(now) };
        state.system_config_mapper.insert(&po).await?;
    }
    Ok(())
}
