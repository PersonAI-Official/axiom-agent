//! 系统配置相关 Tauri 命令
//!
//! 对应 Java: `ConfigController` + `ConfigManager`

use std::time::Duration;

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

/// 本地模型供应商提交项（前端表单；`apiKeyConfigured` 用于区分「保留旧密钥」与「本次新设」）
#[derive(Debug, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct LocalProviderVo {
    #[serde(default)]
    pub id: String,
    /// 内置供应商目录 id（空 = 自定义供应商）
    #[serde(default)]
    pub builtin_id: String,
    #[serde(default)]
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub api_key_configured: bool,
    /// 内置目录声明的环境变量名（apiKey 留空时运行时回退）
    #[serde(default)]
    pub env_key: String,
    #[serde(default)]
    pub protocol: String,
    #[serde(default)]
    pub models: Vec<LocalProviderModelVo>,
}

/// 供应商下的模型提交项（`tier`：high / middle / low）
#[derive(Debug, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct LocalProviderModelVo {
    pub code: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub tier: String,
    #[serde(default = "default_true")]
    pub multimodal: bool,
    #[serde(default)]
    pub context_length: i32,
}

/// 测试自定义模型请求（设置页「测试连接」按钮，使用表单当前值，未保存也可测试）
#[derive(Debug, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct TestLocalModelVo {
    /// 模型编码；为空时只做供应商连通性测试（不核对模型名称）
    #[serde(default)]
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub api_key: String,
    /// 该供应商密钥此前已配置且本次未输入新密钥 → 后端沿用已存密钥
    #[serde(default)]
    pub api_key_configured: bool,
    /// 供应商标识（编辑态下优先按 id 找回已存密钥）
    #[serde(default)]
    pub provider_id: Option<String>,
    /// 内置目录声明的环境变量名（未保存的新供应商测试时使用）
    #[serde(default)]
    pub env_key: Option<String>,
}

/// 测试自定义模型结果（连通失败属于业务结果，以 success=false + message 返回，不抛 Err）
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct TestLocalModelResultVo {
    pub success: bool,
    /// 请求耗时（毫秒）
    pub latency_ms: u64,
    /// 成功为服务端信息摘要（可含模型名称核对提醒），失败为原因说明
    pub message: String,
    /// 服务端返回的可用模型编码（`GET {base}/models` 的 `data[].id`，用于「获取可用模型」）
    #[serde(default)]
    pub models: Vec<String>,
}

/// 远程嵌入模型下拉项（`GET /api/v1/multimedia/models?media_type=6` 公开字段）
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct EmbeddingModelOptionVo {
    /// 模型 ID（服务端多媒体模型主键，可用于 `model_id` 显式指定）
    pub model_id: String,
    /// 模型编码（投递到网关 `model` 字段的值）
    pub model_code: String,
    /// 模型名称（展示用）
    pub model_name: String,
    /// 向量维度（服务端仅嵌入模型下发，可能为空）
    pub dimension: Option<i32>,
}

/// 测试嵌入模型连通性请求（设置页「测试连接」，使用表单当前值，未保存也可测试）
#[derive(Debug, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct TestEmbeddingConfigVo {
    /// 嵌入来源：`server_remote`（远程，缺省）/ 其余按自定义直连处理
    pub vendor: Option<String>,
    pub model_code: Option<String>,
    /// 自定义直连的服务地址（远程模式忽略）
    pub model_url: Option<String>,
    /// 自定义直连的 API Key（留空时沿用已存密钥）
    #[serde(default)]
    pub api_key: String,
    pub dimension: Option<i32>,
}

