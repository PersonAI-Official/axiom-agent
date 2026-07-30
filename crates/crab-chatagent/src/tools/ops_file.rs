//! 远程文件工具模块（运维模式）
//!
//! 对应设计文档 §5.2.4。写/删操作的自动备份（4.6）、人工确认流与审计
//! 在 src-tauri 侧 handler 实现内部完成；path/grep 注入校验同样在服务端完成。

use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde::Serialize;
use serde_json::Value;

use crate::handler::OpsFileHandler;
use crate::tools::{require_str, ToolBuildContext};

/// 执行器标识
const EXECUTOR_ID: &str = "opsFile";

fn to_json_text<T: Serialize>(v: &T) -> String {
    serde_json::to_string_pretty(v).unwrap_or_else(|e| format!("序列化失败: {}", e))
}

// ─── readRemoteFile ──────────────────────────────────────────

/// 读取远程文本文件工具
pub struct ReadRemoteFileTool {
    handler: Arc<dyn OpsFileHandler>,
}

impl ReadRemoteFileTool {
    pub fn new(handler: Arc<dyn OpsFileHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ReadRemoteFileTool {
    fn name(&self) -> &str {
        "readRemoteFile"
    }

    fn description(&self) -> &str {
        "读取远程服务器文本文件内容（单次最大返回 64KB，超出截断）"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("serverId", "string", Some(true), "服务器 ID"),
            FunctionToolParam::new(
                "path",
                "string",
                Some(true),
                "文件绝对路径，禁止含 `;` `|` 反引号等拼接符",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let server_id = match require_str(&arguments, "serverId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let path = match require_str(&arguments, "path", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };

        match self.handler.read_remote_file(server_id, path) {
            Ok(content) => FunctionToolResult::success(content, EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── queryLogs ───────────────────────────────────────────────

/// 读取远程日志工具
pub struct QueryLogsTool {
    handler: Arc<dyn OpsFileHandler>,
}

impl QueryLogsTool {
    pub fn new(handler: Arc<dyn OpsFileHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for QueryLogsTool {
    fn name(&self) -> &str {
        "queryLogs"
    }

    fn description(&self) -> &str {
        "读取远程日志文件末尾 N 行（tail 语义），排查看日志时使用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("serverId", "string", Some(true), "服务器 ID"),
            FunctionToolParam::new("path", "string", Some(true), "日志文件绝对路径"),
            FunctionToolParam::new(
                "lines",
                "integer",
                Some(false),
                "行数，默认 100，最大 1000",
            ),
            FunctionToolParam::new(
                "grep",
                "string",
                Some(false),
                "按关键字过滤（在远程侧过滤，减少传输）",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let server_id = match require_str(&arguments, "serverId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let path = match require_str(&arguments, "path", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let lines = arguments["lines"].as_u64().map(|l| l as u32);
        let grep = arguments["grep"].as_str();

        match self.handler.query_logs(server_id, path, lines, grep) {
            Ok(content) => FunctionToolResult::success(content, EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── listRemoteDir ───────────────────────────────────────────

/// 列出远程目录内容工具
pub struct ListRemoteDirTool {
    handler: Arc<dyn OpsFileHandler>,
}

impl ListRemoteDirTool {
    pub fn new(handler: Arc<dyn OpsFileHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ListRemoteDirTool {
    fn name(&self) -> &str {
        "listRemoteDir"
    }

    fn description(&self) -> &str {
        "列出远程目录内容（名称/类型/大小/修改时间）"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("serverId", "string", Some(true), "服务器 ID"),
            FunctionToolParam::new("path", "string", Some(true), "目录绝对路径"),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let server_id = match require_str(&arguments, "serverId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let path = match require_str(&arguments, "path", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };

        match self.handler.list_remote_dir(server_id, path) {
            Ok(entries) if entries.is_empty() => {
                FunctionToolResult::success("目录为空或不存在", EXECUTOR_ID)
            }
            Ok(entries) => FunctionToolResult::success(to_json_text(&entries), EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── writeRemoteFile ─────────────────────────────────────────

/// 写入远程文件工具
pub struct WriteRemoteFileTool {
    handler: Arc<dyn OpsFileHandler>,
}

impl WriteRemoteFileTool {
    pub fn new(handler: Arc<dyn OpsFileHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for WriteRemoteFileTool {
    fn name(&self) -> &str {
        "writeRemoteFile"
    }

    fn description(&self) -> &str {
        "写入远程文本文件内容（全量覆盖，单次最大 64KB）；写入前自动备份原文件到本地备份区（4.6），备份失败中止写入；经 4.5 人工确认流执行"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("serverId", "string", Some(true), "服务器 ID"),
            FunctionToolParam::new(
                "path",
                "string",
                Some(true),
                "文件绝对路径，禁止含 `;` `|` 反引号等拼接符",
            ),
            FunctionToolParam::new("content", "string", Some(true), "写入的完整内容"),
            FunctionToolParam::new(
                "intent",
                "string",
                Some(true),
                "变更意图说明，写入审计与确认卡片",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let server_id = match require_str(&arguments, "serverId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let path = match require_str(&arguments, "path", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let content = match arguments.get("content").and_then(|v| v.as_str()) {
            Some(s) => s,
            None => {
                return FunctionToolResult::failure(
                    "Missing required parameter: content",
                    EXECUTOR_ID,
                )
            }
        };
        let intent = match require_str(&arguments, "intent", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };

        match self.handler.write_remote_file(server_id, path, content, intent) {
            Ok(()) => FunctionToolResult::success(
                format!("远程文件写入成功: {}", path),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── deleteRemoteFile ────────────────────────────────────────

/// 删除远程文件工具
pub struct DeleteRemoteFileTool {
    handler: Arc<dyn OpsFileHandler>,
}

impl DeleteRemoteFileTool {
    pub fn new(handler: Arc<dyn OpsFileHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for DeleteRemoteFileTool {
    fn name(&self) -> &str {
        "deleteRemoteFile"
    }

    fn description(&self) -> &str {
        "删除远程服务器上的单个文件（目录删除走 execCommand）；删除前自动备份原文件到本地备份区（4.6），备份失败中止删除；经 4.5 人工确认流执行"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("serverId", "string", Some(true), "服务器 ID"),
            FunctionToolParam::new(
                "path",
                "string",
                Some(true),
                "文件绝对路径，禁止含 `;` `|` 反引号等拼接符",
            ),
            FunctionToolParam::new(
                "intent",
                "string",
                Some(true),
                "删除意图说明，写入审计与确认卡片",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let server_id = match require_str(&arguments, "serverId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let path = match require_str(&arguments, "path", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let intent = match require_str(&arguments, "intent", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };

        match self.handler.delete_remote_file(server_id, path, intent) {
            Ok(()) => FunctionToolResult::success(
                format!("远程文件已删除: {}", path),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── 工具构建 ────────────────────────────────────────────────

/// 构建远程文件分类的全部工具；handler 缺失时返回空（分类由外层隐藏）
pub fn build_ops_file_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    match &ctx.ops_file_handler {
        Some(handler) => vec![
            Arc::new(ReadRemoteFileTool::new(handler.clone())),
            Arc::new(QueryLogsTool::new(handler.clone())),
            Arc::new(ListRemoteDirTool::new(handler.clone())),
            Arc::new(WriteRemoteFileTool::new(handler.clone())),
            Arc::new(DeleteRemoteFileTool::new(handler.clone())),
        ],
        None => vec![],
    }
}
