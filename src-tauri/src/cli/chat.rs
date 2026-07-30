//! CLI Chat / Resume 实现及智能体构建

use std::collections::HashMap;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use crab_chatagent::tools::{build_tool_categories, ToolBuildContext};
use crab_chatagent::{
    AguiEvent, AguiEventHandler, ChatAgentOptionBuilder, ChatAgentRuntime,
    HandlerContext, PersonAgentEngineBuilder, SubAgentChatRouter, SubAgentManagerDefault,
};

use crate::browser::HeadlessBrowserHandler;
use crate::commands::agent_init::{self, AgentInitContext, build_embedding_model};
use crate::commands::chat::stream_chat::{
    build_chat_ai_model_config, get_config_value, read_tool_permissions,
};
use crate::commands::chat::ChatRequest;
use crate::config::handler_context::TauriHandlerContextBuilder;
use crate::config::AgentRunData;

use super::args::{ChatArgs, ResumeArgs};
use super::init::{
    build_app_state, init_cli_logging, init_db, open_db, resolve_agent_id, resolve_workspace_id,
};

struct CliAguiFlags {
    run_error: Arc<Mutex<bool>>,
    awaiting_input: Arc<Mutex<bool>>,
    ask_user_call_id: Arc<Mutex<Option<String>>>,
}

fn create_stdout_agui_handler() -> (AguiEventHandler, CliAguiFlags) {
    let flags = CliAguiFlags {
        run_error: Arc::new(Mutex::new(false)),
        awaiting_input: Arc::new(Mutex::new(false)),
        ask_user_call_id: Arc::new(Mutex::new(None)),
    };

    let error_clone = flags.run_error.clone();
    let awaiting_clone = flags.awaiting_input.clone();
    let ask_user_clone = flags.ask_user_call_id.clone();

    let handler: AguiEventHandler = Arc::new(move |event: AguiEvent| {
        match &event {
            AguiEvent::TextMessageContent { content, sub_agent, .. } => {
                if sub_agent.is_none() {
                    print!("{}", content);
                    let _ = io::stdout().flush();
                }
            }
            AguiEvent::TextMessageChunk { delta, sub_agent, .. } => {
                if sub_agent.is_none() {
                    print!("{}", delta);
                    let _ = io::stdout().flush();
                }
            }
            AguiEvent::ToolCallStart { tool_call_id, tool_call_name, .. } => {
                eprintln!("\n[工具调用] {}", tool_call_name);
                if tool_call_name == "askUser" {
                    *ask_user_clone.lock().unwrap() = Some(tool_call_id.clone());
                }
            }
            AguiEvent::ToolCallEnd { tool_call_id, success, .. } => {
                eprintln!("[工具完成] {} ({})", tool_call_id, if *success { "成功" } else { "失败" });
            }
            AguiEvent::RunFinished { result, .. } => {
                println!();
                if let Some(awaiting) = result.get("awaitingUserInput").and_then(|v| v.as_bool()) {
                    if awaiting {
                        *awaiting_clone.lock().unwrap() = true;
                    }
                }
            }
            AguiEvent::RunError { message, .. } => {
                eprintln!("\n[错误] {}", message);
                *error_clone.lock().unwrap() = true;
            }
            _ => {}
        }
    });

    (handler, flags)
}

fn load_files_as_uploads(files: &[PathBuf]) -> Vec<crab_chatmodel::AgentUploadFile> {
    files
        .iter()
        .filter_map(|path| {
            let file_name = path.file_name()?.to_string_lossy().to_string();
            let is_image = matches!(
                path.extension().and_then(|e| e.to_str()).map(|s| s.to_lowercase()).as_deref(),
                Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp")
            );

            if is_image {
                match std::fs::read(path) {
                    Ok(bytes) => {
                        use base64::Engine;
                        let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
                        let mime = match path.extension().and_then(|e| e.to_str()).map(|s| s.to_lowercase()).as_deref() {
                            Some("png") => "image/png",
                            Some("jpg" | "jpeg") => "image/jpeg",
                            Some("gif") => "image/gif",
                            Some("webp") => "image/webp",
                            Some("bmp") => "image/bmp",
                            _ => "image/png",
                        };
                        Some(crab_chatmodel::AgentUploadFile {
                            name: file_name,
                            content: None,
                            url: Some(format!("data:{};base64,{}", mime, b64)),
                        })
                    }
                    Err(e) => {
                        eprintln!("[CLI] 读取图片失败 {:?}: {}", path, e);
                        None
                    }
                }
            } else {
                match std::fs::read_to_string(path) {
                    Ok(content) => Some(crab_chatmodel::AgentUploadFile {
                        name: file_name,
                        content: Some(content),
                        url: None,
                    }),
                    Err(e) => {
                        eprintln!("[CLI] 读取文件失败 {:?}: {}", path, e);
                        None
                    }
                }
            }
        })
        .collect()
}