/// 测试嵌入模型连通性结果（连通/鉴权失败属于业务结果，以 success=false + message 返回，不抛 Err）
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct TestEmbeddingResultVo {
    pub success: bool,
    /// 请求耗时（毫秒）
    pub latency_ms: u64,
    /// 成功为向量维度摘要（维度与向量表不一致时给出提示），失败为错误原文
    pub message: String,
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
    // 模型模式：本地供应商/模型目录已配置则按本地模式（用户可在对话框显式切换远程/本地模型）；
    // 未配置本地模型时兼容旧数据：优先读 useRemoteModel 配置，缺省按 modelVendor 推断
    let model_vendor = state.get_config_value("modelVendor").await.unwrap_or_default();
    let local_configured = !model_config::read_local_models(&state.system_config_mapper)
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
    // 对话模型：本地供应商/模型目录已配置，或网关授权齐备（远程）
    let model_configured = if use_remote { gateway_ok } else { local_configured };
    // 嵌入模型：远程模式随网关授权；自定义模式按地址与模型编码判断（不依赖网关）
    let embedding_vendor = state.get_config_value("embeddingVendor").await.unwrap_or_default();
    let embedding_configured = if crate::commands::agent_init::is_custom_vendor(&embedding_vendor) {
        !state.get_config_value("embeddingModelUrl").await.unwrap_or_default().trim().is_empty()
            && !state.get_config_value("embeddingModelCode").await.unwrap_or_default().trim().is_empty()
    } else {
        gateway_ok
    };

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
    // 兜底字段：其余 key 按配置规范 upsert（Null 跳过）。
    // `serverUrl` 是前端字段名，但运行时统一读取历史兼容键 `serverurl`；
    // 若不归一化，修改服务端地址会写入另一条配置，退出登录后授权页仍显示旧地址。
    for (key, value) in config.extra {
        let storage_key = if key == "serverUrl" { "serverurl" } else { &key };
        let val = match value {
            serde_json::Value::Null => continue,
            serde_json::Value::String(s) => s,
            other => other.to_string(),
        };
        upsert_config(&state, storage_key, &val).await?;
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
            // 敏感字段掩码：本地模型供应商/历史高档模型列表整体掩码密钥（附加 apiKeySet 标记）；其余按键名
            let value = if po.config_key == model_config::LOCAL_PROVIDERS_KEY {
                model_config::mask_local_providers(&value)
            } else if po.config_key == model_config::LEGACY_LOCAL_HIGH_LIST_KEY {
                model_config::mask_legacy_high_list(&value)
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
///
/// 本地模式以「供应商（provider）→ 模型目录（高/中/低档）」为单位保存；
/// 中/低档任务同样使用本地模型（按档位选型，缺失档位按最近档位回退），
/// 从而支持完全不依赖远程网关的纯本地对话。
#[tauri::command(rename_all = "camelCase")]
pub async fn update_model_config(
    state: State<'_, AppState>,
    model_vendor: Option<String>,
    model_url: Option<String>,
    model_name: Option<String>,
    api_key: Option<String>,
    model_multimodal: Option<bool>,
    use_remote_model: Option<bool>,
    local_model_providers: Option<Vec<LocalProviderVo>>,
    local_model_high_list: Option<Vec<LocalHighModelItemVo>>,
    local_model_high_name: Option<String>,
    local_model_high_url: Option<String>,
    local_model_high_api_key: Option<String>,
    local_model_high_multimodal: Option<bool>,
    local_model_high_context_length: Option<i32>,
) -> Result<Res<bool>, AppError> {
    // 模型模式：显式 useRemoteModel 优先；缺省按「是否提交本地供应商 / 旧高档列表」推断
    let providers_present = local_model_providers
        .as_ref()
        .is_some_and(|list| !list.is_empty());
    let legacy_present = local_model_high_list
        .as_ref()
        .is_some_and(|list| !list.is_empty())
        || local_model_high_name
            .as_deref()
            .is_some_and(|v| !v.trim().is_empty());
    let local_mode = match use_remote_model {
        Some(false) => true,
        Some(true) => false,
        None => providers_present || legacy_present,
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
        // 显式切回远程模式且未提交本地供应商：清空供应商列表，避免旧供应商因「存在即本地模式」
        // 继续生效（用户在设置页删除全部供应商即走此路径）。
        if matches!(use_remote_model, Some(true)) && local_model_providers.is_none() {
            model_config::save_local_providers(&state.system_config_mapper, &[])
                .await
                .map_err(AppError::Internal)?;
            crate::config::model_window::refresh_local_context_windows(
                &state.system_config_mapper,
                &state.model_context_windows,
            )
            .await;
        }
    } else {
        // 本地模型模式：校验并持久化供应商 + 模型目录（高/中/低档）
        let vo_providers = match local_model_providers {
            Some(list) => list,
            // 兼容旧前端：仅传 localModelHighList / 单键时，按接入地址折算为供应商
            None => legacy_vo_providers(
                local_model_high_list,
                local_model_high_name,
                local_model_high_url,
                local_model_high_api_key,
                local_model_high_multimodal,
                local_model_high_context_length,
            ),
        };
        if vo_providers.is_empty() {
            return Err(AppError::Validation("请至少配置一个本地模型供应商".into()));
        }
        let mut providers: Vec<model_config::LocalProvider> = Vec::with_capacity(vo_providers.len());
        // 与 providers 同序：该供应商是否需要沿用旧密钥（此前已配置且本次未输入新密钥）
        let mut inherit_flags: Vec<bool> = Vec::with_capacity(vo_providers.len());
        for vo in vo_providers {
            inherit_flags.push(vo.api_key_configured);
            let url = vo.url.trim().to_string();
            if url.is_empty() {
                return Err(AppError::Validation("本地模型供应商的服务地址不能为空".into()));
            }
            let name = if vo.name.trim().is_empty() {
                model_config::derive_provider_name(&url)
            } else {
                vo.name.trim().to_string()
            };
            let mut models: Vec<model_config::LocalProviderModel> = Vec::with_capacity(vo.models.len());
            for m in vo.models {
                let code = m.code.trim().to_string();
                if code.is_empty() {
                    return Err(AppError::Validation(format!(
                        "供应商「{name}」的模型编码不能为空"
                    )));
                }
                models.push(model_config::LocalProviderModel {
                    code,
                    name: m.name.trim().to_string(),
                    tier: model_config::normalize_tier(&m.tier),
                    multimodal: m.multimodal,
                    context_length: m.context_length,
                });
            }
            if models.is_empty() {
                return Err(AppError::Validation(format!(
                    "供应商「{name}」至少配置一个模型"
                )));
            }
            providers.push(model_config::LocalProvider {
                id: if vo.id.trim().is_empty() {
                    uuid::Uuid::new_v4().to_string()
                } else {
                    vo.id.trim().to_string()
                },
                builtin_id: vo.builtin_id.trim().to_string(),
                name,
                url,
                api_key: vo.api_key.trim().to_string(),
                env_key: vo.env_key.trim().to_string(),
                protocol: if vo.protocol.trim().is_empty() {
                    "openai".to_string()
                } else {
                    vo.protocol.trim().to_string()
                },
                models,
            });
        }
        // 密钥沿用：仅对「此前已配置且本次留空」的供应商，按 id / 名称+地址 / 地址+模型编码
        // 匹配旧供应商（前端掩码回显不会丢密钥；用户显式清空密钥时不会被复活）
        let old = model_config::read_local_providers(&state.system_config_mapper).await;
        for (index, inherit) in inherit_flags.iter().enumerate() {
            if *inherit {
                model_config::inherit_provider_key(&old, &mut providers[index]);
            }
        }
        model_config::save_local_providers(&state.system_config_mapper, &providers)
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

/// 旧前端（只传 `localModelHighList` / `localModelHigh*` 单键）折算为供应商提交项：
/// 同一接入地址合并为一个供应商，模型档位记为 high。
fn legacy_vo_providers(
    list: Option<Vec<LocalHighModelItemVo>>,
    single_name: Option<String>,
    single_url: Option<String>,
    single_key: Option<String>,
    single_multimodal: Option<bool>,
    single_context_length: Option<i32>,
) -> Vec<LocalProviderVo> {
    let items = match list {
        Some(list) => list,
        None => match single_name {
            Some(name) => vec![LocalHighModelItemVo {
                name,
                url: single_url.unwrap_or_default(),
                api_key: single_key.unwrap_or_default(),
                // 单键调用不区分是否已配置：留空按沿用旧密钥处理
                api_key_configured: true,
                multimodal: single_multimodal.unwrap_or(true),
                context_length: single_context_length.unwrap_or(0),
            }],
            None => Vec::new(),
        },
    };
    let mut providers: Vec<LocalProviderVo> = Vec::new();
    for item in items {
        let url = item.url.trim().to_string();
        if url.is_empty() || item.name.trim().is_empty() {
            continue;
        }
        let index = match providers
            .iter()
            .position(|p| p.url.trim().eq_ignore_ascii_case(&url))
        {
            Some(i) => i,
            None => {
                providers.push(LocalProviderVo {
                    id: String::new(),
                    builtin_id: String::new(),
                    name: model_config::derive_provider_name(&url),
                    url: url.clone(),
                    api_key: item.api_key.trim().to_string(),
                    api_key_configured: item.api_key_configured,
                    env_key: String::new(),
                    protocol: "openai".to_string(),
                    models: Vec::new(),
                });
                providers.len() - 1
            }
        };
        let provider = &mut providers[index];
        if provider.api_key.is_empty() && !item.api_key.trim().is_empty() {
            provider.api_key = item.api_key.trim().to_string();
        }
        provider.models.push(LocalProviderModelVo {
            code: item.name.trim().to_string(),
            name: item.name.trim().to_string(),
            tier: model_config::TIER_HIGH.to_string(),
            multimodal: item.multimodal,
            context_length: item.context_length,
        });
    }
    providers
}

/// 测试自定义模型连通性（设置页自定义模型卡片的「测试连接」）
///
/// 用表单当前值 GET `{url}/models`（地址归一化口径与 `OpenChatAiChat` 一致：
/// 先按 chat/completions 归一化再回退一级拼 /models）：HTTP 2xx 即视为连通
/// （同时验证服务地址与 API Key），轻量无推理耗时。响应体为 OpenAI 标准
/// 模型列表（`data[].id`）时附带数量与模型名称核对提醒。
/// 测试不落库、不写 chatLog。
#[tauri::command(rename_all = "camelCase")]
pub async fn test_local_model(
    state: State<'_, AppState>,
    config: TestLocalModelVo,
) -> Result<Res<TestLocalModelResultVo>, AppError> {
    let name = config.name.trim();
    let url = config.url.trim();
    if url.is_empty() {
        return Err(AppError::Validation("请先填写服务地址".into()));
    }
    // API Key：新输入优先；留空且此前已配置 → 按 providerId / 地址 / 模型编码沿用已存密钥；
    // 仍为空时按内置目录声明的环境变量回退（与运行时 read_local_models 口径一致）
    let mut api_key = config.api_key.trim().to_string();
    let mut env_key = config
        .env_key
        .as_deref()
        .map(str::trim)
        .unwrap_or_default()
        .to_string();
    if api_key.is_empty() {
        let providers = model_config::read_local_providers(&state.system_config_mapper).await;
        let matched = config
            .provider_id
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .and_then(|pid| providers.iter().find(|p| p.id == pid))
            .or_else(|| {
                providers
                    .iter()
                    .find(|p| p.url.trim().eq_ignore_ascii_case(url))
            })
            .or_else(|| {
                (!name.is_empty())
                    .then(|| {
                        providers
                            .iter()
                            .find(|p| p.models.iter().any(|m| m.code.trim() == name))
                    })
                    .flatten()
            });
        if let Some(provider) = matched {
            if config.api_key_configured {
                api_key = provider.api_key.clone();
            }
            if env_key.is_empty() {
                env_key = provider.env_key.clone();
            }
        }
    }
    if api_key.is_empty() && !env_key.is_empty() {
        api_key = std::env::var(&env_key).unwrap_or_default();
    }

    // 归一化出 /models 地址：…/v1 或 …/v1/chat/completions 均落为 …/v1/models
    let chat_url = crab_chatmodel::vendors::common::normalize_chat_completions_url(url);
    let models_url = chat_url
        .strip_suffix("/chat/completions")
        .map(|base| format!("{base}/models"))
        .unwrap_or(chat_url);

    let started = std::time::Instant::now();
    let send = reqwest::Client::new()
        .get(&models_url)
        .header("Authorization", format!("Bearer {api_key}"))
        .timeout(Duration::from_secs(30))
        .send()
        .await;
    let latency_ms = started.elapsed().as_millis() as u64;

    let fail = |message: String| TestLocalModelResultVo {
        success: false,
        latency_ms,
        message,
        models: Vec::new(),
    };

    let resp = match send {
        Ok(resp) => resp,
        Err(e) => {
            let message = if e.is_timeout() {
                "连接超时（30 秒无响应），请确认服务地址可达且服务已启动".to_string()
            } else {
                format!(
                    "无法连接服务：{}",
                    crab_chatmodel::core::model::format_error_chain(&e)
                )
            };
            return Ok(Res::ok(fail(message)));
        }
    };

    let status = resp.status();
    let resp_text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        let hint = match status.as_u16() {
            401 | 403 => "（API Key 无效或无权限）",
            404 => "（服务地址可能有误，通常需以 /v1 结尾，如 http://localhost:11434/v1）",
            429 => "（请求过于频繁或额度不足）",
            _ => "",
        };
        let snippet: String = resp_text.chars().take(300).collect();
        return Ok(Res::ok(fail(format!(
            "服务返回 HTTP {status}{hint}：{snippet}"
        ))));
    }

    // 2xx：解析模型列表（OpenAI 标准形态 data[].id），附带数量与名称核对提醒
    let parsed: serde_json::Value = match serde_json::from_str(&resp_text) {
        Ok(v) => v,
        Err(_) => {
            return Ok(Res::ok(fail(
                "服务响应不是有效的 JSON，请确认地址为 OpenAI 兼容接口（通常以 /v1 结尾）".into(),
            )));
        }
    };
    let ids: Vec<String> = parsed
        .get("data")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|m| m.get("id").and_then(|v| v.as_str()))
                .map(|s| s.to_string())
                .collect()
        })
        .unwrap_or_default();
    let lower_name = name.to_lowercase();
    let found = !lower_name.is_empty()
        && ids
            .iter()
            .any(|id| id.to_lowercase().contains(&lower_name));
    let message = if ids.is_empty() {
        "服务可用".to_string()
    } else if name.is_empty() {
        format!("服务端返回 {} 个可用模型", ids.len())
    } else if found {
        format!("服务端返回 {} 个可用模型", ids.len())
    } else {
        format!(
            "服务端返回 {} 个可用模型；未在列表中找到「{name}」，请核对模型编码",
            ids.len()
        )
    };
    Ok(Res::ok(TestLocalModelResultVo {
        success: true,
        latency_ms,
        message,
        models: ids,
    }))
}

/// 检查环境变量是否已设置（内置供应商「留空使用环境认证」提示用）
///
/// 返回入参中**已存在且非空**的键名；仅用于 UI 提示，不返回变量值。
#[tauri::command(rename_all = "camelCase")]
pub async fn check_env_keys(keys: Vec<String>) -> Result<Res<Vec<String>>, AppError> {
    let present = keys
        .into_iter()
        .map(|key| key.trim().to_string())
        .filter(|key| !key.is_empty())
        .filter(|key| {
            std::env::var(key)
                .map(|value| !value.trim().is_empty())
                .unwrap_or(false)
        })
        .collect();
    Ok(Res::ok(present))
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
/// + 用户本地供应商的全部模型（高/中/低档均可显式选择）。
/// 每项结构 `{code, name, contextLength, multimodal, type, vendor?, rate?, tier?}`（type: `remote` / `local`）。
/// - `vendor`：远程模型为服务端下发的厂商目录展示名（`provider_name`，缺省回退编码）；
///   本地模型为供应商显示名。
/// - `rate` 为服务端下发的计费倍率，仅远程模型可能有。
/// - `tier` 为本地模型档位，仅本地模型携带。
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
            .header("X-Product-Code", crate::updater::PRODUCT_CODE)
            .header("X-Product-Version", crate::updater::PRODUCT_VERSION)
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

    // 2) 本地供应商模型（所有档位均可显式选择，按供应商名分组展示）：
    //    上下文长度 / 多模态读取用户配置（缺省多模态 true），`tier` 供选择器标注档位
    let local_models = model_config::read_local_models(&state.system_config_mapper).await;
    crate::config::model_window::refresh_local_context_windows(
        &state.system_config_mapper,
        &state.model_context_windows,
    )
    .await;
    for it in local_models {
        let mut model = serde_json::json!({
            "code": it.code,
            "name": it.display_name(),
            "contextLength": it.context_length,
            "multimodal": it.multimodal,
            "type": "local",
            "tier": it.tier,
        });
        if !it.provider_name.trim().is_empty() {
            model["vendor"] = serde_json::json!(it.provider_name);
        }
        models.push(model);
    }

    Ok(Res::ok(models))
}

/// 嵌入模型在多媒体模型表中的类型编码（对应服务端 `MultimediaMediaType.EMBEDDING`）
const EMBEDDING_MEDIA_TYPE: i32 = 6;

/// 嵌入连通性测试文本（发送真实嵌入请求，返回向量即视为配置可用）
const EMBEDDING_TEST_TEXT: &str = "服务器运维智能体嵌入连通性测试";

/// 查询远程网关启用中的嵌入模型列表（`GET /api/v1/multimedia/models?media_type=6`）
///
/// 返回当前用户套餐分配的启用嵌入模型公开信息（含向量维度），供设置页「远程」下拉选择。
/// 不走 SDK 的 MultimediaModelInfo 反序列化（其结构体会丢弃 dimension 字段），直接解析原始 JSON。
/// 未授权或服务端不可用时降级为空列表并告警，不影响自定义嵌入模型的使用。
#[tauri::command(rename_all = "camelCase")]
pub async fn get_embedding_models(
    state: State<'_, AppState>,
) -> Result<Res<Vec<EmbeddingModelOptionVo>>, AppError> {
    let server_url = state.get_config_value("serverurl").await.unwrap_or_default();
    let mut token = state
        .get_config_value("serverAuthRemoteKey")
        .await
        .filter(|v| !v.is_empty());
    if token.is_none() {
        token = state.get_config_value("serverAuthToken").await.filter(|v| !v.is_empty());
    }
    let token = token.unwrap_or_default();

    if server_url.trim().is_empty() || token.is_empty() {
        tracing::info!("[config] get_embedding_models 跳过：网关地址或授权缺失");
        return Ok(Res::ok(vec![]));
    }

    let url = format!(
        "{}/api/v1/multimedia/models",
        server_url.trim().trim_end_matches('/')
    );
    let result = reqwest::Client::new()
        .get(&url)
        .bearer_auth(&token)
        .header("X-Product-Code", crate::updater::PRODUCT_CODE)
        .header("X-Product-Version", crate::updater::PRODUCT_VERSION)
        .query(&[("media_type", EMBEDDING_MEDIA_TYPE)])
        .timeout(Duration::from_secs(30))
        .send()
        .await;

    let body = match result {
        Ok(resp) => {
            let status = resp.status();
            match resp.json::<serde_json::Value>().await {
                Ok(body) => body,
                Err(e) => {
                    tracing::warn!("[config] 嵌入模型列表响应解析失败: http_status={}, {e}", status);
                    return Ok(Res::ok(vec![]));
                }
            }
        }
        Err(e) => {
            tracing::warn!("[config] 查询嵌入模型列表失败: {e}");
            return Ok(Res::ok(vec![]));
        }
    };

    let code = body.get("code").and_then(|v| v.as_i64()).unwrap_or(-1);
    if code != 0 && code != 200 {
        let message = body.get("message").and_then(|v| v.as_str()).unwrap_or_default();
        tracing::warn!("[config] 嵌入模型列表返回业务错误: code={code}, message={message}");
        return Ok(Res::ok(vec![]));
    }

    let models: Vec<EmbeddingModelOptionVo> = body
        .get("data")
        .and_then(|d| d.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let model_code = item.get("model_code").and_then(|v| v.as_str()).unwrap_or_default();
                    if model_code.is_empty() {
                        return None;
                    }
                    let model_id = item.get("model_id").and_then(|v| v.as_str()).unwrap_or_default();
                    let model_name = item
                        .get("model_name")
                        .and_then(|v| v.as_str())
                        .filter(|v| !v.is_empty())
                        .unwrap_or(model_code);
                    let dimension = item.get("dimension").and_then(|v| v.as_i64()).map(|v| v as i32);
                    Some(EmbeddingModelOptionVo {
                        model_id: model_id.to_string(),
                        model_code: model_code.to_string(),
                        model_name: model_name.to_string(),
                        dimension,
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    tracing::info!("[config] 远程启用嵌入模型条数: {}", models.len());
    Ok(Res::ok(models))
}

/// 测试嵌入模型连通性（设置页「测试连接」）
///
/// 使用表单当前值（未保存也可测试）发起一次真实嵌入请求：返回向量即成功，
/// 同时回报维度；维度与本地向量表（1024 维）不一致时给出明确提示。
#[tauri::command(rename_all = "camelCase")]
pub async fn test_embedding_config(
    state: State<'_, AppState>,
    config: TestEmbeddingConfigVo,
) -> Result<Res<TestEmbeddingResultVo>, AppError> {
    let overrides = crate::commands::agent_init::EmbeddingOverrides {
        vendor: config.vendor.clone(),
        model_code: config.model_code.clone(),
        model_url: config.model_url.clone(),
        api_key: Some(config.api_key.clone()).filter(|v| !v.trim().is_empty()),
        dimension: config.dimension,
    };

    let embedding_config = match crate::commands::agent_init::resolve_embedding_config(
        &state.system_config_mapper,
        Some(overrides),
    )
    .await
    {
        Ok(c) => c,
        Err(message) => {
            return Ok(Res::ok(TestEmbeddingResultVo {
                success: false,
                latency_ms: 0,
                message,
            }))
        }
    };

    let model = crab_embedding::EmbeddingModel::new(embedding_config);
    let expected_dimension = model.get_dimension();
    let started = std::time::Instant::now();
    let result = model.embed_checked(EMBEDDING_TEST_TEXT).await;
    let latency_ms = started.elapsed().as_millis() as u64;

    Ok(Res::ok(match result {
        Ok(vector) => {
            let dimension = vector.len() as i32;
            let message = if dimension == expected_dimension {
                format!("嵌入成功，返回 {dimension} 维向量")
            } else {
                format!(
                    "嵌入成功，但返回 {dimension} 维向量，与向量表维度 {expected_dimension} 不一致，写入向量索引会失败，请改用 {expected_dimension} 维的嵌入模型"
                )
            };
            TestEmbeddingResultVo {
                success: true,
                latency_ms,
                message,
            }
        }
        Err(message) => TestEmbeddingResultVo {
            success: false,
            latency_ms,
            message,
        },
    }))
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
