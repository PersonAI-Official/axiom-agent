//! 工作空间与任务 Tauri 命令 — 对应 Java: `WorkspaceInfoController` + `QuestInfoController`
//!
//! 单运维智能体收敛后：系统只有一个默认工作空间（路径存于 system_config.workspacePath），
//! quest 不再带 workspace 维度。

use serde::Serialize;
use std::sync::Arc;
use tauri::{Emitter, State};
use crate::config::{AppState, DEFAULT_WORKSPACE_ID};
use crate::error::{AppError, Res};
use std::fs;
use std::path::Path;

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceTreeNode {
    pub id: String,
    pub name: String,
    pub parent_id: Option<String>,
    pub r#type: String, // "workspace" | "quest"
    pub absolute_path: Option<String>,
    pub create_time: Option<String>,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFileInfo {
    pub name: String,
    pub relative_path: String,
    pub absolute_path: String,
    pub is_dir: bool,
}

/// 默认工作空间节点（id 恒为 default，路径取 system_config.workspacePath）
async fn default_workspace_node(state: &AppState) -> WorkspaceTreeNode {
    let absolute_path = state
        .get_config_value("workspacePath")
        .await
        .filter(|p| !p.is_empty());
    WorkspaceTreeNode {
        id: DEFAULT_WORKSPACE_ID.to_string(),
        name: "默认工作空间".to_string(),
        parent_id: None,
        r#type: "workspace".into(),
        absolute_path,
        create_time: None,
    }
}

fn quest_to_node(q: crab_storage::QuestInfoPo) -> WorkspaceTreeNode {
    WorkspaceTreeNode {
        id: q.id,
        name: q.name,
        parent_id: Some(DEFAULT_WORKSPACE_ID.to_string()),
        r#type: "quest".into(),
        absolute_path: None,
        create_time: q.create_time,
    }
}

fn list_files_recursive(dir: &Path, base: &Path, depth: u32, files: &mut Vec<WorkspaceFileInfo>) {
    if depth > 5 {
        return;
    }
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name == "node_modules" || name == "target" || name == "dist" || name == "build" || name == "out" || name == "__pycache__" {
            continue;
        }
        let relative_path = path.strip_prefix(base).unwrap_or(&path).to_string_lossy().to_string();
        let is_dir = path.is_dir();
        files.push(WorkspaceFileInfo {
            name: name.clone(),
            relative_path: relative_path.clone(),
            absolute_path: path.to_string_lossy().to_string(),
            is_dir,
        });
        if is_dir {
            list_files_recursive(&path, base, depth + 1, files);
        }
    }
}

/// 列出默认工作空间下的文件（前端 @ 引用文件用）
#[tauri::command(rename_all = "camelCase")]
pub async fn list_workspace_files(
    state: State<'_, AppState>,
    keyword: Option<String>,
) -> Result<Res<Vec<WorkspaceFileInfo>>, AppError> {
    let mut all_files: Vec<WorkspaceFileInfo> = Vec::new();
    if let Some(abs_path) = state.get_config_value("workspacePath").await.filter(|p| !p.is_empty()) {
        let base = Path::new(&abs_path);
        if base.exists() && base.is_dir() {
            list_files_recursive(base, base, 0, &mut all_files);
        }
    }
    let kw = keyword.unwrap_or_default().to_lowercase();
    if !kw.is_empty() {
        all_files.retain(|f| f.name.to_lowercase().contains(&kw) || f.relative_path.to_lowercase().contains(&kw));
    }
    all_files.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    if all_files.len() > 50 {
        all_files.truncate(50);
    }
    Ok(Res::ok(all_files))
}

/// 工作空间树：单个默认工作空间节点 + 最近 quest 列表（最多 50 条）
#[tauri::command(rename_all = "camelCase")]
pub async fn get_workspace_tree(state: State<'_, AppState>) -> Result<Res<Vec<WorkspaceTreeNode>>, AppError> {
    let quest_limit = 50i64;
    let quests = state.quest_info_mapper.select_page(None, quest_limit).await?;
    let mut nodes: Vec<WorkspaceTreeNode> = vec![default_workspace_node(&state).await];
    nodes.extend(quests.into_iter().map(quest_to_node));
    Ok(Res::ok(nodes))
}

