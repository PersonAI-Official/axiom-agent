//! ChatAgent 远程服务模式 (ServerRemote) 使用示例
//!
//! 演示流程：
//! 1. 通过用户名密码登录获取 token
//! 2. 构建 HandlerContext 和 ChatAgent
//! 3. 发送问题，触发 ReAct 循环
//! 4. 通过 AGUI 事件观察思考过程和工具调用
//!
//! 运行前请设置以下环境变量（可选，有默认值）：
//! - CRAB_SAMPLE_SERVER_URL  - 网关服务基础地址
//! - CRAB_SAMPLE_MODEL_CODE  - 模型编码
//! - CRAB_SAMPLE_QUESTION    - 测试问题

use std::collections::HashMap;
use std::sync::atomic::AtomicI64;
use std::sync::Arc;

use crab_chatagent::{
    AgentInfoVo, AguiEventHandler, ChatAgentOptionBuilder, HandlerContext,
    MemoryGraphHandler, MemoryOriHandler, MemoryOrganization, MemoryShortHandler,
    MultiChannelHandler, PersonAgentEngineBuilder, ScheduleHandler, SkillHandler,
    TodoHandler, ToolLocalExecHandler,
};
use crab_chatmodel::{ChatAiModelConfig, FunctionTool, FunctionToolParam, FunctionToolResult};
use crab_reactmodel::{ToolCategory, ToolDefinition, ToolPermissionType};
use crab_serverapi::auth::{LoginClient, PasswordLoginRequest};
use crab_serverapi::base::AuthorizedClientContext;

/// 系统提示词
const SYSTEM_PROMPT: &str = "\
你是一个严谨的计算助手。
用户的问题如果是单个加减乘除计算，你必须只调用一次最合适的工具，不能心算。
已经拿到工具执行结果后，请直接给出中文最终答案，不要再次调用工具。";

/// 运行配置
struct Config {
    server_url: String,
    model_code: String,
    question: String,
}

impl Config {
    fn from_env() -> Self {
        Self {
            server_url: std::env::var("CRAB_SAMPLE_SERVER_URL")
                .unwrap_or_else(|_| "https://personai.chat/person-ai-index".to_string()),
            model_code: std::env::var("CRAB_SAMPLE_MODEL_CODE")
                .unwrap_or_else(|_| "default".to_string()),
            question: std::env::var("CRAB_SAMPLE_QUESTION")
                .unwrap_or_else(|_| "计算 48 / 6，并给出最终结果。".to_string()),
        }
    }
}

/// 通过用户名密码登录，返回授权上下文
async fn login(server_url: &str) -> Result<AuthorizedClientContext, Box<dyn std::error::Error>> {
    let login_client = LoginClient::new(server_url)?;

    let req = PasswordLoginRequest {
        account: "testuser".to_string(),
        password: "test1234".to_string(),
        client_name: "crab-chatagent-sample".to_string(),
        os_type: Some(LoginClient::detect_os_type().to_string()),
        computer_name: Some(LoginClient::detect_computer_name()),
        device_id: Some(crab_serverapi::device::detect_device_id()),
    };

    let result = login_client.password_login(&req).await?;

    println!("登录成功: client_id={}", result.client_id);

    Ok(AuthorizedClientContext::default()
        .with_token(result.token)
        .with_refresh_token(result.refresh_token)
        .with_client_id(result.client_id)
        .with_public_key(result.public_key))
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt::init();

    let config = Config::from_env();

    // 1. 通过用户名密码登录获取 token
    println!("=== 登录服务端 ===");
    println!("服务地址: {}", config.server_url);
    let context = match login(&config.server_url).await {
        Ok(ctx) => ctx,
        Err(e) => {
            eprintln!("登录失败: {}", e);
            return;
        }
    };

    let token = context.token.as_ref().unwrap();
    let client_id = context.client_id.as_ref().unwrap();
    let public_key = context.public_key.as_ref().unwrap();

    // 2. 构建 HandlerContext
    let handler_context = Arc::new(PlaceholderHandlerContext::new(
        "sample-agent-001".to_string(),
        "workspace-001".to_string(),
        "quest-001".to_string(),
    ));

    // 3. 构建 ChatAgentOption
    let chat_agent_option = ChatAgentOptionBuilder::new()
        .react_max_iterations(5)
        .workspace("./workspace")
        .agent_id("sample-agent-001")
        .agent_base_url("http://localhost")
        .agent_apikey("sample-api-key")
        .workspace_id("workspace-001")
        .quest_id("quest-001")
        .build()
        .expect("构建 ChatAgentOption 失败");

    // 4. 构建 ChatAiModelConfig (server_remote 模式)
    let chat_ai_model_config = ChatAiModelConfig {
        vendor: Some("server_remote".to_string()),
        model_code: Some(config.model_code.clone()),
        api_key: None,
        model_url: Some(config.server_url.clone()),
        remote_server_api_key: Some(token.clone()),
        client_id: Some(client_id.clone()),
        public_key: Some(public_key.clone()),
        multimodal: Some(true),
    };

    // 5. 构建 AGUI 事件处理器
    let agui_event_handler: AguiEventHandler = Arc::new(|event| {
        handle_agui_event(event);
    });

    // 6. 构建工具分类
    let tool_categories = build_arithmetic_tool_categories();

    // 7. 构建 ChatAgent
    let agent = PersonAgentEngineBuilder::new()
        .handler_context(handler_context)
        .chat_agent_option(chat_agent_option)
        .chat_ai_model_config(chat_ai_model_config)
        .tool_categories(tool_categories)
        .agui_event_handler(agui_event_handler)
        .build();

    let agent = match agent {
        Ok(a) => a,
        Err(e) => {
            eprintln!("构建 ChatAgent 失败: {}", e);
            return;
        }
    };

    println!("\n=== ChatAgent 构建成功 ===");
    println!("问题: {}", config.question);
    println!();

    // 8. 运行智能体
    let result = agent.run(&config.question).await;

    println!("\n=== 最终结果 ===");
    println!("{}", result);
}

