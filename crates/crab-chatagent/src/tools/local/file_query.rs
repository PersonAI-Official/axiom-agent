use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde_json::Value;

use crate::handler::{GrepOptions, ToolLocalExecHandler};

use super::EXECUTOR_ID;

/// 获取文件内容树工具
///
/// 提取文件内容树结构（类/方法/标题），快速了解文件结构而无需读取完整内容。
pub struct GetContentTreeTool {
    handler: Arc<dyn ToolLocalExecHandler>,
}

impl GetContentTreeTool {
    pub fn new(handler: Arc<dyn ToolLocalExecHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for GetContentTreeTool {
    fn name(&self) -> &str {
        "getContentTree"
    }

    fn description(&self) -> &str {
        "提取文件内容树结构（类/方法/标题）；无需读取全文即可快速了解文件结构，处理大文件时优先使用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "filePath",
            "string",
            Some(true),
            "要提取内容树的文件路径",
        )]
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

        let result = self.handler.get_content_tree(file_path);
        FunctionToolResult::success(result, EXECUTOR_ID)
    }
}

/// 获取目录树工具
///
/// 获取目录树结构；rootPath 缺省为工作空间根目录。
pub struct GetDirectoryTreeTool {
    handler: Arc<dyn ToolLocalExecHandler>,
    workspace: String,
}

impl GetDirectoryTreeTool {
    pub fn new(handler: Arc<dyn ToolLocalExecHandler>, workspace: String) -> Self {
        Self { handler, workspace }
    }
}

#[async_trait::async_trait]
impl FunctionTool for GetDirectoryTreeTool {
    fn name(&self) -> &str {
        "getDirectoryTree"
    }

    fn description(&self) -> &str {
        "获取目录树结构，缺省以工作空间为根目录；了解项目或目录布局时使用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "rootPath",
                "string",
                Some(false),
                "根目录路径（默认为工作空间根目录）",
            ),
            FunctionToolParam::new(
                "maxDepth",
                "integer",
                Some(false),
                "最大递归深度（默认 3）",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let root_path = arguments["rootPath"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(self.workspace.as_str());

        let max_depth = arguments["maxDepth"].as_u64().unwrap_or(3) as usize;
        let result = self
            .handler
            .get_directory_tree(root_path, Some(max_depth));
        FunctionToolResult::success(result, EXECUTOR_ID)
    }
}

/// Glob 文件匹配工具
///
/// 按 Glob 模式搜索文件（如 `**/*.java`）。
pub struct GlobTool {
    handler: Arc<dyn ToolLocalExecHandler>,
    workspace: String,
}

impl GlobTool {
    pub fn new(handler: Arc<dyn ToolLocalExecHandler>, workspace: String) -> Self {
        Self { handler, workspace }
    }
}

#[async_trait::async_trait]
impl FunctionTool for GlobTool {
    fn name(&self) -> &str {
        "glob"
    }

    fn description(&self) -> &str {
        "按 Glob 模式搜索文件（如 **/*.rs）；按文件名或扩展名定位文件时使用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "pattern",
                "string",
                Some(true),
                "匹配文件的 Glob 模式",
            ),
            FunctionToolParam::new(
                "path",
                "string",
                Some(false),
                "搜索路径（默认为工作空间）",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let pattern = match arguments["pattern"].as_str() {
            Some(s) => s,
            None => {
                return FunctionToolResult::failure(
                    "Missing required parameter: pattern",
                    EXECUTOR_ID,
                )
            }
        };

        let path = arguments["path"]
            .as_str()
            .unwrap_or(self.workspace.as_str());

        let results = self.handler.glob(pattern, path);
        let output = results.join("\n");
        FunctionToolResult::success(output, EXECUTOR_ID)
    }
}

/// Grep 内容搜索工具
///
/// 递归搜索文件内容，返回 `path:line:content` 格式，支持正则表达式。
pub struct GrepTool {
    handler: Arc<dyn ToolLocalExecHandler>,
    workspace: String,
}

impl GrepTool {
    pub fn new(handler: Arc<dyn ToolLocalExecHandler>, workspace: String) -> Self {
        Self { handler, workspace }
    }
}

#[async_trait::async_trait]
impl FunctionTool for GrepTool {
    fn name(&self) -> &str {
        "grep"
    }

