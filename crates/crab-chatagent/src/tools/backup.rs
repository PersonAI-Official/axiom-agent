//! 文件备份恢复工具模块
//!
//! 提供文件操作备份的查询、查看与恢复能力，
//! 由 `FileBackupHandler` 注入实现（src-tauri 侧基于备份索引）。

use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde_json::Value;

use crate::handler::FileBackupHandler;
use crate::tools::ToolBuildContext;

/// 备份工具执行器标识
const EXECUTOR_ID: &str = "backup";

/// `listFileBackups` 返回条目数上限（与 reader 层截断一致）
const MAX_LIST_ENTRIES: usize = 100;

/// `getFileBackupContent` 单次返回行数上限（对齐 `readFileRange` 约定）
const MAX_CONTENT_LINES: usize = 200;

/// 校验 version 参数（仅 old/new），非法时返回失败结果
fn check_version(version: Option<&str>) -> Result<&str, FunctionToolResult> {
    match version {
        Some(v @ ("old" | "new")) => Ok(v),
        _ => Err(FunctionToolResult::failure(
            "error: version 参数非法或缺失，仅支持 old（变更前）或 new（变更后）",
            EXECUTOR_ID,
        )),
    }
}

// ─── listFileBackups 工具 ────────────────────────────────────

/// 列出文件操作备份历史工具
pub struct ListFileBackupsTool {
    handler: Arc<dyn FileBackupHandler>,
}

