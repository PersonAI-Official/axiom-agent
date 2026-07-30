//! 浏览器操作工具模块
//!
//! 对应 Java: `tools/instance/browser/` 包
//!
//! 提供通过 CDP 协议控制浏览器的能力。

use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde_json::Value;

use crate::handler::BrowserHandler;
use crate::tools::ToolBuildContext;

const EXECUTOR_ID: &str = "browser";

/// 构建浏览器工具列表
pub fn build_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    let handler = match &ctx.browser_handler {
        Some(h) => h.clone(),
        None => return Vec::new(),
    };
    vec![
        Arc::new(OpenTabTool::new(handler.clone(), ctx.browser_window_label.clone())),
        Arc::new(CloseTabTool::new(handler.clone())),
        Arc::new(ListTabsTool::new(handler.clone())),
        Arc::new(ClickElementTool::new(handler.clone())),
        Arc::new(TakeScreenshotTool::new(handler.clone())),
        Arc::new(NavigateToTool::new(handler.clone())),
        Arc::new(ScrollToTool::new(handler.clone())),
        Arc::new(TypeTextTool::new(handler.clone())),
        Arc::new(GetPageTextTool::new(handler.clone())),
        Arc::new(ExecuteScriptTool::new(handler.clone())),
        Arc::new(GetElementInfoTool::new(handler)),
    ]
}

// ─── openTab ────────────────────────────────────────────────────────────

pub struct OpenTabTool {
    handler: Arc<dyn BrowserHandler>,
    window_label: String,
}

impl OpenTabTool {
    pub fn new(handler: Arc<dyn BrowserHandler>, window_label: String) -> Self {
        Self { handler, window_label }
    }
}

#[async_trait::async_trait]
impl FunctionTool for OpenTabTool {
    fn name(&self) -> &str { "openTab" }
    fn description(&self) -> &str { "打开指定 URL 的网页标签页" }
    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new("url", "string", Some(true), "要打开的网页 URL")]
    }
    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let url = arguments.get("url").and_then(|v| v.as_str()).unwrap_or("");
        let url = url.trim().trim_matches('`');
        if url.is_empty() {
            return FunctionToolResult::failure("url 不能为空", EXECUTOR_ID);
        }
        match self.handler.open_tab(url, &self.window_label) {
            Ok(tab_id) => FunctionToolResult::success(format!("标签页已打开: {}", tab_id), EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(format!("打开标签页失败: {}", e), EXECUTOR_ID),
        }
    }
}

// ─── closeTab ───────────────────────────────────────────────────────────

pub struct CloseTabTool {
    handler: Arc<dyn BrowserHandler>,
}

impl CloseTabTool {
    pub fn new(handler: Arc<dyn BrowserHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for CloseTabTool {
    fn name(&self) -> &str { "closeTab" }
    fn description(&self) -> &str { "关闭指定标签页" }
    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new("tabId", "string", Some(true), "要关闭的标签页 ID")]
    }
    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let tab_id = arguments.get("tabId").or_else(|| arguments.get("tab_id")).and_then(|v| v.as_str()).unwrap_or("");
        match self.handler.close_tab(tab_id) {
            Ok(_) => FunctionToolResult::success("标签页已关闭", EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(format!("关闭标签页失败: {}", e), EXECUTOR_ID),
        }
    }
}

// ─── listTabs ───────────────────────────────────────────────────────────

pub struct ListTabsTool {
    handler: Arc<dyn BrowserHandler>,
}

