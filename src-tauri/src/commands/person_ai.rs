//! Person-AI 作为可选 AI Provider 的配置、登录态与能力解析。
//!
//! 设计目标：
//! - Person-AI 不再是全局强制登录，而是一个可开关的 Provider；
//! - 皮肤市场、远程技能、服务端通知、反馈、积分/签到、模型网关、搜索、多媒体、
//!   智能体建站、语音、远程嵌入等能力都通过本模块统一解析凭据；
//! - 版本检查与安装包分发不读本模块，保持公开、免登录。

use std::sync::Arc;

use crab_storage::{SystemConfigMapper, SystemConfigPo};
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::config::AppState;
use crate::error::{AppError, Res};

/// Person-AI Provider 配置键（system_config JSON）
pub const PROVIDER_CONFIG_KEY: &str = "personAiProvider";
/// 默认服务地址
pub const DEFAULT_BASE_URL: &str = "https://personai.chat/person-ai-index";

/// 能力编码：模型网关
pub const CAP_MODEL_GATEWAY: &str = "modelGateway";
/// 能力编码：远程嵌入
pub const CAP_EMBEDDING: &str = "embedding";
/// 能力编码：联网搜索
pub const CAP_SEARCH: &str = "search";
/// 能力编码：多媒体生成
pub const CAP_MULTIMEDIA: &str = "multimedia";
/// 能力编码：智能体建站
pub const CAP_AGENT_SITE: &str = "agentSite";
/// 能力编码：语音转写
pub const CAP_VOICE: &str = "voice";
/// 能力编码：皮肤市场
pub const CAP_SKIN_MARKET: &str = "skinMarket";
/// 能力编码：远程技能仓库
pub const CAP_REMOTE_SKILLS: &str = "remoteSkills";
/// 能力编码：服务端通知
pub const CAP_SERVER_NOTIFICATIONS: &str = "serverNotifications";
/// 能力编码：反馈
pub const CAP_FEEDBACK: &str = "feedback";
/// 能力编码：积分与签到
pub const CAP_CREDITS: &str = "credits";

/// Person-AI 选中时展示的全部能力（是否可用还取决于登录态）
pub const ALL_CAPABILITIES: [&str; 11] = [
    CAP_MODEL_GATEWAY,
    CAP_EMBEDDING,
    CAP_SEARCH,
    CAP_MULTIMEDIA,
    CAP_AGENT_SITE,
    CAP_VOICE,
    CAP_SKIN_MARKET,
    CAP_REMOTE_SKILLS,
    CAP_SERVER_NOTIFICATIONS,
    CAP_FEEDBACK,
    CAP_CREDITS,
];

fn default_name() -> String {
    "Person-AI".to_string()
}

fn default_base_url() -> String {
    DEFAULT_BASE_URL.to_string()
}

/// Person-AI Provider 的持久化配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonAiProviderConfig {
    /// 是否选中 Person-AI 作为云端能力 Provider
    #[serde(default)]
    pub enabled: bool,
    /// 展示名称
    #[serde(default = "default_name")]
    pub name: String,
    /// 服务基础地址（SDK 会在其后拼接 /api/v1）
    #[serde(default = "default_base_url")]
    pub base_url: String,
}

impl Default for PersonAiProviderConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            name: default_name(),
            base_url: default_base_url(),
        }
    }
}

impl PersonAiProviderConfig {
    fn normalized(mut self) -> Self {
        let mut base = self.base_url.trim().trim_end_matches('/').to_string();
        // SDK 自行拼接 /api/v1，粘贴带前缀的地址时避免重复。
        if let Some(stripped) = base.strip_suffix("/api/v1") {
            base = stripped.trim_end_matches('/').to_string();
        }
        self.base_url = if base.is_empty() { default_base_url() } else { base };
        if self.name.trim().is_empty() {
            self.name = default_name();
        }
        self
    }
}

/// Person-AI 登录凭据 + 地址，供各功能统一使用。
#[derive(Debug, Clone)]
pub struct PersonAiConnection {
    pub base_url: String,
    pub token: String,
    pub client_id: String,
    pub public_key: String,
    pub refresh_token: Option<String>,
}

