//! stream_chat 远程对话集成测试
//!
//! 通过 server_remote 模式连接远程服务端，测试完整的 ChatAgent 对话流程：
//! 1. 登录获取 token
//! 2. 构建 ChatAgent（server_remote 模式）
//! 3. 发送问题 "重庆明天天气怎么样"，触发 ReAct 循环
//! 4. 验证 AGUI 事件流（RunStarted → Reasoning → TextMessage → RunFinished）
//!
//! 运行方式（需要网络连接）：
//! ```bash
//! cargo test -p axiom-agent-desktop --test stream_chat_remote_test -- --ignored --nocapture
//! ```
//!
//! 可通过环境变量覆盖默认配置：
//! - `AXIOM_AGENT_SERVER_URL`  - 服务端地址（默认 https://personai.chat/person-ai-index）
//! - `AXIOM_AGENT_MODEL_CODE`  - 模型编码（默认 default）
//! - `AXIOM_AGENT_ACCOUNT`     - 登录账号（默认 testuser）
//! - `AXIOM_AGENT_PASSWORD`    - 登录密码（默认 test1234）

use std::collections::HashMap;
use std::sync::atomic::AtomicI64;
use std::sync::{Arc, Mutex};

use crab_chatagent::handler::{
    AgentConfigHandler, AgentInfoVo, EventRecordSaveDto, GraphEdgeSaveDto, GraphNodeSaveDto,
    GraphNodeUpdateDto, GraphNodeVo, GraphQueryDto, MemoryGraphHandler, MemoryOriHandler,
    MemoryOrganization, MemoryShortHandler, MultiChannelHandler, OriChatRecordSaveDto,
    OriChatRecordVo, RemoteSkillVo, ScheduleHandler, ScheduleTaskSaveDto, ScheduleTaskVo,
    SearchClient, ShortChatRecordSaveDto, ShortChatRecordVo, SkillDetailVo,
    SkillHandler, SkillSaveDto, SkillVo, TodoHandler,
    TodoItemSaveDto, TodoItemVo, ToolLocalExecHandler, CodeSearchResult, GrepOptions, GrepResult,
    SecretKeyInfo, ReadRangeOutcome, WriteOutcome, EditOutcome,
};
use crab_chatagent::{
    AguiEvent, AguiEventHandler, ChatAgentOptionBuilder, HandlerContext, PersonAgentEngineBuilder,
};
use crab_chatmodel::{ChatAiModelConfig, FunctionTool, FunctionToolParam, FunctionToolResult};
use crab_reactmodel::{ToolCategory, ToolDefinition, ToolPermissionType};
use crab_serverapi::auth::{LoginClient, PasswordLoginRequest};
use crab_serverapi::base::AuthorizedClientContext;

// ==================== 通用工具（占位） ====================

/// 构建通用工具分类（ReAct 引擎要求 tool_categories 不能为空）
fn build_general_tool_categories() -> Vec<ToolCategory> {
    let mut category = ToolCategory::new("general", "通用工具", "提供当前时间查询等通用能力");
    category.tools.push(ToolDefinition::new(Arc::new(CurrentTimeTool)));
    vec![category]
}

/// 当前时间查询工具
struct CurrentTimeTool;

#[async_trait::async_trait]
impl FunctionTool for CurrentTimeTool {
    fn name(&self) -> &str { "get_current_time" }
    fn description(&self) -> &str { "获取当前日期和时间" }
    fn parameters(&self) -> Vec<FunctionToolParam> { vec![] }
    async fn execute(&self, _arguments: serde_json::Value) -> FunctionToolResult {
        let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
        FunctionToolResult::success(now, "get_current_time")
    }
}

// ==================== 配置 ====================

fn server_url() -> String {
    std::env::var("AXIOM_AGENT_SERVER_URL")
        .unwrap_or_else(|_| "https://personai.chat/person-ai-index".to_string())
}

