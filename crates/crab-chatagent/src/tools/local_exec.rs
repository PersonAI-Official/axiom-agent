//! 本地执行工具模块
//!
//! 镜像 [`crate::tools::ops_exec`] 的远程执行工具，在本机执行 shell 命令。
//! 风险判定（五级）、人工确认流、审计落库与 AGUI 事件推送全部在
//! src-tauri 侧 handler 实现内部完成，本模块只做参数校验与透传。

use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde::Serialize;
use serde_json::Value;

use crate::handler::{LocalExecHandler, LocalExecRequestDto};
use crate::tools::{require_str, ToolBuildContext};

/// 执行器标识
const EXECUTOR_ID: &str = "localExec";

fn to_json_text<T: Serialize>(v: &T) -> String {
    serde_json::to_string_pretty(v).unwrap_or_else(|e| format!("序列化失败: {}", e))
}

// ─── localExecCommand ────────────────────────────────────────

/// 在本机执行 shell 命令工具
pub struct LocalExecCommandTool {
    handler: Arc<dyn LocalExecHandler>,
}

impl LocalExecCommandTool {
    pub fn new(handler: Arc<dyn LocalExecHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for LocalExecCommandTool {
    fn name(&self) -> &str {
        "localExecCommand"
    }

    fn description(&self) -> &str {
        "在本机执行 shell 命令（用于本地打包、构建、文件操作等）。每条命令执行前必经 low 档模型生成命令解释与五级危险等级并展示在命令审查卡：非常危险直接拦截；其余所有等级（含无风险）一律经用户人工确认后才执行，等级与解释仅供确认决策参考。设置 asyncMode=true 时立即返回 executorId 不等待完成；同步执行时每 3s 推送进度输出到页面，执行超过约 2 分钟转入后台并返回 executorId。可指定 workingDir 切换工作目录"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "command",
                "string",
                Some(true),
                "要执行的命令，禁止拼接未校验的用户输入",
            ),
            FunctionToolParam::new(
                "intent",
                "string",
                Some(true),
                "命令意图说明，写入审计与确认卡片",
            ),
            FunctionToolParam::new(
                "workingDir",
                "string",
                Some(false),
                "工作目录绝对路径（可选），缺省使用进程当前目录",
            ),
            FunctionToolParam::new(
                "timeoutSec",
                "integer",
                Some(false),
                "超时秒数，默认 120",
            ),
            FunctionToolParam::new(
                "asyncMode",
                "boolean",
                Some(false),
                "是否异步执行（true 时立即返回 executorId，通过 getLocalExecOutput 查询进度；默认 false 同步等待完成）",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let command = match require_str(&arguments, "command", EXECUTOR_ID) {
            Ok(s) => s.to_string(),
            Err(e) => return e,
        };
        let intent = match require_str(&arguments, "intent", EXECUTOR_ID) {
            Ok(s) => s.to_string(),
            Err(e) => return e,
        };
        let working_dir = arguments["workingDir"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.to_string());
        let timeout_sec = arguments["timeoutSec"].as_u64();
        let async_mode = arguments["asyncMode"].as_bool();

        let request = LocalExecRequestDto {
            command,
            intent,
            working_dir,
            timeout_sec,
            async_mode,
        };
        match self.handler.exec_local_command(request) {
            Ok(accepted) => FunctionToolResult::success(to_json_text(&accepted), EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── getLocalExecOutput ──────────────────────────────────────

/// 获取本地命令执行输出工具
pub struct GetLocalExecOutputTool {
    handler: Arc<dyn LocalExecHandler>,
}

impl GetLocalExecOutputTool {
    pub fn new(handler: Arc<dyn LocalExecHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for GetLocalExecOutputTool {
    fn name(&self) -> &str {
        "getLocalExecOutput"
    }

    fn description(&self) -> &str {
        "获取本地后台执行中/已完成命令的输出"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "executorId",
            "string",
            Some(true),
            "执行 ID",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let executor_id = match require_str(&arguments, "executorId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };

        match self.handler.get_local_exec_output(executor_id) {
            Ok(output) => FunctionToolResult::success(to_json_text(&output), EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── stopLocalExec ───────────────────────────────────────────

/// 停止本地后台执行命令工具
pub struct StopLocalExecTool {
    handler: Arc<dyn LocalExecHandler>,
}

impl StopLocalExecTool {
    pub fn new(handler: Arc<dyn LocalExecHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for StopLocalExecTool {
    fn name(&self) -> &str {
        "stopLocalExec"
    }

    fn description(&self) -> &str {
        "停止指定本地后台执行中的命令"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "executorId",
            "string",
            Some(true),
            "执行 ID",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let executor_id = match require_str(&arguments, "executorId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };

        match self.handler.stop_local_exec(executor_id) {
            Ok(()) => FunctionToolResult::success(
                format!("已发送停止信号: {}", executor_id),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── 工具构建 ────────────────────────────────────────────────

/// 构建本地执行分类的全部工具；handler 缺失时返回空（分类由外层隐藏）
pub fn build_local_exec_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    match &ctx.local_exec_handler {
        Some(handler) => vec![
            Arc::new(LocalExecCommandTool::new(handler.clone())),
            Arc::new(GetLocalExecOutputTool::new(handler.clone())),
            Arc::new(StopLocalExecTool::new(handler.clone())),
        ],
        None => vec![],
    }
}
