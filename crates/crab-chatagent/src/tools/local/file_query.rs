use std::sync::Arc;

use crab_chatmodel::builder::ChatModelInstance;
use crab_chatmodel::{
    AgentUploadFile, ChatAiModel, ChatAiModelBuilder, ChatAiModelConfig, ChatContextManager,
    FunctionTool, FunctionToolParam, FunctionToolResult, QualityType,
};
use serde_json::Value;

use crate::handler::{GrepOptions, ToolLocalExecHandler, GREP_MAX_RESULTS, SEARCH_CODE_MAX_FILES};

use super::EXECUTOR_ID;

/// glob 工具单次返回的最大路径条数
const GLOB_MAX_RESULTS: usize = 200;

/// 工具文本输出最大字符数，超出截断
const TOOL_OUTPUT_MAX_CHARS: usize = 30_000;

/// 输出超限截断提示
const TOOL_OUTPUT_TRUNCATE_NOTICE: &str = "\n[提示] 输出超过 30000 字符上限，已截断";

/// 输出超过上限时按字符截断并附加提示
fn truncate_tool_output(output: String) -> String {
    if output.chars().count() <= TOOL_OUTPUT_MAX_CHARS {
        return output;
    }
    let mut truncated: String = output.chars().take(TOOL_OUTPUT_MAX_CHARS).collect();
    truncated.push_str(TOOL_OUTPUT_TRUNCATE_NOTICE);
    truncated
}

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
        "localGetContentTree"
    }

    fn description(&self) -> &str {
        "提取文件内容树结构（标题/类/函数/方法及所在行号），支持 md、html、rs、ts、js、vue、java、py 等；无需读取全文即可快速了解文件结构，处理大文件时优先使用，可配合 localReadFileRange 按行号读取；输出最长 30000 字符，超出截断"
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
        "localGetDirectoryTree"
    }

    fn description(&self) -> &str {
        "获取目录树结构，缺省以工作空间为根目录；了解项目或目录布局时使用；输出最长 30000 字符，超出截断"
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

        let max_depth = arguments["maxDepth"].as_u64().unwrap_or(3).clamp(1, 6) as usize;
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
        "localGlob"
    }

    fn description(&self) -> &str {
        "按 Glob 模式搜索文件（如 **/*.rs）；按文件名或扩展名定位文件时使用，最多返回 200 条"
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

        let mut results = self.handler.glob(pattern, path);
        let total = results.len();
        results.truncate(GLOB_MAX_RESULTS);
        let mut output = results.join("\n");
        if total > GLOB_MAX_RESULTS {
            output.push_str(&format!("\n[提示] 共 {} 个文件，仅显示前 {} 个，请缩小 pattern 范围", total, GLOB_MAX_RESULTS));
        }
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
        "localGrep"
    }

    fn description(&self) -> &str {
        "递归搜索文件内容，返回 path:line:content 格式，支持正则表达式，最多返回 50 条；按关键字或模式定位代码位置时使用"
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

        let mut results = self.handler.grep(pattern, path, Some(options));
        results.truncate(GREP_MAX_RESULTS);
        let output = truncate_tool_output(results
            .iter()
            .map(|r| format!("{}:{}:{}", r.file_path, r.line_number, r.line_content))
            .collect::<Vec<_>>()
            .join("\n"));

        FunctionToolResult::success(output, EXECUTOR_ID)
    }
}

