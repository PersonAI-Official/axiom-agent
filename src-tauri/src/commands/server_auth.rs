//! 授权认证 Tauri 命令 — 对应 Java: `ServerAuthController`

use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager, State};
use crab_serverapi::auth::{AccountClient, LoginClient, SessionRequest};
use crab_serverapi::base::AuthorizedClientContext;
use crate::config::AppState;
use crate::error::{AppError, Res};

pub(crate) const AUTH_CONFIG_KEYS: [&str; 7] = [
    "serverAuthToken",
    "serverAuthRefreshToken",
    "serverAuthPublicKey",
    "serverAuthClientId",
    "serverAuthClientName",
    "serverAuthBaseUrl",
    "serverAuthRemoteKey",
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuthCredentialSnapshot(Vec<Option<String>>);

/// Capture the persisted auth state so stale in-flight requests cannot clear a new login.
pub async fn capture_auth_credentials(
    mapper: &std::sync::Arc<dyn crab_storage::SystemConfigMapper>,
) -> AuthCredentialSnapshot {
    let mut values = Vec::with_capacity(AUTH_CONFIG_KEYS.len());
    for key in AUTH_CONFIG_KEYS {
        values.push(
            mapper.select_by_key(key).await.ok().flatten()
                .and_then(|row| row.config_value)
                .filter(|value| !value.is_empty()),
        );
    }
    AuthCredentialSnapshot(values)
}

fn auth_error_invalidates_session(error: &crab_serverapi::ServerApiError) -> bool {
    match error {
        crab_serverapi::ServerApiError::DeviceUnbound
        | crab_serverapi::ServerApiError::DecryptFailed => true,
        crab_serverapi::ServerApiError::Business { message, .. } => {
            message.eq_ignore_ascii_case("device not found")
                || message.eq_ignore_ascii_case("device_unbound")
                || message == "设备已解绑"
        }
        _ => false,
    }
}

pub fn auth_error_message_invalidates_session(message: &str) -> bool {
    let normalized = message.to_ascii_lowercase();
    normalized.contains("device not found")
        || normalized.contains("device_unbound")
        || message.contains("设备已解绑")
        || message.contains("授权密钥已失效")
}

pub async fn invalidate_auth_if_unchanged(
    app: &tauri::AppHandle,
    expected: &AuthCredentialSnapshot,
    reason: &str,
) {
    let state = app.state::<AppState>();
    if capture_auth_credentials(&state.system_config_mapper).await != *expected
        || (expected.0.first().and_then(Option::as_ref).is_none()
            && expected.0.last().and_then(Option::as_ref).is_none())
    {
        return;
    }
    tracing::warn!("[server_auth] authorization invalidated: {reason}; clearing local credentials");
    for key in AUTH_CONFIG_KEYS {
        if let Err(error) = state.system_config_mapper.delete_by_key(key).await {
            tracing::warn!("[server_auth] failed to clear {key}: {error}");
        }
    }
    if let Err(error) = state.secret_key_mapper.delete_by_name("ServerClientName").await {
        tracing::warn!("[server_auth] failed to clear ServerClientName: {error}");
    }
    state.refresh_config_cache().await;
    if let Err(error) = app.emit("server-auth-invalidated", ()) {
        tracing::warn!("[server_auth] failed to emit authorization invalidated: {error}");
    }
}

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
    /// 后端是否已成功拉起系统浏览器；false 时前端需引导用户手动打开登录地址
    pub browser_opened: bool,
    pub token: Option<String>,
    pub refresh_token: Option<String>,
    pub public_key: Option<String>,
    pub expires_at: Option<String>,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ServerAuthAccountInfoVo {
    pub username: String,
    pub vip_level: i32,
    /// 剩余积分：SDK 为 f64 以兼容服务端小数余额，不取整
    pub remaining_tokens: f64,
    pub avatar_url: Option<String>,
}

fn account_info_context(
    token: String,
    client_id: String,
    public_key: String,
) -> AuthorizedClientContext {
    AuthorizedClientContext::new()
        .with_token(token)
        .with_client_id(client_id)
        .with_public_key(public_key)
        .with_product_code(crate::updater::PRODUCT_CODE)
        .with_product_version(crate::updater::PRODUCT_VERSION)
}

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
    let provider = crate::commands::person_ai::read_config(&state.system_config_mapper).await;
    let base_url = Some(provider.base_url.clone());
    let configured = !provider.base_url.trim().is_empty();
    let logged_in = crate::commands::person_ai::is_logged_in(&state.system_config_mapper).await;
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

/// 每次从当前配置读取凭据，避免退出/重新授权/Token 刷新后继续使用旧上下文。
pub async fn heartbeat_once(app: &tauri::AppHandle) {
    let state = app.state::<AppState>();
    let credentials = capture_auth_credentials(&state.system_config_mapper).await;
    let Some(connection) = crate::commands::person_ai::connection(&state.system_config_mapper).await else {
        return;
    };
    let client = match AccountClient::new(&connection.base_url) {
        Ok(client) => client,
        Err(error) => {
            tracing::warn!("[server_auth] device heartbeat client failed: {error}");
            return;
        }
    };
    let context = AuthorizedClientContext::new()
        .with_token(&connection.token)
        .with_client_id(&connection.client_id)
        .with_public_key(&connection.public_key)
        .with_product_code(crate::updater::PRODUCT_CODE)
        .with_product_version(env!("CARGO_PKG_VERSION"));
    match client.heartbeat(&context).await {
        Ok(()) => tracing::debug!("[server_auth] device heartbeat succeeded"),
        Err(error) if auth_error_invalidates_session(&error) => {
            invalidate_auth_if_unchanged(app, &credentials, &error.to_string()).await;
        }
        Err(error) => tracing::warn!("[server_auth] device heartbeat failed: {error}"),
    }
}

pub fn start_heartbeat(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut timer = tokio::time::interval(std::time::Duration::from_secs(5 * 60));
        loop {
            timer.tick().await;
            heartbeat_once(&app).await;
        }
    });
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
    let logged_in = crate::commands::person_ai::is_logged_in(&state.system_config_mapper).await;
    Ok(Res::ok(BootstrapStatusVo {
        system_id,
        logged_in,
        has_token,
        token_valid: logged_in,
        expired: false,
    }))
}

