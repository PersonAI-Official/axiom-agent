//! 用户交互工具模块
//!
//! 对应 Java: `tools/instance/interaction/` 和 `tools/instance/multiChannel/` 包
//!
//! 提供向用户提问和多通道消息发送能力。

use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde_json::{Map, Value};

use crate::handler::{AgentSiteHandler, MultiChannelHandler, SiteFileDto};
use crate::tools::ToolBuildContext;

const EXECUTOR_ID: &str = "interaction";

// ─── askUser 工具 ────────────────────────────────────────────

/// 询问用户工具
///
/// 当智能体需要向用户提问以获取更多信息时调用，
/// 返回包含问题信息的 JSON 字符串，由调用框架处理并暂停等待用户回答。
pub struct AskUserTool;

impl AskUserTool {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait::async_trait]
impl FunctionTool for AskUserTool {
    fn name(&self) -> &str {
        "askUser"
    }

    fn description(&self) -> &str {
        "当任务处理需要向用户提问以获取必要信息时，向用户提出问题并等待回答。调用后你会暂停并等待用户回复，用户回复后继续处理任务。尽可能让用户做选择题而不是输入答案：只要答案可以预判或枚举，必须通过 options 提供选项（建议 2-6 个，覆盖最可能的情况）；仅当答案完全开放、无法预判（如文件路径、自由格式文本）时才不提供 options。一次调用只提一个问题，多个选项用 options 参数承载；需要同时澄清多个相互独立的问题时，应在一次回复中并行调用多次本工具（每个调用一个问题），用户会按向导逐题回答后一并返回给你；仅当问题之间存在依赖（后一个问题取决于前一个问题的答案）时，才在获得回答后再继续提。本工具只用于澄清问题与需求（获取缺失信息、让用户在方案间做选择），不用于请求执行许可、确认操作是否执行、汇报进度或催促确认：「确认执行吗」「可以删除吗」类确认卡一律不要发出，需要用户确认的操作以普通文本输出执行计划并结束回答，等待用户在对话中回复确认；用户回答即视为最终决定，已答复的事项直接继续执行，不得就同一事项重复提问（包括换用「最终确认」「执行前确认」等措辞）。"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("question", "string", Some(true), "需要向用户提出的问题"),
            FunctionToolParam::new("reason", "string", Some(false), "需要询问用户的原因说明"),
            FunctionToolParam::new(
                "options",
                "string",
                Some(false),
                "可选答案列表，用 JSON 数组字符串表示（如 [\"选项A\",\"选项B\"]），也可用多行文本（每行一个选项）；只要答案可预判就必须提供，让用户直接选择而非手动输入",
            ),
            FunctionToolParam::new(
                "selectMode",
                "string",
                Some(false),
                "选择模式，取值严格为 single(单选，默认) 或 multi(多选)，不要写成 multiple 等其他形式。多选时用户可选多个选项并附加自定义文本",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let question = arguments
            .get("question")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_default();

        if question.trim().is_empty() {
            return FunctionToolResult::failure("error,问题不能为空", EXECUTOR_ID);
        }

        let reason = arguments
            .get("reason")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());

        // 归一化选择模式：multi / multiple / multiselect（忽略大小写与 -_ 分隔）视为多选，其余一律按单选处理
        let select_mode_normalized = arguments
            .get("selectMode")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_lowercase().replace(['-', '_', ' '], ""))
            .unwrap_or_default();
        let select_mode = if matches!(
            select_mode_normalized.as_str(),
            "multi" | "multiple" | "multiselect"
        ) {
            "multi"
        } else {
            "single"
        }
        .to_string();

        // 选项容错归一化：模型可能传真 JSON 数组、数组形式的字符串或多行文本（每行一个）
        let options: Vec<Value> = match arguments.get("options") {
            Some(Value::Array(arr)) => arr.iter().filter_map(option_string_value).collect(),
            Some(Value::String(s)) => parse_options_text(s),
            _ => Vec::new(),
        };

        // 构建结果 JSON
        let mut result = Map::new();
        result.insert("type".to_string(), Value::String("askUser".to_string()));
        result.insert(
            "reason".to_string(),
            reason.map(Value::String).unwrap_or(Value::Null),
        );
        result.insert("question".to_string(), Value::String(question));
        result.insert("selectMode".to_string(), Value::String(select_mode));
        if !options.is_empty() {
            result.insert("options".to_string(), Value::Array(options));
        }