async fn read_usize_cfg(mapper: &Arc<dyn crab_storage::SystemConfigMapper>, key: &str) -> Option<usize> {
    get_config_value(mapper, key)
        .await
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|&v| v > 0)
}

pub async fn run_cli_chat(args: ChatArgs) {
    let _log_guard = init_cli_logging();
    eprintln!("[CLI] 启动对话模式...");

    let db = open_db();
    init_db(&db).await;
    let app_state = build_app_state(db);
    let agent_id = resolve_agent_id(&app_state, args.agent_id.as_deref()).await;

    let run_data = app_state.extract_run_data();

    let workspace_id = resolve_workspace_id(&app_state, &args.quest_id).await;
    let quest_id = args.quest_id.clone();
    let conversation_id = uuid::Uuid::new_v4().to_string().replace('-', "");

    let req = ChatRequest {
        agent_id: agent_id.clone(),
        content: args.question.clone(),
        files: None,
        workspace_id: workspace_id.clone(),
        quest_id: quest_id.clone(),
        workspace_path: None,
    };

    let (agui_handler, flags) = create_stdout_agui_handler();

    let upload_files = load_files_as_uploads(&args.files);

    match build_and_run_agent_cli(
        &run_data,
        &req,
        agui_handler,
        upload_files,
        &conversation_id,
        None,
    ).await {
        Ok(result) => {
            if *flags.run_error.lock().unwrap() || is_error_result(&result) {
                eprintln!("[CLI] 智能体运行出错");
                std::process::exit(1);
            }
            if *flags.awaiting_input.lock().unwrap() {
                let resume_id = flags.ask_user_call_id.lock().unwrap().clone().unwrap_or_default();
                eprintln!();
                eprintln!("[需要输入] AI 需要您的回答，请运行:");
                eprintln!("  person-ai-desktop resume --quest-id \"{}\" --resume-id \"{}\" --answer \"你的回答\"", quest_id, resume_id);
            }
        }
        Err(e) => {
            eprintln!("[CLI] 智能体运行失败: {}", e);
            std::process::exit(1);
        }
    }
}

