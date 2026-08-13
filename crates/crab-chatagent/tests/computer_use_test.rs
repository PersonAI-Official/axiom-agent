//! 桌面控制工具测试
//!
//! 测试 AI 桌面控制工具的参数验证和工具构建逻辑。

use std::sync::Arc;

use serde_json::json;

use crab_chatagent::handler::{AccessibilityNode, ComputerUseHandler, Rect, WindowInfo};
use crab_chatmodel::FunctionTool;

// ─── Mock ComputerUseHandler ────────────────────────────────────────────

struct MockComputerUseHandler;

impl ComputerUseHandler for MockComputerUseHandler {
    fn get_desktop_tree(&self) -> Result<Vec<WindowInfo>, String> {
        Ok(vec![
            WindowInfo {
                window_id: "window-1".to_string(),
                title: "Mock Window 1".to_string(),
                app_name: "mock-app-1".to_string(),
                bounds: Rect {
                    x: 0,
                    y: 0,
                    width: 800,
                    height: 600,
                },
                focused: true,
            },
            WindowInfo {
                window_id: "window-2".to_string(),
                title: "Mock Window 2".to_string(),
                app_name: "mock-app-2".to_string(),
                bounds: Rect {
                    x: 100,
                    y: 100,
                    width: 1024,
                    height: 768,
                },
                focused: false,
            },
        ])
    }

    fn get_accessibility_tree(
        &self,
        _window_id: &str,
        _max_depth: Option<i32>,
    ) -> Result<AccessibilityNode, String> {
        Ok(AccessibilityNode {
            path: "window[0]".to_string(),
            role: "window".to_string(),
            name: "Mock Window".to_string(),
            value: None,
            description: "mock window description".to_string(),
            bounds: Some(Rect {
                x: 0,
                y: 0,
                width: 800,
                height: 600,
            }),
            children: vec![AccessibilityNode {
                path: "window[0]/pane[0]".to_string(),
                role: "pane".to_string(),
                name: "Main Pane".to_string(),
                value: None,
                description: "main pane".to_string(),
                bounds: Some(Rect {
                    x: 10,
                    y: 10,
                    width: 780,
                    height: 580,
                }),
                children: vec![AccessibilityNode {
                    path: "window[0]/pane[0]/button[0]".to_string(),
                    role: "button".to_string(),
                    name: "OK".to_string(),
                    value: None,
                    description: "ok button".to_string(),
                    bounds: Some(Rect {
                        x: 100,
                        y: 500,
                        width: 80,
                        height: 30,
                    }),
                    children: vec![],
                    actions: vec!["click".to_string()],
                    focused: false,
                    enabled: true,
                }],
                actions: vec!["focus".to_string()],
                focused: false,
                enabled: true,
            }],
            actions: vec!["focus".to_string(), "resize".to_string()],
            focused: true,
            enabled: true,
        })
    }

    fn find_elements(
        &self,
        _query: &str,
        _role: Option<&str>,
        _window_id: Option<&str>,
    ) -> Result<Vec<AccessibilityNode>, String> {
        Ok(vec![AccessibilityNode {
            path: "window[0]/pane[0]/button[0]".to_string(),
            role: "button".to_string(),
            name: "OK".to_string(),
            value: None,
            description: "ok button".to_string(),
            bounds: Some(Rect {
                x: 100,
                y: 500,
                width: 80,
                height: 30,
            }),
            children: vec![],
            actions: vec!["click".to_string()],
            focused: false,
            enabled: true,
        }])
    }

    fn click_element(&self, _element_path: &str, _offset: Option<(i32, i32)>) -> Result<(), String> {
        Ok(())
    }

    fn type_text(&self, _text: &str) -> Result<(), String> {
        Ok(())
    }

    fn keyboard_hotkey(&self, _keys: &[String]) -> Result<(), String> {
        Ok(())
    }

    fn keyboard_key_press(&self, _key: &str) -> Result<(), String> {
        Ok(())
    }

    fn scroll_element(
        &self,
        _element_path: &str,
        _direction: &str,
        _amount: i32,
    ) -> Result<(), String> {
        Ok(())
    }

    fn set_element_value(&self, _element_path: &str, _value: &str) -> Result<(), String> {
        Ok(())
    }

    fn activate_window(&self, _window_id: &str) -> Result<(), String> {
        Ok(())
    }

    fn right_click_element(&self, _element_path: &str) -> Result<(), String> {
        Ok(())
    }

