//! ChatAiModel 远程服务模式 (ServerRemote) 使用示例。
//!
//! 对应 Java: `ChatAiModelSample.java` (远程模式版本)。
//!
//! 通过 crab-serverapi 的 ChatCompletionsClient 调用远程网关。
//!
//! 演示流程：
//! 1. 通过用户名密码登录获取 token
//! 2. 构建 ServerRemoteChat 对话模型
//! 3. 注册四则运算工具
//! 4. 发送问题，触发工具调用并获取最终答案
//!
//! 运行前请设置以下环境变量（可选，有默认值）：
//! - CRAB_SAMPLE_SERVER_URL  - 网关服务基础地址
//! - CRAB_SAMPLE_MODEL_CODE  - 模型编码
//! - CRAB_SAMPLE_QUESTION    - 测试问题

use std::sync::Arc;

use crab_chatmodel::{
    ChatAiModel, ChatContextManager, FunctionTool, FunctionToolParam, FunctionToolResult,
};
use crab_chatmodel::server_remote::ServerRemoteChat;
use crab_serverapi::auth::{LoginClient, PasswordLoginRequest};
use crab_serverapi::base::AuthorizedClientContext;

/// 系统提示词
const SYSTEM_PROMPT: &str = "\
你是一个严谨的计算助手。
用户的问题如果是单个加减乘除计算，你必须只调用一次最合适的工具，不能心算。
已经拿到工具执行结果后，请直接给出中文最终答案，不要再次调用工具。";

/// 运行配置 (通过环境变量提供)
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
        client_name: "crab-chatmodel-sample".to_string(),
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

    println!("问题: {}", config.question);

    // 2. 构建 ServerRemoteChat 对话模型
    let context_manager = ChatContextManager::new();

    let mut model = ServerRemoteChat::new(
        Some(SYSTEM_PROMPT.to_string()),
        &config.server_url,
        &config.model_code,
        "chat-ai-model-sample",
        token,
        client_id,
        public_key,
        context_manager,
    );

    // 3. 构建并添加工具
    let tool_list = build_tool_list();
    let tool_map = build_tool_map(&tool_list);
    for tool in tool_list {
        model.add_function_tool(tool);
    }
    model
        .enable_function_call(true)
        .enable_json_return(true)
        .enable_thinking(true);

    let conversation_id = format!(
        "chat-ai-model-single-tool-sample-{}",
        uuid::Uuid::new_v4()
    );

    // 4. 运行第一轮 (获取思考并判断是否为工具调用)
    let first_round = run_round(&model, Some(&config.question), &conversation_id).await;

    println!("\n=== 第一轮思考内容 ===");
    println!("{}", default_text(&first_round.reasoning));

    // 5. 判断是否为工具调用
    if !first_round.answer.is_tool_call() {
        println!("\n=== 最终结果 ===");
        println!("{}", extract_display_text(first_round.answer.text_content()));
        return;
    }

    let tool_call = parse_single_tool_call(first_round.answer.tool_calls().unwrap());
    println!("\n=== 工具调用 ===");
    println!("toolName={}", tool_call.tool_name);
    println!("arguments={}", tool_call.arguments);

    // 6. 执行工具
    let tool_result = execute_tool(&tool_map, &tool_call).await;
    println!("\n=== 工具执行结果 ===");
    println!("{}", default_text(&tool_result.result));

    // 7. 将工具调用和结果写回上下文
    {
        let cm = model.base().context_manager.clone();
        let mut cm_write = cm.write().await;
        cm_write.add_assistant_tool_call_message(
            first_round.answer.text_content(),
            first_round.answer.tool_calls().unwrap().to_vec(),
            first_round.answer.reasoning_content(),
        );
        cm_write.add_tool_result_message(
            &tool_call.tool_call_id,
            &tool_result.result,
            Some(&tool_call.tool_name),
        );
    }

    // 8. 运行第二轮 (获取最终答案)
    let second_round = run_round(&model, None, &conversation_id).await;

    println!("\n=== 第二轮思考内容 ===");
    println!("{}", default_text(&second_round.reasoning));
    println!("\n=== 最终结果 ===");
    println!("{}", extract_display_text(second_round.answer.text_content()));
}

