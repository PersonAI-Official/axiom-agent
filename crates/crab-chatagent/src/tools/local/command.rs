use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde_json::Value;

use crate::handler::{CommandSafetyJudge, ToolLocalExecHandler};

use super::EXECUTOR_ID;

/// 会被拦截的文件操作命令（按命令段首个 token 匹配）
///
/// 文件创建/修改/删除/移动必须走专用文件工具（setFileContent、
/// replaceFileContent、deleteFile、deleteDirectory），以便自动备份、可恢复。
const FILE_OP_COMMANDS: &[&str] = &[
    "rm", "rmdir", "del", "erase", "rd", "mv", "move", "ren", "rename",
    "cp", "copy", "xcopy", "robocopy", "shred", "tee",
    "remove-item", "move-item", "copy-item", "set-content", "clear-content", "out-file",
];

/// 去除引号包裹的内容，避免把字符串字面量误判为重定向或命令
fn strip_quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut quote: Option<char> = None;
    for c in s.chars() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                }
                out.push(' ');
            }
            None => {
                if c == '"' || c == '\'' {
                    quote = Some(c);
                    out.push(' ');
                } else {
                    out.push(c);
                }
            }
        }
    }
    out
}

/// 检测 `>` / `>>` 重定向写文件，返回写入目标（`2>&1`、`> nul`、`/dev/null` 放行）
fn find_redirect_target(s: &str) -> Option<String> {
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '>' {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        if j < chars.len() && chars[j] == '>' {
            j += 1;
        }
        while j < chars.len() && chars[j].is_whitespace() {
            j += 1;
        }
        let start = j;
        while j < chars.len() && !matches!(chars[j], '&' | '|' | ';') && !chars[j].is_whitespace() {
            j += 1;
        }
        let target: String = chars[start..j].iter().collect();
        if !target.is_empty()
            && !target.eq_ignore_ascii_case("nul")
            && target != "/dev/null"
        {
            return Some(target);
        }
        i = j.max(i + 1);
    }
    None
}

/// 检测命令中的文件创建/修改/删除/移动操作，命中时返回原因说明
///
/// 按 `&&`、`|`、`;`、换行拆分成命令段，仅检查每段首个 token，
/// 因此 `docker rm xxx`、`npm run clean` 等不会误伤；`git` 命令整体放行（版本库可恢复）。
fn detect_file_operation(command: &str) -> Option<String> {
    let stripped = strip_quoted(command);
    if let Some(target) = find_redirect_target(&stripped) {
        return Some(format!("重定向写入文件 (> {})", target));
    }
    for seg in stripped.split(['&', '|', ';', '\n']) {
        let seg = seg.trim();
        let first = match seg.split_whitespace().next() {
            Some(t) => t,
            None => continue,
        };
        let name = first
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(first)
            .to_ascii_lowercase();
        if name == "git" {
            continue;
        }
        if FILE_OP_COMMANDS.contains(&name.as_str()) {
            return Some(format!("文件操作命令 '{}'", name));
        }
        if name == "sed"
            && seg
                .split_whitespace()
                .skip(1)
                .any(|t| t == "-i" || (t.starts_with('-') && !t.starts_with("--") && t.contains('i')))
        {
            return Some("sed -i 原地修改文件".to_string());
        }
    }
    None
}

/// 执行终端命令工具
///
/// 在本地执行终端命令。
pub struct RunCommandTool {
    handler: Arc<dyn ToolLocalExecHandler>,
    safety_judge: Option<Arc<dyn CommandSafetyJudge>>,
}

impl RunCommandTool {
    pub fn new(
        handler: Arc<dyn ToolLocalExecHandler>,
        safety_judge: Option<Arc<dyn CommandSafetyJudge>>,
    ) -> Self {
        Self {
            handler,
            safety_judge,
        }
    }
}

#[async_trait::async_trait]
impl FunctionTool for RunCommandTool {
    fn name(&self) -> &str {
        "runCommand"
    }

    fn description(&self) -> &str {
        "在本地执行终端命令；需要构建、运行脚本或执行系统命令时使用。命令执行超过约10分钟会转入后台继续执行并返回执行ID，可用 getCurrentConsoleOutput 查看输出、stopCurrentCommand 停止。禁止用于文件创建/修改/删除/移动（会被拦截），文件操作请使用 setFileContent、replaceFileContent、deleteFile、deleteDirectory"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "commandContent",
                "string",
                Some(true),
                "要执行的命令内容",
            ),
            FunctionToolParam::new(
                "workingDir",
                "string",
                Some(false),
                "命令执行的工作目录（绝对路径），默认为当前工作空间",
            ),
        ]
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

        if self.is_file_operation(command).await {
            return FunctionToolResult::failure(
                "error: 已拦截（命令涉及文件创建/修改/删除/移动）。禁止使用 runCommand 执行文件操作，请改用专用文件工具（setFileContent、replaceFileContent、deleteFile、deleteDirectory），确保变更可备份恢复",
                EXECUTOR_ID,
            );
        }

        // 获取引擎注入的流式输出发射器（未注入时为 None，退化为静默执行）；
        // 长时间运行的命令放入阻塞线程池，避免占住异步 worker
        let emitter = crab_chatmodel::current_tool_output_emitter();
        let handler = self.handler.clone();
        let command = command.to_string();
        let working_dir = working_dir.map(|s| s.to_string());
        let output = tokio::task::spawn_blocking(move || {
            handler.run_command_streaming(&command, working_dir.as_deref(), emitter)
        })
        .await
        .unwrap_or_else(|e| format!("命令执行失败: {}", e));
        FunctionToolResult::success(output, EXECUTOR_ID)
    }
}

impl RunCommandTool {
    /// 判断命令是否会执行文件操作：优先由安全判定器（低档快速模型）判定，
    /// 判定器缺失或调用失败时回退到本地规则检测
    async fn is_file_operation(&self, command: &str) -> bool {
        if let Some(judge) = &self.safety_judge {
            match judge.is_file_operation(command).await {
                Ok(v) => return v,
                Err(e) => {
                    tracing::warn!(
                        "[runCommand] 命令安全判定失败，回退本地规则: {}",
                        e
                    );
                }
            }
        }
        detect_file_operation(command).is_some()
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
        "getCurrentConsoleOutput"
    }

    fn description(&self) -> &str {
        "获取指定执行ID的命令控制台输出；查看后台执行中或已完成命令的状态与输出时使用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "executorId",
            "string",
            Some(true),
            "命令执行ID（runCommand 转入后台执行时返回）",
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

        let output = self.handler.get_current_console_output(executor_id);
        FunctionToolResult::success(output, EXECUTOR_ID)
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
        "stopCurrentCommand"
    }

    fn description(&self) -> &str {
        "停止指定执行ID的后台命令；命令卡死或不再需要时调用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "executorId",
            "string",
            Some(true),
            "命令执行ID（runCommand 转入后台执行时返回）",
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