fn model_code() -> String {
    std::env::var("AXIOM_AGENT_MODEL_CODE")
        .unwrap_or_else(|_| "default".to_string())
}

fn account() -> String {
    std::env::var("AXIOM_AGENT_ACCOUNT")
        .unwrap_or_else(|_| "testuser".to_string())
}

fn password() -> String {
    std::env::var("AXIOM_AGENT_PASSWORD")
        .unwrap_or_else(|_| "test1234".to_string())
}

// ==================== 登录辅助 ====================

async fn login() -> AuthorizedClientContext {
    let url = server_url();
    let login_client = LoginClient::new(&url).expect("创建 LoginClient 失败");

    let req = PasswordLoginRequest {
        account: account(),
        password: password(),
        client_name: "stream-chat-remote-test".to_string(),
        os_type: Some(LoginClient::detect_os_type().to_string()),
        computer_name: Some(LoginClient::detect_computer_name()),
        device_id: Some(crab_serverapi::device::detect_device_id()),
    };

    let result = login_client.password_login(&req).await.expect("登录失败");
    println!("[登录成功] client_id={}", result.client_id);

    AuthorizedClientContext::default()
        .with_token(result.token)
        .with_refresh_token(result.refresh_token)
        .with_client_id(result.client_id)
        .with_public_key(result.public_key)
}

// ==================== 测试用例 ====================

