//! AGUI 协议流式对话业务处理
//!
//! 对应 Java `POST /api/chat/agui/stream` SSE 端点，
//! 入口命令在 `chat.rs` 中，本模块负责构建并运行智能体的业务逻辑。

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::Write;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use tauri::Emitter;

use crate::config::handler_context::{MemoryGraphExtras, SkillExtras, TauriHandlerContextBuilder};
use crate::config::chat_agent_registry::ChatAgentHolder;
use crate::config::{AgentRunData, AppState};

use crab_chatagent::tools::{ToolBuildContext, build_tool_categories};
use crab_chatagent::{AguiEvent, AguiEventHandler, ChatAgent, ChatAgentOptionBuilder, ChatAgentRuntime, PersonAgentEngineBuilder, SubAgentChatRouter, SubAgentManagerDefault};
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
) -> Result<(), crate::error::AppError> {
    if req.agent_id.is_empty() {
        return Err(crate::error::AppError::Validation("agentId不能为空".into()));
    }
    if req.quest_id.is_empty() {
        return Err(crate::error::AppError::Validation("questId不能为空".into()));
    }
    if req.content.is_empty() && req.files.as_ref().map(|f| f.is_empty()).unwrap_or(true) {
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
) -> Result<(), String> {
    let agent_id = &req.agent_id;

    // 1-8 + 13（runtime）：构建 ChatAgent + Runtime（不执行 initialize_agent）
    let (chat_agent, runtime, conversation_id) =
        build_chat_agent_only(app, data, req, None, None, None).await?;

    // 9. 构建 EmbeddingModel（用于图谱节点向量生成）
    let embedding_model = build_embedding_model(&data.system_config_mapper).await;

    // 10. 首次启动初始化（图谱固定节点 + 默认配置补全）
    let init_ctx = AgentInitContext {
        agent_id: agent_id.to_string(),
        system_config_mapper: data.system_config_mapper.clone(),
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
            sub_agent_manager: runtime.sub_agent_manager(),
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

/// 读取运维会话（quest）绑定的目标服务器，生成系统提示词片段
///
/// 仅注入连接与资产信息（名称/地址/端口/SSH 用户/系统/状态/ID），绝不包含凭证；
/// 会话未绑定服务器或会话不存在时返回 None（跳过注入）。
/// 注入后由 `SystemPromptHandler::build_bound_servers_section` 包装为「仅能操作」硬限制文案。
async fn load_bound_servers_prompt(data: &AgentRunData, quest_id: &str) -> Option<String> {
    let session = data
        .ops_chat_session_mapper
        .get_by_id(quest_id)
        .await
        .ok()
        .flatten()?;
    let ids: Vec<&str> = session
        .server_ids
        .split(',')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if ids.is_empty() {
        return None;
    }
    let mut lines = Vec::with_capacity(ids.len());
    for id in ids {
        match data.ops_handlers.deps.ops_server_mapper.get_by_id(id).await {
            Ok(Some(po)) => {
                let distro = if po.distro.trim().is_empty() {
                    "未知系统"
                } else {
                    po.distro.trim()
                };
                lines.push(format!(
                    "- {}（{}:{}）：SSH 用户 {}，{}，状态 {}，服务器ID {}",
                    po.name, po.host, po.port, po.username, distro, po.status, po.id
                ));
            }
            _ => lines.push(format!("- 服务器ID {}（资产信息缺失，可能已删除）", id)),
        }
    }
    Some(lines.join("\n"))
}

/// 仅构建 ChatAgent（不执行 initialize_agent、不注册到 Registry、不运行）
///
/// 复用 `build_and_run_agent` 的步骤 1-8、13（runtime 创建），跳过步骤 9-12。
/// 供 `build_and_run_agent`（新对话）和 `answer_ask_user`（无状态恢复）复用。
///
/// 参数：
/// - `context_manager`：可选的初始上下文管理器（无状态恢复路径注入重建后的上下文）
/// - `conversation_id_override`：可选的 conversation_id（无状态恢复路径需保持原 id）
/// - `extra_handler`：可选的额外 AGUI 事件回调（移动端中继入口用于上行事件）
///
/// 返回：(chat_agent, runtime, conversation_id)
pub async fn build_chat_agent_only(
    app: tauri::AppHandle,
    data: &AgentRunData,
    req: &ChatRequest,
    context_manager: Option<ChatContextManager>,
    conversation_id_override: Option<&str>,
    extra_handler: Option<AguiEventHandler>,
) -> Result<(Arc<ChatAgent>, ChatAgentRuntime, String), String> {
    let agent_id = &req.agent_id;
    let workspace_id = &req.workspace_id;
    let quest_id = &req.quest_id;

    // 1. 读取模型配置
    let model_vendor = get_config_value(&data.system_config_mapper, "modelVendor").await.unwrap_or_default();
    let model_url = get_config_value(&data.system_config_mapper, "modelUrl").await.unwrap_or_default();
    let model_name = get_config_value(&data.system_config_mapper, "modelName").await.unwrap_or_default();
    let system_api_key = get_config_value(&data.system_config_mapper, "apiKey").await.unwrap_or_default();

    // workspace_id 为空时通过 quest_id 查 quest_info 表补全；仍为空则回退到默认工作空间常量
    let workspace_id = if workspace_id.is_empty() && !quest_id.is_empty() {
        data.quest_info_mapper
            .get_by_id(quest_id)
            .await
            .ok()
            .flatten()
            .map(|q| q.workspace_id)
            .filter(|id| !id.is_empty())
            .unwrap_or_else(|| crate::constants::OPS_WORKSPACE_ID.to_string())
    } else if workspace_id.is_empty() {
        crate::constants::OPS_WORKSPACE_ID.to_string()
    } else {
        workspace_id.clone()
    };

    // 工作空间路径：单工作空间，读取 system_config 的 workspacePath
    let workspace = get_config_value(&data.system_config_mapper, "workspacePath")
        .await
        .filter(|p| !p.is_empty())
        .ok_or_else(|| "工作空间路径未配置（system_config.workspacePath 为空）".to_string())?;

    if model_name.is_empty() {
        return Err("AI 模型未配置，请先在系统配置中设置 modelName".to_string());
    }

    // 构建 ChatAiModelConfig
    let chat_ai_model_config = build_chat_ai_model_config(
        &model_vendor, &model_name, &model_url,
        &system_api_key,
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

    // 2. 工具权限配置（ai_agent_config 表已移除，写死默认值）
    let permissions_map = read_tool_permissions();

    // 3. 构建 HandlerContext
    let conversation_id = match conversation_id_override {
        Some(cid) => cid.to_string(),
        None => uuid::Uuid::new_v4().to_string().replace('-', ""),
    };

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
    .permission_map(permissions_map.clone())
    .memory_graph_extras(MemoryGraphExtras {
        entities_vec_mapper: data.entities_vec_mapper.clone(),
        app_metadata_mapper: data.app_metadata_mapper.clone(),
        embedding_model: embedding_model.clone(),
    })
    .skill_extras(SkillExtras {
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
        data.sub_agent_mapper.clone(),
        data.system_config_mapper.clone(),
        data.skill_mapper.clone(),
        data.skill_resource_mapper.clone(),
        data.skill_vec_mapper.clone(),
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
    // 单智能体即内置「运维助手」，始终挂载 6 个运维工具分类（§5.2.7）
    let is_ops_agent = agent_id == crate::constants::OPS_AGENT_ID;
    let ops_handlers = if is_ops_agent {
        Some(data.ops_handlers.clone())
    } else {
        None
    };
    let tool_build_ctx = ToolBuildContext {
        workspace: workspace.clone(),
        workspace_id: workspace_id.clone(),
        schedule_handler: handler_context.schedule_handler_arc(),
        sub_agent_handler: handler_context.sub_agent_handler_arc(),
        memory_graph_handler: handler_context.memory_graph_handler_arc(),
        memory_ori_handler: Some(handler_context.memory_ori_handler_arc()),
        sub_agent_chat_handler: Some(sub_agent_router.clone()),
        embedding_provider: embedding_provider.clone(),
        ops_server_handler: ops_handlers.as_ref().map(|h| h.server_handler()),
        ops_monitor_handler: ops_handlers.as_ref().map(|h| h.monitor_handler()),
        ops_exec_handler: ops_handlers.as_ref().map(|h| h.exec_handler()),
        ops_file_handler: ops_handlers.as_ref().map(|h| h.file_handler()),
        ops_backup_handler: ops_handlers.as_ref().map(|h| h.backup_handler()),
        local_exec_handler: ops_handlers.as_ref().map(|h| h.local_exec_handler()),
        local_file_handler: ops_handlers.as_ref().map(|h| h.local_file_handler()),
        skill_handler: Some(handler_context.skill_handler_arc()),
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
        .agent_base_url("http://localhost".to_string())
        .agent_apikey(if !system_api_key.is_empty() { system_api_key.clone() } else if model_vendor.eq_ignore_ascii_case("server_remote") { "server_remote".to_string() } else { String::new() })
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
    builder = builder.skill_handler(handler_context.skill_handler_arc());
    if let Some(provider) = embedding_provider {
        builder = builder.embedding_provider(provider);
    }
    // 运维会话（quest）绑定的目标服务器 -> 系统提示词（未绑定或非运维会话时跳过）
    if let Some(servers_prompt) = load_bound_servers_prompt(data, quest_id).await {
        builder = builder.bound_servers_prompt(servers_prompt);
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
        // server_remote 模式下使用 serverUrl 作为模型地址（对齐 Java 的 serverAuthBaseUrl）
        let server_url = get_config_value(system_config_mapper, "serverUrl").await.unwrap_or_default();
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
        let api_key = system_api_key;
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

/// 工具权限配置（ai_agent_config 表已移除，写死默认）
///
/// 默认语义：空配置时引擎默认生效；`restoreFileBackup` 固定为 `Run`。
pub fn read_tool_permissions() -> HashMap<String, ToolPermissionType> {
    let mut map = HashMap::new();
    map.insert("restoreFileBackup".to_string(), ToolPermissionType::Run);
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

