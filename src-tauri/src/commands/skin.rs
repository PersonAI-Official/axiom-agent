//! 皮肤管理 Tauri 命令
//!
//! 本地皮肤（crab-skin 文件系统驱动）+ 皮肤市场（crab-serverapi）

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use crab_skin::{SkinManifest, DEFAULT_SKIN_JSON};
use crab_serverapi::gateway::QualityType;

use crate::commands::chat::stream_chat::{
    build_chat_ai_model_config, resolve_model_mode, ModelMode, ModelTier,
};
use crate::config::AppState;
use crate::error::{AppError, Res};
use crate::updater::{PRODUCT_CODE, PRODUCT_VERSION};

// ==================== 响应类型 ====================

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct SkinInfoVo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: Option<String>,
    pub description: Option<String>,
    pub tags: Vec<String>,
    pub tagline: Option<String>,
    pub has_preview: bool,
    pub preview_url: Option<String>,
    pub is_builtin: bool,
    pub is_active: bool,
    pub error: Option<String>,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct SkinDetailVo {
    pub info: SkinInfoVo,
    pub skin_json: serde_json::Value,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct MarketSkinVo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub description: String,
    pub tags: Vec<String>,
    pub preview_url: String,
    pub download_url: String,
    pub file_size: i64,
    pub download_count: i64,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct MarketPageVo {
    pub list: Vec<MarketSkinVo>,
    pub total: i64,
    pub page: i64,
    pub size: i64,
}

// ==================== 内部工具 ====================

fn to_info_vo(
    manager: &crab_skin::SkinManager,
    info: crab_skin::SkinInfo,
    active_id: &str,
) -> SkinInfoVo {
    SkinInfoVo {
        is_builtin: manager.is_builtin(&info.id),
        is_active: info.id == active_id,
        id: info.id,
        name: info.name,
        version: info.version,
        author: info.author,
        description: info.description,
        tags: info.tags,
        tagline: info.tagline,
        has_preview: info.has_preview,
        preview_url: info.preview_url,
        error: info.error,
    }
}

fn split_tags(tags: Option<String>) -> Vec<String> {
    tags.map(|t| {
        t.split([',', '，'])
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    })
    .unwrap_or_default()
}

async fn build_market_client(
    state: &AppState,
) -> Result<
    (
        crab_serverapi::skin::SkinMarketClient,
        crab_serverapi::AuthorizedClientContext,
    ),
    AppError,
> {
    let base_url = state
        .get_config_value("serverurl")
        .await
        .ok_or_else(|| AppError::Business("服务端基础地址未配置".into()))?;
    let token = state
        .get_config_value("serverAuthToken")
        .await
        .ok_or_else(|| AppError::Business("客户端授权token不存在".into()))?;
    let client = crab_serverapi::skin::SkinMarketClient::new(&base_url)
        .map_err(|e| AppError::Business(format!("创建皮肤市场客户端失败: {}", e)))?;
    let context = crab_serverapi::AuthorizedClientContext::new()
        .with_token(&token)
        .with_product_code(PRODUCT_CODE)
        .with_product_version(PRODUCT_VERSION);
    Ok((client, context))
}

// ==================== 本地皮肤命令 ====================

/// 列出已安装皮肤
#[tauri::command(rename_all = "camelCase")]
pub async fn list_skins(state: State<'_, AppState>) -> Result<Res<Vec<SkinInfoVo>>, AppError> {
    let manager = state.skin_manager.clone();
    let (skins, active_id) = tauri::async_runtime::spawn_blocking(move || {
        let active_id = manager.active_id();
        let skins = manager.list_skins()?;
        Ok::<_, crab_skin::SkinError>((skins, active_id))
    })
    .await
    .map_err(|e| AppError::Internal(format!("皮肤列表任务失败: {}", e)))??;
    let list = skins
        .into_iter()
        .map(|info| to_info_vo(&state.skin_manager, info, &active_id))
        .collect();
    Ok(Res::ok(list))
}

/// 获取指定皮肤详情
#[tauri::command(rename_all = "camelCase")]
pub async fn get_skin(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<SkinDetailVo>, AppError> {
    let manager = state.skin_manager.clone();
    let (info, value, active_id) = tauri::async_runtime::spawn_blocking(move || {
        let active_id = manager.active_id();
        let (info, value) = manager.get_skin(&id)?;
        Ok::<_, crab_skin::SkinError>((info, value, active_id))
    })
    .await
    .map_err(|e| AppError::Internal(format!("皮肤详情任务失败: {}", e)))??;
    Ok(Res::ok(SkinDetailVo {
        info: to_info_vo(&state.skin_manager, info, &active_id),
        skin_json: value,
    }))
}

/// 获取当前激活皮肤详情
#[tauri::command(rename_all = "camelCase")]
pub async fn get_active_skin(state: State<'_, AppState>) -> Result<Res<SkinDetailVo>, AppError> {
    let manager = state.skin_manager.clone();
    let (info, value, active_id) = tauri::async_runtime::spawn_blocking(move || {
        let active_id = manager.active_id();
        let (info, value) = manager.get_active_skin()?;
        Ok::<_, crab_skin::SkinError>((info, value, active_id))
    })
    .await
    .map_err(|e| AppError::Internal(format!("激活皮肤任务失败: {}", e)))??;
    Ok(Res::ok(SkinDetailVo {
        info: to_info_vo(&state.skin_manager, info, &active_id),
        skin_json: value,
    }))
}

/// 激活指定皮肤
#[tauri::command(rename_all = "camelCase")]
pub async fn activate_skin(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<()>, AppError> {
    let manager = state.skin_manager.clone();
    tauri::async_runtime::spawn_blocking(move || manager.activate_skin(&id))
        .await
        .map_err(|e| AppError::Internal(format!("皮肤激活任务失败: {}", e)))??;
    let _ = app.emit("skin-changed", ());
    Ok(Res::ok(()))
}

/// 从 zip 字节安装皮肤
#[tauri::command(rename_all = "camelCase")]
pub async fn install_skin(
    app: AppHandle,
    state: State<'_, AppState>,
    zip_bytes: Vec<u8>,
    overwrite: Option<bool>,
) -> Result<Res<SkinInfoVo>, AppError> {
    let manager = state.skin_manager.clone();
    let allow_overwrite = overwrite.unwrap_or(false);
    let result = tauri::async_runtime::spawn_blocking(move || {
        let info = manager.install_with_overwrite(&zip_bytes, allow_overwrite)?;
        let active_id = manager.active_id();
        Ok::<_, crab_skin::SkinError>((info, active_id))
    })
    .await
    .map_err(|e| AppError::Internal(format!("皮肤安装任务失败: {}", e)))?;
    let (info, active_id) = match result {
        Ok(v) => v,
        Err(crab_skin::SkinError::AlreadyExists(id)) => {
            return Ok(Res::custom(409, format!("皮肤「{}」已存在", id), None));
        }
        Err(e) => return Err(e.into()),
    };
    let _ = app.emit("skin-changed", ());
    Ok(Res::ok(to_info_vo(&state.skin_manager, info, &active_id)))
}

/// 从本地 zip 文件路径导入皮肤
#[tauri::command(rename_all = "camelCase")]
pub async fn import_skin(
    app: AppHandle,
    state: State<'_, AppState>,
    zip_path: String,
    overwrite: Option<bool>,
) -> Result<Res<SkinInfoVo>, AppError> {
    let manager = state.skin_manager.clone();
    let allow_overwrite = overwrite.unwrap_or(false);
    let result = tauri::async_runtime::spawn_blocking(move || {
        let path = std::path::Path::new(&zip_path);
        if std::fs::metadata(path)?.len() > crab_skin::MAX_ZIP_INPUT_BYTES {
            return Err(crab_skin::SkinError::TooLarge(format!(
                "ZIP包超过{}字节上限",
                crab_skin::MAX_ZIP_INPUT_BYTES
            )));
        }
        let bytes = std::fs::read(path)?;
        let info = manager.install_with_overwrite(&bytes, allow_overwrite)?;
        let active_id = manager.active_id();
        Ok::<_, crab_skin::SkinError>((info, active_id))
    })
    .await
    .map_err(|e| AppError::Internal(format!("皮肤导入任务失败: {}", e)))?;
    let (info, active_id) = match result {
        Ok(v) => v,
        Err(crab_skin::SkinError::AlreadyExists(id)) => {
            return Ok(Res::custom(409, format!("皮肤「{}」已存在", id), None));
        }
        Err(e) => return Err(e.into()),
    };
    let _ = app.emit("skin-changed", ());
    Ok(Res::ok(to_info_vo(&state.skin_manager, info, &active_id)))
}

/// 以 skin.json 内容（+可选预览图）安装皮肤，供 AI 生成皮肤使用
#[tauri::command(rename_all = "camelCase")]
pub async fn install_skin_files(
    app: AppHandle,
    state: State<'_, AppState>,
    skin_json: String,
    preview_png: Option<Vec<u8>>,
) -> Result<Res<SkinInfoVo>, AppError> {
    let manager = state.skin_manager.clone();
    let (info, active_id) = tauri::async_runtime::spawn_blocking(move || {
        let info = manager.install_files(&skin_json, preview_png)?;
        let active_id = manager.active_id();
        Ok::<_, crab_skin::SkinError>((info, active_id))
    })
    .await
    .map_err(|e| AppError::Internal(format!("皮肤安装任务失败: {}", e)))??;
    let _ = app.emit("skin-changed", ());
    Ok(Res::ok(to_info_vo(&state.skin_manager, info, &active_id)))
}

/// 保存皮肤（更新已有皮肤的 skin.json）
#[tauri::command(rename_all = "camelCase")]
pub async fn save_skin(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    skin_json: String,
) -> Result<Res<SkinInfoVo>, AppError> {
    let manager = state.skin_manager.clone();
    let (info, active_id) = tauri::async_runtime::spawn_blocking(move || {
        let active_id = manager.active_id();
        let info = manager.update_skin_json(&id, &skin_json)?;
        Ok::<_, crab_skin::SkinError>((info, active_id))
    })
    .await
    .map_err(|e| AppError::Internal(format!("皮肤保存任务失败: {}", e)))??;
    let _ = app.emit("skin-changed", ());
    Ok(Res::ok(to_info_vo(&state.skin_manager, info, &active_id)))
}

/// 创建新皮肤（系统自动生成 UUID）
#[tauri::command(rename_all = "camelCase")]
pub async fn create_skin(
    app: AppHandle,
    state: State<'_, AppState>,
    name: String,
    skin_json: Option<String>,
) -> Result<Res<SkinInfoVo>, AppError> {
    let manager = state.skin_manager.clone();
    let (info, active_id) = tauri::async_runtime::spawn_blocking(move || {
        let active_id = manager.active_id();
        let info = manager.create_skin(&name, skin_json.as_deref())?;
        Ok::<_, crab_skin::SkinError>((info, active_id))
    })
    .await
    .map_err(|e| AppError::Internal(format!("皮肤创建任务失败: {}", e)))??;
    let _ = app.emit("skin-changed", ());
    Ok(Res::ok(to_info_vo(&state.skin_manager, info, &active_id)))
}

/// 卸载皮肤（default 不可卸载）
#[tauri::command(rename_all = "camelCase")]
pub async fn uninstall_skin(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<()>, AppError> {
    let manager = state.skin_manager.clone();
    tauri::async_runtime::spawn_blocking(move || manager.uninstall(&id))
        .await
        .map_err(|e| AppError::Internal(format!("皮肤卸载任务失败: {}", e)))??;
    let _ = app.emit("skin-changed", ());
    Ok(Res::ok(()))
}

/// 导出皮肤为 zip 字节；传入 savePath 时同时由后端写入该路径
/// （前端经 Tauri 原生保存对话框取得路径，规避 WebView2 File System Access API
/// 对系统目录的限制），返回的 zip 字节前端可忽略。
#[tauri::command(rename_all = "camelCase")]
pub async fn export_skin(
    state: State<'_, AppState>,
    id: String,
    save_path: Option<String>,
) -> Result<Res<Vec<u8>>, AppError> {
    let manager = state.skin_manager.clone();
    let bytes = tauri::async_runtime::spawn_blocking(move || manager.export(&id))
        .await
        .map_err(|e| AppError::Internal(format!("皮肤导出任务失败: {}", e)))??;
    if let Some(save_path) = save_path {
        std::fs::write(&save_path, &bytes)
            .map_err(|e| AppError::Internal(format!("导出皮肤失败: {e}")))?;
    }
    Ok(Res::ok(bytes))
}

/// 读取皮肤目录下的资源文件字节
#[tauri::command(rename_all = "camelCase")]
pub async fn read_skin_resource(
    state: State<'_, AppState>,
    id: String,
    path: String,
) -> Result<Res<Vec<u8>>, AppError> {
    let manager = state.skin_manager.clone();
    let bytes = tauri::async_runtime::spawn_blocking(move || manager.read_resource(&id, &path))
        .await
        .map_err(|e| AppError::Internal(format!("皮肤资源读取任务失败: {}", e)))??;
    Ok(Res::ok(bytes))
}

/// 写入皮肤目录 resources/ 下的资源文件（供皮肤编辑器上传背景图等）
#[tauri::command(rename_all = "camelCase")]
pub async fn write_skin_resource(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    path: String,
    bytes: Vec<u8>,
) -> Result<Res<()>, AppError> {
    let manager = state.skin_manager.clone();
    tauri::async_runtime::spawn_blocking(move || manager.write_resource(&id, &path, &bytes))
        .await
        .map_err(|e| AppError::Internal(format!("皮肤资源写入任务失败: {}", e)))??;
    let _ = app.emit("skin-changed", ());
    Ok(Res::ok(()))
}

// ==================== 皮肤市场命令 ====================

/// 分页查询皮肤市场列表
#[tauri::command(rename_all = "camelCase")]
pub async fn list_market_skins(
    state: State<'_, AppState>,
    tags: Option<String>,
    keyword: Option<String>,
    page: Option<u32>,
    size: Option<u32>,
) -> Result<Res<MarketPageVo>, AppError> {
    let (client, context) = build_market_client(&state).await?;
    let query = crab_serverapi::skin::SkinMarketQuery {
        tags,
        keyword,
        page: Some(page.unwrap_or(1) as i32),
        page_size: Some(size.unwrap_or(20) as i32),
        ..Default::default()
    };
    let result = client.list(&context, &query).await?;
    let list = result
        .items
        .unwrap_or_default()
        .into_iter()
        .map(|item| MarketSkinVo {
            id: item.id.unwrap_or_default(),
            name: item.name.unwrap_or_default(),
            version: String::new(),
            author: item.author.unwrap_or_default(),
            description: String::new(),
            tags: split_tags(item.tags),
            preview_url: item.preview_url.unwrap_or_default(),
            download_url: String::new(),
            file_size: item.file_size.unwrap_or(0),
            download_count: item.download_count.unwrap_or(0),
        })
        .collect();
    Ok(Res::ok(MarketPageVo {
        list,
        total: result.total.unwrap_or(0),
        page: result.page.unwrap_or(1) as i64,
        size: result.page_size.unwrap_or(20) as i64,
    }))
}

/// 获取皮肤市场详情
#[tauri::command(rename_all = "camelCase")]
pub async fn get_market_skin(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<MarketSkinVo>, AppError> {
    let (client, context) = build_market_client(&state).await?;
    let detail = client.detail(&context, &id).await?;
    Ok(Res::ok(MarketSkinVo {
        id: detail.id.unwrap_or_default(),
        name: detail.name.unwrap_or_default(),
        version: String::new(),
        author: detail.author.unwrap_or_default(),
        description: detail.description.unwrap_or_default(),
        tags: split_tags(detail.tags),
        preview_url: detail.preview_url.unwrap_or_default(),
        download_url: detail.file_url.unwrap_or_default(),
        file_size: detail.file_size.unwrap_or(0),
        download_count: detail.download_count.unwrap_or(0),
    }))
}

/// AI 生成皮肤（对应 `POST /api/skin/aiGenerate`）
#[tauri::command(rename_all = "camelCase")]
pub async fn ai_generate_skin(
    app: AppHandle,
    state: State<'_, AppState>,
    description: String,
) -> Result<Res<SkinInfoVo>, AppError> {
    let description = description.trim().to_string();
    if description.is_empty() {
        return Err(AppError::Validation("风格描述不能为空".into()));
    }

    let model_vendor = state.get_config_value("modelVendor").await.unwrap_or_default();
    let model_url = state.get_config_value("modelUrl").await.unwrap_or_default();
    let model_name = state.get_config_value("modelName").await.unwrap_or_default();
    let api_key = state.get_config_value("apiKey").await.unwrap_or_default();

    // 模型是否已配置：与对话/标题生成同口径——本地供应商目录、远程服务标识或旧直连 modelName
    let model_configured = match resolve_model_mode(&state.system_config_mapper, &model_vendor).await {
        ModelMode::Remote => !model_vendor.is_empty(),
        ModelMode::Local => true,
        ModelMode::Direct => !model_name.is_empty(),
    };
    if !model_configured {
        return Err(AppError::Business("请先配置AI模型".into()));
    }

    let skill_rules = include_str!("../../../resources/skills/skin-designer/SKILL.md");

    let system_prompt = format!(
        r##"你是一个皮肤设计器。根据用户的风格描述，生成一份合法的 skin.json。

## 规则摘要

1. 必须输出一个合法的 JSON 对象，不要包含任何解释文字
2. 必填字段：id（仅字母/数字/下划线/中划线，长度1-64）、name、version（如"1.0.0"）
3. id 建议用风格英文名小写加中划线，如 dark-night、cyberpunk-2077、fresh-green
4. CSS 变量名必须以 -- 开头
5. CSS 值禁止包含：url()、@import、expression()、javascript:
6. 深色皮肤必须同时覆盖 --app-text-rgb（如 "29,29,31"）、--app-bg（如 "#1a1a2e"）、--app-card-bg 等变量
7. --el-color-primary-light-3/5/7/8/9 必须是主色向背景色方向递进的渐浅阶梯
8. preview 字段如果设置，必须是 http/https URL
9. resources 中的本地路径必须以 resources/ 开头，不允许绝对路径或 ..

## 默认皮肤模板参考（colors 结构）

{DEFAULT_SKIN_JSON}

## 完整技能文档

{skill_rules}

请只输出 JSON 对象，不要包含 markdown 代码块标记（如 ```json）。"##
    );

    let user_prompt = format!(
        "请生成一套皮肤，风格要求：{}\n皮肤名称（name字段）使用：{}\n请只输出JSON对象。",
        description, description
    );

    let mut ctx = crab_chatmodel::ChatContextManager::new();
    ctx.add_user_message(&format!("{}\n\n{}", system_prompt, user_prompt));

    // 与对话统一选型：皮肤生成属于中档任务。本地模式使用用户标注的中档模型
    // （缺失时按最近档位回退），远程模式仍按 server_remote 中档质量参数选型。
    let model_config = build_chat_ai_model_config(
        &model_vendor,
        &model_name,
        &model_url,
        &api_key,
        &state.system_config_mapper,
        ModelTier::Middle,
        None,
    )
    .await;
    let mut builder = crab_chatmodel::ChatAiModelBuilder::new()
        .vendor(
            model_config
                .vendor
                .clone()
                .unwrap_or_else(|| "openai".to_string()),
        )
        .model_code(model_config.model_code.clone().unwrap_or_default())
        .quality(QualityType::Middle)
        .context_manager(ctx);
    if let Some(key) = model_config.api_key.clone() {
        builder = builder.api_key(key);
    }
    if let Some(url) = model_config.model_url.clone() {
        builder = builder.model_url(url);
    }
    if let Some(key) = model_config.remote_server_api_key.clone() {
        builder = builder.remote_server_api_key(key);
    }
    if let Some(client_id) = model_config.client_id.clone() {
        builder = builder.client_id(client_id);
    }
    if let Some(public_key) = model_config.public_key.clone() {
        builder = builder.public_key(public_key);
    }
    if cfg!(debug_assertions) {
        builder = builder.chat_log_dir(format!("{}/chatLog/system", state.data_dir.display()));
    }
    let instance = builder
        .build()
        .map_err(|e| AppError::AiModel(format!("构建AI模型失败: {}", e)))?;

    let max_attempts = 3;
    let mut last_error = String::new();

    for attempt in 0..max_attempts {
        let answer = instance
            .send_to_ai("ai_generate_skin")
            .await
            .map_err(|e| AppError::AiModel(format!("调用AI模型失败: {}", e)))?;

        let response_text = answer.text_content().to_string();
        let json_str = match extract_json_from_response(&response_text) {
            Some(s) => s,
            None => {
                last_error = "AI响应中未找到有效JSON".to_string();
                if attempt < max_attempts - 1 {
                    continue;
                }
                return Err(AppError::Business(last_error));
            }
        };

        // 第一层：直接解析
        let value = match serde_json::from_str::<serde_json::Value>(&json_str) {
            Ok(v) => v,
            Err(_) => {
                // 第二层：json-repair 修复
                match try_repair_json(&json_str) {
                    Ok(v) => v,
                    Err(e) => {
                        last_error = format!("JSON解析和修复均失败: {}", e);
                        if attempt < max_attempts - 1 {
                            continue;
                        }
                        return Err(AppError::Business(last_error));
                    }
                }
            }
        };

        // 第三层：皮肤规则校验
        match SkinManifest::parse(&value) {
            Ok(_) => {
                let manager = state.skin_manager.clone();
                let (info, active_id) = tauri::async_runtime::spawn_blocking(move || {
                    // AI 生成的 id 容易撞名，冲突时自动追加序号而不是覆盖已有皮肤
                    let mut value = value;
                    let base_id = value
                        .get("id")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string();
                    let mut candidate = base_id.clone();
                    for n in 2..100 {
                        if !manager.root().join(&candidate).exists() {
                            break;
                        }
                        candidate = format!("{}-{}", base_id, n);
                    }
                    if candidate != base_id {
                        value["id"] = serde_json::Value::String(candidate);
                    }
                    let json_str = serde_json::to_string_pretty(&value)?;
                    let info = manager.install_files(&json_str, None)?;
                    let active_id = manager.active_id();
                    manager.activate_skin(&info.id)?;
                    Ok::<_, crab_skin::SkinError>((info, active_id))
                })
                .await
                .map_err(|e| AppError::Internal(format!("皮肤安装任务失败: {}", e)))??;

                let _ = app.emit("skin-changed", ());
                return Ok(Res::ok(to_info_vo(&state.skin_manager, info, &active_id)));
            }
            Err(e) => {
                last_error = format!("皮肤JSON校验失败: {}", e);
                if attempt < max_attempts - 1 {
                    continue;
                }
                return Err(AppError::Business(last_error));
            }
        }
    }

    Err(AppError::Business(format!("AI生成皮肤失败，已重试{}次: {}", max_attempts, last_error)))
}

fn extract_json_from_response(text: &str) -> Option<String> {
    let text = text.trim();
    if let Some(start) = text.find("```json") {
        let after = &text[start + 7..];
        if let Some(end) = after.find("```") {
            return Some(after[..end].trim().to_string());
        }
    }
    if let Some(start) = text.find("```") {
        let after = &text[start + 3..];
        if let Some(end) = after.find("```") {
            let inner = after[..end].trim();
            if inner.starts_with('{') {
                return Some(inner.to_string());
            }
        }
    }
    if text.starts_with('{') {
        if let Some(end) = text.rfind('}') {
            return Some(text[..=end].to_string());
        }
    }
    if let Some(start) = text.find('{') {
        if let Some(end) = text.rfind('}') {
            return Some(text[start..=end].to_string());
        }
    }
    None
}

/// 轻量级 JSON 修复：处理 LLM 输出的常见格式问题
fn try_repair_json(input: &str) -> Result<serde_json::Value, String> {
    let mut s = input.trim().to_string();

    // 去除 // 单行注释（不在字符串内的）
    let mut result = String::with_capacity(s.len());
    let chars: Vec<char> = s.chars().collect();
    let mut in_string = false;
    let mut i = 0;
    while i < chars.len() {
        if in_string {
            result.push(chars[i]);
            if chars[i] == '\\' && i + 1 < chars.len() {
                i += 1;
                result.push(chars[i]);
            } else if chars[i] == '"' {
                in_string = false;
            }
        } else if chars[i] == '/' && i + 1 < chars.len() && chars[i + 1] == '/' {
            // 跳过到行尾
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        } else {
            if chars[i] == '"' {
                in_string = true;
            }
            result.push(chars[i]);
        }
        i += 1;
    }
    s = result;

    // 去除尾随逗号（,} 或 ,]）
    let re_trailing_comma = regex::Regex::new(r",\s*([}\]])").unwrap();
    s = re_trailing_comma.replace_all(&s, "$1").to_string();

    // 补齐缺失的闭合括号
    let open_braces = s.chars().filter(|&c| c == '{').count();
    let close_braces = s.chars().filter(|&c| c == '}').count();
    let open_brackets = s.chars().filter(|&c| c == '[').count();
    let close_brackets = s.chars().filter(|&c| c == ']').count();
    for _ in 0..open_brackets.saturating_sub(close_brackets) {
        s.push(']');
    }
    for _ in 0..open_braces.saturating_sub(close_braces) {
        s.push('}');
    }

    // 尝试解析
    serde_json::from_str::<serde_json::Value>(&s)
        .map_err(|e| format!("JSON修复后仍解析失败: {}", e))
}

/// 下载市场皮肤 zip 字节（下载计数 +1，返回 zip 内容）
#[tauri::command(rename_all = "camelCase")]
pub async fn download_market_skin(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<Vec<u8>>, AppError> {
    let (client, context) = build_market_client(&state).await?;
    let result = client.download(&context, &id).await?;
    let file_url = result
        .file_url
        .ok_or_else(|| AppError::Business("服务端未返回皮肤下载地址".into()))?;
    let bytes = client.download_zip(&file_url).await?;
    Ok(Res::ok(bytes))
}