/// 处理 AGUI 事件
fn handle_agui_event(event: crab_chatagent::AguiEvent) {
    use crab_chatagent::AguiEvent;

    match event {
        AguiEvent::RunStarted { conversation_id, .. } => {
            println!("[事件] 运行开始: conversation_id={}", conversation_id);
        }
        AguiEvent::RunFinished { conversation_id, .. } => {
            println!("[事件] 运行结束: conversation_id={}", conversation_id);
        }
        AguiEvent::RunError { message, code, .. } => {
            println!("[事件] 运行错误: code={:?}, message={}", code, message);
        }
        AguiEvent::ReasoningStart { .. } => {
            println!("[事件] 推理开始...");
        }
        AguiEvent::ReasoningMessageChunk { delta, .. } => {
            print!("{}", delta);
        }
        AguiEvent::ReasoningEnd { content, .. } => {
            if !content.is_empty() {
                println!("\n[事件] 推理结束: {}", content);
            } else {
                println!("\n[事件] 推理结束");
            }
        }
        AguiEvent::TextMessageStart { .. } => {
            println!("[事件] 文本消息开始:");
        }
        AguiEvent::TextMessageContent { content, .. } => {
            print!("{}", content);
        }
        AguiEvent::TextMessageEnd { .. } => {
            println!("\n[事件] 文本消息结束");
        }
        AguiEvent::ToolCallStart { tool_call_id, tool_call_name, tool_args, .. } => {
            println!("\n[事件] 工具调用: name={}, id={}, args={}", tool_call_name, tool_call_id, tool_args);
        }
        AguiEvent::ToolCallEnd { tool_call_id, result, .. } => {
            println!("[事件] 工具结果: id={}, result={}", tool_call_id, result);
        }
        _ => {
            // 忽略其他事件
        }
    }
}

// ─── 简单的 HandlerContext 实现（占位，不运行） ─────────────────────────────────────

/// 占位的 HandlerContext 实现
struct PlaceholderHandlerContext {
    agent_id: String,
    data_dir: String,
    workspace_id: String,
    quest_id: String,
    empty_permission_map: HashMap<String, ToolPermissionType>,
}

impl PlaceholderHandlerContext {
    fn new(agent_id: String, workspace_id: String, quest_id: String) -> Self {
        Self {
            agent_id,
            data_dir: String::new(),
            workspace_id,
            quest_id,
            empty_permission_map: HashMap::new(),
        }
    }
}

impl HandlerContext for PlaceholderHandlerContext {
    fn agent_id(&self) -> &str {
        &self.agent_id
    }

    fn data_dir(&self) -> &str {
        &self.data_dir
    }

    fn workspace_id(&self) -> &str {
        &self.workspace_id
    }


    fn workspace(&self) -> &str {
        ""
    }

    fn quest_id(&self) -> &str {
        &self.quest_id
    }

    fn memory_graph_handler(&self) -> &dyn MemoryGraphHandler {
        &NoOpMemoryGraphHandler
    }

    fn memory_ori_handler(&self) -> &dyn MemoryOriHandler {
        &NoOpMemoryOriHandler
    }

