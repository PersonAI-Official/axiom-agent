use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde_json::Value;

use crate::handler::ToolLocalExecHandler;

use super::EXECUTOR_ID;

/// 设置文件内容工具
///
/// 支持全量写入或按行范围局部替换，文件不存在时自动创建。
pub struct SetFileContentTool {
    handler: Arc<dyn ToolLocalExecHandler>,
}

impl SetFileContentTool {
    pub fn new(handler: Arc<dyn ToolLocalExecHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for SetFileContentTool {
    fn name(&self) -> &str {
        "setFileContent"
    }

    fn description(&self) -> &str {
        "设置文件内容：不指定行号时整文件写入或覆盖（文件不存在时自动创建）；指定 startLine/endLine 时仅替换对应行范围，其余内容保持不变"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "filePath",
                "string",
                Some(true),
                "要写入的文件路径",
            ),
            FunctionToolParam::new(
                "content",
                "string",
                Some(true),
                "要设置的文件内容",
            ),
            FunctionToolParam::new(
                "startLine",
                "integer",
                Some(false),
                "起始行号（从 1 开始，含）；与 endLine 一起提供时仅替换该行范围",
            ),
            FunctionToolParam::new(
                "endLine",
                "integer",
                Some(false),
                "结束行号（从 1 开始，含）；省略时默认为 startLine",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let file_path = match arguments["filePath"].as_str() {
            Some(s) => s,
            None => {
                return FunctionToolResult::failure(
                    "Missing required parameter: filePath",
                    EXECUTOR_ID,
                )
            }
        };

        let content = match arguments["content"].as_str() {
            Some(s) => s,
            None => {
                return FunctionToolResult::failure(
                    "Missing required parameter: content",
                    EXECUTOR_ID,
                )
            }
        };

        let success = match arguments["startLine"].as_u64() {
            Some(start) => {
                let start = start as usize;
                let end = arguments["endLine"]
                    .as_u64()
                    .map(|n| n as usize)
                    .unwrap_or(start);
                self.handler.write_file_range(file_path, start, end, content)
            }
            None => self.handler.set_file_content(file_path, content),
        };

        if success {
            FunctionToolResult::success(
                format!("File content set successfully: {}", file_path),
                EXECUTOR_ID,
            )
        } else {
            FunctionToolResult::failure(
                format!("Failed to set file content: {}", file_path),
                EXECUTOR_ID,
            )
        }
    }
}

/// 替换文件内容工具
///
/// 通过文本匹配替换文件内容。
pub struct ReplaceFileContentTool {
    handler: Arc<dyn ToolLocalExecHandler>,
}

impl ReplaceFileContentTool {
    pub fn new(handler: Arc<dyn ToolLocalExecHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ReplaceFileContentTool {
    fn name(&self) -> &str {
        "replaceFileContent"
    }

    fn description(&self) -> &str {
        "按文本匹配替换文件内容（仅替换第一处匹配）；局部修改已有文件时使用，oldText 需在文件中精确匹配"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "path",
                "string",
                Some(true),
                "要修改的文件路径",
            ),
            FunctionToolParam::new(
                "oldText",
                "string",
                Some(true),
                "要匹配并替换的文本",
            ),
            FunctionToolParam::new(
                "newText",
                "string",
                Some(true),
                "替换后的新文本",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let path = match arguments["path"].as_str() {
            Some(s) => s,
            None => {
                return FunctionToolResult::failure(
                    "Missing required parameter: path",
                    EXECUTOR_ID,
                )
            }
        };

        let old_text = match arguments["oldText"].as_str() {
            Some(s) => s,
            None => {
                return FunctionToolResult::failure(
                    "Missing required parameter: oldText",
                    EXECUTOR_ID,
                )
            }
        };

        let new_text = match arguments["newText"].as_str() {
            Some(s) => s,
            None => {
                return FunctionToolResult::failure(
                    "Missing required parameter: newText",
                    EXECUTOR_ID,
                )
            }
        };

        let success = self
            .handler
            .replace_file_content(path, old_text, new_text);
        if success {
            FunctionToolResult::success(
                format!("File content replaced successfully: {}", path),
                EXECUTOR_ID,
            )
        } else {
            FunctionToolResult::failure(
                format!("Failed to replace file content (oldText not found): {}", path),
                EXECUTOR_ID,
            )
        }
    }
}

/// 删除文件工具
///
/// 删除指定文件（仅文件，不支持目录），相对路径按工作空间解析。
/// 删除前由 handler 自动备份，可通过备份面板恢复。
pub struct DeleteFileTool {
    handler: Arc<dyn ToolLocalExecHandler>,
    workspace: String,
}

impl DeleteFileTool {
    pub fn new(handler: Arc<dyn ToolLocalExecHandler>, workspace: String) -> Self {
        Self { handler, workspace }
    }
}

#[async_trait::async_trait]
impl FunctionTool for DeleteFileTool {
    fn name(&self) -> &str {
        "deleteFile"
    }

    fn description(&self) -> &str {
        "删除指定文件（仅文件，不能删除目录），相对路径按工作空间解析；删除前会自动备份可恢复，仅限工作空间内的文件，谨慎使用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "filePath",
            "string",
            Some(true),
            "要删除的文件路径（绝对路径或相对于工作空间的路径）",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let raw = arguments
            .get("filePath")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        if raw.is_empty() {
            return FunctionToolResult::failure("error: 文件路径不能为空", EXECUTOR_ID);
        }

        let path = std::path::Path::new(raw);
        let path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::path::Path::new(&self.workspace).join(raw)
        };

        if !path.exists() {
            return FunctionToolResult::failure(
                &format!("error: 文件不存在: {}", path.display()),
                EXECUTOR_ID,
            );
        }
        if path.is_dir() {
            return FunctionToolResult::failure(
                &format!("error: 目标是目录，请使用 deleteDirectory: {}", path.display()),
                EXECUTOR_ID,
            );
        }

        match self.handler.delete_file(&path.to_string_lossy()) {
            Ok(_) => FunctionToolResult::success(
                format!("已删除文件: {}", path.display()),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(
                &format!("error: {}", e),
                EXECUTOR_ID,
            ),
        }
    }
}

/// 删除目录工具
///
/// 删除指定目录，默认仅删除空目录，`recursive` 为 true 时递归删除全部内容。
/// 递归删除前由 handler 自动备份目录内文件，仅限工作空间内的目录。
pub struct DeleteDirectoryTool {
    handler: Arc<dyn ToolLocalExecHandler>,
    workspace: String,
}

impl DeleteDirectoryTool {
    pub fn new(handler: Arc<dyn ToolLocalExecHandler>, workspace: String) -> Self {
        Self { handler, workspace }
    }
}

#[async_trait::async_trait]
impl FunctionTool for DeleteDirectoryTool {
    fn name(&self) -> &str {
        "deleteDirectory"
    }

    fn description(&self) -> &str {
        "删除指定目录，默认仅删除空目录，recursive 为 true 时递归删除全部子文件和子目录（删除前会自动备份）；仅限工作空间内的目录，不能删除工作空间根目录，谨慎使用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "dirPath",
                "string",
                Some(true),
                "要删除的目录路径（绝对路径或相对于工作空间的路径）",
            ),
            FunctionToolParam::new(
                "recursive",
                "boolean",
                Some(false),
                "是否递归删除全部子文件和子目录（默认 false，仅删除空目录）",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let raw = arguments
            .get("dirPath")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        if raw.is_empty() {
            return FunctionToolResult::failure("error: 目录路径不能为空", EXECUTOR_ID);
        }

        let path = std::path::Path::new(raw);
        let path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::path::Path::new(&self.workspace).join(raw)
        };

        if !path.exists() {
            return FunctionToolResult::failure(
                &format!("error: 目录不存在: {}", path.display()),
                EXECUTOR_ID,
            );
        }
        if !path.is_dir() {
            return FunctionToolResult::failure(
                &format!("error: 目标不是目录，请使用 deleteFile: {}", path.display()),
                EXECUTOR_ID,
            );
        }

        let recursive = arguments
            .get("recursive")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        match self.handler.delete_directory(&path.to_string_lossy(), recursive) {
            Ok(_) => FunctionToolResult::success(
                format!("已删除目录: {}", path.display()),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(
                &format!("error: {}", e),
                EXECUTOR_ID,
            ),
        }
    }
}
