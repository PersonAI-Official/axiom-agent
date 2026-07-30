//! ReAct (Reasoning + Acting) 循环示例。
//!
//! 对应 Java: `crab-ai-engine` 模块中 ReactAgent 的使用模式
//!
//! 演示流程：
//! 1. 构建 OpenAI 标准对话模型并包装为 ReactModel
//! 2. 注册四则运算工具分类
//! 3. 通过 ReactFunctionCallTextBuilder 构建 ReAct 执行器
//! 4. 注册事件监听器，监听推理增量、消息增量、工具执行等事件
//! 5. 运行完整的 ReAct 循环 (思考 -> 行动 -> 观察 -> 最终答案)

use std::sync::Arc;

use crab_chatmodel::{
    ChatAiModel, ChatContextManager, ChatModelError, EventDispatcher as ChatModelEventDispatcher,
    FunctionTool, FunctionToolParam, FunctionToolResult,
};
use crab_chatmodel::openai::OpenChatAiChat;
use crab_reactmodel::{
    InternalEvent, InternalEventDispatcher, ReactFunctionCallTextBuilder, ReactModel,
};
use tokio::sync::RwLock;

/// 系统提示词
const SYSTEM_PROMPT: &str = "\
你是一个严谨的计算助手。
用户提出计算问题时，请使用工具进行计算，不要心算。
拿到工具执行结果后，请直接给出中文最终答案。";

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

#[tokio::main]
async fn main() {
    let config = Config::from_env();

    println!("问题: {}", config.question);

    // 1. 构建对话模型
    let context_manager = ChatContextManager::new();
    let ai_model = OpenChatAiChat::new(
        Some(SYSTEM_PROMPT.to_string()),
        &config.model_url,
        &config.model_code,
        &config.api_key,
        "react-model-sample",
        context_manager,
    );

    // 2. 包装为 ReactModel
    let react_model: Arc<dyn ReactModel> = Arc::new(SimpleReactModel::new(ai_model));

    // 3. 构建工具列表
    let tools: Vec<Arc<dyn FunctionTool>> = vec![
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
    ];

    // 4. 构建事件分发器
    let mut dispatcher = InternalEventDispatcher::new();
    dispatcher.add_listener(Arc::new(|event: &InternalEvent| {
        match event {
            InternalEvent::ModelThoughtDelta { delta, .. } => {
                print!("{}", delta);
            }
            InternalEvent::ModelMessageDelta { delta, .. } => {
                print!("{}", delta);
            }
            InternalEvent::ToolStarted {
                tool_name,
                arguments,
                ..
            } => {
                println!("\n--- 工具开始: {} 参数: {} ---", tool_name, arguments);
            }
            InternalEvent::ToolCompleted {
                tool_name,
                result,
                success,
                ..
            } => {
                println!(
                    "\n--- 工具完成: {} 成功: {} 结果: {} ---",
                    tool_name, success, result
                );
            }
            InternalEvent::RunError { message, .. } => {
                eprintln!("\n[错误] {}", message);
            }
            _ => {}
        }
    }));
    let dispatcher = Arc::new(dispatcher);

    // 5. 构建 ReAct 执行器
    let react = ReactFunctionCallTextBuilder::new()
        .max_time(10)
        .system_prompt(SYSTEM_PROMPT)
        .ai_model(react_model)
        .function_tools(tools)
        .tool_category(
            "arithmeticTools",
            "算术工具",
            "四则运算工具集，包含加减乘除",
        )
        .conversation_id(format!(
            "react-model-sample-{}",
            uuid::Uuid::new_v4()
        ))
        .agent_id("react-sample-agent")
        .event_dispatcher(dispatcher)
        .build();

    let react = match react {
        Ok(r) => r,
        Err(e) => {
            eprintln!("构建 ReAct 执行器失败: {}", e);
            return;
        }
    };

    // 6. 运行 ReAct 循环
    println!("\n=== 开始 ReAct 循环 ===\n");
    let result = react.run_react(&config.question, Vec::new()).await;

    match result {
        Ok(ai_result) => {
            println!("\n\n=== ReAct 循环结束 ===");
            println!("最终内容: {}", ai_result.content);

            if let Some(ref thought) = ai_result.thought_content {
                if !thought.is_empty() {
                    println!("\n=== 推理内容 ===");
                    println!("{}", thought);
                }
            }

            if let Some(input) = ai_result.input_token {
                println!("\n输入 token: {}", input);
            }
            if let Some(output) = ai_result.output_token {
                println!("输出 token: {}", output);
            }

            if ai_result.stopped_by_user {
                println!("\n(已被用户停止)");
            }
        }
        Err(e) => {
            eprintln!("ReAct 执行失败: {}", e);
        }
    }
}