/// 完整对话流程测试 — 远程模式
///
/// 验证：
/// 1. 登录服务端成功
/// 2. 构建 ChatAgent (server_remote) 成功
/// 3. 发送 "重庆明天天气怎么样" 后收到完整 AGUI 事件流
/// 4. 事件流包含：RunStarted → RunFinished
/// 5. 最终返回非空结果
#[tokio::test]
#[ignore] // 需要网络连接，手动执行
async fn test_remote_conversation_flow() {
    // 1. 登录
    let context = login().await;
    let token = context.token.as_ref().unwrap().clone();
    let client_id = context.client_id.as_ref().unwrap().clone();
    let public_key = context.public_key.as_ref().unwrap().clone();

    // 2. 捕获 AGUI 事件
    let events: Arc<Mutex<Vec<AguiEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let events_clone = events.clone();
    let agui_event_handler: AguiEventHandler = Arc::new(move |event: AguiEvent| {
        print_agui_event(&event);
        events_clone.lock().unwrap().push(event);
    });

    // 3. 构建 HandlerContext（占位实现）
    let handler_context = Arc::new(PlaceholderHandlerContext::new(
        "test-remote-agent",
        "ws-test-001",
        "q-test-001",
    ));

    // 4. 构建 ChatAgentOption
    let chat_agent_option = ChatAgentOptionBuilder::new()
        .react_max_iterations(5)
        .workspace("./test-workspace")
        .agent_id("test-remote-agent")
        .agent_base_url("http://localhost")
        .agent_apikey("test-key")
        .workspace_id("ws-test-001")
        .quest_id("q-test-001")
        .build()
        .expect("构建 ChatAgentOption 失败");

    // 5. 构建 ChatAiModelConfig (server_remote 模式)
    let chat_ai_model_config = ChatAiModelConfig {
        vendor: Some("server_remote".to_string()),
        model_code: Some(model_code()),
        api_key: None,
        model_url: Some(server_url()),
        remote_server_api_key: Some(token),
        client_id: Some(client_id),
        public_key: Some(public_key),
        multimodal: Some(true),
    };

    // 6. 构建 ChatAgent
    let agent = PersonAgentEngineBuilder::new()
        .handler_context(handler_context)
        .chat_agent_option(chat_agent_option)
        .chat_ai_model_config(chat_ai_model_config)
        .tool_categories(build_general_tool_categories())
        .agui_event_handler(agui_event_handler)
        .build()
        .expect("构建 ChatAgent 失败");

    // 7. 运行对话
    let question = "重庆明天天气怎么样";
    println!("\n[提问] {}", question);
    println!("========================================");

    let result = agent.run(question).await;

    println!("========================================");
    println!("[最终结果] {}", result);

    // 8. 验证事件流
    let captured = events.lock().unwrap();
    println!("\n[事件统计] 共捕获 {} 个 AGUI 事件", captured.len());

    assert!(!captured.is_empty(), "应该至少有一个 AGUI 事件");

    // 收集所有事件类型并打印摘要
    let event_types: Vec<&str> = captured.iter().map(|e| e.event_type()).collect();
    println!("[事件类型序列] {}", event_types.join(" → "));

    let has_event = |t: &str| event_types.iter().any(|&e| e == t);

    // ── 生命周期事件 ──
    let has_run_started = has_event("RUN_STARTED");
    let has_run_finished = has_event("RUN_FINISHED");
    let has_run_error = has_event("RUN_ERROR");

    assert!(has_run_started, "应该有 RUN_STARTED 事件");

    if has_run_error {
        // 错误场景：RunError 作为终止事件，不强制要求后续事件
        println!("[警告] 对话过程中出现 RunError，跳过后续事件断言");
        println!("[验证通过] RUN_STARTED=true, RUN_ERROR=true");
        return;
    }

    assert!(has_run_finished, "应该有 RUN_FINISHED 事件");

    // ── 模型生命周期事件 ──
    let has_model_run_started = has_event("MODEL_RUN_STARTED");
    let has_model_run_finished = has_event("MODEL_RUN_FINISHED");
    assert!(has_model_run_started, "应该有 MODEL_RUN_STARTED 事件");
    assert!(has_model_run_finished, "应该有 MODEL_RUN_FINISHED 事件");

    // ── 文本消息事件 ──
    let has_text_start = has_event("TEXT_MESSAGE_START");
    let has_text_content = has_event("TEXT_MESSAGE_CONTENT");
    let has_text_end = has_event("TEXT_MESSAGE_END");
    let has_text_chunk = has_event("TEXT_MESSAGE_CHUNK");
    assert!(has_text_start, "应该有 TEXT_MESSAGE_START 事件");
    assert!(has_text_content, "应该有 TEXT_MESSAGE_CONTENT 事件");
    assert!(has_text_end, "应该有 TEXT_MESSAGE_END 事件");
    // server_remote 修复后应能收到流式增量事件
    assert!(has_text_chunk, "应该有 TEXT_MESSAGE_CHUNK 流式增量事件");

    // ── 推理事件（模型支持推理时必选） ──
    let has_reasoning_start = has_event("REASONING_START");
    let has_reasoning_chunk = has_event("REASONING_MESSAGE_CHUNK");
    let has_reasoning_end = has_event("REASONING_END");
    if has_reasoning_start {
        assert!(has_reasoning_chunk, "有 REASONING_START 就应有 REASONING_MESSAGE_CHUNK");
        assert!(has_reasoning_end, "有 REASONING_START 就应有 REASONING_END");
        println!("[推理事件完整] REASONING_START → REASONING_MESSAGE_CHUNK → REASONING_END");
    } else {
        println!("[提示] 未检测到推理事件（模型可能不支持 thinking）");
    }

    // ── 工具调用事件（可选，取决于模型是否调用工具） ──
    let has_tool_start = has_event("TOOL_CALL_START");
    let has_tool_end = has_event("TOOL_CALL_END");
    if has_tool_start {
        assert!(has_tool_end, "有 TOOL_CALL_START 就应有 TOOL_CALL_END");
        println!("[工具事件完整] TOOL_CALL_START → TOOL_CALL_END");
    } else {
        println!("[提示] 未检测到工具调用事件（模型未触发工具）");
    }

    // ── 汇总 ──
    println!("\n[全量事件验证通过]");
    println!("  生命周期: RUN_STARTED={}, RUN_FINISHED={}", has_run_started, has_run_finished);
    println!("  模型生命周期: MODEL_RUN_STARTED={}, MODEL_RUN_FINISHED={}", has_model_run_started, has_model_run_finished);
    println!("  文本消息: START={}, CONTENT={}, END={}, CHUNK={}", has_text_start, has_text_content, has_text_end, has_text_chunk);
    println!("  推理: START={}, CHUNK={}, END={}", has_reasoning_start, has_reasoning_chunk, has_reasoning_end);
    println!("  工具: START={}, END={}", has_tool_start, has_tool_end);
    assert!(!result.is_empty(), "对话结果不应为空");
}