pub async fn run_cli_resume(args: ResumeArgs) {
    let _log_guard = init_cli_logging();
    eprintln!("[CLI] 恢复对话模式...");

    let db = open_db();
    init_db(&db).await;
    let app_state = build_app_state(db);
    let agent_id = resolve_agent_id(&app_state, args.agent_id.as_deref()).await;

    let run_data = app_state.extract_run_data();
    let quest_id = args.quest_id.clone();

    if !args.files.is_empty() {
        eprintln!("[CLI] 警告: 恢复 askUser 时附件不生效，已忽略");
    }

    let recent = match app_state
        .short_term_memory_mapper
        .select_by_agent_id_and_quest_id(&agent_id, &quest_id, 1)
        .await
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("[CLI] 查询会话历史失败: {}", e);
            std::process::exit(1);
        }
    };
    let conversation_id = match recent.first().and_then(|r| r.conversation_id.clone()) {
        Some(cid) => cid,
        None => {
            eprintln!("[CLI] 任务 {} 没有可恢复的对话历史", quest_id);
            std::process::exit(1);
        }
    };

    let records = match app_state
        .short_term_memory_mapper
        .select_by_conversation_id(&agent_id, &conversation_id)
        .await
    {
        Ok(r) if !r.is_empty() => r,
        Ok(_) => {
            eprintln!("[CLI] 会话 {} 上下文丢失，无法恢复", conversation_id);
            std::process::exit(1);
        }
        Err(e) => {
            eprintln!("[CLI] 查询会话记录失败: {}", e);
            std::process::exit(1);
        }
    };

    let pending = crate::commands::chat::resume::derive_pending_tool_calls(&records);
    let ask_user_ids: Vec<&str> = pending
        .iter()
        .filter(|p| p.tool_name == "askUser")
        .map(|p| p.tool_call_id.as_str())
        .collect();
    if ask_user_ids.is_empty() {
        eprintln!("[CLI] 该任务没有等待回答的问题（无挂起的 askUser 调用）");
        std::process::exit(1);
    }
    if !ask_user_ids.contains(&args.resume_id.as_str()) {
        eprintln!(
            "[CLI] 恢复 ID 无效: {}，当前等待回答的 resume-id: {}",
            args.resume_id,
            ask_user_ids.join(", ")
        );
        std::process::exit(1);
    }

    let workspace_id = resolve_workspace_id(&app_state, &quest_id).await;
    let max_seq = records.iter().map(|r| r.sequence_no).max().unwrap_or(0);
    let mut messages = crate::commands::chat::message_convert::convert_to_ai_messages(records);

    let content_json = serde_json::json!({
        "toolCallId": args.resume_id,
        "toolName": "askUser",
        "result": args.answer,
    })
    .to_string();
    let po = crab_storage::ShortTermMemoryPo {
        id: uuid::Uuid::new_v4().to_string(),
        agent_id: agent_id.clone(),
        upload_file_content: None,
        role: "tool".into(),
        content: Some(content_json),
        agent_type: "main".into(),
        conversation_id: Some(conversation_id.clone()),
        parent_conversation_id: None,
        input_token: 0,
        cached_input_token: 0,
        output_token: 0,
        answer_score: None,
        sequence_no: max_seq + 1,
        workspace_id: Some(workspace_id.clone()),
        quest_id: Some(quest_id.clone()),
        create_time: Some(chrono::Utc::now().to_rfc3339()),
    };
    if let Err(e) = app_state.short_term_memory_mapper.insert(&po).await {
        eprintln!("[CLI] 警告: 持久化用户回答失败: {}", e);
    }

    let answered_event = AguiEvent::Custom {
        conversation_id: conversation_id.clone(),
        agent_id: "main".to_string(),
        timestamp: chrono::Utc::now(),
        name: "ASK_USER_ANSWERED".to_string(),
        value: serde_json::json!({
            "toolCallId": args.resume_id,
            "answer": args.answer,
        }),
    };
    let event_po = crab_storage::EventRecordPo {
        id: uuid::Uuid::new_v4().to_string(),
        agent_id: agent_id.clone(),
        event_type: "CUSTOM".to_string(),
        agent_type: "main".into(),
        conversation_id: Some(conversation_id.clone()),
        agent_phase: None,
        visibility: None,
        payload: serde_json::to_string(&answered_event).ok(),
        sequence_no: (max_seq + 1) as i64,
        workspace_id: Some(workspace_id.clone()),
        quest_id: Some(quest_id.clone()),
        create_time: Some(chrono::Utc::now().to_rfc3339()),
    };
    if let Err(e) = app_state.event_record_mapper.insert(&event_po).await {
        eprintln!("[CLI] 警告: 持久化已回答事件失败: {}", e);
    }

    messages.push(crab_chatmodel::AiMessage::ToolResult(
        crab_chatmodel::entity::ToolResultMessage {
            role: "tool".into(),
            name: Some("askUser".into()),
            tool_call_id: args.resume_id.clone(),
            content: args.answer.clone(),
        },
    ));

    let context_manager = crab_chatmodel::ChatContextManager::from_messages_with_conversation(
        messages,
        &conversation_id,
    );

    let req = ChatRequest {
        agent_id: agent_id.clone(),
        content: String::new(),
        files: None,
        workspace_id: workspace_id.clone(),
        quest_id: quest_id.clone(),
        workspace_path: None,
    };

    let (agui_handler, flags) = create_stdout_agui_handler();

    match build_and_run_agent_cli(
        &run_data,
        &req,
        agui_handler,
        Vec::new(),
        &conversation_id,
        Some(context_manager),
    ).await {
        Ok(result) => {
            if *flags.run_error.lock().unwrap() || is_error_result(&result) {
                eprintln!("[CLI] 智能体运行出错");
                std::process::exit(1);
            }
            if *flags.awaiting_input.lock().unwrap() {
                let resume_id = flags.ask_user_call_id.lock().unwrap().clone().unwrap_or_default();
                eprintln!();
                eprintln!("[需要输入] AI 需要您的回答，请运行:");
                eprintln!("  person-ai-desktop resume --quest-id \"{}\" --resume-id \"{}\" --answer \"你的回答\"", quest_id, resume_id);
            }
        }
        Err(e) => {
            eprintln!("[CLI] 智能体运行失败: {}", e);
            std::process::exit(1);
        }
    }
}