impl ListTabsTool {
    pub fn new(handler: Arc<dyn BrowserHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ListTabsTool {
    fn name(&self) -> &str { "listTabs" }
    fn description(&self) -> &str { "列出当前所有打开的标签页" }
    fn parameters(&self) -> Vec<FunctionToolParam> { Vec::new() }
    async fn execute(&self, _arguments: Value) -> FunctionToolResult {
        match self.handler.list_tabs() {
            Ok(tabs) => {
                let json = serde_json::to_string(&tabs).unwrap_or_default();
                FunctionToolResult::success(json, EXECUTOR_ID)
            }
            Err(e) => FunctionToolResult::failure(format!("列出标签页失败: {}", e), EXECUTOR_ID),
        }
    }
}

// ─── clickElement ───────────────────────────────────────────────────────

pub struct ClickElementTool {
    handler: Arc<dyn BrowserHandler>,
}

impl ClickElementTool {
    pub fn new(handler: Arc<dyn BrowserHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ClickElementTool {
    fn name(&self) -> &str { "clickElement" }
    fn description(&self) -> &str { "点击页面上的元素" }
    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("tabId", "string", Some(true), "标签页 ID"),
            FunctionToolParam::new("selector", "string", Some(true), "CSS 选择器"),
        ]
    }
    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let tab_id = arguments.get("tabId").or_else(|| arguments.get("tab_id")).and_then(|v| v.as_str()).unwrap_or("");
        let selector = arguments.get("selector").and_then(|v| v.as_str()).unwrap_or("");
        match self.handler.click_element(tab_id, selector) {
            Ok(_) => FunctionToolResult::success("元素已点击", EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(format!("点击失败: {}", e), EXECUTOR_ID),
        }
    }
}

// ─── takeScreenshot ─────────────────────────────────────────────────────

pub struct TakeScreenshotTool {
    handler: Arc<dyn BrowserHandler>,
}

impl TakeScreenshotTool {
    pub fn new(handler: Arc<dyn BrowserHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for TakeScreenshotTool {
    fn name(&self) -> &str { "takeScreenshot" }
    fn description(&self) -> &str { "对页面进行截图，截图将以图片形式返回供查看" }
    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new("tabId", "string", Some(true), "标签页 ID")]
    }
    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let tab_id = arguments.get("tabId").or_else(|| arguments.get("tab_id")).and_then(|v| v.as_str()).unwrap_or("");
        match self.handler.take_screenshot(tab_id) {
            Ok(data) => FunctionToolResult::success("已加载截图到上下文", EXECUTOR_ID).with_images(vec![data]),
            Err(e) => FunctionToolResult::failure(format!("截图失败: {}", e), EXECUTOR_ID),
        }
    }
}

// ─── navigateTo ─────────────────────────────────────────────────────────

pub struct NavigateToTool {
    handler: Arc<dyn BrowserHandler>,
}

impl NavigateToTool {
    pub fn new(handler: Arc<dyn BrowserHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for NavigateToTool {
    fn name(&self) -> &str { "navigateTo" }
    fn description(&self) -> &str { "导航标签页到指定 URL" }
    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("tabId", "string", Some(true), "标签页 ID"),
            FunctionToolParam::new("url", "string", Some(true), "目标 URL"),
        ]
    }
    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let tab_id = arguments.get("tabId").or_else(|| arguments.get("tab_id")).and_then(|v| v.as_str()).unwrap_or("");
        let url = arguments.get("url").and_then(|v| v.as_str()).unwrap_or("");
        let url = url.trim().trim_matches('`');
        if url.is_empty() {
            return FunctionToolResult::failure("url 不能为空", EXECUTOR_ID);
        }
        match self.handler.navigate_to(tab_id, url) {
            Ok(_) => FunctionToolResult::success("导航成功", EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(format!("导航失败: {}", e), EXECUTOR_ID),
        }
    }
}

// ─── scrollTo ───────────────────────────────────────────────────────────

pub struct ScrollToTool {
    handler: Arc<dyn BrowserHandler>,
}

impl ScrollToTool {
    pub fn new(handler: Arc<dyn BrowserHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ScrollToTool {
    fn name(&self) -> &str { "scrollTo" }
    fn description(&self) -> &str { "滚动页面到指定坐标" }
    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("tabId", "string", Some(true), "标签页 ID"),
            FunctionToolParam::new("x", "number", Some(true), "水平滚动位置"),
            FunctionToolParam::new("y", "number", Some(true), "垂直滚动位置"),
        ]
    }
    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let tab_id = arguments.get("tabId").or_else(|| arguments.get("tab_id")).and_then(|v| v.as_str()).unwrap_or("");
        let x = arguments.get("x").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
        let y = arguments.get("y").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
        match self.handler.scroll_to(tab_id, x, y) {
            Ok(_) => FunctionToolResult::success(format!("已滚动到 ({}, {})", x, y), EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(format!("滚动失败: {}", e), EXECUTOR_ID),
        }
    }
}

// ─── typeText ───────────────────────────────────────────────────────────

pub struct TypeTextTool {
    handler: Arc<dyn BrowserHandler>,
}

impl TypeTextTool {
    pub fn new(handler: Arc<dyn BrowserHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for TypeTextTool {
    fn name(&self) -> &str { "typeText" }
    fn description(&self) -> &str { "在输入框中输入文字" }
    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("tabId", "string", Some(true), "标签页 ID"),
            FunctionToolParam::new("selector", "string", Some(true), "目标输入框的 CSS 选择器"),
            FunctionToolParam::new("text", "string", Some(true), "要输入的文字"),
        ]
    }
    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let tab_id = arguments.get("tabId").or_else(|| arguments.get("tab_id")).and_then(|v| v.as_str()).unwrap_or("");
        let selector = arguments.get("selector").and_then(|v| v.as_str()).unwrap_or("");
        let text = arguments.get("text").and_then(|v| v.as_str()).unwrap_or("");
        if selector.is_empty() {
            return FunctionToolResult::failure("selector 不能为空", EXECUTOR_ID);
        }
        match self.handler.type_text(tab_id, selector, text) {
            Ok(_) => FunctionToolResult::success("文字已输入", EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(format!("输入失败: {}", e), EXECUTOR_ID),
        }
    }
}

// ─── getPageText ────────────────────────────────────────────────────────

pub struct GetPageTextTool {
    handler: Arc<dyn BrowserHandler>,
}

impl GetPageTextTool {
    pub fn new(handler: Arc<dyn BrowserHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for GetPageTextTool {
    fn name(&self) -> &str { "getPageText" }
    fn description(&self) -> &str { "获取页面文本内容" }
    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new("tabId", "string", Some(true), "标签页 ID")]
    }
    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let tab_id = arguments.get("tabId").or_else(|| arguments.get("tab_id")).and_then(|v| v.as_str()).unwrap_or("");
        match self.handler.get_page_text(tab_id) {
            Ok(text) => FunctionToolResult::success(text, EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(format!("获取页面文本失败: {}", e), EXECUTOR_ID),
        }
    }
}

// ─── executeScript ──────────────────────────────────────────────────────

pub struct ExecuteScriptTool {
    handler: Arc<dyn BrowserHandler>,
}

impl ExecuteScriptTool {
    pub fn new(handler: Arc<dyn BrowserHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ExecuteScriptTool {
    fn name(&self) -> &str { "executeScript" }
    fn description(&self) -> &str { "在页面中执行 JavaScript 并返回结果" }
    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("tabId", "string", Some(true), "标签页 ID"),
            FunctionToolParam::new("script", "string", Some(true), "要执行的 JavaScript 代码"),
        ]
    }
    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let tab_id = arguments.get("tabId").or_else(|| arguments.get("tab_id")).and_then(|v| v.as_str()).unwrap_or("");
        let script = arguments.get("script").and_then(|v| v.as_str()).unwrap_or("");
        if script.is_empty() {
            return FunctionToolResult::failure("script 不能为空", EXECUTOR_ID);
        }
        match self.handler.execute_script(tab_id, script) {
            Ok(result) => FunctionToolResult::success(result, EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(format!("执行脚本失败: {}", e), EXECUTOR_ID),
        }
    }
}

// ─── getElementInfo ─────────────────────────────────────────────────────

pub struct GetElementInfoTool {
    handler: Arc<dyn BrowserHandler>,
}

impl GetElementInfoTool {
    pub fn new(handler: Arc<dyn BrowserHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for GetElementInfoTool {
    fn name(&self) -> &str { "getElementInfo" }
    fn description(&self) -> &str { "获取页面元素的详细信息（标签名、文本、属性、位置等）" }
    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("tabId", "string", Some(true), "标签页 ID"),
            FunctionToolParam::new("selector", "string", Some(true), "CSS 选择器"),
        ]
    }
    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let tab_id = arguments.get("tabId").or_else(|| arguments.get("tab_id")).and_then(|v| v.as_str()).unwrap_or("");
        let selector = arguments.get("selector").and_then(|v| v.as_str()).unwrap_or("");
        if selector.is_empty() {
            return FunctionToolResult::failure("selector 不能为空", EXECUTOR_ID);
        }
        match self.handler.get_element_info(tab_id, selector) {
            Ok(info) => {
                let json = serde_json::to_string(&info).unwrap_or_default();
                FunctionToolResult::success(json, EXECUTOR_ID)
            }
            Err(e) => FunctionToolResult::failure(format!("获取元素信息失败: {}", e), EXECUTOR_ID),
        }
    }
}