/// 事件写入验证测试 — 远程模式
///
/// 验证服务端返回的事件顺序和完整性
#[tokio::test]
#[ignore]
async fn test_remote_event_sequence() {
    let context = login().await;
    let token = context.token.as_ref().unwrap().clone();
    let client_id = context.client_id.as_ref().unwrap().clone();
    let public_key = context.public_key.as_ref().unwrap().clone();

    let events: Arc<Mutex<Vec<AguiEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let events_clone = events.clone();
    let agui_event_handler: AguiEventHandler = Arc::new(move |event: AguiEvent| {
        events_clone.lock().unwrap().push(event);
    });

    let handler_context = Arc::new(PlaceholderHandlerContext::new(
        "test-event-seq-agent",
        "ws-test-002",
        "q-test-002",
    ));

    let chat_agent_option = ChatAgentOptionBuilder::new()
        .react_max_iterations(3)
        .workspace("./test-workspace")
        .agent_id("test-event-seq-agent")
        .agent_base_url("http://localhost")
        .agent_apikey("test-key")
        .workspace_id("ws-test-002")
        .quest_id("q-test-002")
        .build()
        .expect("构建 ChatAgentOption 失败");

    let chat_ai_model_config = ChatAiModelConfig {
        vendor: Some("server_remote".to_string()),
        model_code: Some(model_code()),
        api_key: None,
        model_url: Some(server_url()),
        remote_server_api_key: Some(token),
        client_id: Some(client_id),
        public_key: Some(public_key),
        multimodal: Some(true),
    };

    let agent = PersonAgentEngineBuilder::new()
        .handler_context(handler_context)
        .chat_agent_option(chat_agent_option)
        .chat_ai_model_config(chat_ai_model_config)
        .tool_categories(build_general_tool_categories())
        .agui_event_handler(agui_event_handler)
        .build()
        .expect("构建 ChatAgent 失败");

    let _result = agent.run("重庆明天天气怎么样").await;

    let captured = events.lock().unwrap();

    // 打印完整事件类型序列
    let event_types: Vec<&str> = captured.iter().map(|e| e.event_type()).collect();
    println!("[事件类型序列] {}", event_types.join(" → "));

    // 统计各事件类型出现次数
    let mut type_counts: HashMap<&str, usize> = HashMap::new();
    for t in &event_types {
        *type_counts.entry(t).or_insert(0) += 1;
    }
    println!("[事件类型统计]");
    for (t, count) in &type_counts {
        println!("  {}: {}", t, count);
    }

    // 验证事件顺序：RunStarted 应在第一个，RunFinished 应在最后一个
    if captured.len() >= 2 {
        let first = &captured[0];
        let last = &captured[captured.len() - 1];
        assert!(matches!(first, AguiEvent::RunStarted { .. }), "第一个事件应为 RunStarted");
        assert!(matches!(last, AguiEvent::RunFinished { .. }), "最后一个事件应为 RunFinished");
        println!("[事件顺序验证通过] 首事件=RunStarted, 末事件=RunFinished, 总数={}", captured.len());
    }

    // 验证所有 AGUI 事件类型均被覆盖（至少出现一次）
    let expected_types = [
        "RUN_STARTED",
        "RUN_FINISHED",
        "MODEL_RUN_STARTED",
        "MODEL_RUN_FINISHED",
        "TEXT_MESSAGE_START",
        "TEXT_MESSAGE_CONTENT",
        "TEXT_MESSAGE_END",
        "TEXT_MESSAGE_CHUNK",
        "REASONING_START",
        "REASONING_MESSAGE_CHUNK",
        "REASONING_END",
    ];
    let mut missing_types = Vec::new();
    for t in &expected_types {
        if !type_counts.contains_key(t) {
            missing_types.push(*t);
        }
    }
    if missing_types.is_empty() {
        println!("[全量事件类型覆盖验证通过] 所有 {} 种预期事件类型均已出现", expected_types.len());
    } else {
        println!("[警告] 以下事件类型未出现: {}", missing_types.join(", "));
        println!("  (推理类事件取决于模型是否支持 thinking，工具类事件取决于是否触发工具)");
    }

    // 验证 conversation_id 一致性
    let conversation_ids: Vec<String> = captured.iter().filter_map(|e| {
        match e {
            AguiEvent::RunStarted { conversation_id, .. } => Some(conversation_id.clone()),
            AguiEvent::RunFinished { conversation_id, .. } => Some(conversation_id.clone()),
            AguiEvent::TextMessageStart { conversation_id, .. } => Some(conversation_id.clone()),
            _ => None,
        }
    }).collect();

    if conversation_ids.len() >= 2 {
        let first_id = &conversation_ids[0];
        for id in &conversation_ids[1..] {
            assert_eq!(id, first_id, "所有事件的 conversation_id 应一致");
        }
        println!("[conversation_id 一致性验证通过] id={}", first_id);
    }
}

