//! CLI Chat / Resume 实现及智能体构建

use std::collections::{HashMap, HashSet};
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use crab_chatagent::tools::{SessionMemoryScope, build_tool_categories, ToolBuildContext};
use crab_chatagent::{
    AguiEvent, AguiEventHandler, ChatAgentOption, ChatAgentOptionBuilder, ChatAgentRuntime, HandlerContext,
    PersonAgentEngineBuilder,
};
use crab_reactmodel::ToolPermissionType;

use crate::commands::agent_init::{self, build_embedding_model, AgentInitContext};
use crate::commands::chat::stream_chat::{
    build_chat_ai_model_config, get_config_value, raw_tool_permissions, read_tool_permissions,
    read_loop_detection_config, resolve_model_mode, ModelMode, ModelTier, OBS_SOURCE_WRITE_TOOLS,
};
use crate::commands::chat::ChatRequest;
use crate::config::handler_context::TauriHandlerContextBuilder;
use crate::config::{AgentRunData, DEFAULT_AGENT_ID, DEFAULT_WORKSPACE_ID};
use crab_chatagent::{SubAgentChatRouter, SubAgentManagerDefault};

use super::args::{ChatArgs, ResumeArgs};
use super::init::{build_app_state, init_cli_logging, init_db, open_db};

struct CliAguiFlags {
    run_error: Arc<Mutex<bool>>,
    awaiting_input: Arc<Mutex<bool>>,
    ask_user_call_id: Arc<Mutex<Option<String>>>,
}

/// 按 `message_id` 去重的 stdout 文本决策器（task-61 B）。
///
/// 一条助手消息会收到**两类**事件（见 `crab_chatagent::protocol`）：
/// - `ModelMessageDelta` → `TextMessageChunk { delta }`：流式增量（多个）；
/// - `ModelMessageCompleted` → `TextMessageContent { content }`：完成时携带**整段**内容。
///
/// 两者都打印就会把同一条回答输出两遍（task-50 验收实测：stdout 两份，而 LLM 日志只有
/// 一份 599 字符 content / output_token 290 / 3 轮 —— 即**纯重复打印**，不是真跑两遍）。
/// 规则：流式过则完成事件不再整段重复；未流式（非流式 provider 或无 delta）则在完成时
/// 输出一次。两种情况都**恰好一份**，且重复的完成事件也不会二次输出。
#[derive(Default)]
struct StdoutTextState {
    /// 已按 delta 流式输出过的消息
    streamed: HashSet<String>,
    /// 已按完成事件整段输出过的消息
    completed: HashSet<String>,
}

impl StdoutTextState {
    /// 本次事件应写出的文本；`None` = 不输出（重复的整段 / 已被流式覆盖）
    fn next_text<'a>(
        &mut self,
        message_id: &str,
        chunk_delta: Option<&'a str>,
        completed_content: Option<&'a str>,
    ) -> Option<&'a str> {
        if let Some(delta) = chunk_delta {
            self.streamed.insert(message_id.to_string());
            return Some(delta);
        }
        if let Some(content) = completed_content {
            // 已流式输出过 → 完成事件只是同一份内容的整段回放，不得再打一遍
            if self.streamed.remove(message_id) {
                return None;
            }
            // 首个完成事件输出一次；重复的完成事件（同一 message_id）不再输出
            return if self.completed.insert(message_id.to_string()) {
                Some(content)
            } else {
                None
            };
        }
        None
    }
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
    let text_state = Arc::new(Mutex::new(StdoutTextState::default()));

    let handler: AguiEventHandler = Arc::new(move |event: AguiEvent| match &event {
        // 子智能体的输出不上屏（`sub_agent: Some(..)` 落到末尾 `_ => {}`）
        AguiEvent::TextMessageContent {
            content,
            sub_agent: None,
            message_id,
            ..
        } => {
            let text = text_state
                .lock()
                .unwrap()
                .next_text(message_id, None, Some(content.as_str()));
            if let Some(text) = text {
                print!("{}", text);
                let _ = io::stdout().flush();
            }
        }
        AguiEvent::TextMessageChunk {
            delta,
            sub_agent: None,
            message_id,
            ..
        } => {
            let text = text_state
                .lock()
                .unwrap()
                .next_text(message_id, Some(delta.as_str()), None);
            if let Some(text) = text {
                print!("{}", text);
                let _ = io::stdout().flush();
            }
        }
        AguiEvent::ToolCallStart {
            tool_call_id,
            tool_call_name,
            ..
        } => {
            eprintln!("\n[工具调用] {}", tool_call_name);
            if tool_call_name == "askUser" {
                *ask_user_clone.lock().unwrap() = Some(tool_call_id.clone());
            }
        }
        AguiEvent::ToolCallEnd {
            tool_call_id,
            success,
            ..
        } => {
            eprintln!(
                "[工具完成] {} ({})",
                tool_call_id,
                if *success { "成功" } else { "失败" }
            );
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
    });

    (handler, flags)
}