    fn memory_short_handler(&self) -> &dyn MemoryShortHandler {
        &NoOpMemoryShortHandler
    }

    fn local_tool_exec_handler(&self) -> &dyn ToolLocalExecHandler {
        &NoOpToolLocalExecHandler
    }

    fn multi_channel_handler(&self) -> &dyn MultiChannelHandler {
        &NoOpMultiChannelHandler
    }

    fn schedule_handler(&self) -> &dyn ScheduleHandler {
        &NoOpScheduleHandler
    }

    fn skill_handler(&self) -> &dyn SkillHandler {
        &NoOpSkillHandler
    }

    fn todo_handler(&self) -> &dyn TodoHandler {
        &NoOpTodoHandler
    }

    fn agent_config_handler(&self) -> &dyn crab_chatagent::handler::AgentConfigHandler {
        &NoOpAgentConfigHandler
    }

    fn agent_config_handler_arc(&self) -> Arc<dyn crab_chatagent::handler::AgentConfigHandler> {
        Arc::new(NoOpAgentConfigHandler)
    }

    fn skill_handler_arc(&self) -> Arc<dyn SkillHandler> {
        Arc::new(NoOpSkillHandler)
    }

    fn sub_agent_handler(&self) -> &dyn crab_chatagent::handler::SubAgentHandler {
        &NoOpSubAgentHandler
    }

    fn sub_agent_handler_arc(&self) -> Arc<dyn crab_chatagent::handler::SubAgentHandler> {
        Arc::new(NoOpSubAgentHandler)
    }

    fn tool_permission_map(&self) -> &HashMap<String, ToolPermissionType> {
        &self.empty_permission_map
    }

    fn search_client(&self) -> Option<&dyn crab_chatagent::handler::SearchClient> {
        None
    }

    fn memory_organization(&self) -> &dyn MemoryOrganization {
        &NoOpMemoryOrganization
    }

    fn set_memory_organization(&self, _org: Box<dyn MemoryOrganization>) {
        // 空实现
    }

    fn shared_sequence(&self) -> &AtomicI64 {
        static SEQ: AtomicI64 = AtomicI64::new(0);
        &SEQ
    }
}

// ─── 无操作的各个 Handler 实现（仅占位） ─────────────────────────────────────

struct NoOpMemoryGraphHandler;

impl MemoryGraphHandler for NoOpMemoryGraphHandler {
    fn add_node(&self, _: crab_chatagent::handler::GraphNodeSaveDto) -> String { String::new() }
    fn update_node(&self, _: &str, _: crab_chatagent::handler::GraphNodeUpdateDto) -> bool { false }
    fn delete_node(&self, _: &str) -> bool { false }
    fn get_node_by_id(&self, _: &str) -> Option<crab_chatagent::handler::GraphNodeVo> { None }
    fn query_nodes(&self, _: &crab_chatagent::handler::GraphQueryDto) -> Vec<crab_chatagent::handler::GraphNodeVo> { vec![] }
    fn add_edge(&self, _: crab_chatagent::handler::GraphEdgeSaveDto) -> String { String::new() }
    fn delete_edge(&self, _: &str) -> bool { false }
}

struct NoOpMemoryOriHandler;

impl MemoryOriHandler for NoOpMemoryOriHandler {
    fn add(&self, _: crab_chatagent::handler::OriChatRecordSaveDto) -> String { String::new() }
    fn add_batch(&self, _: Vec<crab_chatagent::handler::OriChatRecordSaveDto>) -> bool { false }
    fn get_by_id(&self, _: &str) -> Option<crab_chatagent::handler::OriChatRecordVo> { None }
    fn get_by_conversation_id(&self, _: &str, _: &str) -> Vec<crab_chatagent::handler::OriChatRecordVo> { vec![] }
    fn get_not_summary_records(&self, _: &str) -> Vec<crab_chatagent::handler::OriChatRecordVo> { vec![] }
    fn update_summary_status(&self, _: &[String]) {}
    fn add_event(&self, _: crab_chatagent::handler::EventRecordSaveDto) -> String { String::new() }
    fn add_events(&self, _: Vec<crab_chatagent::handler::EventRecordSaveDto>) -> bool { false }
}

struct NoOpMemoryShortHandler;

impl MemoryShortHandler for NoOpMemoryShortHandler {
    fn get_short_term_memory_list(&self, _: Option<&str>) -> Vec<crab_chatagent::handler::ShortChatRecordVo> { vec![] }
    fn save_instance_memory(&self, _: &[crab_chatagent::handler::ShortChatRecordSaveDto]) {}
    fn delete_sub_agent_memory(&self) {}
    fn delete_by_agent_type(&self, _: &str) {}
}