    fn double_click_element(&self, _element_path: &str, _offset: Option<(i32, i32)>) -> Result<(), String> {
        Ok(())
    }

    fn mouse_move(&self, _x: i32, _y: i32) -> Result<(), String> {
        Ok(())
    }

    fn mouse_drag(&self, _from_x: i32, _from_y: i32, _to_x: i32, _to_y: i32) -> Result<(), String> {
        Ok(())
    }

    fn screen_bounds(&self) -> Option<Rect> {
        Some(Rect { x: 0, y: 0, width: 1920, height: 1080 })
    }

    fn screenshot(&self, _window_id: Option<&str>) -> Result<String, String> {
        Ok("data:image/png;base64,bW9jaw==".to_string())
    }
}

// ─── 直接构造工具进行测试 ────────────────────────────────────────────────

use crab_chatagent::tools::computer_use::*;

fn make_handler() -> Arc<dyn ComputerUseHandler> {
    Arc::new(MockComputerUseHandler)
}

fn build_all(handler: &Arc<dyn ComputerUseHandler>) -> Vec<Arc<dyn FunctionTool>> {
    let h = handler.clone();
    vec![
        Arc::new(GetDesktopTreeTool::new(h.clone())),
        Arc::new(GetAccessibilityTreeTool::new(h.clone())),
        Arc::new(FindElementsTool::new(h.clone())),
        Arc::new(ClickUIElementTool::new(h.clone())),
        Arc::new(TypeUITextTool::new(h.clone())),
        Arc::new(KeyboardHotkeyTool::new(h.clone())),
        Arc::new(KeyboardKeyPressTool::new(h.clone())),
        Arc::new(ScrollElementTool::new(h.clone())),
        Arc::new(SetElementValueTool::new(h.clone())),
        Arc::new(ActivateWindowTool::new(h.clone())),
        Arc::new(RightClickUIElementTool::new(h.clone())),
        Arc::new(DoubleClickUIElementTool::new(h.clone())),
        Arc::new(MouseMoveTool::new(h.clone())),
        Arc::new(MouseDragTool::new(h.clone())),
        Arc::new(TakeScreenshotTool::new(h.clone())),
    ]
}

// ─── 工具构建测试 ────────────────────────────────────────────────────────

#[test]
fn test_tool_count() {
    let handler = make_handler();
    let tools = build_all(&handler);
    assert_eq!(tools.len(), 15);
}

#[test]
fn test_tool_names() {
    let handler = make_handler();
    let tools = build_all(&handler);
    let names: Vec<&str> = tools.iter().map(|t| t.name()).collect();
    for name in &[
        "getDesktopTree",
        "getAccessibilityTree",
        "findElements",
        "clickUIElement",
        "typeUIText",
        "keyboardHotkey",
        "keyboardKeyPress",
        "scrollElement",
        "setElementValue",
        "activateWindow",
        "rightClickUIElement",
        "doubleClickUIElement",
        "mouseMove",
        "mouseDrag",
        "takeUIScreenshot",
    ] {
        assert!(names.contains(name), "missing tool: {}", name);
    }
}

#[test]
fn test_tool_descriptions_not_empty() {
    let handler = make_handler();
    let tools = build_all(&handler);
    for tool in &tools {
        assert!(
            !tool.description().is_empty(),
            "tool {} has empty description",
            tool.name()
        );
    }
}

// ─── 参数校验测试 ────────────────────────────────────────────────────────

#[tokio::test]
async fn test_get_accessibility_tree_empty_window_id() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "getAccessibilityTree").unwrap();
    let result = tool.execute(json!({"windowId": ""})).await;
    assert!(!result.success);
    assert!(result.result.contains("windowId"));
}

#[tokio::test]
async fn test_find_elements_empty_query() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "findElements").unwrap();
    let result = tool.execute(json!({"query": ""})).await;
    assert!(!result.success);
    assert!(result.result.contains("query"));
}

#[tokio::test]
async fn test_click_empty_path() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "clickUIElement").unwrap();
    let result = tool.execute(json!({"elementPath": ""})).await;
    assert!(!result.success);
    assert!(result.result.contains("elementPath"));
}

#[tokio::test]
async fn test_type_text_empty() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "typeUIText").unwrap();
    let result = tool.execute(json!({"text": ""})).await;
    assert!(!result.success);
    assert!(result.result.contains("text"));
}

#[tokio::test]
async fn test_keyboard_hotkey_empty() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "keyboardHotkey").unwrap();
    let result = tool.execute(json!({"keys": []})).await;
    assert!(!result.success);
    assert!(result.result.contains("keys"));
}

