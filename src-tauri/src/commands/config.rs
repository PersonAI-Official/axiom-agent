//! 系统配置相关 Tauri 命令
//!
//! 对应 Java: `ConfigController` + `ConfigManager`

use crab_storage::SystemConfigPo;
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::config::AppState;
use crate::error::{AppError, Res};

// ==================== 请求/响应类型 ====================

/// 更新系统配置请求（对应 Java `UpdateSystemConfigVo`）
#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSystemConfigVo {
    pub base_url: Option<String>,
    pub react_max_iterations: Option<i32>,
    pub session_min_ori_window_size: Option<i32>,
    pub session_short_size: Option<i32>,
    pub session_max_window_token: Option<i32>,
    pub react_max_loop_token: Option<i32>,
    pub user_agreement_accepted: Option<bool>,
    pub ops_inspection_enabled: Option<bool>,
    pub ops_inspection_timeout_min: Option<i32>,
    pub ops_inspection_auto_alert: Option<bool>,
    pub ops_alert_cpu_threshold: Option<i32>,
    pub ops_alert_memory_threshold: Option<i32>,
    pub ops_alert_disk_threshold: Option<i32>,
    pub ops_alert_offline_fail_count: Option<i32>,
    pub ops_collect_interval_sec: Option<i32>,
    pub ops_metric_retention_hours: Option<i32>,
    pub ops_prediction_retention_days: Option<i32>,
    pub ops_analyze_debounce_min: Option<i32>,
    pub ops_analyze_concurrency: Option<i32>,
    pub ops_script_confirm_level: Option<String>,
    pub server_url: Option<String>,
    pub workspace_path: Option<String>,
    pub app_version: Option<String>,
    pub agent_initialized: Option<bool>,
    pub soul_content: Option<String>,
}

/// 嵌入模型配置（对应 Java `EmbeddingConfigVo`）
#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct EmbeddingConfigVo {
    pub vendor: Option<String>,
    pub api_key: Option<String>,
    pub model_code: Option<String>,
    pub model_url: Option<String>,
    pub dimension: Option<i32>,
}

/// 系统配置项
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct SystemConfigItem {
    pub id: String,
    pub config_key: String,
    pub config_value: String,
    pub config_desc: Option<String>,
}

// ==================== Tauri Commands ====================

/// 获取系统初始化状态（对应 `GET /api/config/getInitializedStatus`）
#[tauri::command(rename_all = "camelCase")]
pub async fn get_initialized_status(
    state: State<'_, AppState>,
) -> Result<Res<bool>, AppError> {
    // 检查对话模型和嵌入模型是否都已配置
    let model_configured = state
        .get_config_value("modelName")
        .await
        .map(|v| !v.is_empty())
        .unwrap_or(false);
    let embedding_configured = state
        .get_config_value("embeddingVendor")
        .await
        .map(|v| !v.is_empty())
        .unwrap_or(false);

    Ok(Res::ok(model_configured && embedding_configured))
}

/// 读取 systemId，不存在时自动生成 UUID 并持久化（供 get_system_id 与聚合引导命令复用）
pub async fn resolve_system_id(state: &AppState) -> String {
    // 优先从缓存读取
    if let Some(val) = state.get_config_value("systemId").await {
        if !val.is_empty() {
            return val;
        }
    }
    // 缓存未命中或为空，自动生成 UUID 并持久化
    let new_uuid = uuid::Uuid::new_v4().to_string();
    let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let po = SystemConfigPo {
        id: String::new(),
        config_key: "systemId".to_string(),
        config_value: Some(new_uuid.clone()),
        config_desc: Some("系统唯一标识".to_string()),
        create_time: Some(now.clone()),
        update_time: Some(now),
    };
    let _ = state.system_config_mapper.insert(&po).await;
    // 刷新缓存
    state.refresh_config_cache().await;
    new_uuid
}

/// 获取系统 systemId（对应 `GET /api/config/system-id`）
///
/// systemId 由后端自动生成并持久化到 system_config 表，前端不可修改。
/// 首次调用时若数据库中尚无 systemId，则自动生成 UUID 并写入。
#[tauri::command(rename_all = "camelCase")]
pub async fn get_system_id(
    state: State<'_, AppState>,
) -> Result<Res<String>, AppError> {
    Ok(Res::ok(resolve_system_id(&state).await))
}