/// 分页读取文件工具
///
/// 不传 startLine/endLine 时读取整个文件；指定行号时读取对应片段，默认 50 行，单次最多 200 行。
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
        "localReadFileRange"
    }

    fn description(&self) -> &str {
        "读取文件内容：不传 startLine/endLine 时读取整个文件；指定行号时读取对应片段（默认 50 行，单次最多 200 行）；读取内容最长 30000 字符，超出自动截断；输出头部含总行数、字节数与内容 hash（编辑文件时把该 hash 作为 localEditFileByReplace 的 expectedHash）；已知大致位置后读取具体内容时使用（位置可先用 localGetContentTree 看文件结构、或用 localGrep/localSearchCode 按关键字定位）"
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
                Some(false),
                "起始行号（从 1 开始）；与 endLine 均省略时读取整个文件",
            ),
            FunctionToolParam::new(
                "endLine",
                "integer",
                Some(false),
                "结束行号（默认为 startLine + 49）；与 startLine 均省略时读取整个文件",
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

        let start_line = arguments["startLine"].as_u64().map(|n| n as usize);
        let end_line = arguments["endLine"].as_u64().map(|n| n as usize);

        // 记录是否因单次 200 行上限发生截断，用于在结果中提示
        let mut truncated = false;

        // startLine 与 endLine 均省略时读取整个文件
        let (start_line, mut end_line) = match (start_line, end_line) {
            (None, None) => (1, usize::MAX),
            (start, end) => {
                let start = start.unwrap_or(1);
                // 未指定 endLine 时默认读取 50 行
                let mut end = end.unwrap_or(start + 49);
                // 限制单次最多 200 行
                if end > start.saturating_add(199) {
                    end = start + 199;
                    truncated = true;
                }
                (start, end)
            }
        };

        // endLine 早于 startLine 时收敛为单行，避免无效区间
        if end_line < start_line {
            end_line = start_line;
        }

        let outcome = match self
            .handler
            .read_file_range(file_path, start_line, end_line)
        {
            Ok(o) => o,
            Err(e) => return FunctionToolResult::failure(e, EXECUTOR_ID),
        };
        // 输出头部：总行数 / 字节数 / hash（编辑文件时把该 hash 作为 localEditFileByReplace 的 expectedHash）
        let mut result = format!(
            "[文件信息] 总行数: {}，字节数: {}，hash: {}\n{}",
            outcome.total_lines, outcome.size_bytes, outcome.hash, outcome.content
        );
        if truncated {
            result.push_str(&format!(
                "\n[提示] 单次最多读取 200 行，已截断至第 {} 行（共 {} 行）；续读请使用 startLine={}",
                end_line,
                outcome.total_lines,
                end_line + 1
            ));
        } else if outcome.truncated {
            result.push_str(&format!(
                "\n[提示] 已到文件末尾（共 {} 行），请求范围 {}-{} 超出部分未返回",
                outcome.total_lines, start_line, end_line
            ));
        }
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
        "localReadPicture"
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

/// 图片识别提示词
///
/// 要求 low 档多模态模型提取图片中的全部文字内容（OCR）并给出客观图像描述。
const RECOGNIZE_IMAGE_PROMPT: &str = r#"你是图片内容识别助手。请识别用户提供的图片，输出两部分内容：

1. 文字识别（OCR）：完整提取图片中所有可见文字（包括标题、正文、表格、代码、水印、按钮文字等），按在图片中出现的顺序逐行输出；若图片中没有文字，明确输出"（图片中未识别到文字）"。
2. 客观图像描述：客观描述图片内容（画面主体、场景、布局、主要颜色、人物或物体及其动作位置等），只做客观描述，不做主观评价与推测。

输出格式：
【文字内容】
（提取的全部文字）

【图像描述】
（客观描述）"#;

/// 图片识别模型调用会话 ID
const RECOGNIZE_IMAGE_CONVERSATION_ID: &str = "recognize-image";

/// 图片内容识别工具
///
/// 调用 low 档多模态模型独立识别图片内容：提取图片中的文字（OCR）并生成客观图像描述，
/// 结果以文本返回给主智能体，不占用主对话上下文的图片 token。
pub struct RecognizeImageTool {
    handler: Arc<dyn ToolLocalExecHandler>,
    config: Option<ChatAiModelConfig>,
}

impl RecognizeImageTool {
    pub fn new(handler: Arc<dyn ToolLocalExecHandler>, config: Option<ChatAiModelConfig>) -> Self {
        Self { handler, config }
    }

    /// 使用 low 档质量构建独立模型实例（仅文本/图片上下文，不启用工具与流式）
    fn build_instance(
        config: &ChatAiModelConfig,
        ctx: ChatContextManager,
    ) -> Result<ChatModelInstance, String> {
        let mut builder = ChatAiModelBuilder::new()
            .vendor(config.vendor.clone().unwrap_or_else(|| "openai".to_string()))
            .model_code(config.model_code.clone().unwrap_or_default())
            .context_manager(ctx)
            .quality(QualityType::Low);
        if let Some(v) = &config.api_key {
            builder = builder.api_key(v.clone());
        }
        if let Some(v) = &config.model_url {
            builder = builder.model_url(v.clone());
        }
        if let Some(v) = &config.remote_server_api_key {
            builder = builder.remote_server_api_key(v.clone());
        }
        if let Some(v) = &config.client_id {
            builder = builder.client_id(v.clone());
        }
        if let Some(v) = &config.public_key {
            builder = builder.public_key(v.clone());
        }
        builder.build()
    }
}

#[async_trait::async_trait]
impl FunctionTool for RecognizeImageTool {
    fn name(&self) -> &str {
        "localRecognizeImage"
    }

    fn description(&self) -> &str {
        "识别图片内容：调用低档多模态模型，提取图片中的全部文字内容（OCR）并给出客观图像描述；需要从图片中读取文字或概括图片内容时使用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "filePath",
            "string",
            Some(true),
            "要识别的图片文件路径",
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

        let config = match &self.config {
            Some(c) => c,
            None => {
                return FunctionToolResult::failure(
                    "图片识别模型配置不可用，请先配置 AI 模型",
                    EXECUTOR_ID,
                )
            }
        };
        if !config.multimodal.unwrap_or(false) {
            return FunctionToolResult::failure(
                "当前模型未开启多模态能力，无法识别图片。请在设置中开启多模态或切换至多模态模型",
                EXECUTOR_ID,
            );
        }

        let data_url = match self.handler.read_picture(file_path) {
            Ok(url) => url,
            Err(e) => return FunctionToolResult::failure(e, EXECUTOR_ID),
        };

        let file_name = std::path::Path::new(file_path)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "image".to_string());
        let mut ctx = ChatContextManager::new();
        let files = vec![AgentUploadFile {
            name: file_name.clone(),
            content: None,
            url: Some(data_url),
        }];
        ctx.add_user_message_with_files(
            &format!("{}\n图片文件：{}", RECOGNIZE_IMAGE_PROMPT, file_name),
            &files,
        );

        let instance = match Self::build_instance(config, ctx) {
            Ok(i) => i,
            Err(e) => return FunctionToolResult::failure(e, EXECUTOR_ID),
        };

        let answer = match ask_image_model(&instance).await {
            Ok(text) => text,
            Err(e) => return FunctionToolResult::failure(e, EXECUTOR_ID),
        };

        FunctionToolResult::success(answer, EXECUTOR_ID)
    }
}