#[tokio::test]
async fn test_keyboard_key_press_empty() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "keyboardKeyPress").unwrap();
    let result = tool.execute(json!({"key": ""})).await;
    assert!(!result.success);
    assert!(result.result.contains("key"));
}

#[tokio::test]
async fn test_scroll_empty_path() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "scrollElement").unwrap();
    let result = tool.execute(json!({"elementPath": "", "direction": "up"})).await;
    assert!(!result.success);
    assert!(result.result.contains("elementPath"));
}

#[tokio::test]
async fn test_scroll_empty_direction() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "scrollElement").unwrap();
    let result = tool.execute(json!({"elementPath": "window[0]/button[0]", "direction": ""})).await;
    assert!(!result.success);
    assert!(result.result.contains("direction"));
}

#[tokio::test]
async fn test_scroll_invalid_direction() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "scrollElement").unwrap();
    let result = tool.execute(json!({"elementPath": "window[0]/button[0]", "direction": "invalid"})).await;
    assert!(!result.success);
    assert!(result.result.contains("up") || result.result.contains("down"));
}

#[tokio::test]
async fn test_set_value_empty_path() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "setElementValue").unwrap();
    let result = tool.execute(json!({"elementPath": "", "value": "test"})).await;
    assert!(!result.success);
    assert!(result.result.contains("elementPath"));
}

// ─── 正常路径测试 ────────────────────────────────────────────────────────

#[tokio::test]
async fn test_get_desktop_tree_success() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "getDesktopTree").unwrap();
    let result = tool.execute(json!({})).await;
    assert!(result.success);
    assert!(result.result.contains("window-1"));
    assert!(result.result.contains("Mock Window"));
}

#[tokio::test]
async fn test_get_accessibility_tree_success() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "getAccessibilityTree").unwrap();
    let result = tool.execute(json!({"windowId": "window-1"})).await;
    assert!(result.success);
    assert!(result.result.contains("window[0]"));
    assert!(result.result.contains("button"));
}

#[tokio::test]
async fn test_get_accessibility_tree_with_depth() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "getAccessibilityTree").unwrap();
    let result = tool.execute(json!({"windowId": "window-1", "depth": 2})).await;
    assert!(result.success);
}

#[tokio::test]
async fn test_find_elements_success() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "findElements").unwrap();
    let result = tool.execute(json!({"query": "OK"})).await;
    assert!(result.success);
    assert!(result.result.contains("button"));
}

#[tokio::test]
async fn test_find_elements_with_role() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "findElements").unwrap();
    let result = tool.execute(json!({"query": "OK", "role": "button"})).await;
    assert!(result.success);
}

#[tokio::test]
async fn test_click_success() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "clickUIElement").unwrap();
    let result = tool.execute(json!({"elementPath": "window[0]/button[0]"})).await;
    assert!(result.success);
}

#[tokio::test]
async fn test_type_text_success() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "typeUIText").unwrap();
    let result = tool.execute(json!({"text": "hello world"})).await;
    assert!(result.success);
}

#[tokio::test]
async fn test_keyboard_hotkey_success() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "keyboardHotkey").unwrap();
    let result = tool.execute(json!({"keys": ["ctrl", "c"]})).await;
    assert!(result.success);
}

#[tokio::test]
async fn test_keyboard_key_press_success() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "keyboardKeyPress").unwrap();
    let result = tool.execute(json!({"key": "enter"})).await;
    assert!(result.success);
    assert!(result.result.contains("enter"));
}

#[tokio::test]
async fn test_scroll_success() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "scrollElement").unwrap();
    let result = tool.execute(json!({"elementPath": "window[0]/list[0]", "direction": "down", "amount": 5})).await;
    assert!(result.success);
    assert!(result.result.contains("down"));
}

#[tokio::test]
async fn test_scroll_default_amount() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "scrollElement").unwrap();
    let result = tool.execute(json!({"elementPath": "window[0]/list[0]", "direction": "up"})).await;
    assert!(result.success);
}

#[tokio::test]
async fn test_set_value_success() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "setElementValue").unwrap();
    let result = tool.execute(json!({"elementPath": "window[0]/textfield[0]", "value": "new value"})).await;
    assert!(result.success);
}

// ─── 参数兼容性测试（snake_case 支持） ──────────────────────────────────

#[tokio::test]
async fn test_window_id_backward_compat() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "getAccessibilityTree").unwrap();
    let result = tool.execute(json!({"window_id": "window-1"})).await;
    assert!(result.success);
}

