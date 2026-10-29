//! 远程执行工具模块（运维模式）
//!
//! 对应设计文档 §5.2.3。所有命令的五级风险分级（4.4）、人工确认流（4.5）、
//! 审计落库与 AGUI 事件推送全部在 src-tauri 侧 handler 实现内部完成，
//! 本模块只做参数校验与透传。

use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde::Serialize;
use serde_json::Value;

use crate::handler::{OpsExecHandler, OpsExecRequestDto};
use crate::tools::{require_str, ToolBuildContext};

/// 执行器标识
const EXECUTOR_ID: &str = "opsExec";

fn to_json_text<T: Serialize>(v: &T) -> String {
    serde_json::to_string_pretty(v).unwrap_or_else(|e| format!("序列化失败: {}", e))
}

// ─── remoteRunCommand ─────────────────────────────────────────────

/// 在目标服务器执行 shell 命令工具
pub struct ExecCommandTool {
    handler: Arc<dyn OpsExecHandler>,
}

impl ExecCommandTool {
    pub fn new(handler: Arc<dyn OpsExecHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ExecCommandTool {
    fn name(&self) -> &str {
        "remoteRunCommand"
    }

    fn description(&self) -> &str {
        "【仅远程】在已绑定的目标服务器（SSH）执行 shell 命令；本机命令用 localRunCommand。多台服务器时逐台执行并汇总结果。前台等待约 2 分钟后自动转入后台继续执行并返回 executorId（用 remoteGetExecOutput 轮询进度，完成后推送终态）；预知耗时很长的任务（镜像构建、大文件下载等）直接设 background=true 立即转后台。命令输出实时流式回传，不要用 `| tail` 之类的管道把输出憋到命令结束"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "serverIds",
                "string",
                Some(true),
                "目标服务器 ID JSON 数组，如 [\"srv-01\"]",
            ),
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
                "timeoutSec",
                "integer",
                Some(false),
                "前台等待秒数，超过后自动转入后台继续执行并返回 executorId，默认 120",
            ),
            FunctionToolParam::new(
                "background",
                "boolean",
                Some(false),
                "true 时立即转入后台执行并返回 executorId（适用于预知耗时很长的任务，如镜像构建、大文件下载），之后用 remoteGetExecOutput 轮询输出、remoteStopExec 停止；默认 false 前台等待",
            ),
        ]
    }

    async fn enrich_start_args(&self, arguments: &Value) -> Option<Value> {
        // 执行前用与确认/审计一致的判定器预评估风险，随 TOOL_CALL_START 的
        // tool_args 一并推送给前端执行卡片（对标本地 localRunCommand 的 scriptDesc/riskLevel）；
        // serverIds 一并传入，供判定器从审计日志查询该服务器的历史命令上下文
        let command = arguments["command"].as_str()?;
        let intent = arguments["intent"].as_str().unwrap_or("");
        let server_ids = parse_server_ids(&arguments["serverIds"]).unwrap_or_default();
        let verdict = self.handler.assess_command_risk(&server_ids, command, intent);
        Some(serde_json::json!({
            "riskLevel": verdict.level,
            "riskLevelDesc": verdict.explanation,
            "riskImpact": verdict.impact,
        }))
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let server_ids = match parse_server_ids(&arguments["serverIds"]) {
            Ok(ids) => ids,
            Err(e) => return FunctionToolResult::failure(e, EXECUTOR_ID),
        };
        let command = match require_str(&arguments, "command", EXECUTOR_ID) {
            Ok(s) => s.to_string(),
            Err(e) => return e,
        };
        let intent = match require_str(&arguments, "intent", EXECUTOR_ID) {
            Ok(s) => s.to_string(),
            Err(e) => return e,
        };
        let timeout_sec = arguments["timeoutSec"].as_u64();
        let background = arguments["background"].as_bool().unwrap_or(false);

        // 预评估风险（enrich_start_args 注入）随 DTO 透传，执行内部优先复用，避免二次评估
        let risk_level = arguments["riskLevel"].as_str().map(String::from);
        let risk_explanation = arguments["riskLevelDesc"].as_str().map(String::from);
        let risk_impact = arguments["riskImpact"].as_str().map(String::from);

        let request = OpsExecRequestDto {
            server_ids,
            command,
            intent,
            timeout_sec,
            background,
            risk_level,
            risk_explanation,
            risk_impact,
        };
        match self.handler.exec_command(request) {
            Ok(accepted) => FunctionToolResult::success(to_json_text(&accepted), EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

/// 解析 serverIds 参数（string 形式的 JSON 数组，兼容直接传数组）
fn parse_server_ids(value: &Value) -> Result<Vec<String>, String> {
    let parsed = match value {
        Value::String(s) => serde_json::from_str::<Value>(s)
            .map_err(|_| "error: serverIds 参数非法，应为服务器 ID JSON 数组，如 [\"srv-01\"]".to_string())?,
        other => other.clone(),
    };
    match parsed {
        Value::Array(items) => {
            let ids: Vec<String> = items
                .iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect();
            if ids.is_empty() || ids.len() != items.len() {
                return Err("error: serverIds 参数非法，数组元素必须为非空服务器 ID 字符串".to_string());
            }
            Ok(ids)
        }
        _ => Err("error: serverIds 参数非法，应为服务器 ID JSON 数组，如 [\"srv-01\"]".to_string()),
    }
}

// ─── remoteGetExecOutput ───────────────────────────────────────────

/// 获取命令执行输出工具
pub struct GetExecOutputTool {
    handler: Arc<dyn OpsExecHandler>,
}

impl GetExecOutputTool {
    pub fn new(handler: Arc<dyn OpsExecHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for GetExecOutputTool {
    fn name(&self) -> &str {
        "remoteGetExecOutput"
    }

    fn description(&self) -> &str {
        "获取后台执行中/已完成命令的输出（对标本地 localGetConsoleOutput）"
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

        match self.handler.get_exec_output(executor_id) {
            Ok(output) => FunctionToolResult::success(to_json_text(&output), EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── remoteStopExec ────────────────────────────────────────────────

/// 停止后台执行命令工具
pub struct StopExecTool {
    handler: Arc<dyn OpsExecHandler>,
}

impl StopExecTool {
    pub fn new(handler: Arc<dyn OpsExecHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for StopExecTool {
    fn name(&self) -> &str {
        "remoteStopExec"
    }

    fn description(&self) -> &str {
        "停止指定后台执行中的命令（远程发送 SIGTERM）"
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

        match self.handler.stop_exec(executor_id) {
            Ok(()) => FunctionToolResult::success(
                format!("已发送停止信号: {}", executor_id),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── 工具构建 ────────────────────────────────────────────────

/// 构建远程执行分类的全部工具；handler 缺失时返回空（分类由外层隐藏）
pub fn build_ops_exec_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    match &ctx.ops_exec_handler {
        Some(handler) => vec![
            Arc::new(ExecCommandTool::new(handler.clone())),
            Arc::new(GetExecOutputTool::new(handler.clone())),
            Arc::new(StopExecTool::new(handler.clone())),
        ],
        None => vec![],
    }
}