/// 返回给前端的状态与能力矩阵。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonAiStatusVo {
    /// 是否选中 Person-AI Provider
    pub enabled: bool,
    /// 是否具备完整登录凭据（token + clientId + publicKey）
    pub logged_in: bool,
    /// 服务基础地址
    pub base_url: String,
    /// Provider 展示名称
    pub name: String,
    /// 本地保存的客户端名称（登录后由服务端下发）
    pub client_name: String,
    /// 选中后展示的能力；未选中时为空数组
    pub capabilities: Vec<String>,
}

/// 更新请求：只传需要修改的字段。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonAiProviderUpdateReq {
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub base_url: Option<String>,
}

async fn get_value(mapper: &Arc<dyn SystemConfigMapper>, key: &str) -> Option<String> {
    mapper
        .select_by_key(key)
        .await
        .ok()
        .flatten()
        .and_then(|po| po.config_value)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// 读取 Provider 配置。
///
/// 兼容旧版本：若 `personAiProvider` 尚未写入，但已有服务端登录 token，
/// 则视为已选中 Person-AI（升级用户不掉云功能）；新安装无 token 时默认关闭。
pub async fn read_config(mapper: &Arc<dyn SystemConfigMapper>) -> PersonAiProviderConfig {
    if let Some(raw) = get_value(mapper, PROVIDER_CONFIG_KEY).await {
        if let Ok(config) = serde_json::from_str::<PersonAiProviderConfig>(&raw) {
            return config.normalized();
        }
        tracing::warn!("[person_ai] personAiProvider 配置解析失败，按兼容规则回退");
    }

    let token = get_value(mapper, "serverAuthToken").await;
    let mut base_url = get_value(mapper, "serverurl").await;
    if base_url.is_none() {
        base_url = get_value(mapper, "serverAuthBaseUrl").await;
    }
    let base_url = base_url.unwrap_or_else(default_base_url);
    PersonAiProviderConfig {
        enabled: token.is_some(),
        name: default_name(),
        base_url,
    }
    .normalized()
}

/// 读取统一凭据；未选中、未登录或凭据不完整时返回 None。
pub async fn connection(mapper: &Arc<dyn SystemConfigMapper>) -> Option<PersonAiConnection> {
    let config = read_config(mapper).await;
    if !config.enabled {
        return None;
    }
    let token = get_value(mapper, "serverAuthToken").await?;
    let client_id = get_value(mapper, "serverAuthClientId").await?;
    let public_key = get_value(mapper, "serverAuthPublicKey").await?;
    let refresh_token = get_value(mapper, "serverAuthRefreshToken").await;
    Some(PersonAiConnection {
        base_url: config.base_url,
        token,
        client_id,
        public_key,
        refresh_token,
    })
}

/// 是否选中 Person-AI（不要求已登录）。
pub async fn is_enabled(mapper: &Arc<dyn SystemConfigMapper>) -> bool {
    read_config(mapper).await.enabled
}

/// 是否已具备完整登录凭据。
pub async fn is_logged_in(mapper: &Arc<dyn SystemConfigMapper>) -> bool {
    connection(mapper).await.is_some()
}

/// 构建状态 + 能力矩阵。
pub async fn status(mapper: &Arc<dyn SystemConfigMapper>) -> PersonAiStatusVo {
    let config = read_config(mapper).await;
    let logged_in = connection(mapper).await.is_some();
    let client_name = get_value(mapper, "serverAuthClientName").await.unwrap_or_default();
    let capabilities = if config.enabled {
        ALL_CAPABILITIES.iter().map(|item| item.to_string()).collect()
    } else {
        Vec::new()
    };
    PersonAiStatusVo {
        enabled: config.enabled,
        logged_in,
        base_url: config.base_url,
        name: config.name,
        client_name,
        capabilities,
    }
}

async fn save_config(
    mapper: &Arc<dyn SystemConfigMapper>,
    config: &PersonAiProviderConfig,
) -> Result<(), AppError> {
    let raw = serde_json::to_string(config)
        .map_err(|err| AppError::Internal(format!("Person-AI 配置序列化失败: {err}")))?;
    let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
    if let Some(mut po) = mapper
        .select_by_key(PROVIDER_CONFIG_KEY)
        .await
        .map_err(|err| AppError::Internal(err.to_string()))?
    {
        po.config_value = Some(raw);
        po.update_time = Some(now);
        mapper.update(&po).await.map_err(|err| AppError::Internal(err.to_string()))?;
    } else {
        let po = SystemConfigPo {
            id: uuid::Uuid::new_v4().to_string(),
            config_key: PROVIDER_CONFIG_KEY.to_string(),
            config_value: Some(raw),
            config_desc: Some("Person-AI Provider 配置（JSON）".to_string()),
            create_time: Some(now.clone()),
            update_time: Some(now),
        };
        mapper.insert(&po).await.map_err(|err| AppError::Internal(err.to_string()))?;
    }
    Ok(())
}

/// 登录成功后确保 Provider 处于选中状态（兼容旧登录流程）。
pub async fn ensure_enabled(
    mapper: &Arc<dyn SystemConfigMapper>,
    base_url: Option<String>,
) -> Result<(), AppError> {
    let mut config = read_config(mapper).await;
    config.enabled = true;
    if let Some(base_url) = base_url.map(|value| value.trim().to_string()).filter(|value| !value.is_empty()) {
        config.base_url = base_url;
    }
    save_config(mapper, &config.normalized()).await
}

fn validate_base_url(base_url: &str) -> Result<(), AppError> {
    let lower = base_url.trim().to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Err(AppError::Validation("Person-AI 服务地址必须以 http:// 或 https:// 开头".into()));
    }
    Ok(())
}