/// 从 system_config 读取 serverurl，构建 LoginClient
async fn build_login_client(state: &AppState) -> Result<LoginClient, AppError> {
    // Person-AI 登录使用 Provider 自己的服务地址，与公开版本/分发地址解耦。
    let server_url = crate::commands::person_ai::read_config(&state.system_config_mapper)
        .await
        .base_url;
    if server_url.trim().is_empty() {
        return Err(AppError::Validation("Person-AI 服务地址未配置".into()));
    }
    let login_client = LoginClient::new(&server_url)
        .map_err(|e| AppError::Validation(format!("创建登录客户端失败: {}", e)))?;
    Ok(login_client)
}

/// 将 crab-serverapi Session 转换为 VO
fn session_to_vo(
    session: &crab_serverapi::auth::Session,
    login_url: Option<String>,
    browser_opened: bool,
) -> ServerAuthSessionVo {
    ServerAuthSessionVo {
        session_id: session.session_id.clone(),
        client_id: session.client_id.clone(),
        client_name: session.client_name.clone(),
        status: session.status.clone(),
        login_url,
        browser_opened,
        token: session.token.clone(),
        refresh_token: session.refresh_token.clone(),
        public_key: session.public_key.clone(),
        expires_at: session.expires_at.clone(),
    }
}

