use std::sync::Arc;
use std::time::Duration;

use crab_chatmodel::builder::ChatModelInstance;
use crab_chatmodel::{
    ChatAiModel, ChatAiModelBuilder, ChatAiModelConfig, ChatContextManager, FunctionTool,
    FunctionToolParam, FunctionToolResult, QualityType,
};
use serde_json::Value;

use crate::handler::ToolLocalExecHandler;

use super::EXECUTOR_ID;

/// 执行终端命令工具
///
/// 在本地执行终端命令。
pub struct RunCommandTool {
    handler: Arc<dyn ToolLocalExecHandler>,
    config: Option<ChatAiModelConfig>,
    exec_permission: String,
}

impl RunCommandTool {
    pub fn new(
        handler: Arc<dyn ToolLocalExecHandler>,
        config: Option<ChatAiModelConfig>,
        exec_permission: String,
    ) -> Self {
        Self {
            handler,
            config,
            exec_permission,
        }
    }
}

#[async_trait::async_trait]
impl FunctionTool for RunCommandTool {
    fn name(&self) -> &str {
        "localRunCommand"
    }

    fn description(&self) -> &str {
        "【仅本机】在本地执行终端命令（远程服务器命令用 remoteRunCommand）；需要构建、运行脚本或执行本机系统命令时使用，输出超长时仅返回尾部 6000 字符。已配置的密钥会以同名环境变量自动注入执行进程（变量名=密钥名称，cmd 用 %名称%、sh 用 $名称 引用），脚本需要密钥时直接引用环境变量，不要把密钥明文写进命令。预知执行时间很长的任务设 asyncRun=true 立即转入后台执行并返回执行ID；未设置时执行超过约10分钟也会自动转后台。命令转入后台后：用 localWaitCommand 阻塞等待执行完成，localGetConsoleOutput 仅用于查看一次当前输出快照，localStopCommand 停止"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "commandContent",
                "string",
                Some(true),
                "要执行的命令内容；密钥通过同名环境变量引用，不要写密钥明文",
            ),
            FunctionToolParam::new(
                "scriptDesc",
                "string",
                Some(true),
                "脚本说明：用一两句话向用户通俗说明这段脚本要做什么、为什么需要执行，会展示在执行卡片上",
            ),
            FunctionToolParam::new(
                "workingDir",
                "string",
                Some(false),
                "命令执行的工作目录（绝对路径），默认为当前工作空间",
            ),
            FunctionToolParam::new(
                "asyncRun",
                "boolean",
                Some(false),
                "是否异步执行：true 时命令立即转入后台并返回执行ID（适用于预知执行时间很长的任务），之后用 localWaitCommand 阻塞等待执行完成、localGetConsoleOutput 查看一次输出快照、localStopCommand 停止；默认 false，前台等待执行完成",
            ),
        ]
    }

    async fn enrich_start_args(&self, arguments: &Value) -> Option<Value> {
        // 执行前用 low 档模型评估脚本风险等级，随 TOOL_CALL_START 的 tool_args
        // 一并推送给前端执行卡片；评估不可用或失败时不阻塞命令执行
        let command = arguments["commandContent"].as_str()?;
        let level = assess_script_risk(&self.config, command).await?;
        Some(serde_json::json!({
            "riskLevel": level,
            "riskLevelDesc": risk_level_desc(level),
        }))
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let command = match arguments["commandContent"].as_str() {
            Some(s) => s,
            None => {
                return FunctionToolResult::failure(
                    "Missing required parameter: commandContent",
                    EXECUTOR_ID,
                )
            }
        };

        let working_dir = arguments
            .get("workingDir")
            .and_then(|v| v.as_str())
            .map(|s| s.trim())
            .filter(|s| !s.is_empty());

        let async_run = arguments
            .get("asyncRun")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        // 获取引擎注入的流式输出发射器（未注入时为 None，退化为静默执行）；
        // 长时间运行的命令放入阻塞线程池，避免占住异步 worker
        let emitter = crab_chatmodel::current_tool_output_emitter();

        // 风险等级优先取 enrich_start_args 注入的评估结果；
        // 缺失时（如挂起确认恢复路径未经过开始事件钩子）现场评估兜底
        let risk_level = match arguments["riskLevel"].as_str() {
            Some(level) => parse_risk_level(level),
            None => assess_script_risk(&self.config, command).await,
        };

        let record = crate::handler::ScriptExecRecordMeta {
            script_content: command.to_string(),
            script_desc: arguments
                .get("scriptDesc")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            risk_level: risk_level.unwrap_or("").to_string(),
            exec_permission: self.exec_permission.clone(),
        };

        let handler = self.handler.clone();
        let command = command.to_string();
        let working_dir = working_dir.map(|s| s.to_string());
        let output = tokio::task::spawn_blocking(move || {
            handler.run_command_streaming(&command, working_dir.as_deref(), emitter, async_run, Some(record))
        })
        .await
        .unwrap_or_else(|e| format!("命令执行失败: {}", e));
        FunctionToolResult::success(output, EXECUTOR_ID)
    }
}