/// 向 low 档模型实例发送图片识别请求，返回回答文本
async fn ask_image_model(instance: &ChatModelInstance) -> Result<String, String> {
    let answer = match instance {
        ChatModelInstance::OpenAi(m) => m.send_to_ai(RECOGNIZE_IMAGE_CONVERSATION_ID).await,
        ChatModelInstance::DeepSeek(m) => m.send_to_ai(RECOGNIZE_IMAGE_CONVERSATION_ID).await,
        ChatModelInstance::Doubao(m) => m.send_to_ai(RECOGNIZE_IMAGE_CONVERSATION_ID).await,
        ChatModelInstance::GLM(m) => m.send_to_ai(RECOGNIZE_IMAGE_CONVERSATION_ID).await,
        ChatModelInstance::Kimi(m) => m.send_to_ai(RECOGNIZE_IMAGE_CONVERSATION_ID).await,
        ChatModelInstance::MiniMax(m) => m.send_to_ai(RECOGNIZE_IMAGE_CONVERSATION_ID).await,
        ChatModelInstance::Qwen(m) => m.send_to_ai(RECOGNIZE_IMAGE_CONVERSATION_ID).await,
        ChatModelInstance::OpenRouter(m) => m.send_to_ai(RECOGNIZE_IMAGE_CONVERSATION_ID).await,
        ChatModelInstance::ServerRemote(m) => m.send_to_ai(RECOGNIZE_IMAGE_CONVERSATION_ID).await,
    }
    .map_err(|e| format!("调用图片识别模型失败: {}", e))?;
    Ok(answer.text_content().trim().to_string())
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
        "localSearchCode"
    }

    fn description(&self) -> &str {
        "按关键字搜索代码（大小写不敏感子串匹配），每文件返回首条命中的代码片段，最多返回 10 个文件；不确定确切关键字、需要查找代码位置时使用"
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
                "搜索路径，可以是目录或单个代码文件（默认为工作空间）",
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

        let mut results = self.handler.search_code(query, path);
        results.truncate(SEARCH_CODE_MAX_FILES);
        let output = truncate_tool_output(if results.is_empty() {
            format!("未找到包含 \"{query}\" 的代码（仅搜索代码文件类型，每文件返回首条命中）")
        } else {
            results
                .iter()
                .map(|r| {
                    format!(
                        "{}:{}-{} ({})\n{}",
                        r.file_path, r.line_start, r.line_end, r.score, r.snippet
                    )
                })
                .collect::<Vec<_>>()
                .join("\n")
        });

        FunctionToolResult::success(output, EXECUTOR_ID)
    }
}

/// 获取文件元信息工具
///
/// 返回文件大小、文本行数与最后修改时间，行数可用于 localReadFileRange 行号规划。
pub struct GetFileStatTool {
    handler: Arc<dyn ToolLocalExecHandler>,
}

impl GetFileStatTool {
    pub fn new(handler: Arc<dyn ToolLocalExecHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for GetFileStatTool {
    fn name(&self) -> &str {
        "localGetFileStat"
    }

    fn description(&self) -> &str {
        "获取文件元信息（大小/文本行数/最后修改时间）；用 localReadFileRange 按行读取前可用它确认总行数，避免行号越界"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "filePath",
            "string",
            Some(true),
            "要查询的文件路径",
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

        match self.handler.get_file_stat(file_path) {
            Ok(info) => {
                let mut lines = vec![
                    format!("路径: {}", info.path),
                    format!("类型: {}", if info.is_dir { "目录" } else { "文件" }),
                    format!("大小: {} 字节", info.size_bytes),
                ];
                if let Some(count) = info.line_count {
                    lines.push(format!("行数: {}", count));
                }
                if let Some(modified) = info.modified {
                    lines.push(format!("最后修改时间: {}", modified));
                }
                FunctionToolResult::success(lines.join("\n"), EXECUTOR_ID)
            }
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}