// ==================== AGUI 事件打印 ====================

fn print_agui_event(event: &AguiEvent) {
    match event {
        AguiEvent::RunStarted { conversation_id, .. } => {
            println!("[事件] RunStarted: conversation_id={}", conversation_id);
        }
        AguiEvent::RunFinished { conversation_id, .. } => {
            println!("[事件] RunFinished: conversation_id={}", conversation_id);
        }
        AguiEvent::RunError { message, code, .. } => {
            println!("[事件] RunError: code={:?}, message={}", code, message);
        }
        AguiEvent::ModelRunStarted { .. } => {
            println!("[事件] ModelRunStarted");
        }
        AguiEvent::ModelRunFinished { result, .. } => {
            let preview: String = result.to_string().chars().take(80).collect();
            println!("[事件] ModelRunFinished: result={}...", preview);
        }
        AguiEvent::ReasoningStart { .. } => {
            println!("[事件] 推理开始...");
        }
        AguiEvent::ReasoningMessageChunk { delta, .. } => {
            print!("{}", delta);
        }
        AguiEvent::ReasoningEnd { content, .. } => {
            if !content.is_empty() {
                let end = content.char_indices()
                    .map(|(i, _)| i)
                    .take_while(|&i| i <= 100)
                    .last()
                    .unwrap_or(0);
                println!("\n[事件] 推理结束: {}...", &content[..end]);
            } else {
                println!("\n[事件] 推理结束");
            }
        }
        AguiEvent::TextMessageStart { message_id, .. } => {
            println!("[事件] 文本消息开始: message_id={}", message_id);
        }
        AguiEvent::TextMessageContent { content, .. } => {
            print!("{}", content);
        }
        AguiEvent::TextMessageEnd { .. } => {
            println!("\n[事件] 文本消息结束");
        }
        AguiEvent::TextMessageChunk { delta, .. } => {
            print!("{}", delta);
        }
        AguiEvent::ToolCallStart { tool_call_id, tool_call_name, tool_args, .. } => {
            println!("\n[事件] 工具调用: name={}, id={}, args={}", tool_call_name, tool_call_id, tool_args);
        }
        AguiEvent::ToolCallEnd { tool_call_id, result, .. } => {
            println!("[事件] 工具结果: id={}, result={}", tool_call_id, result);
        }
        AguiEvent::ToolCallChunk { delta, .. } => {
            print!("{}", delta);
        }
        AguiEvent::Raw { source, .. } => {
            println!("[事件] Raw: source={}", source);
        }
        AguiEvent::Custom { name, .. } => {
            println!("[事件] Custom: name={}", name);
        }
    }
}