// ─── SimpleReactModel: OpenChatAiChat -> ReactModel 适配器 ─────

/// 简单的 ReactModel 适配器
///
/// 使用 `tokio::sync::RwLock` 提供内部可变性，
/// 对应 Java 中 `ReactModelAdapter` 的简化版本。
struct SimpleReactModel {
    inner: RwLock<OpenChatAiChat>,
}

impl SimpleReactModel {
    fn new(model: OpenChatAiChat) -> Self {
        Self {
            inner: RwLock::new(model),
        }
    }
}

#[async_trait::async_trait]
impl ReactModel for SimpleReactModel {
    fn set_system(&self, system: String) {
        self.inner
            .try_write()
            .expect("模型锁被占用")
            .base_mut()
            .system = Some(system);
    }

    fn set_event_dispatcher(&self, dispatcher: ChatModelEventDispatcher) {
        self.inner
            .try_write()
            .expect("模型锁被占用")
            .base_mut()
            .event_dispatcher = dispatcher;
    }

    fn set_enable_function_call(&self, enable: bool) {
        self.inner
            .try_write()
            .expect("模型锁被占用")
            .base_mut()
            .enable_function_call = enable;
    }

    fn set_enable_thinking(&self, enable: bool) {
        self.inner
            .try_write()
            .expect("模型锁被占用")
            .base_mut()
            .enable_thinking = enable;
    }

    fn set_enable_json_return(&self, enable: bool) {
        self.inner
            .try_write()
            .expect("模型锁被占用")
            .base_mut()
            .enable_json_return = enable;
    }

    fn set_function_tools(&self, tools: Vec<Arc<dyn FunctionTool>>) {
        self.inner
            .try_write()
            .expect("模型锁被占用")
            .base_mut()
            .function_tools = tools;
    }

    fn get_tmp_function_tools(&self) -> Vec<Arc<dyn FunctionTool>> {
        self.inner
            .try_read()
            .expect("模型锁被占用")
            .base()
            .tmp_function_tools
            .clone()
    }

    fn set_tmp_function_tools(&self, tools: Vec<Arc<dyn FunctionTool>>) {
        self.inner
            .try_write()
            .expect("模型锁被占用")
            .base_mut()
            .tmp_function_tools = tools;
    }

    fn tmp_tools_merge_lock(&self) -> Arc<tokio::sync::Mutex<()>> {
        self.inner
            .try_read()
            .expect("模型锁被占用")
            .base()
            .tmp_tools_merge_lock
            .clone()
    }

    fn context_manager(&self) -> Arc<RwLock<ChatContextManager>> {
        self.inner
            .try_read()
            .expect("模型锁被占用")
            .base()
            .context_manager
            .clone()
    }

    async fn send_to_ai_stream(
        &self,
        conversation_id: &str,
    ) -> Result<crab_chatmodel::AiAnswer, ChatModelError> {
        let guard = self.inner.read().await;
        guard.send_to_ai_stream(conversation_id).await
    }

    fn get_request_body(&self) -> String {
        String::new()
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
                    self.name.clone(),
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