fn load_files_as_uploads(files: &[PathBuf]) -> Vec<crab_chatmodel::AgentUploadFile> {
    files
        .iter()
        .filter_map(|path| {
            let file_name = path.file_name()?.to_string_lossy().to_string();
            let is_image = matches!(
                path.extension()
                    .and_then(|e| e.to_str())
                    .map(|s| s.to_lowercase())
                    .as_deref(),
                Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp")
            );

            if is_image {
                match std::fs::read(path) {
                    Ok(bytes) => {
                        use base64::Engine;
                        let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
                        let mime = match path
                            .extension()
                            .and_then(|e| e.to_str())
                            .map(|s| s.to_lowercase())
                            .as_deref()
                        {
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

async fn read_usize_cfg(
    mapper: &Arc<dyn crab_storage::SystemConfigMapper>,
    key: &str,
) -> Option<usize> {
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
    // 启动即刷新模型上下文窗口缓存（远程失败保留旧值，压缩预算按真实窗口 × 触发占比解析）
    app_state.refresh_model_context_window_cache().await;

    let run_data = app_state.extract_run_data();

    let quest_id = args.quest_id.clone();
    let conversation_id = uuid::Uuid::new_v4().to_string().replace('-', "");

    let req = ChatRequest {
        content: args.question.clone(),
        files: None,
        quest_id: quest_id.clone(),
        model: None,
        model_type: None,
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
    )
    .await
    {
        Ok(result) => {
            if *flags.run_error.lock().unwrap() || is_error_result(&result) {
                eprintln!("[CLI] 智能体运行出错");
                std::process::exit(1);
            }
            if *flags.awaiting_input.lock().unwrap() {
                let resume_id = flags
                    .ask_user_call_id
                    .lock()
                    .unwrap()
                    .clone()
                    .unwrap_or_default();
                eprintln!();
                eprintln!("[需要输入] AI 需要您的回答，请运行:");
                eprintln!("  axiom-agent-desktop resume --quest-id \"{}\" --resume-id \"{}\" --answer \"你的回答\"", quest_id, resume_id);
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
    // 启动即刷新模型上下文窗口缓存（远程失败保留旧值，压缩预算按真实窗口 × 触发占比解析）
    app_state.refresh_model_context_window_cache().await;

    let run_data = app_state.extract_run_data();
    let quest_id = args.quest_id.clone();

    if !args.files.is_empty() {
        eprintln!("[CLI] 警告: 恢复 askUser 时附件不生效，已忽略");
    }

    let recent = match app_state
        .short_term_memory_mapper
        .select_by_quest_id(&quest_id, 1)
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
        .select_by_conversation_id(&conversation_id)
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
        event_type: "CUSTOM".to_string(),
        agent_type: "main".into(),
        conversation_id: Some(conversation_id.clone()),
        agent_phase: None,
        visibility: None,
        payload: serde_json::to_string(&answered_event).ok(),
        sequence_no: (max_seq + 1) as i64,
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
        content: String::new(),
        files: None,
        quest_id: quest_id.clone(),
        model: None,
        model_type: None,
    };

    let (agui_handler, flags) = create_stdout_agui_handler();

    match build_and_run_agent_cli(
        &run_data,
        &req,
        agui_handler,
        Vec::new(),
        &conversation_id,
        Some(context_manager),
    )
    .await
    {
        Ok(result) => {
            if *flags.run_error.lock().unwrap() || is_error_result(&result) {
                eprintln!("[CLI] 智能体运行出错");
                std::process::exit(1);
            }
            if *flags.awaiting_input.lock().unwrap() {
                let resume_id = flags
                    .ask_user_call_id
                    .lock()
                    .unwrap()
                    .clone()
                    .unwrap_or_default();
                eprintln!();
                eprintln!("[需要输入] AI 需要您的回答，请运行:");
                eprintln!("  axiom-agent-desktop resume --quest-id \"{}\" --resume-id \"{}\" --answer \"你的回答\"", quest_id, resume_id);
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
    let agent_id = DEFAULT_AGENT_ID;
    let workspace_id = DEFAULT_WORKSPACE_ID;
    let quest_id = &req.quest_id;

    let model_vendor = get_config_value(&data.system_config_mapper, "modelVendor")
        .await
        .unwrap_or_default();
    let model_url = get_config_value(&data.system_config_mapper, "modelUrl")
        .await
        .unwrap_or_default();
    let model_name = get_config_value(&data.system_config_mapper, "modelName")
        .await
        .unwrap_or_default();
    let system_api_key = get_config_value(&data.system_config_mapper, "apiKey")
        .await
        .unwrap_or_default();

    // 工作空间绝对路径：从 system_config.workspacePath 读取
    let workspace = get_config_value(&data.system_config_mapper, "workspacePath")
        .await
        .filter(|p| !p.is_empty())
        .ok_or_else(|| "工作空间未配置（system_config.workspacePath 为空）".to_string())?;

    let model_configured = match resolve_model_mode(&data.system_config_mapper, &model_vendor).await {
        ModelMode::Remote => !model_vendor.is_empty(),
        ModelMode::Local => {
            !crate::commands::model_config::read_local_models(&data.system_config_mapper)
                .await
                .is_empty()
        }
        ModelMode::Direct => !model_name.is_empty(),
    };
    if !model_configured {
        return Err("AI 模型未配置，请先在系统配置中设置模型".to_string());
    }

    let chat_ai_model_config = build_chat_ai_model_config(
        &model_vendor,
        &model_name,
        &model_url,
        &system_api_key,
        &data.system_config_mapper,
        ModelTier::High,
        None,
    )
    .await;

    let mut permissions_map = read_tool_permissions(&data.system_config_mapper).await;
    // CLI 终端无权限确认卡 UI：ops 内部确认工具强制直接执行，避免引擎挂起等待无人响应的确认；
    // 确认/审计仍由 ops 执行层的门槛与无人值守拒绝逻辑承担
    for name in crate::config::handler_context::ops_handlers::AGENT_GATE_TOOLS {
        permissions_map.insert(name.to_string(), ToolPermissionType::Run);
    }
    // 可观测源「写」工具（改状态）：本通道无确认卡 UI —— 不能 Ask（会挂起等待无人响应的确认），
    // 也不得 Run（等于无人工确认落库，违反「写配置必须确认」的硬要求），故在本通道置「无权限」：
    // 工具不注册（分类裁剪），需要自然语言写源请在 GUI 交互式会话中确认后执行。
    for name in OBS_SOURCE_WRITE_TOOLS {
        permissions_map.insert(name.to_string(), ToolPermissionType::No);
    }
    let tool_permissions = raw_tool_permissions(&permissions_map);

    let person_ai = crate::commands::person_ai::connection(&data.system_config_mapper).await;

    let mut handler_builder = TauriHandlerContextBuilder::new(
        agent_id.to_string(),
        workspace_id.to_string(),
        quest_id.clone(),
    )
    .data_dir(data.data_dir.to_string_lossy().to_string())
    .workspace(&workspace)
    .conversation_id(conversation_id)
    .permission_map(permissions_map.clone())
    .sub_agent_store(data.sub_agent_store.clone())
    .mcp_handler(data.mcp_runtime.clone(), data.mcp_server_mapper.clone())
    .mcp_server_config_handler(data.mcp_server_mapper.clone(), data.mcp_runtime.clone());

    if let Some(connection) = &person_ai {
        handler_builder = handler_builder
            .search_client(
                connection.base_url.clone(),
                connection.token.clone(),
                connection.client_id.clone(),
                connection.public_key.clone(),
            )
            .skill_repo_client(connection.base_url.clone(), connection.token.clone())
            .multimedia_handler(
                connection.base_url.clone(),
                connection.token.clone(),
                connection.client_id.clone(),
            )
            .agent_site_handler(
                connection.base_url.clone(),
                connection.token.clone(),
                connection.client_id.clone(),
                connection.public_key.clone(),
            );
    }

    let handler_context = handler_builder
    .network_handlers(data.secret_key_mapper.clone())
    .resource_dir(data.resource_dir.clone())
    .ops_deps(data.ops_handlers.deps.clone())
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
        data.secret_key_mapper.clone(),
        data.script_exec_record_mapper.clone(),
        data.system_config_mapper.clone(),
        data.ops_chat_session_mapper.clone(),
        data.shell_session_pool.clone(),
        data.channel_runtime.clone(),
    )
    .build();

    let sub_agent_router = Arc::new(SubAgentChatRouter::new());
    // 使用等级（system_config 的 usageLevel）：裁剪监控告警/定时任务/技能与 MCP 等工具分类
    let usage_level = crate::config::usage_level::read_usage_level(&data.system_config_mapper).await;
    // 会话记忆范围：当前会话绑定的主机资源（ops_chat_session.server_ids）。
    // 供长期记忆检索做「本机优先/跨机降权」与出处标注，修复跨机记忆串台
    let session_scope: Option<Arc<SessionMemoryScope>> = {
        let server_ids = handler_context.get_session_server_ids(&quest_id);
        (!server_ids.is_empty()).then(|| {
            Arc::new(SessionMemoryScope {
                quest_id: quest_id.clone(),
                server_ids,
            })
        })
    };
    let tool_build_ctx = ToolBuildContext {
        workspace: workspace.clone(),
        workspace_id: workspace_id.to_string(),
        local_tool_exec_handler: handler_context.tool_local_exec_handler_arc(),
        multi_channel_handler: handler_context.multi_channel_handler_arc(),
        schedule_handler: handler_context.schedule_handler_arc(),
        sub_agent_handler: handler_context.sub_agent_handler_arc(),
        sub_agent_chat_handler: Some(sub_agent_router.clone()),
        skill_handler: handler_context.skill_handler_arc(),
        memory_graph_handler: handler_context.memory_graph_handler_arc(),
        memory_ori_handler: Some(handler_context.memory_ori_handler_arc()),
        todo_handler: handler_context.todo_handler_arc(),
        search_client: handler_context.search_client_arc(),
        http_handler: handler_context.http_handler_arc(),
        web_fetch_handler: handler_context.web_fetch_handler_arc(),
        embedding_provider: None,
        mcp_handler: handler_context.mcp_handler(),
        mcp_server_config_handler: handler_context.mcp_server_config_handler_arc(),
        skin_manager: Some(data.skin_manager.clone()),
        skin_event_handler: None,
        widget_handler: Some(Arc::new(
            crate::config::handler_context::TauriWidgetHandler::new(data.ops_widget_mapper.clone()),
        )),
        widget_event_handler: None,
        multimedia_handler: handler_context.multimedia_handler_arc(),
        agent_site_handler: handler_context.agent_site_handler_arc(),
        chat_ai_model_config: Some(chat_ai_model_config.clone()),
        ops_server_handler: Some(data.ops_handlers.server_handler()),
        ops_resource_handler: data.ops_handlers.resource_handler(),
        ops_monitor_handler: Some(data.ops_handlers.monitor_handler()),
        ops_exec_handler: Some(data.ops_handlers.exec_handler()),
        ops_file_handler: Some(data.ops_handlers.file_handler()),
        ops_backup_handler: Some(data.ops_handlers.backup_handler()),
        // 数据源 handler（database 分类工具，04-运维智能体设计 §5.2.5b）
        ops_datasource_handler: Some(data.ops_handlers.datasource_handler()),
        // 可观测 handler（指标 PromQL 查询 / 链路查询 / 标签深钻，高级「可观测」工具分类）
        ops_observability_handler: Some(data.ops_handlers.observability_handler()),
        permission_map: permissions_map.clone(),
        tool_permissions,
        cron_inspection: false,
        ask_user_disabled: false,
        usage_level,
        session_scope,
    };
    let tool_categories = build_tool_categories(&tool_build_ctx);

    // 子智能体管理器（CLI 场景无完成冒泡回调：委派结果由引擎同步等待链路返回）
    let context_window_resolver: Arc<dyn crab_chatagent::util::ModelContextWindowResolver> =
        Arc::new(crate::config::model_window::CachedModelContextWindowResolver::new(
            data.model_context_windows.clone(),
        ));
    let sub_agent_manager = Arc::new(SubAgentManagerDefault::new(
        &chat_ai_model_config,
        handler_context.clone(),
        None,
        agui_event_handler.clone(),
        tool_categories.clone(),
        context_window_resolver.clone(),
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
        .agent_id(agent_id.to_string())
        .workspace(&workspace)
        .data_dir(data.data_dir.to_string_lossy().to_string())
        .agent_base_url("http://localhost".to_string())
        .agent_apikey(if !system_api_key.is_empty() {
            system_api_key.clone()
        } else if model_vendor.eq_ignore_ascii_case("server_remote") {
            "server_remote".to_string()
        } else {
            String::new()
        })
        .workspace_id(workspace_id.to_string())
        .quest_id(quest_id.clone())
        .context_window_resolver(context_window_resolver.clone())
        // 使用等级与工具分类裁剪同源，流入系统提示词层做等级感知裁剪
        .usage_level(usage_level);

    if let Some(v) = read_usize_cfg(&sys_config_mapper, "reactMaxIterations").await {
        option_builder = option_builder.react_max_iterations(v);
    }
    if let Some(v) = read_usize_cfg(&sys_config_mapper, "sessionMinOriWindowSize").await {
        option_builder = option_builder.session_min_ori_window_size(v);
    }
    if let Some(v) = read_usize_cfg(&sys_config_mapper, "sessionShortSize").await {
        option_builder = option_builder.session_short_size(v);
    }
    let loop_detection = read_loop_detection_config(
        &sys_config_mapper,
        ChatAgentOption::default().loop_detection,
    )
    .await;
    option_builder = option_builder.loop_detection(loop_detection);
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
        .default_visible_tool_names(
            crab_chatagent::MAIN_AGENT_DEFAULT_VISIBLE_TOOLS
                .iter()
                .map(|s| s.to_string())
                .collect(),
        )
        .agui_event_handler(agui_event_handler.clone())
        .delegate_tool_names(std::iter::once("callSubAgent".to_string()).collect());
    if let Some(cm) = context_manager {
        engine_builder = engine_builder.context_manager(cm);
    }
    let chat_agent = engine_builder
        .build()
        .map_err(|e| format!("构建 ChatAgent 失败: {}", e))?;

    let chat_agent = Arc::new(chat_agent);

    let runtime = ChatAgentRuntime::new(handler_context, Some(sub_agent_manager));

    let embedding_model = build_embedding_model(&data.system_config_mapper).await;
    let init_ctx = AgentInitContext {
        app_metadata_mapper: data.app_metadata_mapper.clone(),
        system_config_mapper: data.system_config_mapper.clone(),
        kg_entities_mapper: data.kg_entities_mapper.clone(),
        kg_entity_content_mapper: data.kg_entity_content_mapper.clone(),
        kg_relations_mapper: data.kg_relations_mapper.clone(),
        skill_mapper: data.skill_mapper.clone(),
        skill_resource_mapper: data.skill_resource_mapper.clone(),
        data_dir: data.data_dir.clone(),
        resource_dir: data.resource_dir.clone(),
    };
    agent_init::initialize_agent(&init_ctx, embedding_model.as_ref()).await;

    data.chat_agent_registry
        .register(
            quest_id.clone(),
            crate::config::chat_agent_registry::ChatAgentHolder {
                agent: chat_agent.clone(),
                agent_id: agent_id.to_string(),
                conversation_id: conversation_id.to_string(),
                sub_agent_manager: runtime.sub_agent_manager(),
            },
        )
        .await;

    eprintln!(
        "[CLI] 开始运行智能体 agent_id={}, conversation_id={}",
        agent_id, conversation_id
    );

    let result = if resume_mode {
        chat_agent.run_with_existing_context(conversation_id).await
    } else {
        runtime
            .run_agent(&chat_agent, conversation_id, &req.content, upload_files)
            .await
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

#[cfg(test)]
mod stdout_text_state_tests {
    use super::StdoutTextState;

    /// task-61 B 取证结论是「只重复打印」：流式 delta 已经输出了整条回答，
    /// 完成事件的整段内容**不得**再输出，否则 stdout 出现两份（实测形态）。
    #[test]
    fn completion_after_streaming_does_not_print_second_copy() {
        let mut st = StdoutTextState::default();
        // 流式两段
        let mut out = String::new();
        out.push_str(st.next_text("m1", Some("两项查询已完成，"), None).unwrap());
        out.push_str(st.next_text("m1", Some("结果如下："), None).unwrap());
        // 完成事件携带整段（同一 message_id）→ 必须不输出
        assert_eq!(
            st.next_text("m1", None, Some("两项查询已完成，结果如下：")),
            None,
            "流式已输出整条，完成事件不得再整段重复"
        );
        assert_eq!(out, "两项查询已完成，结果如下：", "恰好一份");
    }

    /// 非流式（无 delta）时，完成事件仍必须输出，保证任何 provider 都有一份输出。
    #[test]
    fn completion_without_streaming_prints_once() {
        let mut st = StdoutTextState::default();
        assert_eq!(st.next_text("m1", None, Some("答案")), Some("答案"));
    }

    /// 重复的完成事件（同一 message_id 再来一次）不得二次输出。
    #[test]
    fn duplicate_completion_event_prints_once() {
        let mut st = StdoutTextState::default();
        assert_eq!(st.next_text("m1", None, Some("答案")), Some("答案"));
        assert_eq!(st.next_text("m1", None, Some("答案")), None, "重复完成事件应被抑制");
    }

    /// 多条消息互不影响：上一条走了流式，不影响下一条的完成事件输出。
    #[test]
    fn state_is_per_message_id() {
        let mut st = StdoutTextState::default();
        assert_eq!(st.next_text("m1", Some("a"), None), Some("a"));
        assert_eq!(st.next_text("m1", None, Some("a")), None, "m1 已流式覆盖");
        assert_eq!(st.next_text("m2", None, Some("b")), Some("b"), "m2 未流式，应输出");
    }

    /// 无文本的事件（如仅 ToolCallStart 之类）不应输出任何东西。
    #[test]
    fn no_text_events_emit_nothing() {
        let mut st = StdoutTextState::default();
        assert_eq!(st.next_text("m1", None, None), None);
    }
}