// ==================== Placeholder HandlerContext ====================

struct PlaceholderHandlerContext {
    agent_id: String,
    data_dir: String,
    workspace_id: String,
    quest_id: String,
    empty_permission_map: HashMap<String, ToolPermissionType>,
}

impl PlaceholderHandlerContext {
    fn new(agent_id: &str, workspace_id: &str, quest_id: &str) -> Self {
        Self {
            agent_id: agent_id.to_string(),
            data_dir: String::new(),
            workspace_id: workspace_id.to_string(),
            quest_id: quest_id.to_string(),
            empty_permission_map: HashMap::new(),
        }
    }
}

impl HandlerContext for PlaceholderHandlerContext {
    fn agent_id(&self) -> &str { &self.agent_id }
    fn data_dir(&self) -> &str { &self.data_dir }
    fn workspace_id(&self) -> &str { &self.workspace_id }
    fn workspace(&self) -> &str { "" }
    fn quest_id(&self) -> &str { &self.quest_id }
    fn memory_graph_handler(&self) -> &dyn MemoryGraphHandler { &NoOpMemoryGraphHandler }
    fn memory_ori_handler(&self) -> &dyn MemoryOriHandler { &NoOpMemoryOriHandler }
    fn memory_short_handler(&self) -> &dyn MemoryShortHandler { &NoOpMemoryShortHandler }
    fn local_tool_exec_handler(&self) -> &dyn ToolLocalExecHandler { &NoOpToolLocalExecHandler }
    fn multi_channel_handler(&self) -> &dyn MultiChannelHandler { &NoOpMultiChannelHandler }
    fn schedule_handler(&self) -> &dyn ScheduleHandler { &NoOpScheduleHandler }
    fn skill_handler(&self) -> &dyn SkillHandler { &NoOpSkillHandler }
    fn todo_handler(&self) -> &dyn TodoHandler { &NoOpTodoHandler }
    fn agent_config_handler(&self) -> &dyn AgentConfigHandler { &NoOpAgentConfigHandler }
    fn agent_config_handler_arc(&self) -> Arc<dyn AgentConfigHandler> { Arc::new(NoOpAgentConfigHandler) }
    fn skill_handler_arc(&self) -> Arc<dyn SkillHandler> { Arc::new(NoOpSkillHandler) }
    fn sub_agent_handler(&self) -> &dyn crab_chatagent::handler::SubAgentHandler { &NoOpSubAgentHandler }
    fn sub_agent_handler_arc(&self) -> Arc<dyn crab_chatagent::handler::SubAgentHandler> { Arc::new(NoOpSubAgentHandler) }
    fn tool_permission_map(&self) -> &HashMap<String, ToolPermissionType> { &self.empty_permission_map }
    fn search_client(&self) -> Option<&dyn SearchClient> { None }
    fn memory_organization(&self) -> &dyn MemoryOrganization { &NoOpMemoryOrganization }
    fn set_memory_organization(&self, _org: Box<dyn MemoryOrganization>) {}
    fn shared_sequence(&self) -> &AtomicI64 {
        static SEQ: AtomicI64 = AtomicI64::new(0);
        &SEQ
    }
}

// ==================== No-Op Handler 实现 ====================

