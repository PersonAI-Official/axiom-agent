//! AGUI 协议流式对话业务处理
//!
//! 对应 Java `POST /api/chat/agui/stream` SSE 端点，
//! 入口命令在 `chat.rs` 中，本模块负责构建并运行智能体的业务逻辑。

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::Write;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use tauri::{Emitter, Manager};

use crate::config::handler_context::{MemoryGraphExtras, TauriHandlerContextBuilder};
use crate::config::chat_agent_registry::ChatAgentHolder;
use crate::config::{AgentRunData, AppState};

use crab_chatagent::tools::{ToolBuildContext, build_tool_categories};
use crab_chatagent::{AguiEvent, AguiEventHandler, ChatAgent, ChatAgentOptionBuilder, ChatAgentRuntime, HandlerContext, PersonAgentEngineBuilder, SubAgentChatRouter, SubAgentManagerDefault};
use crab_chatagent::handler::{EmbeddingProvider, SubAgentChatHandler};
use crab_chatmodel::ChatAiModelConfig;
use crab_chatmodel::ChatContextManager;
use crab_reactmodel::ToolPermissionType;

use super::ChatRequest;
use crate::commands::agent_init::{self, AgentInitContext, TauriEmbeddingProvider, build_embedding_model};

/// AGUI 协议流式对话业务处理
///
/// 由 `chat.rs` 中的 `stream_chat_agui` 命令调用，
/// 负责参数校验、创建停止标志、spawn 后台任务运行智能体。
pub async fn handle_stream_chat(
    app: tauri::AppHandle,
    state: &AppState,
    req: ChatRequest,
    window_label: String,
) -> Result<(), crate::error::AppError> {
    if req.agent_id.is_empty() {
        return Err(crate::error::AppError::Validation("agentId不能为空".into()));
    }
    if req.quest_id.is_empty() {
        return Err(crate::error::AppError::Validation("questId不能为空".into()));
    }
    if req.content.is_empty() {
        return Err(crate::error::AppError::Validation("content不能为空".into()));
    }

    // 并发检查 + stop_flag 占位在同一锁内完成，消除 register 前的竞态空窗
    // 锁顺序固定为 chat_stop_flags → chat_agent_registry，不得反向获取
    let stop_flag = Arc::new(AtomicBool::new(false));
    {
        let mut flags = state.chat_stop_flags.lock().await;
        if flags.contains_key(&req.quest_id) || state.chat_agent_registry.is_running(&req.quest_id).await {
            return Err(crate::error::AppError::Business("智能体正在运行中，请等待完成或停止后再试".into()));
        }
        flags.insert(req.quest_id.clone(), stop_flag.clone());
    }

    let agent_id = req.agent_id.clone();
    let quest_id = req.quest_id.clone();
    let app_clone = app.clone();

    // 在 spawn 前提取所有需要的 owned 数据
    let run_data = state.extract_run_data();

    // 在后台 tokio task 中构建并运行 ChatAgent
    tokio::spawn(async move {
        let run_result = build_and_run_agent(
            app_clone.clone(),
            &run_data,
            &req,
            &window_label,
        ).await;

        if let Err(e) = run_result {
            tracing::error!("[chat] 智能体运行失败: {}", e);
            let _ = app_clone.emit("agui-event", serde_json::json!({
                "type": "RUN_ERROR",
                "data": {
                    "agent_id": &agent_id,
                    "quest_id": &quest_id,
                    "message": format!("智能体运行失败: {}", e),
                }
            }));
        }

        // 清理停止标志
        {
            let mut flags = run_data.chat_stop_flags.lock().await;
            flags.remove(&quest_id);
        }
        // 注销智能体：仅在智能体未等待用户输入时才注销
        // - askUser 暂停：保留在注册表（is_awaiting_user_input=true），
        //   answer_ask_user 会创建新 agent 覆盖旧值（无状态恢复）
        // - 权限确认暂停：保留在注册表，供 confirm_tool_execution 有状态恢复
        // - 挂起退出（委派即挂起）：对象销毁即注销，等待无状态重建续跑
        // - 正常完成：注销
        if let Some(agent) = run_data.chat_agent_registry.get(&quest_id).await {
            if !agent.is_awaiting_user_input() {
                run_data.chat_agent_registry.unregister(&quest_id).await;
            }
        } else {
            run_data.chat_agent_registry.unregister(&quest_id).await;
        }
    });

    Ok(())
}

