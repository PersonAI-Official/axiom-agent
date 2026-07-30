//! ChatAiModel 直连 Function Call 单次工具调用示例。
//!
//! 对应 Java: `ChatAiModelSample.java`
//!
//! 演示流程：
//! 1. 构建 OpenAI 标准对话模型，开启 Function Call / JSON 返回 / 思考链
//! 2. 注册四则运算工具 (add / subtract / multiply / divide)
//! 3. 第一轮：发送用户问题，收集推理内容，判断是否为工具调用
//! 4. 若为工具调用：执行工具，将结果写回上下文
//! 5. 第二轮：以空问题再次请求模型，获取最终答案

use std::sync::Arc;

use crab_chatmodel::{
    AiAnswer, ChatAiModel, ChatContextManager, ChatModelEvent, EventDispatcher, FunctionTool,
    FunctionToolParam, FunctionToolResult,
};
use crab_chatmodel::openai::OpenChatAiChat;
use tokio::sync::RwLock;

/// 系统提示词
const SYSTEM_PROMPT: &str = "\
你是一个严谨的计算助手。
用户的问题如果是单个加减乘除计算，你必须只调用一次最合适的工具，不能心算。
已经拿到工具执行结果后，请直接给出中文最终答案，不要再次调用工具。";

/// 运行配置 (可通过环境变量覆盖)
struct Config {
    model_url: String,
    model_code: String,
    api_key: String,
    question: String,
}

impl Config {
    fn from_env() -> Self {
        Self {
            model_url: std::env::var("CRAB_SAMPLE_MODEL_URL")
                .unwrap_or_else(|_| "https://api.deepseek.com/chat/completions".to_string()),
            model_code: std::env::var("CRAB_SAMPLE_MODEL_CODE")
                .unwrap_or_else(|_| "deepseek-chat".to_string()),
            api_key: std::env::var("CRAB_SAMPLE_API_KEY")
                .unwrap_or_else(|_| "sk-your-api-key".to_string()),
            question: std::env::var("CRAB_SAMPLE_QUESTION")
                .unwrap_or_else(|_| "计算 48 / 6，并给出最终结果。".to_string()),
        }
    }
}

/// 单轮结果
struct RoundResult {
    answer: AiAnswer,
    reasoning: String,
}

/// 工具调用信息
struct ToolInvocation {
    tool_call_id: String,
    tool_name: String,
    arguments: serde_json::Value,
}

#[tokio::main]
async fn main() {
    let config = Config::from_env();

    println!("问题: {}", config.question);

    // 1. 构建对话模型
    let context_manager = ChatContextManager::new();
    let mut ai_model = OpenChatAiChat::new(
        Some(SYSTEM_PROMPT.to_string()),
        &config.model_url,
        &config.model_code,
        &config.api_key,
        "chat-ai-model-sample",
        context_manager,
    );
    ai_model
        .enable_function_call(true)
        .enable_json_return(true)
        .enable_thinking(true);

    // 2. 注册工具
    let tool_list = build_tool_list();
    let tool_map = build_tool_map(&tool_list);
    for tool in &tool_list {
        ai_model.add_function_tool(tool.clone());
    }

    let conversation_id = format!(
        "chat-ai-model-single-tool-sample-{}",
        uuid::Uuid::new_v4()
    );

    // 3. 第一轮
    let first_round = run_round(&mut ai_model, Some(&config.question), &conversation_id).await;
    println!("\n=== 第一轮思考内容 ===");
    println!("{}", default_text(&first_round.reasoning));

    // 4. 判断是否为工具调用
    if !first_round.answer.is_tool_call() {
        println!("\n=== 最终结果 ===");
        println!("{}", extract_display_text(first_round.answer.text_content()));
        return;
    }

    let tool_calls = first_round.answer.tool_calls().unwrap();
    let tool_invocation = parse_single_tool_call(tool_calls);
    println!("\n=== 工具调用 ===");
    println!("toolName={}", tool_invocation.tool_name);
    println!("arguments={}", tool_invocation.arguments);

    // 5. 执行工具
    let tool_result = execute_tool(&tool_map, &tool_invocation).await;
    println!("\n=== 工具执行结果 ===");
    println!("{}", default_text(&tool_result.result));

    // 6. 将工具调用和结果写回上下文
    {
        let cm = ai_model.base().context_manager.clone();
        let mut cm = cm.write().await;
        cm.add_assistant_tool_call_message(
            first_round.answer.text_content(),
            tool_calls.to_vec(),
            first_round.answer.reasoning_content(),
        );
        cm.add_tool_result_message(
            &tool_invocation.tool_call_id,
            &tool_result.result,
            Some(&tool_invocation.tool_name),
        );
    }

    // 7. 第二轮 (不添加新问题，直接以工具结果继续)
    let second_round = run_round(&mut ai_model, None, &conversation_id).await;
    println!("\n=== 第二轮思考内容 ===");
    println!("{}", default_text(&second_round.reasoning));
    println!("\n=== 最终结果 ===");
    println!("{}", extract_display_text(second_round.answer.text_content()));
}