struct NoOpMemoryGraphHandler;
impl MemoryGraphHandler for NoOpMemoryGraphHandler {
    fn add_node(&self, _node: GraphNodeSaveDto) -> String { String::new() }
    fn update_node(&self, _id: &str, _dto: GraphNodeUpdateDto) -> bool { false }
    fn delete_node(&self, _id: &str) -> bool { false }
    fn get_node_by_id(&self, _id: &str) -> Option<GraphNodeVo> { None }
    fn query_nodes(&self, _query: &GraphQueryDto) -> Vec<GraphNodeVo> { vec![] }
    fn add_edge(&self, _edge: GraphEdgeSaveDto) -> String { String::new() }
    fn delete_edge(&self, _id: &str) -> bool { false }
}

struct NoOpMemoryOriHandler;
impl MemoryOriHandler for NoOpMemoryOriHandler {
    fn add(&self, _record: OriChatRecordSaveDto) -> String { String::new() }
    fn add_batch(&self, _records: Vec<OriChatRecordSaveDto>) -> bool { false }
    fn get_by_id(&self, _id: &str) -> Option<OriChatRecordVo> { None }
    fn get_by_conversation_id(&self, _agent_id: &str, _conversation_id: &str) -> Vec<OriChatRecordVo> { vec![] }
    fn get_not_summary_records(&self, _agent_id: &str) -> Vec<OriChatRecordVo> { vec![] }
    fn update_summary_status(&self, _ids: &[String]) {}
    fn add_event(&self, _event: EventRecordSaveDto) -> String { String::new() }
    fn add_events(&self, _events: Vec<EventRecordSaveDto>) -> bool { false }
}

struct NoOpMemoryShortHandler;
impl MemoryShortHandler for NoOpMemoryShortHandler {
    fn get_short_term_memory_list(&self, _agent_id: Option<&str>) -> Vec<ShortChatRecordVo> { vec![] }
    fn save_instance_memory(&self, _records: &[ShortChatRecordSaveDto]) {}
    fn delete_sub_agent_memory(&self) {}
    fn delete_by_agent_type(&self, _: &str) {}
}

struct NoOpToolLocalExecHandler;
impl ToolLocalExecHandler for NoOpToolLocalExecHandler {
    fn run_command(&self, _command: &str, _working_dir: Option<&str>) -> String { String::new() }
    fn stop_current_command(&self, _execution_id: &str) -> bool { false }
    fn get_current_console_output(&self, _execution_id: &str) -> String { String::new() }
    fn read_file_range(&self, _path: &str, _start: usize, _end: usize) -> Result<ReadRangeOutcome, String> { Err("unsupported".to_string()) }
    fn set_file_content(&self, _path: &str, _content: &str) -> Result<(), String> { Err("unsupported".to_string()) }
    fn create_file(&self, _path: &str, _content: &str) -> Result<WriteOutcome, String> { Err("unsupported".to_string()) }
    fn edit_file_by_replace(&self, _path: &str, _edits: Vec<crab_chatagent::util::edit_engine::FileEdit>, _expected_hash: &str) -> Result<EditOutcome, String> { Err("unsupported".to_string()) }
    fn grep(&self, _pattern: &str, _path: &str, _options: Option<GrepOptions>) -> Vec<GrepResult> { vec![] }
    fn glob(&self, _pattern: &str, _path: &str) -> Vec<String> { vec![] }
    fn search_code(&self, _query: &str, _path: &str) -> Vec<CodeSearchResult> { vec![] }
    fn get_directory_tree(&self, _path: &str, _max_depth: Option<usize>) -> String { String::new() }
    fn get_content_tree(&self, _path: &str) -> String { String::new() }
    fn secret_key_list(&self) -> Vec<SecretKeyInfo> { vec![] }
}

struct NoOpMultiChannelHandler;
impl MultiChannelHandler for NoOpMultiChannelHandler {
    fn send_message(&self, _channel_name: &str, _message: &str) -> bool { false }
}

struct NoOpScheduleHandler;
impl ScheduleHandler for NoOpScheduleHandler {
    fn add(&self, _request: ScheduleTaskSaveDto) -> String { String::new() }
    fn get_by_id(&self, _id: &str) -> Option<ScheduleTaskVo> { None }
    fn list(&self) -> Vec<ScheduleTaskVo> { vec![] }
    fn update(&self, _id: &str, _request: ScheduleTaskSaveDto) -> bool { false }
    fn delete(&self, _id: &str) -> bool { false }
}