        let result_str = Value::Object(result).to_string();
        FunctionToolResult::success(result_str, EXECUTOR_ID)
    }
}

/// 从选项 JSON 值提取字符串：字符串直接采用，对象取 label 字段，其余忽略
fn option_string_value(v: &Value) -> Option<Value> {
    match v {
        Value::String(s) => Some(Value::String(s.clone())),
        Value::Object(o) => o
            .get("label")
            .and_then(|l| l.as_str())
            .map(|s| Value::String(s.to_string())),
        _ => None,
    }
}

/// 文本形态的选项解析：整体为 JSON 数组字符串时按数组解析，否则按行切分
fn parse_options_text(s: &str) -> Vec<Value> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if trimmed.starts_with('[') && trimmed.ends_with(']') {
        if let Ok(arr) = serde_json::from_str::<Vec<Value>>(trimmed) {
            return arr.iter().filter_map(option_string_value).collect();
        }
    }
    trimmed
        .lines()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty())
        .map(|line| Value::String(line.to_string()))
        .collect()
}

// ─── multiChannelChat 工具 ───────────────────────────────────

/// 多通道消息发送工具
///
/// 向指定通道的用户发送消息。
pub struct MultiChannelChatTool {
    handler: Arc<dyn MultiChannelHandler>,
}

impl MultiChannelChatTool {
    pub fn new(handler: Arc<dyn MultiChannelHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for MultiChannelChatTool {
    fn name(&self) -> &str {
        "multiChannelChat"
    }

    fn description(&self) -> &str {
        "通过指定通道向用户发送消息；通道编码：weixin（微信）、wecom（企业微信）、feishu（飞书）；需要主动跨通道触达用户时使用，如定时提醒、任务完成通知"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("channelName", "string", Some(true), "目标通道编码：weixin（微信）/ wecom（企业微信）/ feishu（飞书）"),
            FunctionToolParam::new("content", "string", Some(true), "要发送给该通道用户的消息内容"),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let channel_name = arguments
            .get("channelName")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let content = arguments
            .get("content")
            .and_then(|v| v.as_str())
            .unwrap_or("");

        let success = self.handler.send_message(channel_name, content);
        if success {
            FunctionToolResult::success("已发送消息", EXECUTOR_ID)
        } else {
            FunctionToolResult::failure("发送失败", EXECUTOR_ID)
        }
    }
}

// ─── offerFileDownload 工具 ────────────────────────────────────
/// 文件下载工具
///
/// 当智能体需要向用户提供文件下载时调用，
/// 验证文件存在后返回文件描述信息，前端识别后渲染下载卡片。
pub struct OfferFileDownloadTool;

impl OfferFileDownloadTool {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait::async_trait]
impl FunctionTool for OfferFileDownloadTool {
    fn name(&self) -> &str {
        "offerFileDownload"
    }

    fn description(&self) -> &str {
        "当需要向用户提供一个可下载的文件时调用此工具。传入文件的绝对路径，系统会验证文件存在性并将文件信息展示给用户供其下载。"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "filePath",
            "string",
            Some(true),
            "要提供给用户下载的文件的绝对路径",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let file_path = arguments
            .get("filePath")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();

        if file_path.is_empty() {
            return FunctionToolResult::failure("error: 文件路径不能为空", EXECUTOR_ID);
        }

        let path = std::path::Path::new(&file_path);
        if !path.exists() {
            return FunctionToolResult::failure(
                &format!("error: 文件不存在: {}", file_path),
                EXECUTOR_ID,
            );
        }
        if !path.is_file() {
            return FunctionToolResult::failure(
                &format!("error: 路径不是文件: {}", file_path),
                EXECUTOR_ID,
            );
        }

        let file_name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();

        let file_size = match std::fs::metadata(&file_path) {
            Ok(meta) => meta.len(),
            Err(_) => 0,
        };

        let extension = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();

        let result = serde_json::json!({
            "name": file_name,
            "size": file_size,
            "path": file_path,
            "extension": extension,
        });
        FunctionToolResult::success(result.to_string(), EXECUTOR_ID)
    }
}

// ─── publishStaticSite 工具 ───────────────────────────────────

/// 静态资源在线发布工具
///
/// 将本地目录中的静态资源发布到服务端（agent-sites/publish），
/// 在用户二级域名下生成可公开访问的在线服务地址。
pub struct PublishStaticSiteTool {
    handler: Arc<dyn AgentSiteHandler>,
}

/// 可发布的文本类静态资源扩展名（二进制资源暂不发布）
const PUBLISH_TEXT_EXTENSIONS: &[&str] = &[
    "html", "htm", "css", "js", "mjs", "json", "svg", "txt", "md", "xml", "map", "webmanifest",
];

/// 单文件大小上限（512 KB），避免超大文件拖垮发布请求
const PUBLISH_MAX_FILE_SIZE: u64 = 512 * 1024;

/// 单次发布文件数上限
const PUBLISH_MAX_FILE_COUNT: usize = 200;

impl PublishStaticSiteTool {
    pub fn new(handler: Arc<dyn AgentSiteHandler>) -> Self {
        Self { handler }
    }

    /// 递归收集目录下的文本类静态资源文件，返回 (发布文件列表, 跳过文件数)
    fn collect_site_files(root: &std::path::Path) -> std::io::Result<(Vec<SiteFileDto>, usize)> {
        let mut files = Vec::new();
        let mut skipped = 0usize;
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir)? {
                let entry = entry?;
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().to_string();
                // 跳过隐藏文件/目录
                if name.starts_with('.') {
                    continue;
                }
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                if files.len() >= PUBLISH_MAX_FILE_COUNT {
                    skipped += 1;
                    continue;
                }
                let ext = path
                    .extension()
                    .map(|e| e.to_string_lossy().to_lowercase())
                    .unwrap_or_default();
                if !PUBLISH_TEXT_EXTENSIONS.contains(&ext.as_str()) {
                    skipped += 1;
                    continue;
                }
                let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                if size > PUBLISH_MAX_FILE_SIZE {
                    skipped += 1;
                    continue;
                }
                let content = match std::fs::read_to_string(&path) {
                    Ok(c) => c,
                    Err(_) => {
                        skipped += 1;
                        continue;
                    }
                };
                let rel = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .iter()
                    .map(|c| c.to_string_lossy().to_string())
                    .collect::<Vec<_>>()
                    .join("/");
                files.push(SiteFileDto { path: rel, content });
            }
        }
        Ok((files, skipped))
    }
}