/// 更新系统配置（对应 `POST /api/config/updateSystem`）
#[tauri::command(rename_all = "camelCase")]
pub async fn update_system_config(
    state: State<'_, AppState>,
    config: UpdateSystemConfigVo,
) -> Result<Res<bool>, AppError> {
    // 逐项 upsert 配置
    if let Some(val) = config.base_url {
        upsert_config(&state, "baseUrl", &val).await?;
    }
    if let Some(val) = config.react_max_iterations {
        upsert_config(&state, "reactMaxIterations", &val.to_string()).await?;
    }
    if let Some(val) = config.session_min_ori_window_size {
        upsert_config(&state, "sessionMinOriWindowSize", &val.to_string()).await?;
    }
    if let Some(val) = config.session_short_size {
        upsert_config(&state, "sessionShortSize", &val.to_string()).await?;
    }
    if let Some(val) = config.session_max_window_token {
        upsert_config(&state, "sessionMaxWindowToken", &val.to_string()).await?;
    }
    if let Some(val) = config.react_max_loop_token {
        upsert_config(&state, "reactMaxLoopToken", &val.to_string()).await?;
    }
    if let Some(val) = config.user_agreement_accepted {
        upsert_config(&state, "userAgreementAccepted", if val { "true" } else { "false" }).await?;
    }
    if let Some(val) = config.ops_inspection_enabled {
        upsert_config(&state, "opsInspectionEnabled", if val { "true" } else { "false" }).await?;
    }
    if let Some(val) = config.ops_inspection_timeout_min {
        upsert_config(&state, "opsInspectionTimeoutMin", &val.to_string()).await?;
    }
    if let Some(val) = config.ops_inspection_auto_alert {
        upsert_config(&state, "opsInspectionAutoAlert", if val { "true" } else { "false" }).await?;
    }
    if let Some(val) = config.ops_alert_cpu_threshold {
        upsert_config(&state, "opsAlertCpuThreshold", &val.to_string()).await?;
    }
    if let Some(val) = config.ops_alert_memory_threshold {
        upsert_config(&state, "opsAlertMemoryThreshold", &val.to_string()).await?;
    }
    if let Some(val) = config.ops_alert_disk_threshold {
        upsert_config(&state, "opsAlertDiskThreshold", &val.to_string()).await?;
    }
    if let Some(val) = config.ops_alert_offline_fail_count {
        upsert_config(&state, "opsAlertOfflineFailCount", &val.to_string()).await?;
    }
    if let Some(val) = config.ops_collect_interval_sec {
        upsert_config(&state, "opsCollectIntervalSec", &val.to_string()).await?;
    }
    if let Some(val) = config.ops_metric_retention_hours {
        upsert_config(&state, "opsMetricRetentionHours", &val.to_string()).await?;
    }
    if let Some(val) = config.ops_prediction_retention_days {
        upsert_config(&state, "opsPredictionRetentionDays", &val.to_string()).await?;
    }
    if let Some(val) = config.ops_analyze_debounce_min {
        upsert_config(&state, "opsAnalyzeDebounceMin", &val.to_string()).await?;
    }
    if let Some(val) = config.ops_analyze_concurrency {
        upsert_config(&state, "opsAnalyzeConcurrency", &val.to_string()).await?;
    }
    if let Some(val) = config.ops_script_confirm_level {
        upsert_config(&state, "opsScriptConfirmLevel", &val).await?;
    }
    if let Some(val) = config.server_url {
        upsert_config(&state, "serverUrl", &val).await?;
    }
    if let Some(val) = config.workspace_path {
        upsert_config(&state, "workspacePath", &val).await?;
    }
    if let Some(val) = config.app_version {
        upsert_config(&state, "appVersion", &val).await?;
    }
    if let Some(val) = config.agent_initialized {
        upsert_config(&state, "agentInitialized", if val { "true" } else { "false" }).await?;
    }
    if let Some(val) = config.soul_content {
        upsert_config(&state, "soulContent", &val).await?;
    }
    // 刷新缓存
    state.refresh_config_cache().await;
    Ok(Res::ok(true))
}