async fn build_and_run_agent_cli(
    data: &AgentRunData,
    req: &ChatRequest,
    agui_event_handler: AguiEventHandler,
    upload_files: Vec<crab_chatmodel::AgentUploadFile>,
    conversation_id: &str,
    context_manager: Option<crab_chatmodel::ChatContextManager>,
) -> std::result::Result<String, String> {
    let agent_id = &req.agent_id;
    let workspace_id = &req.workspace_id;
    let quest_id = &req.quest_id;

    let model_vendor = get_config_value(&data.system_config_mapper, "modelVendor").await.unwrap_or_default();
    let model_url = get_config_value(&data.system_config_mapper, "modelUrl").await.unwrap_or_default();
    let model_name = get_config_value(&data.system_config_mapper, "modelName").await.unwrap_or_default();
    let system_api_key = get_config_value(&data.system_config_mapper, "apiKey").await.unwrap_or_default();

    let agent_api_key = data
        .ai_agent_config_mapper
        .get_by_key(agent_id, "apiKey")
        .await
        .ok()
        .flatten()
        .and_then(|c| c.config_value)
        .unwrap_or_default();

    // 工作空间路径：必须通过 workspaceId 查 workspace_info 表获取关联的绝对地址
    let workspace = data
        .workspace_info_mapper
        .get_by_id(workspace_id)
        .await
        .map_err(|e| format!("读取工作空间信息失败: {}", e))?
        .and_then(|w| w.absolute_path)
        .filter(|p| !p.is_empty())
        .ok_or_else(|| format!("工作空间 {} 未配置绝对地址", workspace_id))?;

    if model_name.is_empty() {
        return Err("AI 模型未配置，请先在系统配置中设置 modelName".to_string());
    }

    let chat_ai_model_config = build_chat_ai_model_config(
        &model_vendor, &model_name, &model_url,
        &system_api_key, &agent_api_key,
        &data.system_config_mapper,
    ).await;

    let permissions_map = read_tool_permissions(&data.ai_agent_config_mapper, agent_id).await;

    let server_url = get_config_value(&data.system_config_mapper, "serverurl").await.unwrap_or_default();
    let server_token = get_config_value(&data.system_config_mapper, "serverAuthToken").await.unwrap_or_default();
    let server_client_id = get_config_value(&data.system_config_mapper, "serverAuthClientId").await.unwrap_or_default();
    let server_public_key = get_config_value(&data.system_config_mapper, "serverAuthPublicKey").await.unwrap_or_default();

    let handler_context = TauriHandlerContextBuilder::new(
        agent_id.clone(),
        workspace_id.clone(),
        quest_id.clone(),
    )
    .data_dir(data.data_dir.to_string_lossy().to_string())
    .workspace(&workspace)
    .conversation_id(conversation_id)
    .permission_map(permissions_map.clone())
    .mcp_handler(data.mcp_runtime.clone())
    .mcp_server_config_handler(data.mcp_server_mapper.clone(), data.mcp_runtime.clone())
    .code_graph_service(data.code_graph_service.clone())
    .search_client(server_url.clone(), server_token.clone(), server_client_id.clone(), server_public_key)
    .network_handlers()
    .multimedia_handler(server_url, server_token, server_client_id)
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

    let sub_agent_router = Arc::new(SubAgentChatRouter::new());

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
        browser_handler: Some(Arc::new(HeadlessBrowserHandler::new())),
        browser_window_label: "main".to_string(),
        http_handler: handler_context.http_handler_arc(),
        web_fetch_handler: handler_context.web_fetch_handler_arc(),
        sub_agent_chat_handler: Some(sub_agent_router.clone()),
        embedding_provider: None,
        mcp_handler: handler_context.mcp_handler(),
        mcp_server_config_handler: handler_context.mcp_server_config_handler_arc(),
        skin_manager: Some(data.skin_manager.clone()),
        skin_event_handler: None,
        computer_use_handler: data.computer_use_handler.clone(),
        command_safety_judge: None,
        file_backup_handler: handler_context.file_backup_handler_arc(),
        code_graph_handler: handler_context.code_graph_handler_arc(),
        multimedia_handler: handler_context.multimedia_handler_arc(),
        ops_server_handler: ops_handlers.as_ref().map(|h| h.server_handler()),
        ops_monitor_handler: ops_handlers.as_ref().map(|h| h.monitor_handler()),
        ops_exec_handler: ops_handlers.as_ref().map(|h| h.exec_handler()),
        ops_file_handler: ops_handlers.as_ref().map(|h| h.file_handler()),
        ops_backup_handler: ops_handlers.as_ref().map(|h| h.backup_handler()),
        ops_service_cmd_handler: ops_handlers.as_ref().map(|h| h.service_cmd_handler()),
        permission_map: permissions_map.clone(),
    };
    let tool_categories = build_tool_categories(&tool_build_ctx);

    let sub_agent_manager = Arc::new(SubAgentManagerDefault::new(
        &chat_ai_model_config,
        handler_context.clone(),
        None,
        agui_event_handler.clone(),
        tool_categories.clone(),
    ));
    sub_agent_manager.bind_self();
    sub_agent_router.set_manager(sub_agent_manager.clone());

    let mut tool_map = HashMap::new();
    for cat in &tool_categories {
        for tool_def in &cat.tools {
            tool_map.insert(tool_def.tool.name().to_string(), tool_def.tool.clone());
        }
    }

    let sys_config_mapper = data.system_config_mapper.clone();

    let mut option_builder = ChatAgentOptionBuilder::new()
        .agent_id(agent_id.clone())
        .workspace(&workspace)
        .data_dir(data.data_dir.to_string_lossy().to_string())
        .agent_base_url("http://localhost".to_string())
        .agent_apikey(if !agent_api_key.is_empty() { agent_api_key } else if !system_api_key.is_empty() { system_api_key.clone() } else if model_vendor.eq_ignore_ascii_case("server_remote") { "server_remote".to_string() } else { String::new() })
        .workspace_id(workspace_id.clone())
        .quest_id(quest_id.clone());

    if let Some(v) = read_usize_cfg(&sys_config_mapper, "reactMaxIterations").await {
        option_builder = option_builder.react_max_iterations(v);
    }
    if let Some(v) = read_usize_cfg(&sys_config_mapper, "sessionMinOriWindowSize").await {
        option_builder = option_builder.session_min_ori_window_size(v);
    }
    if let Some(v) = read_usize_cfg(&sys_config_mapper, "sessionMaxWindowToken").await {
        option_builder = option_builder.session_max_window_token(v);
    }
    if let Some(v) = read_usize_cfg(&sys_config_mapper, "sessionShortSize").await {
        option_builder = option_builder.session_short_size(v);
    }
    if let Some(v) = read_usize_cfg(&sys_config_mapper, "reactMaxLoopToken").await {
        option_builder = option_builder.react_max_loop_token(v);
    }
    let chat_agent_option = option_builder
        .build()
        .map_err(|e| format!("构建智能体配置失败: {}", e))?;

    let resume_mode = context_manager.is_some();
    let mut engine_builder = PersonAgentEngineBuilder::new()
        .handler_context(handler_context.clone() as Arc<dyn crab_chatagent::HandlerContext>)
        .chat_agent_option(chat_agent_option.clone())
        .chat_ai_model_config(chat_ai_model_config.clone())
        .tools(tool_map)
        .tool_categories(tool_categories.clone())
        .agui_event_handler(agui_event_handler.clone())
        .delegate_tool_names(std::iter::once("callSubAgent".to_string()).collect());
    if let Some(cm) = context_manager {
        engine_builder = engine_builder.context_manager(cm);
    }
    let chat_agent = engine_builder
        .build()
        .map_err(|e| format!("构建 ChatAgent 失败: {}", e))?;

    let chat_agent = Arc::new(chat_agent);

    let runtime = ChatAgentRuntime::new(
        handler_context,
        Some(sub_agent_manager),
    );

    let embedding_model = build_embedding_model(&data.system_config_mapper).await;
    let init_ctx = AgentInitContext {
        agent_id: agent_id.clone(),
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

    data.chat_agent_registry.register(
        quest_id.clone(),
        crate::config::chat_agent_registry::ChatAgentHolder {
            agent: chat_agent.clone(),
            agent_id: agent_id.clone(),
            conversation_id: conversation_id.to_string(),
        },
    ).await;

    eprintln!("[CLI] 开始运行智能体 agent_id={}, conversation_id={}", agent_id, conversation_id);

    let result = if resume_mode {
        chat_agent.run_with_existing_context(conversation_id).await
    } else {
        runtime.run_agent(
            &chat_agent,
            conversation_id,
            &req.content,
            upload_files,
        ).await
    };

    eprintln!("[CLI] 智能体运行完成");

    if let Some(agent) = data.chat_agent_registry.get(quest_id).await {
        if !agent.is_awaiting_user_input() {
            data.chat_agent_registry.unregister(quest_id).await;
        }
    } else {
        data.chat_agent_registry.unregister(quest_id).await;
    }

    Ok(result)
}

fn is_error_result(result: &str) -> bool {
    const ERR_PREFIXES: &[&str] = &[
        "执行错误:",
        "构建 AI 模型失败:",
        "构建 ReAct 执行器失败:",
        "恢复失败:",
        "恢复执行错误:",
    ];
    ERR_PREFIXES.iter().any(|p| result.starts_with(p))
}