/// 脚本风险评估提示词
const RISK_EVAL_PROMPT: &str = r#"你是脚本安全风险评估助手。评估用户给出的脚本/命令的风险等级，只输出等级编码一个词，不要输出任何其他内容。

等级定义：
- critical（非常危险）：不可逆破坏性操作，如 rm -rf 关键路径、mkfs、dd 写设备、fork 炸弹、关机等
- high（高）：重要变更，如删除/清理数据、重启或停止服务、修改系统配置、批量操作
- medium（中）：有限变更，如写应用层文件、重载配置、安装/更新包、创建清理临时文件
- low（低）：可回滚的轻微变更，如创建普通文件、启动服务、读取并写日志
- safe（无风险）：纯只读操作，如查询、诊断、状态采集

只输出 critical / high / medium / low / safe 之一。待评估的脚本如下：
"#;

/// 风险评估会话 ID
const RISK_EVAL_CONVERSATION_ID: &str = "script-risk-eval";

/// 风险评估超时时间
const RISK_EVAL_TIMEOUT: Duration = Duration::from_secs(30);

/// 风险等级编码（critical / high / medium / low / safe）
const RISK_LEVELS: [&str; 5] = ["critical", "high", "medium", "low", "safe"];

/// 用 low 档模型评估脚本风险等级，配置不可用或评估失败时返回 None
async fn assess_script_risk(
    config: &Option<ChatAiModelConfig>,
    command: &str,
) -> Option<&'static str> {
    let config = config.as_ref()?;

    let mut ctx = ChatContextManager::new();
    ctx.add_user_message(&format!("{}{}", RISK_EVAL_PROMPT, command));

    let mut builder = ChatAiModelBuilder::new()
        .vendor(config.vendor.clone().unwrap_or_else(|| "openai".to_string()))
        .model_code(config.model_code.clone().unwrap_or_default())
        .context_manager(ctx)
        .quality(QualityType::Low);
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
    let instance = builder.build().ok()?;

    let answer = tokio::time::timeout(RISK_EVAL_TIMEOUT, ask_risk_model(&instance))
        .await
        .ok()?
        .ok()?;

    parse_risk_level(&answer)
}

/// 向 low 档模型实例发送风险评估请求，返回回答文本
async fn ask_risk_model(instance: &ChatModelInstance) -> Result<String, String> {
    let answer = match instance {
        ChatModelInstance::OpenAi(m) => m.send_to_ai(RISK_EVAL_CONVERSATION_ID).await,
        ChatModelInstance::DeepSeek(m) => m.send_to_ai(RISK_EVAL_CONVERSATION_ID).await,
        ChatModelInstance::Doubao(m) => m.send_to_ai(RISK_EVAL_CONVERSATION_ID).await,
        ChatModelInstance::GLM(m) => m.send_to_ai(RISK_EVAL_CONVERSATION_ID).await,
        ChatModelInstance::Kimi(m) => m.send_to_ai(RISK_EVAL_CONVERSATION_ID).await,
        ChatModelInstance::MiniMax(m) => m.send_to_ai(RISK_EVAL_CONVERSATION_ID).await,
        ChatModelInstance::Qwen(m) => m.send_to_ai(RISK_EVAL_CONVERSATION_ID).await,
        ChatModelInstance::OpenRouter(m) => m.send_to_ai(RISK_EVAL_CONVERSATION_ID).await,
        ChatModelInstance::ServerRemote(m) => m.send_to_ai(RISK_EVAL_CONVERSATION_ID).await,
    }
    .map_err(|e| format!("调用风险评估模型失败: {}", e))?;
    Ok(answer.text_content().trim().to_string())
}

/// 从模型回答中解析风险等级编码
fn parse_risk_level(text: &str) -> Option<&'static str> {
    let text = text.to_lowercase();
    RISK_LEVELS
        .iter()
        .find(|level| text.contains(*level))
        .copied()
}

/// 风险等级对应的中文描述，与评估提示词中的等级定义保持一致
fn risk_level_desc(level: &str) -> &'static str {
    match level {
        "critical" => "非常危险：不可逆破坏性操作，可能造成数据丢失或系统损坏",
        "high" => "高风险：重要变更，可能删除数据、停止服务或修改系统配置",
        "medium" => "中风险：有限变更，如写应用文件、重载配置、安装或更新包",
        "low" => "低风险：可回滚的轻微变更，如创建普通文件、启动服务",
        _ => "无风险：只读操作，如查询、诊断、状态采集",
    }
}

/// 获取控制台输出工具
///
/// 获取指定执行器的控制台输出。
pub struct GetCurrentConsoleOutputTool {
    handler: Arc<dyn ToolLocalExecHandler>,
}