    fn description(&self) -> &str {
        "递归搜索文件内容，返回 path:line:content 格式，支持正则表达式；按关键字或模式定位代码位置时使用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "pattern",
                "string",
                Some(true),
                "要搜索的正则表达式",
            ),
            FunctionToolParam::new(
                "path",
                "string",
                Some(false),
                "搜索路径（默认为工作空间）",
            ),
            FunctionToolParam::new(
                "include",
                "string",
                Some(false),
                "文件名过滤模式（如 *.rs）",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let pattern = match arguments["pattern"].as_str() {
            Some(s) => s,
            None => {
                return FunctionToolResult::failure(
                    "Missing required parameter: pattern",
                    EXECUTOR_ID,
                )
            }
        };

        let path = arguments["path"]
            .as_str()
            .unwrap_or(self.workspace.as_str());

        // 构建搜索选项，设置文件名过滤模式
        let mut options = GrepOptions::default();
        if let Some(include) = arguments["include"].as_str() {
            options.file_pattern = Some(include.to_string());
        }

        let results = self.handler.grep(pattern, path, Some(options));
        let output = results
            .iter()
            .map(|r| format!("{}:{}:{}", r.file_path, r.line_number, r.line_content))
            .collect::<Vec<_>>()
            .join("\n");

        FunctionToolResult::success(output, EXECUTOR_ID)
    }
}

/// 分页读取文件工具
///
/// 按精确行号读取文件片段，默认 50 行，单次最多 200 行。
pub struct ReadFileRangeTool {
    handler: Arc<dyn ToolLocalExecHandler>,
}

impl ReadFileRangeTool {
    pub fn new(handler: Arc<dyn ToolLocalExecHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ReadFileRangeTool {
    fn name(&self) -> &str {
        "readFileRange"
    }

    fn description(&self) -> &str {
        "按精确行号读取文件片段，默认 50 行，单次最多 200 行；已知大致位置后读取具体内容时使用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "filePath",
                "string",
                Some(true),
                "要读取的文件路径",
            ),
            FunctionToolParam::new(
                "startLine",
                "integer",
                Some(true),
                "起始行号（从 1 开始）",
            ),
            FunctionToolParam::new(
                "endLine",
                "integer",
                Some(false),
                "结束行号（默认为 startLine + 49）",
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

        let start_line = match arguments["startLine"].as_u64() {
            Some(n) => n as usize,
            None => {
                return FunctionToolResult::failure(
                    "Missing required parameter: startLine",
                    EXECUTOR_ID,
                )
            }
        };

        // 未指定 endLine 时默认读取 50 行
        let mut end_line = match arguments["endLine"].as_u64() {
            Some(n) => n as usize,
            None => start_line + 49,
        };

        // 限制单次最多 200 行
        if end_line > start_line + 199 {
            end_line = start_line + 199;
        }

        // endLine 早于 startLine 时收敛为单行，避免无效区间
        if end_line < start_line {
            end_line = start_line;
        }

        let result = self
            .handler
            .read_file_range(file_path, start_line, end_line);
        FunctionToolResult::success(result, EXECUTOR_ID)
    }
}

/// 读取图片工具
///
/// 读取本地图片文件并以多模态消息形式加载到上下文，供视觉模型理解图片内容。
pub struct ReadPictureTool {
    handler: Arc<dyn ToolLocalExecHandler>,
}

impl ReadPictureTool {
    pub fn new(handler: Arc<dyn ToolLocalExecHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ReadPictureTool {
    fn name(&self) -> &str {
        "readPicture"
    }

    fn description(&self) -> &str {
        "读取本地图片文件（png/jpg/jpeg/gif/webp/bmp，不超过 10 MB）并加载到上下文，加载后即可直接看到并分析图片内容"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "filePath",
            "string",
            Some(true),
            "要读取的图片文件路径",
        )]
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

        match self.handler.read_picture(file_path) {
            Ok(data_url) => {
                FunctionToolResult::success(format!("已加载 {} 图片到上下文", file_path), EXECUTOR_ID)
                    .with_images(vec![data_url])
            }
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

/// 代码搜索工具
///
/// 按关键字大小写不敏感子串匹配，每文件返回首条命中的代码片段。
pub struct SearchCodeTool {
    handler: Arc<dyn ToolLocalExecHandler>,
    workspace: String,
}

impl SearchCodeTool {
    pub fn new(handler: Arc<dyn ToolLocalExecHandler>, workspace: String) -> Self {
        Self { handler, workspace }
    }
}

#[async_trait::async_trait]
impl FunctionTool for SearchCodeTool {
    fn name(&self) -> &str {
        "searchCode"
    }

    fn description(&self) -> &str {
        "按关键字搜索代码（大小写不敏感子串匹配），每文件返回首条命中的代码片段；不确定确切关键字、需要查找代码位置时使用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "query",
                "string",
                Some(true),
                "搜索关键字",
            ),
            FunctionToolParam::new(
                "path",
                "string",
                Some(false),
                "搜索路径（默认为工作空间）",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let query = match arguments["query"].as_str() {
            Some(s) => s,
            None => {
                return FunctionToolResult::failure(
                    "Missing required parameter: query",
                    EXECUTOR_ID,
                )
            }
        };

        let path = arguments["path"]
            .as_str()
            .unwrap_or(self.workspace.as_str());

        let results = self.handler.search_code(query, path);
        let output = results
            .iter()
            .map(|r| {
                format!(
                    "{}:{}-{} ({})\n{}",
                    r.file_path, r.line_start, r.line_end, r.score, r.snippet
                )
            })
            .collect::<Vec<_>>()
            .join("\n");

        FunctionToolResult::success(output, EXECUTOR_ID)
    }
}