/// 查询配置列表（对应 `GET /api/config/list`）
#[tauri::command(rename_all = "camelCase")]
pub async fn get_config_list(
    state: State<'_, AppState>,
) -> Result<Res<Vec<SystemConfigItem>>, AppError> {
    let configs = state.system_config_mapper.select_all().await?;
    let items: Vec<SystemConfigItem> = configs
        .into_iter()
        .map(|po| {
            let value = po.config_value.unwrap_or_default();
            // 敏感字段掩码
            let value = if po.config_key.contains("apiKey")
                || po.config_key.contains("secret")
                || po.config_key.contains("password")
            {
                if value.is_empty() {
                    String::new()
                } else {
                    "******".to_string()
                }
            } else {
                value
            };
            SystemConfigItem {
                id: po.id,
                config_key: po.config_key,
                config_value: value,
                config_desc: po.config_desc,
            }
        })
        .collect();
    Ok(Res::ok(items))
}

/// 更新对话模型配置（对应 `POST /api/config/updateModel`）
#[tauri::command(rename_all = "camelCase")]
pub async fn update_model_config(
    state: State<'_, AppState>,
    model_vendor: Option<String>,
    model_url: Option<String>,
    model_name: String,
    api_key: String,
    model_multimodal: Option<bool>,
) -> Result<Res<bool>, AppError> {
    if model_name.is_empty() {
        return Err(AppError::Validation("modelName不能为空".into()));
    }

    if let Some(vendor) = model_vendor {
        upsert_config(&state, "modelVendor", &vendor).await?;
    }
    if let Some(url) = model_url {
        upsert_config(&state, "modelUrl", &url).await?;
    }
    upsert_config(&state, "modelName", &model_name).await?;
    upsert_config(&state, "apiKey", &api_key).await?;
    if let Some(multimodal) = model_multimodal {
        upsert_config(&state, "modelMultimodal", if multimodal { "true" } else { "false" }).await?;
    }

    state.refresh_config_cache().await;
    Ok(Res::ok(true))
}

/// 更新嵌入模型配置（对应 `PUT /api/config/embedding`）
#[tauri::command(rename_all = "camelCase")]
pub async fn update_embedding_config(
    state: State<'_, AppState>,
    config: EmbeddingConfigVo,
) -> Result<Res<EmbeddingConfigVo>, AppError> {
    if let Some(v) = &config.vendor {
        upsert_config(&state, "embeddingVendor", v).await?;
    }
    if let Some(v) = &config.api_key {
        upsert_config(&state, "embeddingApiKey", v).await?;
    }
    if let Some(v) = &config.model_code {
        upsert_config(&state, "embeddingModelCode", v).await?;
    }
    if let Some(v) = &config.model_url {
        upsert_config(&state, "embeddingModelUrl", v).await?;
    }
    if let Some(v) = config.dimension {
        upsert_config(&state, "embeddingDimension", &v.to_string()).await?;
    }
    state.refresh_config_cache().await;
    Ok(Res::ok(config))
}

/// 获取支持的对话模型列表（对应 `GET /api/config/chat/models`）
#[tauri::command(rename_all = "camelCase")]
pub async fn get_chat_models() -> Result<Res<Vec<serde_json::Value>>, AppError> {
    let models = vec![
        serde_json::json!({"vendor": "openai", "desc": "OpenAI", "defaultModel": "gpt-4o"}),
        serde_json::json!({"vendor": "doubao", "desc": "豆包", "defaultModel": "doubao-pro-32k"}),
        serde_json::json!({"vendor": "glm", "desc": "智谱 GLM", "defaultModel": "glm-4"}),
        serde_json::json!({"vendor": "kimi", "desc": "Kimi", "defaultModel": "moonshot-v1-32k"}),
        serde_json::json!({"vendor": "deepseek", "desc": "DeepSeek", "defaultModel": "deepseek-chat"}),
    ];
    Ok(Res::ok(models))
}

/// 获取嵌入模型厂商列表（对应 `GET /api/config/embedding/vendors`）
#[tauri::command(rename_all = "camelCase")]
pub async fn get_embedding_vendors() -> Result<Res<Vec<serde_json::Value>>, AppError> {
    let vendors = vec![
        serde_json::json!({"code": "openai", "desc": "OpenAI", "embeddingModel": "text-embedding-3-small"}),
        serde_json::json!({"code": "doubao", "desc": "豆包", "embeddingModel": "doubao-embedding"}),
        serde_json::json!({"code": "glm", "desc": "智谱 GLM", "embeddingModel": "embedding-3"}),
    ];
    Ok(Res::ok(vendors))
}

// ==================== 辅助函数 ====================

/// Upsert 系统配置（存在则更新，不存在则插入）
async fn upsert_config(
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
    Ok(())
}