/// 构建并运行 ChatAgent
async fn build_and_run_agent(
    app: tauri::AppHandle,
    data: &AgentRunData,
    req: &ChatRequest,
    window_label: &str,
) -> Result<(), String> {
    let agent_id = &req.agent_id;

    // 1-8 + 13（runtime）：构建 ChatAgent + Runtime（不执行 initialize_agent）
    let (chat_agent, runtime, conversation_id) =
        build_chat_agent_only(app, data, req, None, None, None, Some(window_label.to_string())).await?;

    // 9. 构建 EmbeddingModel（用于图谱节点向量生成）
    let embedding_model = build_embedding_model(&data.system_config_mapper).await;

    // 10. 首次启动初始化（图谱 + 内置技能 + 默认灵魂内容）
    let init_ctx = AgentInitContext {
        agent_id: agent_id.to_string(),
        ai_agent_config_mapper: data.ai_agent_config_mapper.clone(),
        app_metadata_mapper: data.app_metadata_mapper.clone(),
        kg_entities_mapper: data.kg_entities_mapper.clone(),
        kg_entity_content_mapper: data.kg_entity_content_mapper.clone(),
        kg_relations_mapper: data.kg_relations_mapper.clone(),
        skill_mapper: data.skill_mapper.clone(),
        skill_resource_mapper: data.skill_resource_mapper.clone(),
        data_dir: data.data_dir.clone(),
        resource_dir: data.resource_dir.clone(),
    };
    agent_init::initialize_agent(&init_ctx, embedding_model.as_ref()).await;

    // 11. 注册到 ChatAgentRegistry（conversation_id 已在 build_chat_agent_only 中生成）
    data.chat_agent_registry.register(
        req.quest_id.clone(),
        ChatAgentHolder {
            agent: chat_agent.clone(),
            agent_id: agent_id.clone(),
            conversation_id: conversation_id.clone(),
        },
    ).await;

    tracing::info!("[chat] 开始运行智能体 agent_id={}, conversation_id={}", agent_id, conversation_id);

    // 12. 转换上传文件
    let upload_files: Vec<crab_chatmodel::AgentUploadFile> = req.files.as_ref()
        .map(|files| {
            files.iter().map(|f| {
                let is_image = f.file_type.as_deref()
                    .map(|t| t.starts_with("image/"))
                    .unwrap_or(false);
                if is_image && !f.file_content.is_empty() {
                    let mime = f.file_type.as_deref().unwrap_or("image/png");
                    crab_chatmodel::AgentUploadFile {
                        name: f.file_name.clone(),
                        content: None,
                        url: Some(format!("data:{};base64,{}", mime, f.file_content)),
                    }
                } else {
                    crab_chatmodel::AgentUploadFile {
                        name: f.file_name.clone(),
                        content: Some(f.file_content.clone()),
                        url: None,
                    }
                }
            }).collect()
        })
        .unwrap_or_default();

    let _result = runtime.run_agent(
        &chat_agent,
        &conversation_id,
        &req.content,
        upload_files,
    ).await;

    tracing::info!("[chat] 智能体运行完成 agent_id={}", agent_id);

    Ok(())
}

