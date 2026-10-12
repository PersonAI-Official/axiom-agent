//! 网络访问工具模块
//!
//! 对应 Java: `tools/instance/http/` 包
//!
//! 提供 HTTP 请求执行、网页内容抓取和互联网搜索能力。

use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde_json::Value;

use crate::handler::{HttpExecHandler, SearchClient, WebFetchHandler};
use crate::tools::ToolBuildContext;
use crate::util::memory_text::truncate_with_hint;

const EXECUTOR_ID: &str = "http";

/// httpRequest 响应体返回给模型的最大字符数（保留头部）
const HTTP_BODY_MAX_CHARS: usize = 8_000;

/// fetchWebPage 网页文本返回给模型的最大字符数（保留头部）
const WEB_PAGE_MAX_CHARS: usize = 30_000;

/// 构建网络访问工具列表
pub fn build_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    let mut tools: Vec<Arc<dyn FunctionTool>> = Vec::new();

    if let Some(ref http_handler) = ctx.http_handler {
        tools.push(Arc::new(HttpRequestTool::new(http_handler.clone())));
    }

    if let Some(ref fetch_handler) = ctx.web_fetch_handler {
        tools.push(Arc::new(FetchWebPageTool::new(fetch_handler.clone())));
    }

    if let Some(ref search_client) = ctx.search_client {
        tools.push(Arc::new(SearchWebTool::new(search_client.clone())));
    }

    tools
}

// ─── httpRequest 工具 ────────────────────────────────────────

pub struct HttpRequestTool {
    handler: Arc<dyn HttpExecHandler>,
}

impl HttpRequestTool {
    pub fn new(handler: Arc<dyn HttpExecHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for HttpRequestTool {
    fn name(&self) -> &str { "httpRequest" }
    fn description(&self) -> &str { "发送 HTTP 请求并返回响应结果；响应体最长返回 8000 字符，超出自动截断" }
    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("method", "string", Some(true), "请求方法: GET/POST/PUT/DELETE"),
            FunctionToolParam::new("url", "string", Some(true), "请求 URL"),
            FunctionToolParam::new("headers", "object", Some(false), "请求头 JSON 对象"),
            FunctionToolParam::new("params", "object", Some(false), "查询参数 JSON 对象"),
            FunctionToolParam::new("body", "string", Some(false), "请求体内容"),
        ]
    }
    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let method = arguments.get("method").and_then(|v| v.as_str()).unwrap_or("GET");
        let url = arguments.get("url").and_then(|v| v.as_str()).unwrap_or("");
        if url.is_empty() {
            return FunctionToolResult::failure("url 不能为空", EXECUTOR_ID);
        }

        let headers = arguments.get("headers").and_then(|v| v.as_object());
        let params = arguments.get("params").and_then(|v| v.as_object());
        let body = arguments.get("body").and_then(|v| v.as_str());

        let response = self.handler.execute(method, url, headers, params, body);

        let body = truncate_with_hint(
            &response.body,
            HTTP_BODY_MAX_CHARS,
            "[提示] 响应体过长，已截断；请改用更精确的请求（分页参数、Range 头等）获取所需数据",
        );

        let mut result = serde_json::Map::new();
        result.insert("statusCode".to_string(), Value::Number(response.status_code.into()));
        result.insert("body".to_string(), Value::String(body));
        result.insert("headers".to_string(), serde_json::to_value(&response.headers).unwrap_or_default());

        FunctionToolResult::success(
            serde_json::Value::Object(result).to_string(),
            EXECUTOR_ID,
        )
    }
}

// ─── fetchWebPage 工具 ───────────────────────────────────────

pub struct FetchWebPageTool {
    handler: Arc<dyn WebFetchHandler>,
}

impl FetchWebPageTool {
    pub fn new(handler: Arc<dyn WebFetchHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for FetchWebPageTool {
    fn name(&self) -> &str { "fetchWebPage" }
    fn description(&self) -> &str { "抓取指定 URL 网页并转换为可读文本；已知网址、需要获取页面正文内容时优先使用，比浏览器工具更轻量高效；正文最长返回 30000 字符，超出自动截断" }
    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new("url", "string", Some(true), "要抓取的网页 URL")]
    }
    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let url = arguments.get("url").and_then(|v| v.as_str()).unwrap_or("");
        if url.is_empty() {
            return FunctionToolResult::failure("url 不能为空", EXECUTOR_ID);
        }
        match self.handler.fetch(url) {
            Ok(text) => FunctionToolResult::success(
                truncate_with_hint(
                    &text,
                    WEB_PAGE_MAX_CHARS,
                    "[提示] 网页内容过长，已截断；可用更具体的正文 URL 重试",
                ),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(format!("抓取网页失败: {}", e), EXECUTOR_ID),
        }
    }
}

// ─── searchWeb 工具 ──────────────────────────────────────────

pub struct SearchWebTool {
    client: Arc<dyn SearchClient>,
}

impl SearchWebTool {
    pub fn new(client: Arc<dyn SearchClient>) -> Self {
        Self { client }
    }
}

#[async_trait::async_trait]
impl FunctionTool for SearchWebTool {
    fn name(&self) -> &str { "searchWeb" }
    fn description(&self) -> &str { "在互联网上搜索信息；查询知识、新闻、技术文档等首选，无需打开浏览器，直接返回搜索结果摘要与链接" }
    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("query", "string", Some(true), "搜索关键词"),
            FunctionToolParam::new("limit", "number", Some(false), "返回结果数量，默认 5"),
        ]
    }
    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let query = arguments.get("query").and_then(|v| v.as_str()).unwrap_or("");
        if query.is_empty() {
            return FunctionToolResult::failure("query 不能为空", EXECUTOR_ID);
        }
        let limit = arguments.get("limit").and_then(|v| {
            v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse::<u64>().ok()))
        }).unwrap_or(5) as usize;
        let results = self.client.search(query, limit);
        let json = serde_json::to_string(&results).unwrap_or_default();
        FunctionToolResult::success(json, EXECUTOR_ID)
    }
}