/// 运行单个对话轮次
async fn run_round(
    model: &ServerRemoteChat,
    question: Option<&str>,
    conversation_id: &str,
) -> RoundResult {
    // 添加用户消息
    if let Some(q) = question {
        let cm = model.base().context_manager.clone();
        cm.write().await.add_user_message(q);
    }

    // 直接运行模型
    let answer = model
        .send_to_ai_stream(conversation_id)
        .await
        .expect("模型请求失败");

    RoundResult {
        reasoning: answer.reasoning_content().unwrap_or("").to_string(),
        answer,
    }
}

/// 单轮结果
struct RoundResult {
    answer: crab_chatmodel::AiAnswer,
    reasoning: String,
}

/// 工具调用信息
struct ToolInvocation {
    tool_call_id: String,
    tool_name: String,
    arguments: serde_json::Value,
}

/// 构建工具列表
fn build_tool_list() -> Vec<Arc<dyn FunctionTool>> {
    vec![
        Arc::new(ArithmeticTool::new(
            "add_numbers",
            "计算两个数字的和",
            ArithmeticOp::Add,
        )),
        Arc::new(ArithmeticTool::new(
            "subtract_numbers",
            "计算两个数字的差",
            ArithmeticOp::Subtract,
        )),
        Arc::new(ArithmeticTool::new(
            "multiply_numbers",
            "计算两个数字的积",
            ArithmeticOp::Multiply,
        )),
        Arc::new(ArithmeticTool::new(
            "divide_numbers",
            "计算两个数字相除的结果",
            ArithmeticOp::Divide,
        )),
    ]
}

/// 构建工具映射
fn build_tool_map(
    tools: &[Arc<dyn FunctionTool>],
) -> std::collections::HashMap<String, Arc<dyn FunctionTool>> {
    tools
        .iter()
        .map(|t| (t.name().to_string(), t.clone()))
        .collect()
}

/// 解析单个工具调用
fn parse_single_tool_call(tool_calls: &[crab_chatmodel::ToolCall]) -> ToolInvocation {
    if tool_calls.is_empty() {
        panic!("模型没有返回 tool_calls");
    }
    if tool_calls.len() != 1 {
        panic!("该示例要求模型只调用一次工具，当前返回次数: {}", tool_calls.len());
    }

    let tool_call = &tool_calls[0];
    let tool_call_id = if tool_call.id.is_empty() {
        uuid::Uuid::new_v4().to_string()
    } else {
        tool_call.id.clone()
    };

    let tool_name = tool_call.function.name.clone();
    if tool_name.is_empty() {
        panic!("工具名称不能为空");
    }

    let arguments: serde_json::Value = if tool_call.function.arguments.is_empty() {
        serde_json::json!({})
    } else {
        serde_json::from_str(&tool_call.function.arguments).unwrap_or_else(|_| serde_json::json!({}))
    };

    ToolInvocation {
        tool_call_id,
        tool_name,
        arguments,
    }
}

/// 执行工具
async fn execute_tool(
    tool_map: &std::collections::HashMap<String, Arc<dyn FunctionTool>>,
    invocation: &ToolInvocation,
) -> FunctionToolResult {
    let tool = tool_map
        .get(&invocation.tool_name)
        .unwrap_or_else(|| panic!("未找到工具: {}", invocation.tool_name));

    let result = tool.execute(invocation.arguments.clone()).await;
    if !result.success {
        panic!("{}", result.result);
    }
    result
}

/// 默认文本
fn default_text(text: &str) -> String {
    if text.is_empty() {
        "(模型未返回内容)".to_string()
    } else {
        text.to_string()
    }
}

/// 提取展示文本
fn extract_display_text(raw_content: &str) -> String {
    if raw_content.trim().is_empty() {
        return "".to_string();
    }

    let json_result: serde_json::Value = match serde_json::from_str(raw_content) {
        Ok(v) => v,
        Err(_) => return raw_content.to_string(),
    };

    for key in ["finalAnswer", "answer", "result"] {
        if let Some(value) = json_result.get(key) {
            if let Some(text) = value.as_str() {
                if !text.is_empty() {
                    return text.to_string();
                }
            }
        }
    }

    raw_content.to_string()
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