/// 发起 Person-AI 网页登录
///
/// 与参考实现（person-git-repository-manager）保持一致：**浏览器由后端命令拉起**，
/// 前端只负责轮询会话结果。前端若自己调 opener 插件，打开失败时既没有反馈、
/// 也不会让界面退出「等待浏览器授权」。
#[tauri::command(rename_all = "camelCase")]
pub async fn create_auth_session(state: State<'_, AppState>) -> Result<Res<ServerAuthSessionVo>, AppError> {
    let login_client = build_login_client(&state).await?;

    let system_id = crate::commands::config::resolve_system_id(&state).await;
    let req = SessionRequest {
        client_id: None,
        client_name: format!("{}-desktop-{}", crate::updater::PRODUCT_CODE, system_id),
        callback_url: None,
    };

    let session = login_client.create_session(&req).await
        .map_err(|e| AppError::Validation(format!("创建登录会话失败: {}", e)))?;

    // SDK 新版要求把设备指纹随浏览器授权链路透传到 index，
    // 否则 authorized_client 的设备信息无法完整落库。
    let device_id = crab_serverapi::device::detect_device_id();
    let login_url = login_client.build_login_url_with_device(
        &session.session_id,
        Some(LoginClient::detect_os_type()),
        Some(&LoginClient::detect_computer_name()),
        Some(&device_id),
    );

    // 浏览器由后端拉起；只有 Shell 明确返回成功才算“已打开”。
    // 回退进程启动成功但无法确认窗口时同样按失败处理（browserOpened=false），
    // 由前端引导用户复制登录链接手动打开，避免界面停在「等待浏览器授权」却无事发生。
    let browser_opened = match crate::commands::external::open_url_in_default_browser(&login_url) {
        Ok(crate::commands::external::OpenOutcome::Verified) => true,
        Ok(crate::commands::external::OpenOutcome::Unverified) => {
            tracing::warn!("[server_auth] 浏览器打开结果无法确认，改为引导用户手动打开登录链接");
            false
        }
        Err(error) => {
            tracing::warn!("[server_auth] 打开系统浏览器失败: {error}");
            false
        }
    };

    tracing::info!(
        "[server_auth] create_auth_session session_id={}, browser_opened={}, login_url={}",
        session.session_id,
        browser_opened,
        login_url
    );
    Ok(Res::ok(session_to_vo(&session, Some(login_url), browser_opened)))
}

/// 查询登录会话状态
///
/// 授权完成（status=completed）时**由后端完成凭据落库**并刷新 Provider 状态，
/// 与参考实现一致；前端只拿状态，不再回传 token/公钥（save_auth_result 仅作兼容保留）。
#[tauri::command(rename_all = "camelCase")]
pub async fn get_auth_session(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    session_id: String,
) -> Result<Res<ServerAuthSessionVo>, AppError> {
    let login_client = build_login_client(&state).await?;

    let session = login_client.get_session(&session_id).await
        .map_err(|e| AppError::Validation(format!("查询登录会话失败: {}", e)))?;

    let completed = session.status.eq_ignore_ascii_case("completed");
    if completed {
        let base_url = crate::commands::person_ai::read_config(&state.system_config_mapper)
            .await
            .base_url;
        persist_session_credentials(&app, &*state, &session, &base_url).await?;
    }

    tracing::info!(
        "[server_auth] get_auth_session session_id={}, status={}, persisted={}",
        session.session_id,
        session.status,
        completed
    );

    // 凭据已落库：不再把 token/公钥回传给前端
    let mut vo = session_to_vo(&session, None, false);
    if completed {
        vo.token = None;
        vo.refresh_token = None;
        vo.public_key = None;
    }
    Ok(Res::ok(vo))
}

/// 把已完成的授权会话写入本地配置（供后续请求与心跳使用）
async fn persist_session_credentials(
    app: &tauri::AppHandle,
    state: &AppState,
    session: &crab_serverapi::auth::Session,
    base_url: &str,
) -> Result<(), AppError> {
    let token = session
        .token
        .clone()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| AppError::Business("登录已完成，但服务端未返回 token，请重新登录".into()))?;
    let public_key = session
        .public_key
        .clone()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| AppError::Business("登录已完成，但服务端未返回公钥，请重新登录".into()))?;
    let client_id = session
        .client_id
        .clone()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| AppError::Business("登录已完成，但服务端未返回 clientId，请重新登录".into()))?;

    upsert_sys_config(state, "serverAuthToken", &token).await?;
    if let Some(refresh_token) = session
        .refresh_token
        .clone()
        .filter(|value| !value.trim().is_empty())
    {
        upsert_sys_config(state, "serverAuthRefreshToken", &refresh_token).await?;
    }
    upsert_sys_config(state, "serverAuthPublicKey", &public_key).await?;
    upsert_sys_config(state, "serverAuthClientId", &client_id).await?;
    if let Some(client_name) = session
        .client_name
        .clone()
        .filter(|value| !value.trim().is_empty())
    {
        upsert_sys_config(state, "serverAuthClientName", &client_name).await?;
    }
    if !base_url.trim().is_empty() {
        upsert_sys_config(state, "serverAuthBaseUrl", base_url).await?;
    }
    // 登录成功即视为选中 Person-AI Provider（兼容旧版“先登录再配置模型”的流程）
    crate::commands::person_ai::ensure_enabled(
        &state.system_config_mapper,
        Some(base_url.to_string()),
    )
    .await?;
    state.refresh_config_cache().await;

    tracing::info!(
        "[server_auth] 登录凭据已落库 session_id={}, client_id={}",
        session.session_id,
        client_id
    );

    let app_handle = app.clone();
    tauri::async_runtime::spawn(async move { heartbeat_once(&app_handle).await });
    Ok(())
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