struct NoOpToolLocalExecHandler;

impl ToolLocalExecHandler for NoOpToolLocalExecHandler {
    fn run_command(&self, _: &str, _: Option<&str>) -> String { String::new() }
    fn stop_current_command(&self, _execution_id: &str) -> bool { false }
    fn get_current_console_output(&self, _execution_id: &str) -> Result<String, String> {
        Err("当前没有任何命令执行记录".to_string())
    }
    fn read_file_range(&self, _: &str, _: usize, _: usize) -> Result<crab_chatagent::handler::ReadRangeOutcome, String> { Err("unsupported".to_string()) }
    fn set_file_content(&self, _: &str, _: &str) -> Result<(), String> { Err("unsupported".to_string()) }
    fn create_file(&self, _: &str, _: &str) -> Result<crab_chatagent::handler::WriteOutcome, String> { Err("unsupported".to_string()) }
    fn edit_file_by_replace(&self, _: &str, _: Vec<crab_chatagent::util::edit_engine::FileEdit>, _: &str) -> Result<crab_chatagent::handler::EditOutcome, String> { Err("unsupported".to_string()) }
    fn grep(&self, _: &str, _: &str, _: Option<crab_chatagent::handler::GrepOptions>) -> Vec<crab_chatagent::handler::GrepResult> { vec![] }
    fn glob(&self, _: &str, _: &str) -> Vec<String> { vec![] }
    fn search_code(&self, _: &str, _: &str) -> Vec<crab_chatagent::handler::CodeSearchResult> { vec![] }
    fn get_directory_tree(&self, _: &str, _: Option<usize>) -> String { String::new() }
    fn get_content_tree(&self, _: &str) -> String { String::new() }
    fn secret_key_list(&self) -> Vec<crab_chatagent::handler::SecretKeyInfo> { vec![] }
}

struct NoOpMultiChannelHandler;

impl MultiChannelHandler for NoOpMultiChannelHandler {
    fn send_message(&self, _channel_name: &str, _message: &str) -> bool {
        false
    }
}

struct NoOpScheduleHandler;

impl ScheduleHandler for NoOpScheduleHandler {
    fn add(&self, _: crab_chatagent::handler::ScheduleTaskSaveDto) -> String { String::new() }
    fn get_by_id(&self, _: &str) -> Option<crab_chatagent::handler::ScheduleTaskVo> { None }
    fn list(&self) -> Vec<crab_chatagent::handler::ScheduleTaskVo> { vec![] }
    fn update(&self, _: &str, _: crab_chatagent::handler::ScheduleTaskSaveDto) -> bool { false }
    fn delete(&self, _: &str) -> bool { false }
}

struct NoOpSkillHandler;

impl SkillHandler for NoOpSkillHandler {
    fn add(&self, _: crab_chatagent::handler::SkillSaveDto) -> String { String::new() }
    fn get_by_id(&self, _: &str) -> Option<crab_chatagent::handler::SkillDetailVo> { None }
    fn get_by_name(&self, _: &str) -> Option<crab_chatagent::handler::SkillDetailVo> { None }
    fn search(&self, _: &str, _: Option<&[f32]>) -> Vec<crab_chatagent::handler::SkillVo> { vec![] }
    fn count(&self) -> usize { 0 }
    fn update_basic_info(&self, _: &str, _: crab_chatagent::handler::SkillSaveDto) -> bool { false }
    fn update_content(&self, _: &str, _: &str) -> bool { false }
    fn update_resource(&self, _: &str, _: &str, _: &str) -> bool { false }
    fn delete_resource(&self, _: &str, _: &str) -> bool { false }
    fn delete(&self, _: &str) -> bool { false }
    fn get_resource(&self, _: &str, _: &str) -> Option<String> { None }
    fn load_skill_to_files(&self, _: &str, _: &str) -> bool { false }
    fn list_all(&self) -> Vec<crab_chatagent::handler::SkillVo> { vec![] }
    fn query_remote_skills(&self, _: &str) -> Vec<crab_chatagent::handler::RemoteSkillVo> { vec![] }
    fn install_remote_skill(&self, _: &str) -> String { String::new() }
}

struct NoOpTodoHandler;

