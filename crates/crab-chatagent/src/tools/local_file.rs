//! 本地文件工具模块
//!
//! 镜像 [`crate::tools::ops_file`] 的远程文件工具，操作本机文件。
//! 写/删操作的自动备份、人工确认流与审计在 src-tauri 侧 handler
//! 实现内部完成；本模块只做参数校验与透传。

use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde::Serialize;
use serde_json::Value;

use crate::handler::LocalFileHandler;
use crate::tools::{require_str, ToolBuildContext};

/// 执行器标识
const EXECUTOR_ID: &str = "localFile";

fn to_json_text<T: Serialize>(v: &T) -> String {
    serde_json::to_string_pretty(v).unwrap_or_else(|e| format!("序列化失败: {}", e))
}

// ─── readLocalFile ───────────────────────────────────────────

/// 读取本地文本文件工具
pub struct ReadLocalFileTool {
    handler: Arc<dyn LocalFileHandler>,
}

impl ReadLocalFileTool {
    pub fn new(handler: Arc<dyn LocalFileHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ReadLocalFileTool {
    fn name(&self) -> &str {
        "readLocalFile"
    }

    fn description(&self) -> &str {
        "读取本地文本文件内容（单次最大返回 64KB，超出截断）"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "path",
            "string",
            Some(true),
            "文件绝对路径",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let path = match require_str(&arguments, "path", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };

        match self.handler.read_local_file(path) {
            Ok(content) => FunctionToolResult::success(content, EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── listLocalDir ────────────────────────────────────────────

/// 列出本地目录内容工具
pub struct ListLocalDirTool {
    handler: Arc<dyn LocalFileHandler>,
}

impl ListLocalDirTool {
    pub fn new(handler: Arc<dyn LocalFileHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ListLocalDirTool {
    fn name(&self) -> &str {
        "listLocalDir"
    }

    fn description(&self) -> &str {
        "列出本地目录内容（名称/类型/大小/修改时间）"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "path",
            "string",
            Some(true),
            "目录绝对路径",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let path = match require_str(&arguments, "path", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };

        match self.handler.list_local_dir(path) {
            Ok(entries) if entries.is_empty() => {
                FunctionToolResult::success("目录为空或不存在", EXECUTOR_ID)
            }
            Ok(entries) => FunctionToolResult::success(to_json_text(&entries), EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── writeLocalFile ──────────────────────────────────────────

/// 写入本地文件工具
pub struct WriteLocalFileTool {
    handler: Arc<dyn LocalFileHandler>,
}

impl WriteLocalFileTool {
    pub fn new(handler: Arc<dyn LocalFileHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for WriteLocalFileTool {
    fn name(&self) -> &str {
        "writeLocalFile"
    }

    fn description(&self) -> &str {
        "写入本地文本文件内容（全量覆盖，单次最大 64KB）；写入前自动备份原文件，备份失败中止写入；经人工确认流执行"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("path", "string", Some(true), "文件绝对路径"),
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

        match self.handler.write_local_file(path, content, intent) {
            Ok(()) => FunctionToolResult::success(
                format!("本地文件写入成功: {}", path),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── deleteLocalFile ─────────────────────────────────────────

/// 删除本地文件工具
pub struct DeleteLocalFileTool {
    handler: Arc<dyn LocalFileHandler>,
}

impl DeleteLocalFileTool {
    pub fn new(handler: Arc<dyn LocalFileHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for DeleteLocalFileTool {
    fn name(&self) -> &str {
        "deleteLocalFile"
    }

    fn description(&self) -> &str {
        "删除本地单个文件（目录删除走 localExecCommand）；删除前自动备份原文件，备份失败中止删除；经人工确认流执行"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("path", "string", Some(true), "文件绝对路径"),
            FunctionToolParam::new(
                "intent",
                "string",
                Some(true),
                "删除意图说明，写入审计与确认卡片",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let path = match require_str(&arguments, "path", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let intent = match require_str(&arguments, "intent", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };

        match self.handler.delete_local_file(path, intent) {
            Ok(()) => FunctionToolResult::success(
                format!("本地文件已删除: {}", path),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── localGrep ──────────────────────────────────────────────

/// 本地文件内容搜索工具
pub struct LocalGrepTool {
    handler: Arc<dyn LocalFileHandler>,
}

impl LocalGrepTool {
    pub fn new(handler: Arc<dyn LocalFileHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for LocalGrepTool {
    fn name(&self) -> &str {
        "localGrep"
    }

    fn description(&self) -> &str {
        "在本地目录中递归搜索文件内容（大小写不敏感），返回包含关键字的文件路径、行号与行内容；用于查找代码、配置或日志中的特定内容"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "pattern",
                "string",
                Some(true),
                "搜索关键字（大小写不敏感）",
            ),
            FunctionToolParam::new(
                "path",
                "string",
                Some(true),
                "搜索根目录绝对路径",
            ),
            FunctionToolParam::new(
                "include",
                "string",
                Some(false),
                "文件名过滤（可选，如 *.rs 或 *.ts）",
            ),
            FunctionToolParam::new(
                "maxResults",
                "integer",
                Some(false),
                "最大返回匹配数，默认 50，上限 200",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let pattern = match require_str(&arguments, "pattern", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let path = match require_str(&arguments, "path", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let include = arguments["include"].as_str();
        let max_results = arguments["maxResults"].as_u64().map(|v| v as u32);

        match self.handler.grep_local_files(pattern, path, include, max_results) {
            Ok(matches) if matches.is_empty() => {
                FunctionToolResult::success("未找到匹配内容", EXECUTOR_ID)
            }
            Ok(matches) => FunctionToolResult::success(to_json_text(&matches), EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── uploadLocalFile ────────────────────────────────────────

/// 上传本地文件到远程服务器工具
pub struct UploadLocalFileTool {
    handler: Arc<dyn LocalFileHandler>,
}

impl UploadLocalFileTool {
    pub fn new(handler: Arc<dyn LocalFileHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for UploadLocalFileTool {
    fn name(&self) -> &str {
        "uploadLocalFile"
    }

    fn description(&self) -> &str {
        "通过 SFTP 上传本地文件到远程服务器；经五级风险判定与人工确认流后执行，同步等待完成但每 3s 推送上传进度到页面。用于部署包上传、配置文件分发等场景"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "localPath",
                "string",
                Some(true),
                "本地文件绝对路径",
            ),
            FunctionToolParam::new(
                "serverId",
                "string",
                Some(true),
                "目标服务器 ID",
            ),
            FunctionToolParam::new(
                "remotePath",
                "string",
                Some(true),
                "远程目标文件绝对路径",
            ),
            FunctionToolParam::new(
                "intent",
                "string",
                Some(true),
                "上传意图说明，写入审计与确认卡片",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let local_path = match require_str(&arguments, "localPath", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let server_id = match require_str(&arguments, "serverId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let remote_path = match require_str(&arguments, "remotePath", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let intent = match require_str(&arguments, "intent", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };

        match self
            .handler
            .upload_local_file(local_path, server_id, remote_path, intent)
        {
            Ok(()) => FunctionToolResult::success(
                format!("文件上传成功: {} -> {}", local_path, remote_path),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── 工具构建 ────────────────────────────────────────────────

/// 构建本地文件分类的全部工具；handler 缺失时返回空（分类由外层隐藏）
pub fn build_local_file_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    match &ctx.local_file_handler {
        Some(handler) => vec![
            Arc::new(ReadLocalFileTool::new(handler.clone())),
            Arc::new(ListLocalDirTool::new(handler.clone())),
            Arc::new(WriteLocalFileTool::new(handler.clone())),
            Arc::new(DeleteLocalFileTool::new(handler.clone())),
            Arc::new(LocalGrepTool::new(handler.clone())),
            Arc::new(UploadLocalFileTool::new(handler.clone())),
        ],
        None => vec![],
    }
}