#[async_trait::async_trait]
impl FunctionTool for PublishStaticSiteTool {
    fn name(&self) -> &str {
        "publishStaticSite"
    }

    fn description(&self) -> &str {
        "将本地目录中的静态资源（HTML/CSS/JS 等文本文件）发布为在线可访问的网页服务，返回公网访问 URL。适用于把生成的网页、报告、演示页发布给用户在线访问/分享。项目名由服务端自动生成，访问地址为 用户名.personai.chat 二级域名下的项目路径。仅发布文本类资源（html/css/js/json/svg/txt/md/xml 等），图片等二进制资源会被跳过，请使用外链图片。"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "dirPath",
            "string",
            Some(true),
            "要发布的本地静态资源目录绝对路径，目录内应包含 index.html 入口文件及其引用的静态资源",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let dir_path = arguments
            .get("dirPath")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();

        if dir_path.is_empty() {
            return FunctionToolResult::failure("error: 目录路径不能为空", EXECUTOR_ID);
        }

        let root = std::path::Path::new(&dir_path);
        if !root.is_dir() {
            return FunctionToolResult::failure(
                &format!("error: 目录不存在或不是目录: {}", dir_path),
                EXECUTOR_ID,
            );
        }

        let (files, skipped) = match Self::collect_site_files(root) {
            Ok(v) => v,
            Err(e) => {
                return FunctionToolResult::failure(
                    &format!("error: 读取目录失败: {}: {}", dir_path, e),
                    EXECUTOR_ID,
                )
            }
        };

        if files.is_empty() {
            return FunctionToolResult::failure(
                "error: 目录中没有可发布的静态资源文件（仅支持 html/css/js/json/svg/txt/md/xml 等文本文件）",
                EXECUTOR_ID,
            );
        }

        match self.handler.publish_site(files.clone()) {
            Ok(result) => {
                let out = serde_json::json!({
                    "url": result.url,
                    "projectName": result.project_name,
                    "username": result.username,
                    "createdAt": result.created_at,
                    "publishedFileCount": files.len(),
                    "skippedFileCount": skipped,
                    "message": format!("发布成功，在线访问地址: {}", result.url),
                });
                FunctionToolResult::success(out.to_string(), EXECUTOR_ID)
            }
            Err(e) => FunctionToolResult::failure(format!("error: 发布失败: {}", e), EXECUTOR_ID),
        }
    }
}