impl TodoHandler for NoOpTodoHandler {
    fn add(&self, _: crab_chatagent::handler::TodoItemSaveDto) -> String { String::new() }
    fn get_by_id(&self, _: &str) -> Option<crab_chatagent::handler::TodoItemVo> { None }
    fn list(&self) -> Vec<crab_chatagent::handler::TodoItemVo> { vec![] }
    fn update(&self, _: &str, _: crab_chatagent::handler::TodoItemSaveDto) -> bool { false }
    fn delete(&self, _: &str) -> bool { false }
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

impl crab_chatagent::handler::AgentConfigHandler for NoOpAgentConfigHandler {
    fn get_soul_content(&self) -> String {
        SYSTEM_PROMPT.to_string()
    }
    fn update_soul_content(&self, _: &str) -> bool { false }
    fn get_agent_info(&self) -> AgentInfoVo {
        AgentInfoVo {
            agent_id: String::new(),
            agent_name: "sample-agent".to_string(),
            role_name: "计算助手".to_string(),
            description: "一个严谨的计算助手".to_string(),
            system_prompt: Some(SYSTEM_PROMPT.to_string()),
        }
    }
    fn update_agent_info(&self, _: Option<&str>, _: Option<&str>) -> bool { false }
}

struct NoOpMemoryOrganization;

impl MemoryOrganization for NoOpMemoryOrganization {
    fn organization_short(&self, _: &str) {}
}

// ─── 四则运算工具 ─────────────────────────────────────

/// 构建四则运算工具分类
fn build_arithmetic_tool_categories() -> Vec<ToolCategory> {
    let mut category = ToolCategory::new(
        "arithmetic",
        "四则运算",
        "提供加减乘除计算工具",
    );

    category.tools.push(ToolDefinition::new(Arc::new(ArithmeticTool::new(
        "add_numbers",
        "计算两个数字的和",
        ArithmeticOp::Add,
    ))));
    category.tools.push(ToolDefinition::new(Arc::new(ArithmeticTool::new(
        "subtract_numbers",
        "计算两个数字的差",
        ArithmeticOp::Subtract,
    ))));
    category.tools.push(ToolDefinition::new(Arc::new(ArithmeticTool::new(
        "multiply_numbers",
        "计算两个数字的积",
        ArithmeticOp::Multiply,
    ))));
    category.tools.push(ToolDefinition::new(Arc::new(ArithmeticTool::new(
        "divide_numbers",
        "计算两个数字相除的结果",
        ArithmeticOp::Divide,
    ))));

    vec![category]
}

/// 四则运算类型
#[derive(Clone, Copy)]
enum ArithmeticOp {
    Add,
    Subtract,
    Multiply,
    Divide,
}

impl ArithmeticOp {
    fn symbol(&self) -> &'static str {
        match self {
            Self::Add => "+",
            Self::Subtract => "-",
            Self::Multiply => "*",
            Self::Divide => "/",
        }
    }

    fn calculate(&self, left: f64, right: f64) -> Result<f64, String> {
        match self {
            Self::Add => Ok(left + right),
            Self::Subtract => Ok(left - right),
            Self::Multiply => Ok(left * right),
            Self::Divide => {
                if right == 0.0 {
                    return Err("除数不能为 0".to_string());
                }
                Ok(left / right)
            }
        }
    }
}

/// 四则运算工具
struct ArithmeticTool {
    name: String,
    description: String,
    op: ArithmeticOp,
}

impl ArithmeticTool {
    fn new(name: impl Into<String>, description: impl Into<String>, op: ArithmeticOp) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            op,
        }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ArithmeticTool {
    fn name(&self) -> &str {
        &self.name
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("left", "number", Some(true), "左操作数"),
            FunctionToolParam::new("right", "number", Some(true), "右操作数"),
        ]
    }

    async fn execute(&self, arguments: serde_json::Value) -> FunctionToolResult {
        let left = read_number(&arguments, "left");
        let right = read_number(&arguments, "right");

        match (left, right) {
            (Ok(l), Ok(r)) => match self.op.calculate(l, r) {
                Ok(result) => FunctionToolResult::success(
                    format!(
                        "{} {} {} = {}",
                        format_number(l),
                        self.op.symbol(),
                        format_number(r),
                        format_number(result)
                    ),
                    &self.name,
                ),
                Err(e) => FunctionToolResult::failure(e, &self.name),
            },
            (Err(e), _) | (_, Err(e)) => FunctionToolResult::failure(e, &self.name),
        }
    }
}

/// 从 JSON 中读取数字
fn read_number(arguments: &serde_json::Value, key: &str) -> Result<f64, String> {
    let value = arguments
        .get(key)
        .ok_or_else(|| format!("缺少参数: {}", key))?;

    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|s| s.trim().parse().ok()))
        .ok_or_else(|| format!("参数 {} 不是合法数字: {}", key, value))
}

/// 格式化数字
fn format_number(value: f64) -> String {
    if value == value.trunc() {
        format!("{}", value as i64)
    } else {
        format!("{}", value)
    }
}