/// 执行一轮对话
async fn run_round(
    ai_model: &mut OpenChatAiChat,
    question: Option<&str>,
    conversation_id: &str,
) -> RoundResult {
    let reasoning = Arc::new(RwLock::new(String::new()));
    let reasoning_clone = reasoning.clone();

    let mut dispatcher = EventDispatcher::new();
    dispatcher.add_listener(Arc::new(move |event: &ChatModelEvent| {
        if let ChatModelEvent::ReasoningDelta { delta, .. } = event {
            // 不能在 async 闭包中直接 await，使用 try_write
            if let Ok(mut guard) = reasoning_clone.try_write() {
                guard.push_str(delta);
            }
        }
    }));

    // 替换事件分发器
    ai_model.base_mut().event_dispatcher = dispatcher;

    if let Some(q) = question {
        let cm = ai_model.base().context_manager.clone();
        cm.write().await.add_user_message(q);
    }

    let answer = ai_model
        .send_to_ai_stream(conversation_id)
        .await
        .expect("模型请求失败");

    let reasoning_text = reasoning.read().await.clone();
    RoundResult {
        answer,
        reasoning: reasoning_text,
    }
}

// ─── 工具构建 ────────────────────────────────────────────────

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

// ─── 工具调用解析 ────────────────────────────────────────────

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

// ─── 辅助函数 ────────────────────────────────────────────────

/// 提取展示文本 (尝试从 JSON 中提取 finalAnswer / answer / result)
fn extract_display_text(raw_content: &str) -> String {
    if raw_content.trim().is_empty() {
        return String::new();
    }

    let parsed: serde_json::Value = match serde_json::from_str(raw_content) {
        Ok(v) => v,
        Err(_) => return raw_content.to_string(),
    };

    if let Some(obj) = parsed.as_object() {
        for key in ["finalAnswer", "answer", "result"] {
            if let Some(val) = obj.get(key).and_then(|v| v.as_str()) {
                if !val.is_empty() {
                    return val.to_string();
                }
            }
        }
    }

    raw_content.to_string()
}

/// 默认文本 (空则返回提示)
fn default_text(text: &str) -> String {
    if text.is_empty() {
        "(模型未返回内容)".to_string()
    } else {
        text.to_string()
    }
}

// ─── 四则运算工具 ────────────────────────────────────────────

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
                    Err("除数不能为 0".to_string())
                } else {
                    Ok(left / right)
                }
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
    fn new(name: &str, description: &str, op: ArithmeticOp) -> Self {
        Self {
            name: name.to_string(),
            description: description.to_string(),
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
            (Err(e), _) | (_, Err(e)) => {
                FunctionToolResult::failure(e, &self.name)
            }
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
        .or_else(|| {
            value
                .as_str()
                .and_then(|s| s.trim().parse::<f64>().ok())
        })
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
