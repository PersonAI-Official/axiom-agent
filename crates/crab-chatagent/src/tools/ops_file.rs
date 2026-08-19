//! 远程文件工具模块（运维模式）
//!
//! 本工具集全部作用于**远程服务器**（经 SSH 连接目标服务器执行，每个工具
//! 必须传 serverId 指定目标服务器），与本机文件工具（localFileRead /
//! localFileWrite）相区分；仅用于服务器运维场景。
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
        "读取远程服务器上日志文件的末尾 N 行（tail 语义），排查服务器日志时使用"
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
        "列出远程服务器上的目录内容（名称/类型/大小/修改时间）"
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

// ─── findRemoteFiles ─────────────────────────────────────────

/// 远程目录下正则匹配文件名称工具
pub struct FindRemoteFilesTool {
    handler: Arc<dyn OpsFileHandler>,
}

impl FindRemoteFilesTool {
    pub fn new(handler: Arc<dyn OpsFileHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for FindRemoteFilesTool {
    fn name(&self) -> &str {
        "findRemoteFiles"
    }

    fn description(&self) -> &str {
        "在远程服务器的目录下递归查找文件：按正则匹配文件名（也匹配完整路径），返回匹配的完整路径列表；定位远程配置文件、日志文件时使用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("serverId", "string", Some(true), "服务器 ID"),
            FunctionToolParam::new("path", "string", Some(true), "目录绝对路径"),
            FunctionToolParam::new(
                "pattern",
                "string",
                Some(true),
                "正则表达式（匹配文件名或完整路径），如 .*\\.log$",
            ),
            FunctionToolParam::new(
                "maxDepth",
                "integer",
                Some(false),
                "递归深度，默认 5，最大 20",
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
        let pattern = match require_str(&arguments, "pattern", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let max_depth = arguments["maxDepth"].as_u64().map(|l| l as u32);

        match self.handler.find_remote_files(server_id, path, pattern, max_depth) {
            Ok(files) if files.is_empty() => {
                FunctionToolResult::success("未匹配到任何文件", EXECUTOR_ID)
            }
            Ok(files) => FunctionToolResult::success(
                format!("共匹配 {} 个文件:\n{}", files.len(), files.join("\n")),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── grepRemoteFile ──────────────────────────────────────────

/// 远程文件内容正则搜索工具
pub struct GrepRemoteFileTool {
    handler: Arc<dyn OpsFileHandler>,
}

impl GrepRemoteFileTool {
    pub fn new(handler: Arc<dyn OpsFileHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for GrepRemoteFileTool {
    fn name(&self) -> &str {
        "grepRemoteFile"
    }

    fn description(&self) -> &str {
        "在远程服务器的文件或目录内容中按正则搜索（grep -rn -E），返回 path:line:content 格式；pattern 禁止含 `;` `|` 反引号等拼接符"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("serverId", "string", Some(true), "服务器 ID"),
            FunctionToolParam::new(
                "path",
                "string",
                Some(true),
                "文件或目录绝对路径，禁止含 `;` `|` 反引号等拼接符",
            ),
            FunctionToolParam::new(
                "pattern",
                "string",
                Some(true),
                "正则表达式，禁止含 `;` `|` 反引号等拼接符",
            ),
            FunctionToolParam::new(
                "include",
                "string",
                Some(false),
                "文件名过滤模式（如 *.conf），仅目录搜索时生效",
            ),
            FunctionToolParam::new(
                "maxResults",
                "integer",
                Some(false),
                "最大返回条数，默认 200，最大 1000",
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
        let pattern = match require_str(&arguments, "pattern", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let include = arguments["include"].as_str();
        let max_results = arguments["maxResults"].as_u64().map(|l| l as u32);

        match self
            .handler
            .grep_remote_file(server_id, path, pattern, include, max_results)
        {
            Ok(content) => FunctionToolResult::success(content, EXECUTOR_ID),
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
        "写入远程服务器上的文本文件内容（全量覆盖，单次最大 64KB）；写入前自动备份原文件到本地备份区，备份失败中止写入"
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
        "删除远程服务器上的单个文件（目录删除走 execCommand）；删除前自动备份原文件到本地备份区，备份失败中止删除"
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

// ─── regexReplaceRemoteFile ──────────────────────────────────

/// 远程文件内容正则替换工具
pub struct RegexReplaceRemoteFileTool {
    handler: Arc<dyn OpsFileHandler>,
}

impl RegexReplaceRemoteFileTool {
    pub fn new(handler: Arc<dyn OpsFileHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for RegexReplaceRemoteFileTool {
    fn name(&self) -> &str {
        "regexReplaceRemoteFile"
    }

    fn description(&self) -> &str {
        "按正则表达式替换远程服务器上单文件的内容（替换全部匹配，replacement 支持 $1/$2 或 ${name} 引用捕获组）；替换前自动备份原文件到本地备份区"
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
                "pattern",
                "string",
                Some(true),
                "正则表达式（用于匹配待替换的内容）",
            ),
            FunctionToolParam::new(
                "replacement",
                "string",
                Some(true),
                "替换后的文本，可用 $1/$2 或 ${name} 引用捕获组",
            ),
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
        let pattern = match require_str(&arguments, "pattern", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let replacement = match require_str(&arguments, "replacement", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let intent = match require_str(&arguments, "intent", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };

        match self
            .handler
            .regex_replace_remote_file(server_id, path, pattern, replacement, intent)
        {
            Ok(0) => FunctionToolResult::success(
                "正则替换完成，未匹配到任何内容，文件未变更".to_string(),
                EXECUTOR_ID,
            ),
            Ok(count) => FunctionToolResult::success(
                format!("正则替换完成，共替换 {} 处: {}", count, path),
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
            Arc::new(FindRemoteFilesTool::new(handler.clone())),
            Arc::new(GrepRemoteFileTool::new(handler.clone())),
            Arc::new(WriteRemoteFileTool::new(handler.clone())),
            Arc::new(DeleteRemoteFileTool::new(handler.clone())),
            Arc::new(RegexReplaceRemoteFileTool::new(handler.clone())),
        ],
        None => vec![],
    }
}
