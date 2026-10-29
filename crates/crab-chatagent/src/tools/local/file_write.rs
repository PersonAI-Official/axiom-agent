use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde_json::{json, Value};

use crate::handler::{RegexReplaceResult, ToolLocalExecHandler};
use crate::util::edit_engine::FileEdit;
use crate::util::file_hash::MAX_WRITE_BYTES;

use super::EXECUTOR_ID;

/// 写入大小超限的统一报错（含实际上限与当前大小）
fn size_limit_error(action: &str, actual: usize) -> String {
    format!(
        "{}内容大小 {} 字节超出单次写入上限 {} 字节（64KB），已拒绝执行；超长内容请用占位符骨架分段填充（见 localCreateFile 说明）",
        action, actual, MAX_WRITE_BYTES
    )
}

/// 本地变更工具的风险预评估（供 TOOL_CALL_START 参数补充与引擎权限门槛判定）：
/// 判定串为语义化工具命令，与执行路径 confirm_gate 的判定串一致以共享判定缓存；
/// handler 无判定能力（None）时不注入，引擎权限层对缺失 riskLevel 保守保持 Ask。
fn enrich_local_risk(handler: &Arc<dyn ToolLocalExecHandler>, tool_command: String) -> Option<Value> {
    let verdict = handler.assess_local_risk(&tool_command, "")?;
    Some(serde_json::json!({
        "riskLevel": verdict.level,
        "riskLevelDesc": verdict.explanation,
        "riskImpact": verdict.impact,
    }))
}

