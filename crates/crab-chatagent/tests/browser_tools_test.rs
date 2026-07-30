//! 浏览器工具测试
//!
//! 测试 AI 浏览器工具的参数验证和工具构建逻辑。

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::json;

use crab_chatagent::handler::{
    BrowserHandler, BrowserType, ElementInfo, ElementRect, TabInfo, WebviewArea,
};
use crab_chatmodel::FunctionTool;

// ─── Mock BrowserHandler ────────────────────────────────────────────────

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
    fn relocate(&self, _area: WebviewArea, _window_label: &str) -> Result<(), String> { Ok(()) }
}

// ─── 直接构造工具进行测试，不通过 ToolBuildContext ────────────────────────

use crab_chatagent::tools::browser::*;

fn make_handler() -> Arc<dyn BrowserHandler> {
    Arc::new(MockBrowserHandler)
}

// ─── 工具构建测试 ────────────────────────────────────────────────────────

#[test]
fn test_no_handler_returns_empty() {
    // 直接测试 build_tools 在无 handler 时返回空
    // 这需要完整的 ToolBuildContext，暂且跳过集成测试
}

#[test]
fn test_tool_count() {
    let handler = make_handler();
    let tools: Vec<Arc<dyn FunctionTool>> = build_tools_internal(&handler);
    assert_eq!(tools.len(), 11);
}

#[test]
fn test_tool_names() {
    let handler = make_handler();
    let tools = build_tools_internal(&handler);
    let names: Vec<&str> = tools.iter().map(|t| t.name()).collect();
    for name in &["openTab", "closeTab", "listTabs", "clickElement", "takeScreenshot",
                   "navigateTo", "scrollTo", "typeText", "getPageText", "executeScript", "getElementInfo"] {
        assert!(names.contains(name), "missing tool: {}", name);
    }
}

#[test]
fn test_tool_descriptions_not_empty() {
    let handler = make_handler();
    let tools = build_tools_internal(&handler);
    for tool in &tools {
        assert!(!tool.description().is_empty(), "tool {} has empty description", tool.name());
    }
}

// ─── navigateTo 参数验证 ─────────────────────────────────────────────────

#[tokio::test]
async fn test_navigate_to_empty_url() {
    let tools = build_tools_internal(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "navigateTo").unwrap();
    let result = tool.execute(json!({"tabId": "tab1", "url": ""})).await;
    assert!(!result.success);
    assert!(result.result.contains("url"));
}

#[tokio::test]
async fn test_navigate_to_success() {
    let tools = build_tools_internal(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "navigateTo").unwrap();
    let result = tool.execute(json!({"tabId": "tab1", "url": "https://example.com"})).await;
    assert!(result.success);
}

// ─── typeText 参数验证 ───────────────────────────────────────────────────

#[tokio::test]
async fn test_type_text_empty_selector() {
    let tools = build_tools_internal(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "typeText").unwrap();
    let result = tool.execute(json!({"tabId": "tab1", "selector": "", "text": "hello"})).await;
    assert!(!result.success);
    assert!(result.result.contains("selector"));
}

// ─── executeScript 参数验证 ──────────────────────────────────────────────

#[tokio::test]
async fn test_execute_script_empty_script() {
    let tools = build_tools_internal(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "executeScript").unwrap();
    let result = tool.execute(json!({"tabId": "tab1", "script": ""})).await;
    assert!(!result.success);
    assert!(result.result.contains("script"));
}

// ─── takeScreenshot 多模态图片结果 ────────────────────────────────────────

#[tokio::test]
async fn test_take_screenshot_returns_image_not_base64_text() {
    let tools = build_tools_internal(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "takeScreenshot").unwrap();
    let result = tool.execute(json!({"tabId": "tab1"})).await;
    assert!(result.success);
    assert!(!result.result.contains("base64"), "截图 base64 不应作为文本结果返回");
    assert_eq!(result.images, vec!["base64".to_string()]);
}

// ─── getElementInfo 参数验证 ─────────────────────────────────────────────

#[tokio::test]
async fn test_get_element_info_empty_selector() {
    let tools = build_tools_internal(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "getElementInfo").unwrap();
    let result = tool.execute(json!({"tabId": "tab1", "selector": ""})).await;
    assert!(!result.success);
    assert!(result.result.contains("selector"));
}

// ─── 辅助函数：直接构建工具列表（不依赖 ToolBuildContext） ────────────────

fn build_tools_internal(handler: &Arc<dyn BrowserHandler>) -> Vec<Arc<dyn FunctionTool>> {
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