/// 仅构建 ChatAgent（不执行 initialize_agent、不注册到 Registry、不运行）
///
/// 复用 `build_and_run_agent` 的步骤 1-8、13（runtime 创建），跳过步骤 9-12。
/// 供 `build_and_run_agent`（新对话）和 `answer_ask_user`（无状态恢复）复用。
///
/// 参数：
/// - `context_manager`：可选的初始上下文管理器（无状态恢复路径注入重建后的上下文）
/// - `conversation_id_override`：可选的 conversation_id（无状态恢复路径需保持原 id）
/// - `extra_handler`：可选的额外 AGUI 事件回调（渠道入口用于转发事件到 IM 渠道）
/// - `browser_window_label`：浏览器内嵌 webview 的目标窗口 label；
///   缺省时优先使用已打开的聊天窗口 `chat-{agent_id}`，否则回退 "main"
///
/// 返回：(chat_agent, runtime, conversation_id)
pub async fn build_chat_agent_only(
    app: tauri::AppHandle,
    data: &AgentRunData,
    req: &ChatRequest,
    context_manager: Option<ChatContextManager>,
    conversation_id_override: Option<&str>,
    extra_handler: Option<AguiEventHandler>,
    browser_window_label: Option<String>,
) -> Result<(Arc<ChatAgent>, ChatAgentRuntime, String), String> {
    let agent_id = &req.agent_id;
    let workspace_id = &req.workspace_id;
    let quest_id = &req.quest_id;

    // 浏览器 webview 目标窗口：调用方指定 > 已存在的聊天窗口 > 主窗口
    let browser_window_label = browser_window_label.unwrap_or_else(|| {
        let chat_label = format!("chat-{}", agent_id);
        if app.get_webview_window(&chat_label).is_some() {
            chat_label
        } else {
            "main".to_string()
        }
    });

    // 1. 读取模型配置
    let model_vendor = get_config_value(&data.system_config_mapper, "modelVendor").await.unwrap_or_default();
    let model_url = get_config_value(&data.system_config_mapper, "modelUrl").await.unwrap_or_default();
    let model_name = get_config_value(&data.system_config_mapper, "modelName").await.unwrap_or_default();
    let system_api_key = get_config_value(&data.system_config_mapper, "apiKey").await.unwrap_or_default();

    // 读取智能体专属 apiKey
    let agent_api_key = data
        .ai_agent_config_mapper
        .get_by_key(agent_id, "apiKey")
        .await
        .ok()
        .flatten()
        .and_then(|c| c.config_value)
        .unwrap_or_default();

    // workspace_id 为空时通过 quest_id 查 quest_info 表补全
    let workspace_id = if workspace_id.is_empty() && !quest_id.is_empty() {
        data.quest_info_mapper
            .get_by_id(quest_id)
            .await
            .ok()
            .flatten()
            .map(|q| q.workspace_id)
            .filter(|id| !id.is_empty())
            .unwrap_or_default()
    } else {
        workspace_id.clone()
    };

    // 工作空间路径：必须通过 workspaceId 查 workspace_info 表获取关联的绝对地址
    let workspace = data
        .workspace_info_mapper
        .get_by_id(&workspace_id)
        .await
        .map_err(|e| format!("读取工作空间信息失败: {}", e))?
        .and_then(|w| w.absolute_path)
        .filter(|p| !p.is_empty())
        .ok_or_else(|| format!("工作空间 {} 未配置绝对地址", workspace_id))?;

    // 读取 A2A 基础 URL
    let agent_base_url = data
        .ai_agent_config_mapper
        .get_by_key(agent_id, "agentBaseUrl")
        .await
        .ok()
        .flatten()
        .and_then(|c| c.config_value)
        .unwrap_or_default();

    if model_name.is_empty() {
        return Err("AI 模型未配置，请先在系统配置中设置 modelName".to_string());
    }

    // 构建 ChatAiModelConfig
    let chat_ai_model_config = build_chat_ai_model_config(
        &model_vendor, &model_name, &model_url,
        &system_api_key, &agent_api_key,
        &data.system_config_mapper,
    ).await;

    if !chat_ai_model_config.multimodal.unwrap_or(false) {
        let has_image = req.files.as_ref()
            .map(|files| files.iter().any(|f| is_image_file(&f.file_name, f.file_type.as_deref())))
            .unwrap_or(false);
        if has_image {
            return Err("当前模型未开启多模态能力，无法处理图片。请在设置中开启多模态或切换至多模态模型。".to_string());
        }
    }

    // 2. 读取工具权限配置
    let permissions_map = read_tool_permissions(&data.ai_agent_config_mapper, agent_id).await;

    // 3. 构建 HandlerContext
    let conversation_id = match conversation_id_override {
        Some(cid) => cid.to_string(),
        None => uuid::Uuid::new_v4().to_string().replace('-', ""),
    };

    // 读取服务端授权信息（用于 searchWeb）
    let server_url = get_config_value(&data.system_config_mapper, "serverurl").await.unwrap_or_default();
    let server_token = get_config_value(&data.system_config_mapper, "serverAuthToken").await.unwrap_or_default();
    let server_client_id = get_config_value(&data.system_config_mapper, "serverAuthClientId").await.unwrap_or_default();
    let server_public_key = get_config_value(&data.system_config_mapper, "serverAuthPublicKey").await.unwrap_or_default();

    // 构建 EmbeddingModel（图谱节点写入向量 + 查询向量）
    let embedding_model = build_embedding_model(&data.system_config_mapper).await.map(Arc::new);
    let embedding_provider: Option<Arc<dyn EmbeddingProvider>> = embedding_model
        .clone()
        .map(|m| Arc::new(TauriEmbeddingProvider::new(m)) as Arc<dyn EmbeddingProvider>);

    let handler_context = TauriHandlerContextBuilder::new(
        agent_id.clone(),
        workspace_id.clone(),
        quest_id.clone(),
    )
    .data_dir(data.data_dir.to_string_lossy().to_string())
    .workspace(&workspace)
    .conversation_id(&conversation_id)
    .permission_map(permissions_map.clone())
    .mcp_handler(data.mcp_runtime.clone())
    .mcp_server_config_handler(data.mcp_server_mapper.clone(), data.mcp_runtime.clone())
    .code_graph_service(data.code_graph_service.clone())
    .search_client(server_url.clone(), server_token.clone(), server_client_id.clone(), server_public_key)
    .network_handlers()
    .multimedia_handler(server_url, server_token, server_client_id)
    .memory_graph_extras(MemoryGraphExtras {
        entities_vec_mapper: data.entities_vec_mapper.clone(),
        app_metadata_mapper: data.app_metadata_mapper.clone(),
        embedding_model: embedding_model.clone(),
    })
    .with_mappers(
        data.kg_entities_mapper.clone(),
        data.kg_entity_content_mapper.clone(),
        data.kg_relations_mapper.clone(),
        data.raw_memory_mapper.clone(),
        data.event_record_mapper.clone(),
        data.short_term_memory_mapper.clone(),
        data.schedule_task_mapper.clone(),
        data.todo_item_mapper.clone(),
        data.skill_mapper.clone(),
        data.skill_resource_mapper.clone(),
        data.sub_agent_mapper.clone(),
        data.secret_key_mapper.clone(),
        data.ai_agent_mapper.clone(),
        data.ai_agent_config_mapper.clone(),
        data.ai_agent_relation_mapper.clone(),
        data.workspace_info_mapper.clone(),
        data.shell_session_pool.clone(),
        data.channel_runtime.clone(),
    )
    .build();

    // 4. 构建 AGUI 事件处理器（同时 emit 到前端 + 写入 {data_dir}/chatEvent/{quest_id}/{conversation_id}.log）
    // 事件日志文件仅在开发（debug）构建中写入，生产环境不落盘
    let chat_event_file: Option<Arc<Mutex<std::fs::File>>> = if cfg!(debug_assertions) {
        let chat_event_dir = data.data_dir.join("chatEvent").join(quest_id);
        let chat_event_path = chat_event_dir.join(format!("{}.log", conversation_id));
        match std::fs::create_dir_all(&chat_event_dir)
            .and_then(|_| OpenOptions::new().create(true).append(true).open(&chat_event_path))
        {
            Ok(f) => {
                tracing::info!("[chat] AGUI 事件日志文件已创建: {}", chat_event_path.display());
                Some(Arc::new(Mutex::new(f)))
            }
            Err(e) => {
                tracing::warn!("[chat] 创建 AGUI 事件日志文件失败: {}, path={}", e, chat_event_path.display());
                None
            }
        }
    } else {
        None
    };

    let app_for_handler = app.clone();
    let agui_event_handler: AguiEventHandler = Arc::new(move |event: AguiEvent| {
        let _ = app_for_handler.emit("agui-event", &event);
        if let Some(file_arc) = &chat_event_file {
            if let Ok(json) = serde_json::to_string(&event) {
                if let Ok(mut f) = file_arc.lock() {
                    let _ = writeln!(f, "{}", json);
                }
            }
        }
        if let Some(extra) = &extra_handler {
            extra(event.clone());
        }
    });

    // 5. 构建工具分类（委派路由器先注入，子智能体管理器构建完成后晚绑定）
    let sub_agent_router = Arc::new(SubAgentChatRouter::new());
    let command_safety_judge: Option<Arc<dyn crab_chatagent::handler::CommandSafetyJudge>> =
        crate::config::command_safety::AiCommandSafetyJudge::try_new(
            chat_ai_model_config.clone(),
            if cfg!(debug_assertions) {
                Some(format!("{}/chatLog/{}", data.data_dir.to_string_lossy(), quest_id))
            } else {
                None
            },
        )
        .map(|j| j as Arc<dyn crab_chatagent::handler::CommandSafetyJudge>);
    if command_safety_judge.is_none() {
        tracing::warn!("[chat] 命令安全判定模型不可用，runCommand 拦截将回退到本地规则");
    }
    // 运维助手（ai_agent.role_name = ops-assistant）挂载 6 个运维工具分类；
    // 其余智能体保持 None，运维分类按 handler 可用性自动隐藏（§5.2.7）
    let is_ops_agent = data
        .ai_agent_mapper
        .get_by_id(agent_id)
        .await
        .ok()
        .flatten()
        .map(|a| a.role_name == crate::commands::ops::OPS_ASSISTANT_ROLE)
        .unwrap_or(false);
    let ops_handlers = if is_ops_agent {
        Some(data.ops_handlers.clone())
    } else {
        None
    };
    let tool_build_ctx = ToolBuildContext {
        workspace: workspace.clone(),
        workspace_id: workspace_id.clone(),
        local_tool_exec_handler: handler_context.tool_local_exec_handler_arc(),
        multi_channel_handler: handler_context.multi_channel_handler_arc(),
        schedule_handler: handler_context.schedule_handler_arc(),
        skill_handler: handler_context.skill_handler_arc(),
        sub_agent_handler: handler_context.sub_agent_handler_arc(),
        memory_graph_handler: handler_context.memory_graph_handler_arc(),
        memory_ori_handler: Some(handler_context.memory_ori_handler_arc()),
        todo_handler: handler_context.todo_handler_arc(),
        search_client: handler_context.search_client_arc(),
        browser_handler: data.browser_handler.lock().unwrap().clone(),
        browser_window_label,
        http_handler: handler_context.http_handler_arc(),
        web_fetch_handler: handler_context.web_fetch_handler_arc(),
        sub_agent_chat_handler: Some(sub_agent_router.clone()),
        embedding_provider: embedding_provider.clone(),
        mcp_handler: handler_context.mcp_handler(),
        mcp_server_config_handler: handler_context.mcp_server_config_handler_arc(),
        skin_manager: Some(data.skin_manager.clone()),
        skin_event_handler: Some(Arc::new(crate::handler::skin_event::TauriSkinEventHandler::new(app.clone()))),
        computer_use_handler: data.computer_use_handler.clone(),
        command_safety_judge,
        file_backup_handler: handler_context.file_backup_handler_arc(),
        code_graph_handler: handler_context.code_graph_handler_arc(),
        multimedia_handler: handler_context.multimedia_handler_arc(),
        ops_server_handler: ops_handlers.as_ref().map(|h| h.server_handler()),
        ops_monitor_handler: ops_handlers.as_ref().map(|h| h.monitor_handler()),
        ops_exec_handler: ops_handlers.as_ref().map(|h| h.exec_handler()),
        ops_file_handler: ops_handlers.as_ref().map(|h| h.file_handler()),
        ops_backup_handler: ops_handlers.as_ref().map(|h| h.backup_handler()),
        ops_service_cmd_handler: ops_handlers.as_ref().map(|h| h.service_cmd_handler()),
        permission_map: permissions_map,
    };
    let tool_categories = build_tool_categories(&tool_build_ctx);

    // 6. 创建子智能体管理器（传入工具分类），并绑定委派路由器
    let sub_agent_manager = Arc::new(SubAgentManagerDefault::new(
        &chat_ai_model_config,
        handler_context.clone(),
        embedding_provider.clone(),
        agui_event_handler.clone(),
        tool_categories.clone(),
    ));
    sub_agent_manager.bind_self();
    sub_agent_router.set_manager(sub_agent_manager.clone());

    // 委派任务完成回调（完成冒泡：结果落父级会话 + 未决重算 + 父级重建续跑）
    let completion_handler: crab_reactmodel::DelegateCompletionHandler = {
        let app_for_completion = app.clone();
        let run_data_for_completion = data.clone();
        let agent_id_for_completion = agent_id.clone();
        let quest_id_for_completion = quest_id.clone();
        let workspace_id_for_completion = workspace_id.clone();
        Arc::new(move |completion: crab_reactmodel::DelegateCompletion| {
            super::resume::handle_delegate_completion(
                app_for_completion.clone(),
                run_data_for_completion.clone(),
                agent_id_for_completion.clone(),
                quest_id_for_completion.clone(),
                Some(workspace_id_for_completion.clone()),
                completion,
            );
        })
    };
    sub_agent_manager.set_delegate_completion_handler(completion_handler.clone());

    // 收集所有工具到 tool_map
    let mut tool_map = HashMap::new();
    for cat in &tool_categories {
        for tool_def in &cat.tools {
            tool_map.insert(tool_def.tool.name().to_string(), tool_def.tool.clone());
        }
    }

    // 7. 构建 ChatAgentOption（会话窗口与循环参数从系统配置读取，缺省或非法时使用默认值）
    let read_usize_config = async |key: &str| -> Option<usize> {
        get_config_value(&data.system_config_mapper, key)
            .await
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|&v| v > 0)
    };
    let mut option_builder = ChatAgentOptionBuilder::new()
        .agent_id(agent_id.clone())
        .workspace(&workspace)
        .data_dir(data.data_dir.to_string_lossy().to_string())
        .agent_base_url(if agent_base_url.is_empty() { "http://localhost".to_string() } else { agent_base_url })
        .agent_apikey(if !agent_api_key.is_empty() { agent_api_key } else if !system_api_key.is_empty() { system_api_key.clone() } else if model_vendor.eq_ignore_ascii_case("server_remote") { "server_remote".to_string() } else { String::new() })
        .workspace_id(workspace_id.clone())
        .quest_id(quest_id.clone());
    if let Some(v) = read_usize_config("reactMaxIterations").await {
        option_builder = option_builder.react_max_iterations(v);
    }
    if let Some(v) = read_usize_config("sessionMinOriWindowSize").await {
        option_builder = option_builder.session_min_ori_window_size(v);
    }
    if let Some(v) = read_usize_config("sessionMaxWindowToken").await {
        option_builder = option_builder.session_max_window_token(v);
    }
    if let Some(v) = read_usize_config("sessionShortSize").await {
        option_builder = option_builder.session_short_size(v);
    }
    if let Some(v) = read_usize_config("reactMaxLoopToken").await {
        option_builder = option_builder.react_max_loop_token(v);
    }
    let chat_agent_option = option_builder
        .build()
        .map_err(|e| format!("构建智能体配置失败: {}", e))?;

    // 8. 构建 ChatAgent（可选注入 context_manager）
    let mut builder = PersonAgentEngineBuilder::new()
        .handler_context(handler_context.clone() as Arc<dyn crab_chatagent::HandlerContext>)
        .chat_agent_option(chat_agent_option.clone())
        .chat_ai_model_config(chat_ai_model_config.clone())
        .tools(tool_map)
        .tool_categories(tool_categories.clone())
        .agui_event_handler(agui_event_handler.clone())
        // 委派即挂起：callSubAgent 进入 Delegate 组，派生独立任务后主智能体挂起退出；
        // 派生前经路由器校验目标存在且可委派（校验失败同步执行、不挂起）
        .delegate_tool_names(std::iter::once("callSubAgent".to_string()).collect());
    {
        let validator_router = sub_agent_router.clone();
        builder = builder.delegate_validator(Arc::new(
            move |action: &crab_reactmodel::tools::ToolCallAction| {
                let target_id = action
                    .tool_params
                    .get("sub_agent_id")
                    .or_else(|| action.tool_params.get("subAgentId"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                validator_router.validate_delegation(target_id)
            },
        ));
    }
    builder = builder.delegate_completion_handler(completion_handler);
    if let Some(provider) = embedding_provider {
        builder = builder.embedding_provider(provider);
    }
    if let Some(cm) = context_manager {
        builder = builder.context_manager(cm);
    }
    let chat_agent = builder
        .build()
        .map_err(|e| format!("构建 ChatAgent 失败: {}", e))?;

    let chat_agent = Arc::new(chat_agent);

    // 13. 构建 ChatAgentRuntime（不运行）
    let runtime = ChatAgentRuntime::new(
        handler_context,
        Some(sub_agent_manager),
    );

    Ok((chat_agent, runtime, conversation_id))
}

/// 构建 ChatAiModelConfig
pub async fn build_chat_ai_model_config(
    model_vendor: &str,
    model_name: &str,
    model_url: &str,
    system_api_key: &str,
    agent_api_key: &str,
    system_config_mapper: &Arc<dyn crab_storage::SystemConfigMapper>,
) -> ChatAiModelConfig {
    let use_server_remote = model_vendor.eq_ignore_ascii_case("server_remote");
    if use_server_remote {
        let remote_key = match get_config_value(system_config_mapper, "serverAuthRemoteKey").await {
            Some(v) if !v.is_empty() => v,
            _ => get_config_value(system_config_mapper, "serverAuthToken").await.unwrap_or_default(),
        };
        let client_id_val = get_config_value(system_config_mapper, "serverAuthClientId").await.unwrap_or_default();
        let public_key = get_config_value(system_config_mapper, "serverAuthPublicKey").await.unwrap_or_default();
        // server_remote 模式下使用 serverurl 作为模型地址（对齐 Java 的 serverAuthBaseUrl）
        let server_url = get_config_value(system_config_mapper, "serverurl").await.unwrap_or_default();
        let effective_url = if !model_url.is_empty() { model_url.to_string() } else { server_url };
        ChatAiModelConfig {
            vendor: Some(model_vendor.to_string()),
            model_code: Some(model_name.to_string()),
            api_key: None,
            model_url: if effective_url.is_empty() { None } else { Some(effective_url) },
            remote_server_api_key: if remote_key.is_empty() { None } else { Some(remote_key) },
            client_id: if client_id_val.is_empty() { None } else { Some(client_id_val) },
            public_key: if public_key.is_empty() { None } else { Some(public_key) },
            multimodal: Some(true),
        }
    } else {
        let api_key = if !agent_api_key.is_empty() { agent_api_key } else { system_api_key };
        let multimodal = get_config_value(system_config_mapper, "modelMultimodal")
            .await
            .map(|v| v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        ChatAiModelConfig {
            vendor: Some(if model_vendor.is_empty() { "openai".to_string() } else { model_vendor.to_string() }),
            model_code: Some(model_name.to_string()),
            api_key: Some(api_key.to_string()),
            model_url: Some(model_url.to_string()),
            remote_server_api_key: None,
            client_id: None,
            public_key: None,
            multimodal: Some(multimodal),
        }
    }
}

/// 判断上传文件是否为图片（按 MIME 类型或文件名后缀）
fn is_image_file(file_name: &str, file_type: Option<&str>) -> bool {
    if let Some(t) = file_type {
        if t.to_ascii_lowercase().starts_with("image/") {
            return true;
        }
    }
    let name = file_name.to_ascii_lowercase();
    ["png", "jpg", "jpeg", "gif", "webp", "bmp"]
        .iter()
        .any(|ext| name.ends_with(&format!(".{}", ext)))
}

/// 读取工具权限配置
pub async fn read_tool_permissions(
    ai_agent_config_mapper: &Arc<dyn crab_storage::AiAgentConfigMapper>,
    agent_id: &str,
) -> HashMap<String, ToolPermissionType> {
    let permissions_str = ai_agent_config_mapper
        .get_by_key(agent_id, "toolPermissions")
        .await
        .ok()
        .flatten()
        .and_then(|c| c.config_value)
        .unwrap_or_else(|| "{}".into());
    let mut map: HashMap<String, ToolPermissionType> = serde_json::from_str::<serde_json::Value>(&permissions_str)
        .unwrap_or_default()
        .as_object()
        .unwrap_or(&serde_json::Map::new())
        .iter()
        .filter_map(|(k, v)| {
            v.as_str().map(|s| {
                let perm = match s.to_uppercase().as_str() {
                    "ALLOW" => ToolPermissionType::Run,
                    "ASK" => ToolPermissionType::Ask,
                    _ => ToolPermissionType::No,
                };
                (k.clone(), perm)
            })
        })
        .collect();
    // 恢复备份默认自动执行（恢复前会再备份一次，可二次撤销；用户显式配置则覆盖该默认值）
    map.entry("restoreFileBackup".to_string())
        .or_insert(ToolPermissionType::Run);
    map
}

/// 从 SystemConfigMapper 读取配置值（无缓存版本，用于 spawn 内部）
pub async fn get_config_value(
    mapper: &Arc<dyn crab_storage::SystemConfigMapper>,
    key: &str,
) -> Option<String> {
    mapper.select_by_key(key).await.ok().flatten()
        .and_then(|po| po.config_value)
}