/// 兼容旧版前端：登录结果手动落库。
///
/// 现版本由 `get_auth_session` 在授权完成时自动落库，前端不再调用本命令。
#[tauri::command(rename_all = "camelCase")]
pub async fn save_auth_result(app: tauri::AppHandle, state: State<'_, AppState>, req: SaveServerAuthResultVo) -> Result<Res<bool>, AppError> {
    tracing::info!("[server_auth] save_auth_result token={}, refresh_token={}, public_key={}, client_id={:?}, client_name={:?}, base_url={}",
        req.token.as_ref().map(|t| if t.is_empty() { "<empty>" } else { "***" }).unwrap_or("<none>"),
        req.refresh_token.as_ref().map(|_| "***").unwrap_or("<none>"),
        req.public_key.as_ref().map(|k| if k.is_empty() { "<empty>" } else { "***" }).unwrap_or("<none>"),
        req.client_id,
        req.client_name,
        req.base_url.as_deref().unwrap_or("<none>"),
    );
    let provider_base_url = req.base_url.clone();
    if let Some(t) = req.token { upsert_sys_config(&state, "serverAuthToken", &t).await?; }
    if let Some(r) = req.refresh_token { upsert_sys_config(&state, "serverAuthRefreshToken", &r).await?; }
    if let Some(p) = req.public_key { upsert_sys_config(&state, "serverAuthPublicKey", &p).await?; }
    if let Some(u) = req.base_url { upsert_sys_config(&state, "serverAuthBaseUrl", &u).await?; }
    if let Some(id) = req.client_id { upsert_sys_config(&state, "serverAuthClientId", &id).await?; }
    if let Some(n) = req.client_name { upsert_sys_config(&state, "serverAuthClientName", &n).await?; }
    // 登录成功即视为选中 Person-AI Provider，兼容旧版“先登录再配置模型”的流程。
    crate::commands::person_ai::ensure_enabled(&state.system_config_mapper, provider_base_url).await?;
    state.refresh_config_cache().await;
    tauri::async_runtime::spawn(async move { heartbeat_once(&app).await });
    Ok(Res::ok(true))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn logout_server_auth(state: State<'_, AppState>) -> Result<Res<bool>, AppError> {
    // 删除授权相关的 system_config
    for key in AUTH_CONFIG_KEYS {
        state.system_config_mapper.delete_by_key(key).await?;
    }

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
    let base_url = crate::commands::person_ai::read_config(&state.system_config_mapper)
        .await
        .base_url;

    let token = state.get_config_value("serverAuthToken").await
        .ok_or_else(|| AppError::Business("客户端授权token不存在".into()))?;
    let client_id = state.get_config_value("serverAuthClientId").await
        .ok_or_else(|| AppError::Business("客户端授权client_id不存在".into()))?;
    // 网关请求构建会校验 publicKey 非空；/account/info 实际只依赖 token + X-Client-Id，
    // 历史配置缺失时传空串即可，不再阻断账户信息查询
    let public_key = state.get_config_value("serverAuthPublicKey").await.unwrap_or_default();

    let context = account_info_context(token, client_id, public_key);
    let info = AccountClient::new(&base_url)
        .map_err(|e| AppError::Business(format!("创建账户客户端失败: {e}")))?
        .get_info(&context)
        .await
        .map_err(|e| AppError::Business(format!("获取账户信息失败: {e}")))?;
    Ok(Res::ok(ServerAuthAccountInfoVo {
        username: info.username.unwrap_or_default(),
        vip_level: info.vip_level.unwrap_or_default(),
        remaining_tokens: info.remaining_tokens.unwrap_or_default(),
        avatar_url: info.avatar_url,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_info_context_includes_required_product_version() {
        let context = account_info_context(
            "token".to_string(),
            "client-id".to_string(),
            String::new(),
        );

        assert!(context.validate_gateway_access().is_ok());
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