// ─── 测试 ───────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use serde_json::json;
    use crate::handler::{BrowserType, ElementInfo, ElementRect, TabInfo};

    struct MockBrowserHandler;

    impl BrowserHandler for MockBrowserHandler {
        fn browser_type(&self) -> BrowserType { BrowserType::Embedded }
        fn open_tab(&self, url: &str, _window_label: &str) -> Result<String, String> { Ok(format!("tab-{}", url)) }
        fn close_tab(&self, _tab_id: &str) -> Result<(), String> { Ok(()) }
        fn list_tabs(&self) -> Result<Vec<TabInfo>, String> { Ok(vec![]) }
        fn click_element(&self, _tab_id: &str, _selector: &str) -> Result<(), String> { Ok(()) }
        fn take_screenshot(&self, _tab_id: &str) -> Result<String, String> { Ok("base64".into()) }
        fn navigate_to(&self, _tab_id: &str, _url: &str) -> Result<(), String> { Ok(()) }
        fn scroll_to(&self, _tab_id: &str, _x: i32, _y: i32) -> Result<(), String> { Ok(()) }
        fn type_text(&self, _tab_id: &str, _selector: &str, _text: &str) -> Result<(), String> { Ok(()) }
        fn get_page_text(&self, _tab_id: &str) -> Result<String, String> { Ok("page".into()) }
        fn execute_script(&self, _tab_id: &str, _script: &str) -> Result<String, String> { Ok("result".into()) }
        fn start_element_picker(&self, _tab_id: &str) -> Result<(), String> { Ok(()) }
        fn stop_element_picker(&self, _tab_id: &str) -> Result<(), String> { Ok(()) }
        fn get_element_info(&self, _tab_id: &str, _selector: &str) -> Result<ElementInfo, String> {
            Ok(ElementInfo {
                selector: "#test".into(), tag_name: "div".into(), text: "hello".into(),
                attributes: HashMap::new(),
                bounding_rect: ElementRect { x: 0.0, y: 0.0, width: 100.0, height: 50.0 },
            })
        }
        fn activate_tab(&self, _tab_id: &str) -> Result<(), String> { Ok(()) }
        fn relocate(&self, _area: crate::handler::WebviewArea, _window_label: &str) -> Result<(), String> { Ok(()) }
    }

    fn make_handler() -> Arc<dyn BrowserHandler> {
        Arc::new(MockBrowserHandler)
    }

    fn build_all(handler: &Arc<dyn BrowserHandler>) -> Vec<Arc<dyn FunctionTool>> {
        let h = handler.clone();
        vec![
            Arc::new(OpenTabTool::new(h.clone(), "main".into())),
            Arc::new(CloseTabTool::new(h.clone())),
            Arc::new(ListTabsTool::new(h.clone())),
            Arc::new(ClickElementTool::new(h.clone())),
            Arc::new(TakeScreenshotTool::new(h.clone())),
            Arc::new(NavigateToTool::new(h.clone())),
            Arc::new(ScrollToTool::new(h.clone())),
            Arc::new(TypeTextTool::new(h.clone())),
            Arc::new(GetPageTextTool::new(h.clone())),
            Arc::new(ExecuteScriptTool::new(h.clone())),
            Arc::new(GetElementInfoTool::new(h.clone())),
        ]
    }

    #[test]
    fn test_tool_count() {
        let handler = make_handler();
        let tools = build_all(&handler);
        assert_eq!(tools.len(), 11);
    }

    #[test]
    fn test_tool_names() {
        let handler = make_handler();
        let tools = build_all(&handler);
        let names: Vec<&str> = tools.iter().map(|t| t.name()).collect();
        for name in &["openTab", "closeTab", "listTabs", "clickElement", "takeScreenshot",
                       "navigateTo", "scrollTo", "typeText", "getPageText", "executeScript", "getElementInfo"] {
            assert!(names.contains(name), "missing tool: {}", name);
        }
    }

    #[test]
    fn test_tool_descriptions_not_empty() {
        let handler = make_handler();
        let tools = build_all(&handler);
        for tool in &tools {
            assert!(!tool.description().is_empty(), "tool {} has empty description", tool.name());
        }
    }

    #[tokio::test]
    async fn test_navigate_to_empty_url() {
        let tools = build_all(&make_handler());
        let tool = tools.iter().find(|t| t.name() == "navigateTo").unwrap();
        let result = tool.execute(json!({"tabId": "tab1", "url": ""})).await;
        assert!(!result.success);
        assert!(result.result.contains("url"));
    }

    #[tokio::test]
    async fn test_navigate_to_success() {
        let tools = build_all(&make_handler());
        let tool = tools.iter().find(|t| t.name() == "navigateTo").unwrap();
        let result = tool.execute(json!({"tabId": "tab1", "url": "https://example.com"})).await;
        assert!(result.success);
    }

    #[tokio::test]
    async fn test_type_text_empty_selector() {
        let tools = build_all(&make_handler());
        let tool = tools.iter().find(|t| t.name() == "typeText").unwrap();
        let result = tool.execute(json!({"tabId": "tab1", "selector": "", "text": "hello"})).await;
        assert!(!result.success);
        assert!(result.result.contains("selector"));
    }

    #[tokio::test]
    async fn test_execute_script_empty_script() {
        let tools = build_all(&make_handler());
        let tool = tools.iter().find(|t| t.name() == "executeScript").unwrap();
        let result = tool.execute(json!({"tabId": "tab1", "script": ""})).await;
        assert!(!result.success);
        assert!(result.result.contains("script"));
    }

    #[tokio::test]
    async fn test_get_element_info_empty_selector() {
        let tools = build_all(&make_handler());
        let tool = tools.iter().find(|t| t.name() == "getElementInfo").unwrap();
        let result = tool.execute(json!({"tabId": "tab1", "selector": ""})).await;
        assert!(!result.success);
        assert!(result.result.contains("selector"));
    }

    #[tokio::test]
    async fn test_tab_id_backward_compat_close_tab() {
        let tools = build_all(&make_handler());
        let tool = tools.iter().find(|t| t.name() == "closeTab").unwrap();
        let result = tool.execute(json!({"tab_id": "tab1"})).await;
        assert!(result.success);
    }

    #[tokio::test]
    async fn test_tab_id_backward_compat_navigate() {
        let tools = build_all(&make_handler());
        let tool = tools.iter().find(|t| t.name() == "navigateTo").unwrap();
        let result = tool.execute(json!({"tab_id": "tab1", "url": "https://example.com"})).await;
        assert!(result.success);
    }

    #[tokio::test]
    async fn test_tab_id_backward_compat_screenshot() {
        let tools = build_all(&make_handler());
        let tool = tools.iter().find(|t| t.name() == "takeScreenshot").unwrap();
        let result = tool.execute(json!({"tab_id": "tab1"})).await;
        assert!(result.success);
    }

    #[tokio::test]
    async fn test_tab_id_backward_compat_click() {
        let tools = build_all(&make_handler());
        let tool = tools.iter().find(|t| t.name() == "clickElement").unwrap();
        let result = tool.execute(json!({"tab_id": "tab1", "selector": "#btn"})).await;
        assert!(result.success);
    }

    #[tokio::test]
    async fn test_tab_id_backward_compat_scroll() {
        let tools = build_all(&make_handler());
        let tool = tools.iter().find(|t| t.name() == "scrollTo").unwrap();
        let result = tool.execute(json!({"tab_id": "tab1", "x": 100, "y": 200})).await;
        assert!(result.success);
    }

    #[tokio::test]
    async fn test_tab_id_backward_compat_type_text() {
        let tools = build_all(&make_handler());
        let tool = tools.iter().find(|t| t.name() == "typeText").unwrap();
        let result = tool.execute(json!({"tab_id": "tab1", "selector": "#input", "text": "hi"})).await;
        assert!(result.success);
    }

    #[tokio::test]
    async fn test_tab_id_backward_compat_get_page_text() {
        let tools = build_all(&make_handler());
        let tool = tools.iter().find(|t| t.name() == "getPageText").unwrap();
        let result = tool.execute(json!({"tab_id": "tab1"})).await;
        assert!(result.success);
    }

    #[tokio::test]
    async fn test_tab_id_backward_compat_execute_script() {
        let tools = build_all(&make_handler());
        let tool = tools.iter().find(|t| t.name() == "executeScript").unwrap();
        let result = tool.execute(json!({"tab_id": "tab1", "script": "return 1"})).await;
        assert!(result.success);
    }

    #[tokio::test]
    async fn test_tab_id_backward_compat_get_element_info() {
        let tools = build_all(&make_handler());
        let tool = tools.iter().find(|t| t.name() == "getElementInfo").unwrap();
        let result = tool.execute(json!({"tab_id": "tab1", "selector": "#el"})).await;
        assert!(result.success);
    }
}