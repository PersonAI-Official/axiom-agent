use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde_json::Value;

use crate::handler::{RegexReplaceResult, ToolLocalExecHandler};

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
                "要设置的文件内容（允许空字符串，可用于创建空文件）",
            )
            .with_allow_empty(),
            FunctionToolParam::new(
                "startLine",
                "integer",
                Some(false),
                "起始行号（从 1 开始，含）；省略时忽略行范围，整文件完全覆盖写入",
            ),
            FunctionToolParam::new(
                "endLine",
                "integer",
                Some(false),
                "结束行号（从 1 开始，含），仅在提供 startLine 时生效；省略时默认为 startLine",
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

        let start_opt = match arguments.get("startLine") {
            None | Some(Value::Null) => None,
            Some(v) => match v.as_i64() {
                Some(n) if n >= 1 => Some(n as usize),
                _ => {
                    return FunctionToolResult::failure(
                        "startLine 行号必须为正整数",
                        EXECUTOR_ID,
                    )
                }
            },
        }; 
        

        match start_opt {
            Some(start) => {
                let end = match arguments.get("endLine") {
                    None | Some(Value::Null) => start,
                    Some(v) => match v.as_i64() {
                        Some(n) if n >= 1 => n as usize,
                        _ => {
                            return FunctionToolResult::failure(
                                "endLine 行号必须为正整数",
                                EXECUTOR_ID,
                            )
                        }
                    },
                };
                match self.handler.write_file_range(file_path, start, end, content) {
                    Ok(()) => FunctionToolResult::success(
                        format!("File content set successfully: {}", file_path),
                        EXECUTOR_ID,
                    ),
                    Err(e) => FunctionToolResult::failure(
                        format!("Failed to set file content: {}", e),
                        EXECUTOR_ID,
                    ),
                }
            }
            None => {
                match self.handler.set_file_content(file_path, content) {
                    Ok(()) => FunctionToolResult::success(
                        format!("File content set successfully: {}", file_path),
                        EXECUTOR_ID,
                    ),
                    Err(reason) => FunctionToolResult::failure(
                        format!("Failed to set file content: {}. Reason: {}", file_path, reason),
                        EXECUTOR_ID,
                    ),
                }
            }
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

/// 正则替换文件内容工具
///
/// 对指定文件或目录（递归）中的文件内容按正则表达式进行替换，
/// replacement 中可用 `$1`/`${name}` 引用捕获组。
pub struct RegexReplaceTool {
    handler: Arc<dyn ToolLocalExecHandler>,
}

impl RegexReplaceTool {
    pub fn new(handler: Arc<dyn ToolLocalExecHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for RegexReplaceTool {
    fn name(&self) -> &str {
        "regexReplace"
    }

    fn description(&self) -> &str {
        "按正则表达式替换文件内容：path 为文件或目录（目录时递归处理其下全部文件）；replacement 支持用 $1/$2 等引用捕获组；仅处理文本文件，修改前自动备份可恢复"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "path",
                "string",
                Some(true),
                "要处理的文件或目录路径（绝对路径；目录时递归处理其下全部文件）",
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

        let pattern = match arguments["pattern"].as_str() {
            Some(s) => s,
            None => {
                return FunctionToolResult::failure(
                    "Missing required parameter: pattern",
                    EXECUTOR_ID,
                )
            }
        };

        let replacement = match arguments["replacement"].as_str() {
            Some(s) => s,
            None => {
                return FunctionToolResult::failure(
                    "Missing required parameter: replacement",
                    EXECUTOR_ID,
                )
            }
        };

        let results = self
            .handler
            .regex_replace_in_path(path, pattern, replacement);

        if results.is_empty() {
            return FunctionToolResult::success(
                "正则替换未执行：路径不存在或正则表达式无效",
                EXECUTOR_ID,
            );
        }

        let total_count: usize = results.iter().map(|r| r.replace_count).sum();
        let modified: Vec<&RegexReplaceResult> = results
            .iter()
            .filter(|r| r.success && r.replace_count > 0)
            .collect();
        let failed: Vec<&RegexReplaceResult> =
            results.iter().filter(|r| !r.success).collect();
        let all_failed = failed.len() == results.len();

        let mut lines = Vec::new();
        if !modified.is_empty() {
            lines.push(format!(
                "正则替换完成，共修改 {} 个文件，替换 {} 处。",
                modified.len(),
                total_count
            ));
            for r in &modified {
                lines.push(format!("- {} (替换 {} 处)", r.file_path, r.replace_count));
            }
        } else if !all_failed {
            lines.push(format!(
                "正则替换完成，未匹配到任何内容，共处理 {} 个文件，替换 0 处。",
                results.len()
            ));
        }

        if !failed.is_empty() {
            lines.push(format!("{} 个文件处理失败：", failed.len()));
            for r in &failed {
                lines.push(format!(
                    "- {} ({})",
                    r.file_path,
                    r.error.as_deref().unwrap_or("未知错误")
                ));
            }
        }

        let output = lines.join("\n");
        if all_failed {
            FunctionToolResult::failure(output, EXECUTOR_ID)
        } else {
            FunctionToolResult::success(output, EXECUTOR_ID)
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

/// 移动文件工具
///
/// 移动或重命名工作空间内的文件，源与目标均限工作空间内；
/// 移动前由 handler 自动备份，可通过备份面板恢复。
pub struct MoveFileTool {
    handler: Arc<dyn ToolLocalExecHandler>,
}

impl MoveFileTool {
    pub fn new(handler: Arc<dyn ToolLocalExecHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for MoveFileTool {
    fn name(&self) -> &str {
        "moveFile"
    }

    fn description(&self) -> &str {
        "移动或重命名文件（仅文件，不支持目录），相对路径按工作空间解析；目标路径已存在时会拒绝执行，源与目标均仅限工作空间内，移动前会自动备份可恢复"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "sourcePath",
                "string",
                Some(true),
                "源文件路径（绝对路径或相对于工作空间的路径）",
            ),
            FunctionToolParam::new(
                "targetPath",
                "string",
                Some(true),
                "目标文件路径（绝对路径或相对于工作空间的路径），目标已存在时报错不覆盖",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let source = arguments
            .get("sourcePath")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        if source.is_empty() {
            return FunctionToolResult::failure("error: 源文件路径不能为空", EXECUTOR_ID);
        }
        let target = arguments
            .get("targetPath")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        if target.is_empty() {
            return FunctionToolResult::failure("error: 目标文件路径不能为空", EXECUTOR_ID);
        }

        match self.handler.move_file(source, target) {
            Ok(_) => FunctionToolResult::success(
                format!("已移动文件: {} -> {}", source, target),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(
                &format!("error: {}", e),
                EXECUTOR_ID,
            ),
        }
    }
}

/// 复制文件工具
///
/// 复制工作空间内的文件到目标路径，源与目标均限工作空间内；
/// 目标路径已存在时拒绝覆盖。
pub struct CopyFileTool {
    handler: Arc<dyn ToolLocalExecHandler>,
}

impl CopyFileTool {
    pub fn new(handler: Arc<dyn ToolLocalExecHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for CopyFileTool {
    fn name(&self) -> &str {
        "copyFile"
    }

    fn description(&self) -> &str {
        "复制文件（仅文件，不支持目录），相对路径按工作空间解析；目标路径已存在时会拒绝执行不覆盖，源与目标均仅限工作空间内"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "sourcePath",
                "string",
                Some(true),
                "源文件路径（绝对路径或相对于工作空间的路径）",
            ),
            FunctionToolParam::new(
                "targetPath",
                "string",
                Some(true),
                "目标文件路径（绝对路径或相对于工作空间的路径），目标已存在时报错不覆盖",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let source = arguments
            .get("sourcePath")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        if source.is_empty() {
            return FunctionToolResult::failure("error: 源文件路径不能为空", EXECUTOR_ID);
        }
        let target = arguments
            .get("targetPath")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        if target.is_empty() {
            return FunctionToolResult::failure("error: 目标文件路径不能为空", EXECUTOR_ID);
        }

        match self.handler.copy_file(source, target) {
            Ok(_) => FunctionToolResult::success(
                format!("已复制文件: {} -> {}", source, target),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(
                &format!("error: {}", e),
                EXECUTOR_ID,
            ),
        }
    }
}
