//! 系统配置相关 Tauri 命令
//!
//! 对应 Java: `ConfigController` + `ConfigManager`

use crab_storage::SystemConfigPo;
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::commands::model_config;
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
    /// 兜底字段：前端传入的其他 key 原样透传落库，避免静默丢弃
    #[serde(flatten)]
    pub extra: std::collections::HashMap<String, serde_json::Value>,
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

/// 本地高档模型配置项（前端表单提交；apiKeyConfigured 用于区分「保留旧密钥」与「清除/新设」）
#[derive(Debug, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct LocalHighModelItemVo {
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub api_key_configured: bool,
    #[serde(default = "default_true")]
    pub multimodal: bool,
    #[serde(default)]
    pub context_length: i32,
}

fn default_true() -> bool {
    true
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
    // 模型模式：本地高档已配置则按本地模式（用户可在对话框显式切换远程/本地模型）；
    // 未配置本地模型时兼容旧数据：优先读 useRemoteModel 配置，缺省按 modelVendor 推断
    let model_vendor = state.get_config_value("modelVendor").await.unwrap_or_default();
    let local_configured = !model_config::read_local_high_models(&state.system_config_mapper)
        .await
        .is_empty();
    let use_remote = if local_configured {
        false
    } else {
        match state.get_config_value("useRemoteModel").await {
            Some(v) => v.eq_ignore_ascii_case("true"),
            None => model_vendor.eq_ignore_ascii_case("server_remote"),
        }
    };
    // 网络授权齐备性：远程对话与嵌入模型（仅走远程网关）均依赖
    let gateway_ok = {
        let url_ok = !state.get_config_value("serverurl").await.unwrap_or_default().is_empty();
        let mut token = state
            .get_config_value("serverAuthRemoteKey")
            .await
            .filter(|v| !v.is_empty());
        if token.is_none() {
            token = state.get_config_value("serverAuthToken").await.filter(|v| !v.is_empty());
        }
        url_ok && token.is_some()
    };
    // 对话模型：本地高档已配置，或网关授权齐备（远程）；嵌入模型仅走远程网关，随网关可用
    let model_configured = if use_remote { gateway_ok } else { local_configured };
    let embedding_configured = gateway_ok;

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
    // 兜底字段：其余 key 直接按 camelCase 键名 upsert（Null 跳过）
    for (key, value) in config.extra {
        let val = match value {
            serde_json::Value::Null => continue,
            serde_json::Value::String(s) => s,
            other => other.to_string(),
        };
        upsert_config(&state, &key, &val).await?;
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
            // 敏感字段掩码：本地高档模型列表整体掩码密钥（附加 apiKeySet 标记）；其余按键名
            let value = if po.config_key == model_config::LOCAL_HIGH_LIST_KEY {
                model_config::mask_local_high_list(&value)
            } else if po.config_key.contains("apiKey")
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
    model_name: Option<String>,
    api_key: Option<String>,
    model_multimodal: Option<bool>,
    use_remote_model: Option<bool>,
    local_model_high_list: Option<Vec<LocalHighModelItemVo>>,
    local_model_high_name: Option<String>,
    local_model_high_url: Option<String>,
    local_model_high_api_key: Option<String>,
    local_model_high_multimodal: Option<bool>,
    local_model_high_context_length: Option<i32>,
) -> Result<Res<bool>, AppError> {
    // 模型模式：本地高档模型列表已配置（或旧 useRemoteModel=false）按本地模式保存；
    // 本地仅维护高档模型（可多条），中/低档与嵌入模型均走远程网关。否则兼容旧逻辑：
    // 显式 useRemoteModel 优先，缺省按 modelVendor 推断
    let local_mode = match use_remote_model {
        Some(false) => true,
        _ => match &local_model_high_list {
            Some(list) => !list.is_empty(),
            None => local_model_high_name.as_deref().is_some_and(|v| !v.trim().is_empty()),
        },
    };
    if let Some(v) = use_remote_model {
        upsert_config(&state, "useRemoteModel", if v { "true" } else { "false" }).await?;
    }

    if !local_mode {
        // 远程 / 旧直连模式：模型由服务端或厂商直连提供
        if let Some(vendor) = model_vendor {
            upsert_config(&state, "modelVendor", &vendor).await?;
        }
        if let Some(url) = model_url {
            upsert_config(&state, "modelUrl", &url).await?;
        }
        if let Some(name) = model_name {
            if name.trim().is_empty() {
                return Err(AppError::Validation("modelName不能为空".into()));
            }
            upsert_config(&state, "modelName", &name).await?;
        }
        if let Some(key) = api_key {
            upsert_config(&state, "apiKey", &key).await?;
        }
        if let Some(multimodal) = model_multimodal {
            upsert_config(&state, "modelMultimodal", if multimodal { "true" } else { "false" }).await?;
        }
    } else {
        // 本地模型模式：校验并持久化本地高档对话模型列表（可多条，中/低档与嵌入模型均走远程网关）
        let vo_items = match local_model_high_list {
            Some(list) => list,
            // 兼容旧单键调用：前端旧版传 localModelHigh* 单键时组装为单条
            None => {
                let mut v = Vec::new();
                if let Some(name) = local_model_high_name {
                    let api_key_configured = local_model_high_api_key.is_none();
                    v.push(LocalHighModelItemVo {
                        name,
                        url: local_model_high_url.unwrap_or_default(),
                        api_key: local_model_high_api_key.unwrap_or_default(),
                        api_key_configured,
                        multimodal: local_model_high_multimodal.unwrap_or(true),
                        context_length: local_model_high_context_length.unwrap_or(0),
                    });
                }
                v
            }
        };
        if vo_items.is_empty() {
            return Err(AppError::Validation("请至少配置一个本地高档模型".into()));
        }
        for vo in &vo_items {
            if vo.name.trim().is_empty() || vo.url.trim().is_empty() {
                return Err(AppError::Validation("本地高档模型的名称与服务地址均不能为空".into()));
            }
        }
        let old_list = model_config::read_local_high_models(&state.system_config_mapper).await;
        let mut items: Vec<model_config::LocalHighModelItem> = Vec::with_capacity(vo_items.len());
        for vo in vo_items {
            let mut item = model_config::LocalHighModelItem {
                name: vo.name.trim().to_string(),
                url: vo.url.trim().to_string(),
                api_key: vo.api_key.trim().to_string(),
                multimodal: vo.multimodal,
                context_length: vo.context_length,
            };
            // 该项密钥此前已配置且本次未输入新密钥 → 沿用旧密钥（按名称匹配）
            if vo.api_key_configured && item.api_key.is_empty() {
                if let Some(old) = old_list.iter().find(|o| o.name == item.name) {
                    item.api_key = old.api_key.clone();
                }
            }
            items.push(item);
        }
        model_config::save_local_high_models(&state.system_config_mapper, &items)
            .await
            .map_err(AppError::Internal)?;
        // 本地模型窗口缓存同步重建（压缩预算按真实窗口 × 触发占比解析）
        crate::config::model_window::refresh_local_context_windows(
            &state.system_config_mapper,
            &state.model_context_windows,
        )
        .await;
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

/// 获取可选择的对话模型列表
///
/// 返回远程高质量模型（直连网关 `GET /api/v1/chat/models?quality_type=high`，仅需 Bearer Token）
/// + 用户本地配置的高档模型（中/低档与嵌入模型均走远程，不展示）。
/// 每项结构 `{code, name, contextLength, multimodal, type, vendor?, rate?}`（type: `remote` / `local`）。
/// - `vendor`：远程模型为服务端下发的厂商目录展示名（`provider_name`，缺省回退编码）；
///   本地模型按接入地址关键词识别（口径见 `vendor_from_url`），无法识别时不携带。
/// - `rate` 为服务端下发的计费倍率，仅远程模型可能有。
/// 远程查询失败时降级为空列表并告警，不影响本地模型展示。
#[tauri::command(rename_all = "camelCase")]
pub async fn get_chat_models(
    state: State<'_, AppState>,
) -> Result<Res<Vec<serde_json::Value>>, AppError> {
    let mut models: Vec<serde_json::Value> = Vec::new();

    // 1) 远程高质量模型：serverurl + 授权 token 齐备时查询网关。
    // 不走 SDK 的 ChatModelInfo 反序列化（其结构体会丢弃扩展字段），
    // 直接解析原始 JSON 以读取计费倍率等 SDK 未覆盖的字段。
    let server_url = state.get_config_value("serverurl").await.unwrap_or_default();
    let mut token = state
        .get_config_value("serverAuthRemoteKey")
        .await
        .filter(|v| !v.is_empty());
    if token.is_none() {
        token = state.get_config_value("serverAuthToken").await.filter(|v| !v.is_empty());
    }
    let token = token.unwrap_or_default();
    tracing::info!(
        "[config] get_chat_models 入口: server_url_empty={}, token_empty={}",
        server_url.is_empty(),
        token.is_empty()
    );
    if !server_url.is_empty() && !token.is_empty() {
        let url = format!("{}/api/v1/chat/models", server_url.trim().trim_end_matches('/'));
        let result = reqwest::Client::new()
            .get(&url)
            .bearer_auth(&token)
            .query(&[("quality_type", "high")])
            .send()
            .await;
        match result {
            Ok(resp) => {
                let status = resp.status();
                match resp.json::<serde_json::Value>().await {
                    Ok(body) => {
                        let code = body.get("code").and_then(|v| v.as_i64()).unwrap_or(-1);
                        tracing::info!("[config] 远程模型列表响应: http_status={}, code={}", status, code);
                        if code == 0 || code == 200 {
                            let items = body
                                .get("data")
                                .and_then(|d| d.as_array())
                                .cloned()
                                .unwrap_or_default();
                            tracing::info!("[config] 远程模型列表原始条数: {}", items.len());
                            // 同步模型上下文窗口缓存（压缩预算按真实窗口 × 触发占比解析）
                            crate::config::model_window::update_remote_context_windows(
                                &state.model_context_windows,
                                &items,
                            );
                            for item in items {
                                let model_code = item
                                    .get("model_code")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or_default();
                                if model_code.is_empty() {
                                    continue;
                                }
                                let name = item
                                    .get("model_name")
                                    .and_then(|v| v.as_str())
                                    .filter(|v| !v.is_empty())
                                    .unwrap_or(model_code);
                                let context_length = item
                                    .get("context_length")
                                    .and_then(|v| v.as_i64())
                                    .unwrap_or(0);
                                // 厂商：服务端厂商目录展示名，缺展示名时回退编码
                                let vendor = item
                                    .get("provider_name")
                                    .or_else(|| item.get("provider_code"))
                                    .and_then(|v| v.as_str())
                                    .filter(|v| !v.is_empty());
                                // 计费倍率：服务端字段 model_coefficient（兼容数字与字符串形式）；无则不下发
                                let rate = item
                                    .get("model_coefficient")
                                    .or_else(|| item.get("rate"))
                                    .and_then(|v| {
                                        v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse::<f64>().ok()))
                                    });
                                // 远程高质量模型视为支持多模态（服务端按需识别图片）
                                let mut model = serde_json::json!({
                                    "code": model_code,
                                    "name": name,
                                    "contextLength": context_length,
                                    "multimodal": true,
                                    "type": "remote",
                                });
                                if let Some(v) = vendor {
                                    model["vendor"] = serde_json::json!(v);
                                }
                                if let Some(r) = rate {
                                    model["rate"] = serde_json::json!(r);
                                }
                                models.push(model);
                            }
                        } else {
                            tracing::warn!(
                                "[config] 远程模型列表查询返回业务错误(code={})，降级为空列表",
                                code
                            );
                        }
                    }
                    Err(e) => {
                        tracing::warn!("[config] 远程模型列表响应解析失败，降级为空列表: {}", e);
                    }
                }
            }
            Err(e) => {
                tracing::warn!("[config] 远程模型列表查询失败，降级为空列表: {}", e);
            }
        }
    }

    // 2) 本地高档模型（可多条，中/低档与嵌入模型均走远程，不再展示）：
    //    上下文长度 / 多模态读取用户配置（缺省多模态 true），厂商按接入地址识别
    let high_models = model_config::read_local_high_models(&state.system_config_mapper).await;
    crate::config::model_window::refresh_local_context_windows(
        &state.system_config_mapper,
        &state.model_context_windows,
    )
    .await;
    for it in high_models {
        let mut model = serde_json::json!({
            "code": it.name,
            "name": it.name,
            "contextLength": it.context_length,
            "multimodal": it.multimodal,
            "type": "local",
        });
        if let Some(v) = vendor_from_url(&it.url) {
            model["vendor"] = serde_json::json!(v);
        }
        models.push(model);
    }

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

/// 本地模型厂商识别：按接入地址关键词匹配主流厂商域名，
/// 无匹配但地址为本机/内网时识别为「本地部署」，其余返回 None（由前端归入「其他」分组）。
fn vendor_from_url(url: &str) -> Option<&'static str> {
    const KEYWORDS: &[(&str, &str)] = &[
        ("deepseek", "DeepSeek"),
        ("dashscope", "通义千问"),
        ("aliyuncs", "通义千问"),
        ("bigmodel", "智谱GLM"),
        ("moonshot", "Kimi"),
        ("minimax", "MiniMax"),
        ("volces", "豆包"),
        ("openrouter", "OpenRouter"),
        ("openai", "OpenAI"),
    ];
    let lower = url.trim().to_lowercase();
    if let Some((_, name)) = KEYWORDS.iter().find(|(kw, _)| lower.contains(kw)) {
        return Some(name);
    }
    // 提取 host：剥除协议前缀、IPv6 括号与端口（[::1]:8080 → ::1，localhost:11434 → localhost）
    let authority = lower.split("://").nth(1).unwrap_or(lower.as_str());
    let host = if let Some(rest) = authority.strip_prefix('[') {
        rest.split(']').next().unwrap_or_default().to_string()
    } else {
        authority
            .split(['/', '?', ':'])
            .next()
            .unwrap_or_default()
            .to_string()
    };
    if host.is_empty() {
        return None;
    }
    // 本机/内网地址识别（127.x / 10.x / 0.x / 192.168.x / 172.16-31.x）
    let dotted = host.split('.').collect::<Vec<_>>();
    let octets: Vec<u16> = dotted.iter().filter_map(|s| s.parse::<u16>().ok()).collect();
    let is_private_ip = dotted.len() == 4
        && octets.len() == 4
        && (octets[0] == 127
            || octets[0] == 10
            || octets[0] == 0
            || (octets[0] == 192 && octets[1] == 168)
            || (octets[0] == 172 && (16..=31).contains(&octets[1])));
    let is_local_host = host == "localhost"
        || host.ends_with(".local")
        || host == "::1"
        || host == "0.0.0.0"
        || is_private_ip;
    if is_local_host {
        return Some("本地部署");
    }
    None
}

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