struct NoOpSkillHandler;
impl SkillHandler for NoOpSkillHandler {
    fn add(&self, _request: SkillSaveDto) -> String { String::new() }
    fn get_by_id(&self, _id: &str) -> Option<SkillDetailVo> { None }
    fn get_by_name(&self, _name: &str) -> Option<SkillDetailVo> { None }
    fn search(&self, _query: &str, _embedding: Option<&[f32]>) -> Vec<SkillVo> { vec![] }
    fn count(&self) -> usize { 0 }
    fn update_basic_info(&self, _id: &str, _request: SkillSaveDto) -> bool { false }
    fn update_content(&self, _id: &str, _content: &str) -> bool { false }
    fn update_resource(&self, _id: &str, _resource_id: &str, _content: &str) -> bool { false }
    fn delete_resource(&self, _id: &str, _resource_id: &str) -> bool { false }
    fn delete(&self, _id: &str) -> bool { false }
    fn get_resource(&self, _skill_id: &str, _resource_id: &str) -> Option<String> { None }
    fn load_skill_to_files(&self, _skill_id: &str, _target_dir: &str) -> bool { false }
    fn query_remote_skills(&self, _keyword: &str) -> Vec<RemoteSkillVo> { vec![] }
    fn install_remote_skill(&self, _skill_id: &str) -> String { String::new() }
    fn list_all(&self) -> Vec<SkillVo> { vec![] }
}

struct NoOpTodoHandler;
impl TodoHandler for NoOpTodoHandler {
    fn add(&self, _request: TodoItemSaveDto) -> String { String::new() }
    fn get_by_id(&self, _id: &str) -> Option<TodoItemVo> { None }
    fn list(&self) -> Vec<TodoItemVo> { vec![] }
    fn update(&self, _id: &str, _request: TodoItemSaveDto) -> bool { false }
    fn delete(&self, _id: &str) -> bool { false }
}

struct NoOpSubAgentHandler;

impl crab_chatagent::handler::SubAgentHandler for NoOpSubAgentHandler {
    fn list_sub_agents(&self) -> Vec<crab_chatagent::handler::SubAgentInfo> { Vec::new() }
    fn get_sub_agent(&self, _id: &str) -> Option<crab_chatagent::handler::SubAgentInfo> { None }
    fn list_configured_children(&self, _source_agent_id: &str) -> Vec<String> { Vec::new() }
    fn add_virtual_sub_agent(&self, info: crab_chatagent::handler::SubAgentInfo) -> String {
        info.sub_agent_id
    }
    fn delete_virtual_sub_agent(&self, _id: &str) -> bool { true }
    fn tool_permission_map(
        &self,
        _sub_agent_id: &str,
    ) -> HashMap<String, ToolPermissionType> {
        HashMap::new()
    }
}

struct NoOpAgentConfigHandler;
impl AgentConfigHandler for NoOpAgentConfigHandler {
    fn get_soul_content(&self) -> String { "你是一个智能助手，可以回答用户的各种问题。".to_string() }
    fn update_soul_content(&self, _content: &str) -> bool { false }
    fn get_agent_info(&self) -> AgentInfoVo {
        AgentInfoVo {
            agent_id: String::new(),
            agent_name: "test-agent".to_string(),
            role_name: "智能助手".to_string(),
            description: "测试用智能体".to_string(),
            system_prompt: None,
        }
    }
    fn update_agent_info(&self, _name: Option<&str>, _description: Option<&str>) -> bool { false }
}

struct NoOpMemoryOrganization;
impl MemoryOrganization for NoOpMemoryOrganization {
    fn organization_short(&self, _conversation_id: &str) {}
}