impl ListFileBackupsTool {
    pub fn new(handler: Arc<dyn FileBackupHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ListFileBackupsTool {
    fn name(&self) -> &str {
        "listFileBackups"
    }

    fn description(&self) -> &str {
        "列出文件操作备份历史；省略 conversationId 时返回当前任务下所有会话的备份条目，可用 filePath 子串过滤定位某文件；每条含 conversationId/fileUuid/filePath，配合 version 参数（old/new）可供后续查看或恢复"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "conversationId",
                "string",
                Some(false),
                "会话 ID（省略时列出当前任务下的所有会话）",
            ),
            FunctionToolParam::new(
                "filePath",
                "string",
                Some(false),
                "文件路径子串过滤",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let conversation_id = arguments["conversationId"].as_str();
        let file_path = arguments["filePath"].as_str();

        let mut entries = self.handler.list_backups(conversation_id, file_path);
        let total = entries.len();
        let truncated = total > MAX_LIST_ENTRIES;
        if truncated {
            entries.truncate(MAX_LIST_ENTRIES);
        }

        if entries.is_empty() {
            return FunctionToolResult::success("无备份记录".to_string(), EXECUTOR_ID);
        }

        let mut output = serde_json::to_string_pretty(&entries)
            .unwrap_or_else(|e| format!("序列化失败: {}", e));
        if truncated {
            output.push_str(&format!(
                "\n... 共 {} 条，仅显示最近 {} 条，请用 filePath 参数过滤",
                total, MAX_LIST_ENTRIES
            ));
        }
        FunctionToolResult::success(output, EXECUTOR_ID)
    }
}

// ─── getFileBackupContent 工具 ───────────────────────────────

/// 读取指定备份版本内容工具
pub struct GetFileBackupContentTool {
    handler: Arc<dyn FileBackupHandler>,
}

impl GetFileBackupContentTool {
    pub fn new(handler: Arc<dyn FileBackupHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for GetFileBackupContentTool {
    fn name(&self) -> &str {
        "getFileBackupContent"
    }

    fn description(&self) -> &str {
        "读取指定备份版本内容（old=变更前，new=变更后）；新增文件无 old、删除文件无 new"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "conversationId",
                "string",
                Some(true),
                "会话 ID（来自 listFileBackups）",
            ),
            FunctionToolParam::new(
                "fileUuid",
                "string",
                Some(true),
                "备份文件 UUID（来自 listFileBackups）",
            ),
            FunctionToolParam::new(
                "version",
                "string",
                Some(true),
                "要读取的版本：old（变更前）或 new（变更后）",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let conversation_id = match arguments["conversationId"].as_str() {
            Some(s) => s,
            None => {
                return FunctionToolResult::failure(
                    "Missing required parameter: conversationId",
                    EXECUTOR_ID,
                )
            }
        };
        let file_uuid = match arguments["fileUuid"].as_str() {
            Some(s) => s,
            None => {
                return FunctionToolResult::failure(
                    "Missing required parameter: fileUuid",
                    EXECUTOR_ID,
                )
            }
        };
        let version = match check_version(arguments["version"].as_str()) {
            Ok(v) => v,
            Err(e) => return e,
        };

        match self.handler.get_backup_content(conversation_id, file_uuid, version) {
            Some(content) => {
                let lines: Vec<&str> = content.lines().collect();
                if lines.len() > MAX_CONTENT_LINES {
                    let mut output = lines[..MAX_CONTENT_LINES].join("\n");
                    output.push_str(&format!(
                        "\n... 共 {} 行，已截断（仅显示前 {} 行）",
                        lines.len(),
                        MAX_CONTENT_LINES
                    ));
                    FunctionToolResult::success(output, EXECUTOR_ID)
                } else {
                    FunctionToolResult::success(content, EXECUTOR_ID)
                }
            }
            None => FunctionToolResult::failure(
                format!(
                    "备份版本不存在（conversationId={}, fileUuid={}, version={}）；新增文件无 old、删除文件无 new",
                    conversation_id, file_uuid, version
                ),
                EXECUTOR_ID,
            ),
        }
    }
}

// ─── restoreFileBackup 工具 ──────────────────────────────────

/// 将指定备份版本恢复到原文件路径工具
pub struct RestoreFileBackupTool {
    handler: Arc<dyn FileBackupHandler>,
}

impl RestoreFileBackupTool {
    pub fn new(handler: Arc<dyn FileBackupHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for RestoreFileBackupTool {
    fn name(&self) -> &str {
        "restoreFileBackup"
    }

    fn description(&self) -> &str {
        "将指定备份版本恢复到原文件路径；恢复前会再备份一次当前内容，可二次撤销；恢复会覆盖现有文件"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "conversationId",
                "string",
                Some(true),
                "会话 ID（来自 listFileBackups）",
            ),
            FunctionToolParam::new(
                "fileUuid",
                "string",
                Some(true),
                "备份文件 UUID（来自 listFileBackups）",
            ),
            FunctionToolParam::new(
                "version",
                "string",
                Some(true),
                "要恢复的版本：old（变更前）或 new（变更后）",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let conversation_id = match arguments["conversationId"].as_str() {
            Some(s) => s,
            None => {
                return FunctionToolResult::failure(
                    "Missing required parameter: conversationId",
                    EXECUTOR_ID,
                )
            }
        };
        let file_uuid = match arguments["fileUuid"].as_str() {
            Some(s) => s,
            None => {
                return FunctionToolResult::failure(
                    "Missing required parameter: fileUuid",
                    EXECUTOR_ID,
                )
            }
        };
        let version = match check_version(arguments["version"].as_str()) {
            Ok(v) => v,
            Err(e) => return e,
        };

        match self.handler.restore_backup(conversation_id, file_uuid, version) {
            Ok(()) => FunctionToolResult::success(
                "恢复成功（恢复前已备份当前内容，可二次撤销）".to_string(),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── 工具构建 ────────────────────────────────────────────────

/// 构建文件备份恢复分类的全部工具；handler 缺失时返回空（分类由外层隐藏）
pub fn build_backup_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    match &ctx.file_backup_handler {
        Some(handler) => vec![
            Arc::new(ListFileBackupsTool::new(handler.clone())),
            Arc::new(GetFileBackupContentTool::new(handler.clone())),
            Arc::new(RestoreFileBackupTool::new(handler.clone())),
        ],
        None => vec![],
    }
}