/// 查询更多 quest（keyset 游标分页）
#[tauri::command(rename_all = "camelCase")]
pub async fn get_workspace_quests(
    state: State<'_, AppState>,
    before_create_time: Option<String>,
) -> Result<Res<Vec<WorkspaceTreeNode>>, AppError> {
    let limit = 50i64;
    let quests = state
        .quest_info_mapper
        .select_page(before_create_time, limit)
        .await?;
    let nodes: Vec<WorkspaceTreeNode> = quests.into_iter().map(quest_to_node).collect();
    Ok(Res::ok(nodes))
}

/// 关键词模糊检索 quest（标题 + 对话内容），返回默认工作空间节点 + 命中的 quest 节点
#[tauri::command(rename_all = "camelCase")]
pub async fn search_quests(
    state: State<'_, AppState>,
    keyword: String,
) -> Result<Res<Vec<WorkspaceTreeNode>>, AppError> {
    let keyword = keyword.trim().to_string();
    if keyword.is_empty() {
        return Ok(Res::ok(Vec::new()));
    }
    let quests = state
        .quest_info_mapper
        .search_by_keyword(&keyword, 100)
        .await?;
    let mut nodes: Vec<WorkspaceTreeNode> = Vec::new();
    if !quests.is_empty() {
        nodes.push(default_workspace_node(&state).await);
    }
    nodes.extend(quests.into_iter().map(quest_to_node));
    Ok(Res::ok(nodes))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn create_quest(
    state: State<'_, AppState>,
    app_handle: tauri::AppHandle,
    name: String,
    model_code: Option<String>,
    model_type: Option<String>,
) -> Result<Res<crab_storage::QuestInfoPo>, AppError> {
    let po = crab_storage::QuestInfoPo {
        id: uuid::Uuid::new_v4().to_string().replace('-', ""),
        name: name.clone(),
        quest_type: None,
        // 会话模型偏好：显式选择写入，空/自动不落库（后续发送时由 update_quest_model 更新）
        model_code: model_code.filter(|v| !v.is_empty()),
        model_type: model_type.filter(|v| !v.is_empty()),
        create_time: Some(chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string()),
    };
    state.quest_info_mapper.insert(&po).await?;

    if name.chars().count() > 8 {
        let quest_id = po.id.clone();
        let quest_info_mapper = state.quest_info_mapper.clone();
        let system_config_mapper = state.system_config_mapper.clone();

        tauri::async_runtime::spawn(async move {
            match generate_quest_title(&system_config_mapper, &name).await {
                Ok(short_title) => {
                    if let Err(e) = quest_info_mapper.update_name(&quest_id, &short_title).await {
                        tracing::warn!(quest_id = %quest_id, error = %e, "更新 quest 短标题失败");
                    } else {
                        let _ = app_handle.emit("quest-title-updated", serde_json::json!({
                            "questId": quest_id,
                            "title": short_title,
                        }));
                    }
                }
                Err(e) => {
                    tracing::warn!(quest_id = %quest_id, error = %e, "生成 quest 短标题失败");
                }
            }
        });
    }

    Ok(Res::ok(po))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn delete_quest(state: State<'_, AppState>, id: String) -> Result<Res<bool>, AppError> {
    state.quest_info_mapper.delete(&id).await?;
    Ok(Res::ok(true))
}

/// 更新会话模型偏好（用户每次发送时同步；modelCode/modelType 传空即置回自动选择）
#[tauri::command(rename_all = "camelCase")]
pub async fn update_quest_model(
    state: State<'_, AppState>,
    id: String,
    model_code: Option<String>,
    model_type: Option<String>,
) -> Result<Res<bool>, AppError> {
    state.quest_info_mapper.update_model(&id, model_code, model_type).await?;
    Ok(Res::ok(true))
}

async fn generate_quest_title(
    system_config_mapper: &Arc<dyn crab_storage::SystemConfigMapper>,
    original_name: &str,
) -> Result<String, String> {
    use crab_chatmodel::builder::ChatModelInstance;
    use crab_chatmodel::{ChatAiModel, ChatAiModelBuilder, ChatContextManager, QualityType};

    let model_vendor = crate::commands::chat::stream_chat::get_config_value(system_config_mapper, "modelVendor").await.unwrap_or_default();
    let model_url = crate::commands::chat::stream_chat::get_config_value(system_config_mapper, "modelUrl").await.unwrap_or_default();
    let model_name = crate::commands::chat::stream_chat::get_config_value(system_config_mapper, "modelName").await.unwrap_or_default();
    let system_api_key = crate::commands::chat::stream_chat::get_config_value(system_config_mapper, "apiKey").await.unwrap_or_default();

    // 模型是否已配置：远程模式看服务端标识，本地模式看本地模型目录，直连看 modelName
    let model_configured = match crate::commands::chat::stream_chat::resolve_model_mode(system_config_mapper, &model_vendor).await {
        crate::commands::chat::stream_chat::ModelMode::Remote => {
            crate::commands::person_ai::is_logged_in(system_config_mapper).await
        }
        crate::commands::chat::stream_chat::ModelMode::Local => {
            !crate::commands::model_config::read_local_models(system_config_mapper)
                .await
                .is_empty()
        }
        crate::commands::chat::stream_chat::ModelMode::Direct => !model_name.is_empty(),
    };
    if !model_configured {
        return Err("AI 模型未配置".to_string());
    }

    let config = crate::commands::chat::stream_chat::build_chat_ai_model_config(
        &model_vendor, &model_name, &model_url,
        &system_api_key,
        system_config_mapper,
        crate::commands::chat::stream_chat::ModelTier::Low,
        None,
    ).await;

    let prompt = format!(
        "请将以下内容概括为一个简短的标题，要求：\n1. 中文\n2. 不超过8个字\n3. 只输出标题本身，不要引号、不要标点、不要解释\n\n内容：{}",
        original_name
    );

    let mut context_manager = ChatContextManager::new();
    context_manager.add_user_message(&prompt);

    let mut builder = ChatAiModelBuilder::new()
        .vendor(config.vendor.clone().unwrap_or_else(|| "openai".to_string()))
        .model_code(config.model_code.clone().unwrap_or_default())
        .system("你是一个标题生成助手，根据用户内容生成简短标题。")
        .agent_name("title-generator")
        .quality(QualityType::Low)
        .context_manager(context_manager);

    if let Some(api_key) = &config.api_key {
        builder = builder.api_key(api_key);
    }
    if let Some(model_url) = &config.model_url {
        builder = builder.model_url(model_url);
    }
    if let Some(remote_key) = &config.remote_server_api_key {
        builder = builder.remote_server_api_key(remote_key);
    }
    if let Some(client_id) = &config.client_id {
        builder = builder.client_id(client_id);
    }
    if let Some(public_key) = &config.public_key {
        builder = builder.public_key(public_key);
    }

    let instance = builder.build()?;
    let conversation_id = uuid::Uuid::new_v4().to_string().replace('-', "");
    let answer = match instance {
        ChatModelInstance::OpenAi(m) => m.send_to_ai_stream(&conversation_id).await,
        ChatModelInstance::DeepSeek(m) => m.send_to_ai_stream(&conversation_id).await,
        ChatModelInstance::Doubao(m) => m.send_to_ai_stream(&conversation_id).await,
        ChatModelInstance::GLM(m) => m.send_to_ai_stream(&conversation_id).await,
        ChatModelInstance::Kimi(m) => m.send_to_ai_stream(&conversation_id).await,
        ChatModelInstance::MiniMax(m) => m.send_to_ai_stream(&conversation_id).await,
        ChatModelInstance::Qwen(m) => m.send_to_ai_stream(&conversation_id).await,
        ChatModelInstance::OpenRouter(m) => m.send_to_ai_stream(&conversation_id).await,
        ChatModelInstance::ServerRemote(m) => m.send_to_ai_stream(&conversation_id).await,
    }
    .map_err(|e| e.to_string())?;

    let title = answer.text_content().trim().to_string();
    if title.is_empty() {
        return Err("LLM 返回空标题".to_string());
    }

    let title: String = title.chars().take(8).collect();
    Ok(title)
}