/// 读取状态（Tauri 命令）。
#[tauri::command(rename_all = "camelCase")]
pub async fn get_person_ai_status(
    state: State<'_, AppState>,
) -> Result<Res<PersonAiStatusVo>, AppError> {
    Ok(Res::ok(status(&state.system_config_mapper).await))
}

/// 更新 Person-AI Provider（Tauri 命令）。
///
/// 修改服务地址时会清除旧登录凭据，避免 token 被发往新地址；需要重新登录。
#[tauri::command(rename_all = "camelCase")]
pub async fn update_person_ai_provider(
    state: State<'_, AppState>,
    req: PersonAiProviderUpdateReq,
) -> Result<Res<PersonAiStatusVo>, AppError> {
    let mut config = read_config(&state.system_config_mapper).await;
    let old_base_url = config.base_url.clone();

    if let Some(base_url) = req.base_url.as_deref().map(str::trim).filter(|value| !value.is_empty()) {
        validate_base_url(base_url)?;
        config.base_url = base_url.trim_end_matches('/').to_string();
    }
    if let Some(enabled) = req.enabled {
        config.enabled = enabled;
    }

    if old_base_url != config.base_url {
        for key in crate::commands::server_auth::AUTH_CONFIG_KEYS {
            state
                .system_config_mapper
                .delete_by_key(key)
                .await
                .map_err(|err| AppError::Internal(err.to_string()))?;
        }
    }

    save_config(&state.system_config_mapper, &config.normalized()).await?;
    state.refresh_config_cache().await;
    Ok(Res::ok(status(&state.system_config_mapper).await))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_url_strips_api_v1_once() {
        let config = PersonAiProviderConfig {
            enabled: true,
            name: "Person-AI".to_string(),
            base_url: " https://personai.chat/person-ai-index/api/v1/ ".to_string(),
        }
        .normalized();
        assert_eq!(config.base_url, "https://personai.chat/person-ai-index");
    }

    #[test]
    fn empty_base_url_falls_back_to_default() {
        let config = PersonAiProviderConfig {
            enabled: false,
            name: String::new(),
            base_url: "   ".to_string(),
        }
        .normalized();
        assert_eq!(config.base_url, DEFAULT_BASE_URL);
        assert_eq!(config.name, "Person-AI");
    }

    #[test]
    fn all_capabilities_are_unique() {
        let mut seen = std::collections::BTreeSet::new();
        for capability in ALL_CAPABILITIES {
            assert!(seen.insert(capability), "duplicate capability: {capability}");
        }
        assert_eq!(seen.len(), 11);
    }
}
