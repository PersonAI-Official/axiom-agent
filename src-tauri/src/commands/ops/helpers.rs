use super::*;
use std::sync::Arc;

use crate::commands::chat::stream_chat;
use crate::config::ssh_connection_pool::TestConnectionResult;
use crate::config::AppState;
use crate::error::AppError;
use crab_chatmodel::builder::ChatModelInstance;
use crab_chatmodel::{ChatAiModel, ChatAiModelBuilder, ChatContextManager};

/// 前端 authType 归一化：privateKey → private_key；其余（含 plugin）原样通过
pub fn normalize_auth_type(auth_type: &str) -> String {
    match auth_type {
        "privateKey" => "private_key".to_string(),
        other => other.to_string(),
    }
}

/// 当前时间（UTC "YYYY-MM-DD HH:MM:SS"，与 ops_* 表 CURRENT_TIMESTAMP 默认值一致）
pub fn now_string() -> String {
    chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

/// 连接测试结果回写：成功更新 distro + status=online + last_connected_at，失败置 offline
pub async fn write_back_test_result(
    ops_server_mapper: &Arc<dyn crab_storage::OpsServerMapper>,
    server_id: &str,
    result: &TestConnectionResult,
) {
    if result.ok {
        if let Ok(Some(mut po)) = ops_server_mapper.get_by_id(server_id).await {
            po.distro = result.distro.clone();
            po.status = "online".to_string();
            po.last_connected_at = Some(now_string());
            // 主机名未填写时用命令探测结果回填（保留用户显式填写的主机名）
            if po.name.trim().is_empty() && !result.hostname.is_empty() {
                po.name = result.hostname.clone();
            }
            if let Err(e) = ops_server_mapper.update(&po).await {
                tracing::warn!(server_id, error = %e, "[ops] 回写服务器发行版失败");
            }
        }
    } else if let Err(e) = ops_server_mapper
        .update_status(server_id, "offline", None)
        .await
    {
        tracing::warn!(server_id, error = %e, "[ops] 回写服务器离线状态失败");
    }
}

/// 连接测试在**连接层直接报错**（`Err`，非 `ok=false`）时的状态回写：一律置离线。
///
/// 与 handler 侧 `ops_handlers::utils::write_back_test_error` 同逻辑：`Err` 同属
/// 「连不上」，不回写会让 `ops_server.status` 停留在旧值（如仍显示在线）；
/// `last_connected_at` 保留最近一次成功连接时间（传 `None` 不覆写该列）。
pub async fn write_back_test_error(
    ops_server_mapper: &Arc<dyn crab_storage::OpsServerMapper>,
    server_id: &str,
) {
    if let Err(e) = ops_server_mapper
        .update_status(server_id, "offline", None)
        .await
    {
        tracing::warn!(server_id, error = %e, "[ops] 回写服务器离线状态失败（连接测试报错）");
    }
}

/// 确保内置「运维助手」的运行时初始化完成（幂等）：
/// 智能体身份由常量 [`OPS_AGENT_ID`] / [`OPS_AGENT_NAME`] 表达（ai_agent 表已移除）。
/// 初始化内容：创建工作空间目录；system_config 的 `workspacePath` 为空时写入该路径；
/// `soulContent` 为空时读 resources/ai/ops/soul.txt 写入 system_config。
/// （与 `agent_init::initialize_agent` 的步骤 1~2 同语义，均为幂等回填）
pub(crate) async fn ensure_ops_assistant(state: &AppState) -> Result<OpsAgentInfoVo, AppError> {
    use crate::constants::{OPS_AGENT_ID, OPS_AGENT_NAME};

    let workspace_dir = state.data_dir.join("workspaces").join(OPS_AGENT_ID);
    std::fs::create_dir_all(&workspace_dir)?;
    if cfg!(debug_assertions) {
        std::fs::create_dir_all(state.data_dir.join("chatLog"))?;
    }

    // workspacePath 为空时回填默认工作空间目录
    let workspace_path = state
        .get_config_value("workspacePath")
        .await
        .unwrap_or_default();
    if workspace_path.trim().is_empty() {
        crate::commands::agent_config::upsert_agent_config(
            state,
            "workspacePath",
            &workspace_dir.to_string_lossy(),
        )
        .await?;
    }

    let soul_empty = state
        .get_config_value("soulContent")
        .await
        .map(|v| v.trim().is_empty())
        .unwrap_or(true);
    if soul_empty {
        let soul_path = state.resource_dir.join("ai").join("ops").join("soul.txt");
        if let Ok(default_soul) = std::fs::read_to_string(&soul_path) {
            if !default_soul.trim().is_empty() {
                crate::commands::agent_config::upsert_agent_config(state, "soulContent", &default_soul).await?;
            }
        }
    }

    Ok(OpsAgentInfoVo {
        id: OPS_AGENT_ID.to_string(),
        name: OPS_AGENT_NAME.to_string(),
    })
}

/// 根据用户首条消息生成会话标题
///
/// - 消息不超过 5 个字：直接用作标题
/// - 消息超过 5 个字：调用 low 档大模型生成简短标题
pub async fn generate_quest_title(
    content: &str,
    config_mapper: &Arc<dyn crab_storage::SystemConfigMapper>,
) -> Option<String> {
    let char_count = content.chars().count();
    if char_count <= 5 {
        return Some(content.to_string());
    }

    let model_vendor = stream_chat::get_config_value(config_mapper, "modelVendor").await.unwrap_or_default();
    let model_name = stream_chat::get_config_value(config_mapper, "modelName").await.unwrap_or_default();
    let model_url = stream_chat::get_config_value(config_mapper, "modelUrl").await.unwrap_or_default();
    let system_api_key = stream_chat::get_config_value(config_mapper, "apiKey").await.unwrap_or_default();

    // 模型是否已配置：远程模式看服务端标识，本地模式看本地模型目录，直连看 modelName
    let model_configured = match stream_chat::resolve_model_mode(config_mapper, &model_vendor).await {
        stream_chat::ModelMode::Remote => {
            crate::commands::person_ai::is_logged_in(config_mapper).await
        }
        stream_chat::ModelMode::Local => {
            !crate::commands::model_config::read_local_models(config_mapper)
                .await
                .is_empty()
        }
        stream_chat::ModelMode::Direct => !model_name.is_empty(),
    };
    if !model_configured {
        tracing::warn!("[ops] AI 模型未配置，会话标题生成跳过");
        return None;
    }

    let config = stream_chat::build_chat_ai_model_config(
        &model_vendor, &model_name, &model_url, &system_api_key, config_mapper,
        stream_chat::ModelTier::Low, None,
    ).await;

    let mut ctx = ChatContextManager::new();
    let prompt = TITLE_GEN_PROMPT.replace("{content}", content);
    ctx.add_user_message(&prompt);

    let mut builder = ChatAiModelBuilder::new()
        .vendor(config.vendor.clone().unwrap_or_else(|| "openai".to_string()))
        .model_code(config.model_code.clone().unwrap_or_default())
        .context_manager(ctx)
        .quality(crab_serverapi::gateway::QualityType::Low);

    if let Some(v) = &config.api_key {
        builder = builder.api_key(v.clone());
    }
    if let Some(v) = &config.model_url {
        builder = builder.model_url(v.clone());
    }
    if let Some(v) = &config.remote_server_api_key {
        builder = builder.remote_server_api_key(v.clone());
    }
    if let Some(v) = &config.client_id {
        builder = builder.client_id(v.clone());
    }
    if let Some(v) = &config.public_key {
        builder = builder.public_key(v.clone());
    }

    let instance = match builder.build() {
        Ok(i) => i,
        Err(e) => {
            tracing::warn!(error = %e, "[ops] 标题模型构建失败，会话标题生成跳过");
            return None;
        }
    };
    // 流式请求：SERVER_REMOTE 对话网关仅支持流式接口（与 workspace::generate_quest_title 一致）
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
    };
    let answer = match answer {
        Ok(a) => a,
        Err(e) => {
            tracing::warn!(error = %e, "[ops] 标题模型调用失败，会话标题生成跳过");
            return None;
        }
    };
    let title = answer.text_content().trim().to_string();

    if title.is_empty() { None } else { Some(title) }
}