// ─── listPublishedSites 工具 ────────────────────────────────

/// 查询已发布静态服务列表工具
///
/// 查询当前用户二级域名下已发布的全部静态服务项目。
pub struct ListPublishedSitesTool {
    handler: Arc<dyn AgentSiteHandler>,
}

impl ListPublishedSitesTool {
    pub fn new(handler: Arc<dyn AgentSiteHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ListPublishedSitesTool {
    fn name(&self) -> &str {
        "listPublishedSites"
    }

    fn description(&self) -> &str {
        "查询当前用户已发布的全部在线静态服务（网页）列表，返回每个项目的名称、访问地址和发布时间，以及用户二级域名根地址。适用于用户想查看自己发布过哪些网页服务时。"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![]
    }

    async fn execute(&self, _arguments: Value) -> FunctionToolResult {
        match self.handler.list_sites() {
            Ok(result) => {
                let projects: Vec<Value> = result
                    .projects
                    .iter()
                    .map(|p| {
                        serde_json::json!({
                            "projectName": p.project_name,
                            "url": p.url,
                            "createdAt": p.created_at,
                        })
                    })
                    .collect();
                let count = projects.len();
                let out = serde_json::json!({
                    "username": result.username,
                    "rootUrl": result.url,
                    "projectCount": count,
                    "projects": projects,
                    "message": format!("共查询到 {} 个已发布的静态服务", count),
                });
                FunctionToolResult::success(out.to_string(), EXECUTOR_ID)
            }
            Err(e) => FunctionToolResult::failure(format!("error: 查询失败: {}", e), EXECUTOR_ID),
        }
    }
}

// ─── deletePublishedSite 工具 ───────────────────────────────

/// 删除已发布静态服务工具
///
/// 按项目名删除当前用户二级域名下已发布的静态服务项目。
pub struct DeletePublishedSiteTool {
    handler: Arc<dyn AgentSiteHandler>,
}

impl DeletePublishedSiteTool {
    pub fn new(handler: Arc<dyn AgentSiteHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for DeletePublishedSiteTool {
    fn name(&self) -> &str {
        "deletePublishedSite"
    }

    fn description(&self) -> &str {
        "删除当前用户已发布的在线静态服务（网页），按项目名删除，删除后对应访问地址立即失效且不可恢复。项目名可通过 listPublishedSites 工具查询获得。删除前应先向用户确认要删除的项目名。"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "projectName",
            "string",
            Some(true),
            "要删除的已发布项目名称（如 20260810_abcdef），可通过 listPublishedSites 查询获得",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let project_name = arguments
            .get("projectName")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();

        if project_name.is_empty() {
            return FunctionToolResult::failure("error: 项目名称不能为空", EXECUTOR_ID);
        }

        match self.handler.delete_site(&project_name) {
            Ok(()) => {
                let out = serde_json::json!({
                    "projectName": project_name,
                    "message": format!("已删除静态服务: {}", project_name),
                });
                FunctionToolResult::success(out.to_string(), EXECUTOR_ID)
            }
            Err(e) => FunctionToolResult::failure(format!("error: 删除失败: {}", e), EXECUTOR_ID),
        }
    }
}

// ─── 工具构建 ────────────────────────────────────────────────

/// 构建用户交互分类的全部工具
///
/// `ctx.ask_user_disabled`（无人值守自动化流程）时不注册 askUser：
/// 该流程没有用户在线回答，注册只会让智能体暂停空等。
pub fn build_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    let h = ctx.multi_channel_handler.clone();
    let mut tools: Vec<Arc<dyn FunctionTool>> = Vec::new();
    if !ctx.ask_user_disabled {
        tools.push(Arc::new(AskUserTool::new()));
    }
    tools.push(Arc::new(MultiChannelChatTool::new(h)));
    tools.push(Arc::new(OfferFileDownloadTool::new()));
    if let Some(ref agent_site_handler) = ctx.agent_site_handler {
        tools.push(Arc::new(PublishStaticSiteTool::new(agent_site_handler.clone())));
        tools.push(Arc::new(ListPublishedSitesTool::new(agent_site_handler.clone())));
        tools.push(Arc::new(DeletePublishedSiteTool::new(agent_site_handler.clone())));
    }
    tools
}