#[tokio::test]
async fn test_element_path_backward_compat() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "clickUIElement").unwrap();
    let result = tool.execute(json!({"element_path": "window[0]/button[0]"})).await;
    assert!(result.success);
}

// ─── 新增工具测试 ────────────────────────────────────────────────────────

#[tokio::test]
async fn test_activate_window_empty_id() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "activateWindow").unwrap();
    let result = tool.execute(json!({"windowId": ""})).await;
    assert!(!result.success);
    assert!(result.result.contains("windowId"));
}

#[tokio::test]
async fn test_activate_window_success() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "activateWindow").unwrap();
    let result = tool.execute(json!({"windowId": "window-1"})).await;
    assert!(result.success);
}

#[tokio::test]
async fn test_right_click_empty_path() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "rightClickUIElement").unwrap();
    let result = tool.execute(json!({"elementPath": ""})).await;
    assert!(!result.success);
    assert!(result.result.contains("elementPath"));
}

#[tokio::test]
async fn test_right_click_success() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "rightClickUIElement").unwrap();
    let result = tool.execute(json!({"elementPath": "window[0]/button[0]"})).await;
    assert!(result.success);
}

#[tokio::test]
async fn test_double_click_empty_path() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "doubleClickUIElement").unwrap();
    let result = tool.execute(json!({"elementPath": ""})).await;
    assert!(!result.success);
    assert!(result.result.contains("elementPath"));
}

#[tokio::test]
async fn test_double_click_success() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "doubleClickUIElement").unwrap();
    let result = tool.execute(json!({"elementPath": "window[0]/button[0]"})).await;
    assert!(result.success);
}

#[tokio::test]
async fn test_mouse_move_missing_params() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "mouseMove").unwrap();
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_mouse_move_success() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "mouseMove").unwrap();
    let result = tool.execute(json!({"x": 100, "y": 200})).await;
    assert!(result.success);
    assert!(result.result.contains("100"));
}

#[tokio::test]
async fn test_mouse_drag_missing_params() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "mouseDrag").unwrap();
    let result = tool.execute(json!({"fromX": 0})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_mouse_drag_success() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "mouseDrag").unwrap();
    let result = tool.execute(json!({"fromX": 0, "fromY": 0, "toX": 100, "toY": 100})).await;
    assert!(result.success);
}

#[tokio::test]
async fn test_take_screenshot_success() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "takeUIScreenshot").unwrap();
    let result = tool.execute(json!({})).await;
    assert!(result.success);
    assert_eq!(result.images.len(), 1);
    assert!(result.images[0].starts_with("data:image/png;base64,"));
}

#[tokio::test]
async fn test_take_screenshot_with_window() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "takeUIScreenshot").unwrap();
    let result = tool.execute(json!({"windowId": "window-1"})).await;
    assert!(result.success);
    assert_eq!(result.images.len(), 1);
}


#[tokio::test]
async fn test_mouse_move_out_of_bounds() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "mouseMove").unwrap();
    let result = tool.execute(json!({"x": -100, "y": -100})).await;
    assert!(!result.success);
    assert!(result.result.contains("超出屏幕范围"));
}

#[tokio::test]
async fn test_mouse_drag_out_of_bounds() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "mouseDrag").unwrap();
    let result = tool.execute(json!({"fromX": 0, "fromY": 0, "toX": 99999, "toY": 100})).await;
    assert!(!result.success);
    assert!(result.result.contains("超出屏幕范围"));
}

#[tokio::test]
async fn test_click_with_offset() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "clickUIElement").unwrap();
    let result = tool
        .execute(json!({"elementPath": "window[0]/edit[0]", "offsetX": 10, "offsetY": 5}))
        .await;
    assert!(result.success);
}

#[tokio::test]
async fn test_click_partial_offset_rejected() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "clickUIElement").unwrap();
    let result = tool
        .execute(json!({"elementPath": "window[0]/edit[0]", "offsetX": 10}))
        .await;
    assert!(!result.success);
    assert!(result.result.contains("offsetX 和 offsetY"));
}

#[tokio::test]
async fn test_double_click_with_offset() {
    let tools = build_all(&make_handler());
    let tool = tools.iter().find(|t| t.name() == "doubleClickUIElement").unwrap();
    let result = tool
        .execute(json!({"elementPath": "window[0]/edit[0]", "offsetX": 30, "offsetY": 8}))
        .await;
    assert!(result.success);
}