/// 设置文件内容工具
///
/// 仅整文件覆盖写入，文件不存在时自动创建；内容不得超过 64KB。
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
        "localSetFileContent"
    }

    fn description(&self) -> &str {
        "整文件覆盖写入（文件不存在时自动创建，内容不超过 64KB）；新建文件优先用 localCreateFile，局部修改已有文件用 localEditFileByReplace"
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
                "要设置的文件内容（允许空字符串，可用于创建空文件；不超过 64KB）",
            )
            .with_allow_empty(),
        ]
    }

    async fn enrich_start_args(&self, arguments: &Value) -> Option<Value> {
        let file_path = arguments["filePath"].as_str()?;
        enrich_local_risk(&self.handler, format!("localSetFileContent {}", file_path))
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

        if content.len() > MAX_WRITE_BYTES {
            return FunctionToolResult::failure(size_limit_error("", content.len()), EXECUTOR_ID);
        }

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

/// 创建新文件工具
///
/// 仅创建新文件（已存在报错，无 overwrite），一次性写入完整内容（≤64KB），
/// 自动创建父目录；description 内含超大内容占位符骨架规则。
pub struct CreateFileTool {
    handler: Arc<dyn ToolLocalExecHandler>,
}

impl CreateFileTool {
    pub fn new(handler: Arc<dyn ToolLocalExecHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for CreateFileTool {
    fn name(&self) -> &str {
        "localCreateFile"
    }

    fn description(&self) -> &str {
        "创建新文件并一次性写入完整内容（仅创建，文件已存在时报错不覆盖；自动创建父目录；内容不超过 64KB），返回路径/行数/字节数/hash。需要突破单次输出长度限制时：先写入占位符骨架（每段一个 <<<<SECTION_N>>>>，N 从 1 起全局唯一），再按编号用 localEditFileByReplace 逐段填充——每段的 expectedHash 直接用上一次编辑返回的新 hash，无需重新读取；全部填充后用 localGrep 搜索 \"<<<<\" 确认无残留占位符（不要读全文确认）；成品文件仍不得超过 64KB"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "filePath",
                "string",
                Some(true),
                "要创建的文件路径（已存在时报错；父目录不存在时自动创建）",
            ),
            FunctionToolParam::new(
                "content",
                "string",
                Some(true),
                "完整文件内容（允许空字符串；不超过 64KB）",
            )
            .with_allow_empty(),
        ]
    }

    async fn enrich_start_args(&self, arguments: &Value) -> Option<Value> {
        let file_path = arguments["filePath"].as_str()?;
        enrich_local_risk(&self.handler, format!("localCreateFile {}", file_path))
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

        if content.len() > MAX_WRITE_BYTES {
            return FunctionToolResult::failure(size_limit_error("", content.len()), EXECUTOR_ID);
        }

        match self.handler.create_file(file_path, content) {
            Ok(w) => FunctionToolResult::success(
                format!(
                    "文件已创建: {}，{} 行 / {} 字节，hash: {}（后续编辑请用 localEditFileByReplace 并携带该 hash 作为 expectedHash）",
                    w.path, w.line_count, w.size_bytes, w.hash
                ),
                EXECUTOR_ID,
            ),
            Err(reason) => FunctionToolResult::failure(
                format!("Failed to create file: {}. Reason: {}", file_path, reason),
                EXECUTOR_ID,
            ),
        }
    }
}

/// 精确匹配编辑文件工具
///
/// edits[] 顺序执行、原子落盘；`expectedHash` 必填，强制"先读取拿 hash → 再编辑"流程。
pub struct EditFileByReplaceTool {
    handler: Arc<dyn ToolLocalExecHandler>,
}

impl EditFileByReplaceTool {
    pub fn new(handler: Arc<dyn ToolLocalExecHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for EditFileByReplaceTool {
    fn name(&self) -> &str {
        "localEditFileByReplace"
    }

    fn description(&self) -> &str {
        "精确匹配编辑已存在文件：edits[] 顺序执行、原子落盘（任一失败全部不生效）；oldString 逐字符精确匹配、默认要求唯一（多处匹配报错并列出所在行号，确认全替换时设 replaceAll=true）；expectedHash 必填——取最近一次 localReadFileRange/localCreateFile/localEditFileByReplace 返回的 hash，不匹配即拒绝并返回当前 hash（此时须重新读取）；hash 是防过期编辑的防呆机制；文件或编辑结果不得超过 64KB；成功返回新 hash，链式编辑可直接复用为下一次的 expectedHash"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "filePath",
                "string",
                Some(true),
                "要修改的文件路径（文件必须已存在）",
            ),
            FunctionToolParam::new(
                "edits",
                "array",
                Some(true),
                "编辑列表，顺序执行；每条含 oldString（待匹配文本，逐字符精确匹配）、newString（替换后文本，不得含 \"<<<<\"）、replaceAll（可选，默认 false：要求 oldString 唯一匹配，true：替换全部匹配处）",
            )
            .with_schema(json!({
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "oldString": { "type": "string", "description": "待匹配文本，逐字符精确匹配" },
                        "newString": { "type": "string", "description": "替换后的文本" },
                        "replaceAll": { "type": "boolean", "description": "是否替换全部匹配处（默认 false，要求唯一匹配）" }
                    },
                    "required": ["oldString", "newString"]
                }
            })),
            FunctionToolParam::new(
                "expectedHash",
                "string",
                Some(true),
                "文件当前内容的 hash（16 位十六进制，取自最近一次 localReadFileRange/localCreateFile/localEditFileByReplace 的返回）；不匹配即拒绝并返回当前 hash",
            ),
        ]
    }

    async fn enrich_start_args(&self, arguments: &Value) -> Option<Value> {
        let path = arguments["filePath"].as_str()?;
        enrich_local_risk(&self.handler, format!("localEditFileByReplace {}", path))
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let path = match arguments["filePath"].as_str() {
            Some(s) => s,
            None => {
                return FunctionToolResult::failure(
                    "Missing required parameter: filePath",
                    EXECUTOR_ID,
                )
            }
        };

        let expected_hash = match arguments["expectedHash"].as_str() {
            Some(s) if !s.is_empty() => s,
            _ => {
                return FunctionToolResult::failure(
                    "Missing required parameter: expectedHash（先用 localReadFileRange 读取文件获取 hash，再携带该 hash 编辑）",
                    EXECUTOR_ID,
                )
            }
        };

        let edits: Vec<FileEdit> = match arguments.get("edits") {
            Some(v) => match serde_json::from_value(v.clone()) {
                Ok(e) => e,
                Err(e) => {
                    return FunctionToolResult::failure(
                        format!("参数 edits 格式错误（应为 [{{oldString, newString, replaceAll?}}] 数组）: {}", e),
                        EXECUTOR_ID,
                    )
                }
            },
            None => {
                return FunctionToolResult::failure(
                    "Missing required parameter: edits",
                    EXECUTOR_ID,
                )
            }
        };

        match self.handler.edit_file_by_replace(path, edits, expected_hash) {
            Ok(outcome) => FunctionToolResult::success(
                format!(
                    "编辑完成: {}，应用 {} 条编辑、替换 {} 处，行数 {} -> {}，新 hash: {}（链式编辑可直接复用为下一次 expectedHash）",
                    path,
                    outcome.applied_edits,
                    outcome.replaced,
                    outcome.old_line_count,
                    outcome.new_line_count,
                    outcome.new_hash
                ),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(
                format!("Failed to edit file: {}. Reason: {}", path, e),
                EXECUTOR_ID,
            ),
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
        "localRegexReplace"
    }

    fn description(&self) -> &str {
        "按正则表达式替换文件内容：path 为文件或目录（目录时递归处理其下全部文件）；^/$ 为行首/行尾锚、按行匹配；replacement 支持用 $1/$2 等引用捕获组；仅处理文本文件"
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

    async fn enrich_start_args(&self, arguments: &Value) -> Option<Value> {
        let path = arguments["path"].as_str()?;
        enrich_local_risk(&self.handler, format!("localRegexReplace {}", path))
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
        "localDeleteFile"
    }

    fn description(&self) -> &str {
        "删除指定文件（仅文件，不能删除目录），相对路径按工作空间解析，支持绝对路径删除工作空间外文件，谨慎使用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "filePath",
            "string",
            Some(true),
            "要删除的文件路径（绝对路径或相对于工作空间的路径）",
        )]
    }

    async fn enrich_start_args(&self, arguments: &Value) -> Option<Value> {
        let path = arguments["filePath"].as_str()?;
        enrich_local_risk(&self.handler, format!("localDeleteFile {}", path))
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
                &format!("error: 目标是目录，请使用 localDeleteDirectory: {}", path.display()),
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
/// 支持工作空间外目录，但不能删除工作空间根目录。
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
        "localDeleteDirectory"
    }

    fn description(&self) -> &str {
        "删除指定目录，默认仅删除空目录，recursive 为 true 时递归删除全部子文件和子目录；支持绝对路径删除工作空间外目录，不能删除工作空间根目录，谨慎使用"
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

    async fn enrich_start_args(&self, arguments: &Value) -> Option<Value> {
        let path = arguments["dirPath"].as_str()?;
        enrich_local_risk(&self.handler, format!("localDeleteDirectory {}", path))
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
                &format!("error: 目标不是目录，请使用 localDeleteFile: {}", path.display()),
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
/// 移动或重命名文件，源与目标均支持工作空间外路径。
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
        "localMoveFile"
    }

    fn description(&self) -> &str {
        "移动或重命名文件（仅文件，不支持目录），相对路径按工作空间解析；目标路径已存在时会拒绝执行，源与目标均支持工作空间外绝对路径"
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

    async fn enrich_start_args(&self, arguments: &Value) -> Option<Value> {
        let source = arguments["sourcePath"].as_str()?;
        let target = arguments["targetPath"].as_str().unwrap_or("");
        enrich_local_risk(&self.handler, format!("localMoveFile {} -> {}", source, target))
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
/// 复制文件到目标路径，源与目标均支持工作空间外路径；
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
        "localCopyFile"
    }

    fn description(&self) -> &str {
        "复制文件（仅文件，不支持目录），相对路径按工作空间解析；源与目标均支持工作空间外绝对路径，目标已存在时会拒绝执行不覆盖"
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