impl GetCurrentConsoleOutputTool {
    pub fn new(handler: Arc<dyn ToolLocalExecHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for GetCurrentConsoleOutputTool {
    fn name(&self) -> &str {
        "localGetConsoleOutput"
    }

    fn description(&self) -> &str {
        "获取指定执行ID的命令控制台输出快照；仅需查看一次后台命令当前状态与输出时使用。等待后台命令执行完成必须使用 localWaitCommand 阻塞等待，禁止反复调用本工具轮询"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "executorId",
            "string",
            Some(true),
            "必须原样使用 localRunCommand 转入后台执行时返回的执行ID，不得猜测或使用命令内容、输出中的其他字符串",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let executor_id = match arguments["executorId"].as_str() {
            Some(s) if !s.trim().is_empty() => s,
            _ => {
                return FunctionToolResult::failure(
                    "Missing required parameter: executorId",
                    EXECUTOR_ID,
                )
            }
        };

        match self.handler.get_current_console_output(executor_id) {
            Ok(output) => FunctionToolResult::success(output, EXECUTOR_ID),
            Err(error) => FunctionToolResult::failure(error, EXECUTOR_ID),
        }
    }
}

/// 等待后台命令执行完成工具
///
/// 阻塞等待指定执行器的后台命令结束，避免智能体反复轮询 localGetConsoleOutput。
pub struct WaitCurrentCommandTool {
    handler: Arc<dyn ToolLocalExecHandler>,
}

impl WaitCurrentCommandTool {
    pub fn new(handler: Arc<dyn ToolLocalExecHandler>) -> Self {
        Self { handler }
    }
}

/// 单次等待上限（秒），必须低于 ReAct 引擎的工具执行取消超时（10 分钟）
const WAIT_TIMEOUT_MAX_SECS: u64 = 540;

/// 单次默认等待时长（秒）
const WAIT_TIMEOUT_DEFAULT_SECS: u64 = 120;

#[async_trait::async_trait]
impl FunctionTool for WaitCurrentCommandTool {
    fn name(&self) -> &str {
        "localWaitCommand"
    }

    fn description(&self) -> &str {
        "阻塞等待指定执行ID的后台命令执行完成，返回最终状态与输出；等待后台命令结束时必须使用本工具，不要反复调用 localGetConsoleOutput 轮询。到达等待上限仍未完成时返回当前输出快照，可再次调用本工具继续等待"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "executorId",
                "string",
                Some(true),
                "必须原样使用 localRunCommand 转入后台执行时返回的执行ID，不得猜测或使用命令内容、输出中的其他字符串",
            ),
            FunctionToolParam::new(
                "timeoutSeconds",
                "number",
                Some(false),
                "本次等待上限（秒），默认 120，最大 540；超时仍未完成时返回当前输出快照，可再次调用继续等待",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let executor_id = match arguments["executorId"].as_str() {
            Some(s) if !s.trim().is_empty() => s.to_string(),
            _ => {
                return FunctionToolResult::failure(
                    "Missing required parameter: executorId",
                    EXECUTOR_ID,
                )
            }
        };

        let timeout_secs = arguments
            .get("timeoutSeconds")
            .and_then(|v| v.as_u64())
            .unwrap_or(WAIT_TIMEOUT_DEFAULT_SECS)
            .clamp(1, WAIT_TIMEOUT_MAX_SECS);

        let handler = self.handler.clone();
        let output = tokio::task::spawn_blocking(move || {
            handler.wait_current_command(&executor_id, timeout_secs)
        })
        .await
        .unwrap_or_else(|e| Err(format!("等待命令执行失败: {}", e)));
        match output {
            Ok(output) => FunctionToolResult::success(output, EXECUTOR_ID),
            Err(error) => FunctionToolResult::failure(error, EXECUTOR_ID),
        }
    }
}

/// 停止当前命令工具
///
/// 通过 executorId 停止正在运行的命令。
pub struct StopCurrentCommandTool {
    handler: Arc<dyn ToolLocalExecHandler>,
}

impl StopCurrentCommandTool {
    pub fn new(handler: Arc<dyn ToolLocalExecHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for StopCurrentCommandTool {
    fn name(&self) -> &str {
        "localStopCommand"
    }

    fn description(&self) -> &str {
        "停止指定执行ID的后台命令；命令卡死或不再需要时调用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "executorId",
            "string",
            Some(true),
            "命令执行ID（localRunCommand 转入后台执行时返回）",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let executor_id = match arguments["executorId"].as_str() {
            Some(s) if !s.trim().is_empty() => s,
            _ => {
                return FunctionToolResult::failure(
                    "Missing required parameter: executorId",
                    EXECUTOR_ID,
                )
            }
        };

        let success = self.handler.stop_current_command(executor_id);
        if success {
            FunctionToolResult::success("Command stopped successfully", EXECUTOR_ID)
        } else {
            FunctionToolResult::failure("Failed to stop command (execution ID not found or command already finished)", EXECUTOR_ID)
        }
    }
}
