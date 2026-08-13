//! 桌面控制工具模块
//!
//! 提供通过操作系统无障碍 API（Accessibility Tree）控制桌面的能力。
//! 包含感知类工具（读取结构树）和操作类工具（与元素交互）。

use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde_json::Value;

use crate::handler::ComputerUseHandler;
use crate::tools::ToolBuildContext;

const EXECUTOR_ID: &str = "computer_use";

/// 解析可选的元素内坐标偏移（offsetX/offsetY 必须成对出现）
fn parse_offset(arguments: &Value) -> Result<Option<(i32, i32)>, String> {
    let x = arguments
        .get("offsetX")
        .or_else(|| arguments.get("offset_x"))
        .and_then(|v| v.as_i64());
    let y = arguments
        .get("offsetY")
        .or_else(|| arguments.get("offset_y"))
        .and_then(|v| v.as_i64());
    match (x, y) {
        (None, None) => Ok(None),
        (Some(x), Some(y)) => Ok(Some((x as i32, y as i32))),
        _ => Err("offsetX 和 offsetY 必须同时提供且为数字".to_string()),
    }
}

/// 校验屏幕坐标是否越界（handler 不支持查询屏幕边界时跳过）
fn validate_screen_coords(handler: &Arc<dyn ComputerUseHandler>, coords: &[(i32, i32)]) -> Result<(), String> {
    let Some(bounds) = handler.screen_bounds() else { return Ok(()) };
    let right = bounds.x + bounds.width;
    let bottom = bounds.y + bounds.height;
    for &(x, y) in coords {
        if x < bounds.x || x >= right || y < bounds.y || y >= bottom {
            return Err(format!(
                "坐标 ({}, {}) 超出屏幕范围 ({}, {}) - ({}, {})",
                x, y, bounds.x, bounds.y, right - 1, bottom - 1
            ));
        }
    }
    Ok(())
}

/// 构建桌面控制工具列表
pub fn build_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    let handler = match &ctx.computer_use_handler {
        Some(h) => h.clone(),
        None => return Vec::new(),
    };
    build_tools_internal(&handler)
}

/// 构建桌面控制工具列表（内部使用，接受 handler 引用）
pub fn build_tools_internal(handler: &Arc<dyn ComputerUseHandler>) -> Vec<Arc<dyn FunctionTool>> {
    vec![
        Arc::new(GetDesktopTreeTool::new(handler.clone())),
        Arc::new(GetAccessibilityTreeTool::new(handler.clone())),
        Arc::new(FindElementsTool::new(handler.clone())),
        Arc::new(ClickUIElementTool::new(handler.clone())),
        Arc::new(TypeUITextTool::new(handler.clone())),
        Arc::new(KeyboardHotkeyTool::new(handler.clone())),
        Arc::new(KeyboardKeyPressTool::new(handler.clone())),
        Arc::new(ScrollElementTool::new(handler.clone())),
        Arc::new(SetElementValueTool::new(handler.clone())),
        Arc::new(ActivateWindowTool::new(handler.clone())),
        Arc::new(RightClickUIElementTool::new(handler.clone())),
        Arc::new(DoubleClickUIElementTool::new(handler.clone())),
        Arc::new(MouseMoveTool::new(handler.clone())),
        Arc::new(MouseDragTool::new(handler.clone())),
        Arc::new(TakeScreenshotTool::new(handler.clone())),
    ]
}

// ─── getDesktopTree ────────────────────────────────────────────────────

/// 获取桌面顶层窗口列表
pub struct GetDesktopTreeTool {
    handler: Arc<dyn ComputerUseHandler>,
}

impl GetDesktopTreeTool {
    pub fn new(handler: Arc<dyn ComputerUseHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for GetDesktopTreeTool {
    fn name(&self) -> &str {
        "getDesktopTree"
    }

    fn description(&self) -> &str {
        "获取桌面顶层窗口列表，返回所有可见窗口的信息（标题、应用名、位置等）"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        Vec::new()
    }

    async fn execute(&self, _arguments: Value) -> FunctionToolResult {
        match self.handler.get_desktop_tree() {
            Ok(windows) => {
                let json = serde_json::to_string_pretty(&windows).unwrap_or_default();
                FunctionToolResult::success(json, EXECUTOR_ID)
            }
            Err(e) => FunctionToolResult::failure(format!("获取窗口列表失败: {}", e), EXECUTOR_ID),
        }
    }
}

// ─── getAccessibilityTree ──────────────────────────────────────────────

/// 获取指定窗口的无障碍结构树
pub struct GetAccessibilityTreeTool {
    handler: Arc<dyn ComputerUseHandler>,
}

impl GetAccessibilityTreeTool {
    pub fn new(handler: Arc<dyn ComputerUseHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for GetAccessibilityTreeTool {
    fn name(&self) -> &str {
        "getAccessibilityTree"
    }

    fn description(&self) -> &str {
        "获取指定窗口的无障碍结构树，返回 UI 元素的角色、名称、值、位置等结构化信息。元素路径锚定窗口句柄（hwnd: 前缀），但窗口内界面变化（弹窗、菜单开合等）后仍可能漂移失效，执行操作前建议先用 findElements 重新定位目标元素"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("windowId", "string", Some(true), "窗口唯一标识"),
            FunctionToolParam::new(
                "depth",
                "number",
                Some(false),
                "最大遍历深度，默认为 3",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let window_id = arguments
            .get("windowId")
            .or_else(|| arguments.get("window_id"))
            .and_then(|v| v.as_str())
            .unwrap_or("");

        if window_id.is_empty() {
            return FunctionToolResult::failure("windowId 不能为空", EXECUTOR_ID);
        }

        let max_depth = arguments
            .get("depth")
            .and_then(|v| v.as_i64())
            .map(|v| v as i32);

        match self.handler.get_accessibility_tree(window_id, max_depth) {
            Ok(tree) => {
                let json = serde_json::to_string_pretty(&tree).unwrap_or_default();
                FunctionToolResult::success(json, EXECUTOR_ID)
            }
            Err(e) => FunctionToolResult::failure(format!("获取结构树失败: {}", e), EXECUTOR_ID),
        }
    }
}

// ─── findElements ──────────────────────────────────────────────────────

/// 按角色/名称/文本模糊搜索 UI 元素
pub struct FindElementsTool {
    handler: Arc<dyn ComputerUseHandler>,
}

impl FindElementsTool {
    pub fn new(handler: Arc<dyn ComputerUseHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for FindElementsTool {
    fn name(&self) -> &str {
        "findElements"
    }

    fn description(&self) -> &str {
        "按角色、名称或文本模糊搜索 UI 元素，返回匹配的元素列表"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("query", "string", Some(true), "搜索关键字"),
            FunctionToolParam::new("role", "string", Some(false), "角色过滤，如 button, textfield"),
            FunctionToolParam::new("windowId", "string", Some(false), "窗口范围限制"),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let query = arguments
            .get("query")
            .and_then(|v| v.as_str())
            .unwrap_or("");

        if query.is_empty() {
            return FunctionToolResult::failure("query 不能为空", EXECUTOR_ID);
        }

        let role = arguments.get("role").and_then(|v| v.as_str());
        let window_id = arguments
            .get("windowId")
            .or_else(|| arguments.get("window_id"))
            .and_then(|v| v.as_str());

        match self.handler.find_elements(query, role, window_id) {
            Ok(elements) => {
                let json = serde_json::to_string_pretty(&elements).unwrap_or_default();
                FunctionToolResult::success(json, EXECUTOR_ID)
            }
            Err(e) => FunctionToolResult::failure(format!("搜索元素失败: {}", e), EXECUTOR_ID),
        }
    }
}

// ─── clickUIElement ──────────────────────────────────────────────────────

/// 点击指定无障碍元素
pub struct ClickUIElementTool {
    handler: Arc<dyn ComputerUseHandler>,
}

impl ClickUIElementTool {
    pub fn new(handler: Arc<dyn ComputerUseHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ClickUIElementTool {
    fn name(&self) -> &str {
        "clickUIElement"
    }

    fn description(&self) -> &str {
        "点击指定的无障碍元素（按钮、链接等）"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "elementPath",
                "string",
                Some(true),
                "元素的无障碍路径",
            ),
            FunctionToolParam::new(
                "offsetX",
                "number",
                Some(false),
                "相对元素左上角的 X 偏移，与 offsetY 成对提供，缺省点击元素中心",
            ),
            FunctionToolParam::new(
                "offsetY",
                "number",
                Some(false),
                "相对元素左上角的 Y 偏移，与 offsetX 成对提供，缺省点击元素中心",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let element_path = arguments
            .get("elementPath")
            .or_else(|| arguments.get("element_path"))
            .and_then(|v| v.as_str())
            .unwrap_or("");

        if element_path.is_empty() {
            return FunctionToolResult::failure("elementPath 不能为空", EXECUTOR_ID);
        }

        let offset = match parse_offset(&arguments) {
            Ok(o) => o,
            Err(e) => return FunctionToolResult::failure(e, EXECUTOR_ID),
        };

        match self.handler.click_element(element_path, offset) {
            Ok(_) => FunctionToolResult::success("元素已点击", EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(format!("点击失败: {}", e), EXECUTOR_ID),
        }
    }
}

// ─── typeUIText ──────────────────────────────────────────────────────────

/// 向焦点元素输入文字
pub struct TypeUITextTool {
    handler: Arc<dyn ComputerUseHandler>,
}

impl TypeUITextTool {
    pub fn new(handler: Arc<dyn ComputerUseHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for TypeUITextTool {
    fn name(&self) -> &str {
        "typeUIText"
    }

    fn description(&self) -> &str {
        "向当前焦点元素输入文字"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new("text", "string", Some(true), "要输入的文字")]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let text = arguments
            .get("text")
            .and_then(|v| v.as_str())
            .unwrap_or("");

        if text.is_empty() {
            return FunctionToolResult::failure("text 不能为空", EXECUTOR_ID);
        }

        match self.handler.type_text(text) {
            Ok(_) => FunctionToolResult::success("文字已输入", EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(format!("输入失败: {}", e), EXECUTOR_ID),
        }
    }
}

// ─── keyboardHotkey ────────────────────────────────────────────────────

/// 按下组合键
pub struct KeyboardHotkeyTool {
    handler: Arc<dyn ComputerUseHandler>,
}

impl KeyboardHotkeyTool {
    pub fn new(handler: Arc<dyn ComputerUseHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for KeyboardHotkeyTool {
    fn name(&self) -> &str {
        "keyboardHotkey"
    }

    fn description(&self) -> &str {
        "按下组合键，如 Ctrl+C 复制、Ctrl+V 粘贴"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "keys",
            "array",
            Some(true),
            "按键列表，如 [\"ctrl\", \"c\"] 表示 Ctrl+C",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let keys: Vec<String> = arguments
            .get("keys")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();

        if keys.is_empty() {
            return FunctionToolResult::failure("keys 不能为空", EXECUTOR_ID);
        }

        match self.handler.keyboard_hotkey(&keys) {
            Ok(_) => FunctionToolResult::success("组合键已按下", EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(format!("按键失败: {}", e), EXECUTOR_ID),
        }
    }
}

// ─── keyboardKeyPress ──────────────────────────────────────────────────

/// 按下单个键
pub struct KeyboardKeyPressTool {
    handler: Arc<dyn ComputerUseHandler>,
}

impl KeyboardKeyPressTool {
    pub fn new(handler: Arc<dyn ComputerUseHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for KeyboardKeyPressTool {
    fn name(&self) -> &str {
        "keyboardKeyPress"
    }

    fn description(&self) -> &str {
        "按下单个键，如 enter、tab、escape"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "key",
            "string",
            Some(true),
            "按键名称，如 \"enter\", \"tab\", \"escape\"",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let key = arguments
            .get("key")
            .and_then(|v| v.as_str())
            .unwrap_or("");

        if key.is_empty() {
            return FunctionToolResult::failure("key 不能为空", EXECUTOR_ID);
        }

        match self.handler.keyboard_key_press(key) {
            Ok(_) => FunctionToolResult::success(format!("已按下 {} 键", key), EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(format!("按键失败: {}", e), EXECUTOR_ID),
        }
    }
}

// ─── scrollElement ─────────────────────────────────────────────────────

/// 滚动指定元素
pub struct ScrollElementTool {
    handler: Arc<dyn ComputerUseHandler>,
}

impl ScrollElementTool {
    pub fn new(handler: Arc<dyn ComputerUseHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ScrollElementTool {
    fn name(&self) -> &str {
        "scrollElement"
    }

    fn description(&self) -> &str {
        "滚动指定的无障碍元素（列表、文本区域等）"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "elementPath",
                "string",
                Some(true),
                "元素的无障碍路径",
            ),
            FunctionToolParam::new(
                "direction",
                "string",
                Some(true),
                "滚动方向：up, down, left, right",
            ),
            FunctionToolParam::new("amount", "number", Some(false), "滚动量，默认为 3"),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let element_path = arguments
            .get("elementPath")
            .or_else(|| arguments.get("element_path"))
            .and_then(|v| v.as_str())
            .unwrap_or("");

        if element_path.is_empty() {
            return FunctionToolResult::failure("elementPath 不能为空", EXECUTOR_ID);
        }

        let direction = arguments
            .get("direction")
            .and_then(|v| v.as_str())
            .unwrap_or("");

        if direction.is_empty() {
            return FunctionToolResult::failure("direction 不能为空", EXECUTOR_ID);
        }

        // 验证方向值
        if !["up", "down", "left", "right"].contains(&direction) {
            return FunctionToolResult::failure(
                "direction 必须是 up, down, left, right 之一",
                EXECUTOR_ID,
            );
        }

        let amount = arguments
            .get("amount")
            .and_then(|v| v.as_i64())
            .unwrap_or(3) as i32;

        match self.handler.scroll_element(element_path, direction, amount) {
            Ok(_) => FunctionToolResult::success(
                format!("已{}滚动 {} 个单位", direction, amount),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(format!("滚动失败: {}", e), EXECUTOR_ID),
        }
    }
}

// ─── setElementValue ───────────────────────────────────────────────────

/// 设置元素的值
pub struct SetElementValueTool {
    handler: Arc<dyn ComputerUseHandler>,
}

impl SetElementValueTool {
    pub fn new(handler: Arc<dyn ComputerUseHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for SetElementValueTool {
    fn name(&self) -> &str {
        "setElementValue"
    }

    fn description(&self) -> &str {
        "设置元素的值（如文本框内容、滑块位置等）"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "elementPath",
                "string",
                Some(true),
                "元素的无障碍路径",
            ),
            FunctionToolParam::new("value", "string", Some(true), "要设置的值"),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let element_path = arguments
            .get("elementPath")
            .or_else(|| arguments.get("element_path"))
            .and_then(|v| v.as_str())
            .unwrap_or("");

        if element_path.is_empty() {
            return FunctionToolResult::failure("elementPath 不能为空", EXECUTOR_ID);
        }

        let value = arguments
            .get("value")
            .and_then(|v| v.as_str())
            .unwrap_or("");

        match self.handler.set_element_value(element_path, value) {
            Ok(_) => FunctionToolResult::success("元素值已设置", EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(format!("设置值失败: {}", e), EXECUTOR_ID),
        }
    }
}

// ─── activateWindow ────────────────────────────────────────────────────

/// 激活指定窗口到前台
pub struct ActivateWindowTool {
    handler: Arc<dyn ComputerUseHandler>,
}

impl ActivateWindowTool {
    pub fn new(handler: Arc<dyn ComputerUseHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ActivateWindowTool {
    fn name(&self) -> &str {
        "activateWindow"
    }

    fn description(&self) -> &str {
        "将指定窗口激活到前台并获取焦点，对窗口进行键盘输入前应先调用此工具"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new("windowId", "string", Some(true), "窗口唯一标识")]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let window_id = arguments
            .get("windowId")
            .or_else(|| arguments.get("window_id"))
            .and_then(|v| v.as_str())
            .unwrap_or("");

        if window_id.is_empty() {
            return FunctionToolResult::failure("windowId 不能为空", EXECUTOR_ID);
        }

        match self.handler.activate_window(window_id) {
            Ok(_) => FunctionToolResult::success("窗口已激活到前台", EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(format!("激活窗口失败: {}", e), EXECUTOR_ID),
        }
    }
}

// ─── rightClickUIElement ───────────────────────────────────────────────

/// 右键点击指定无障碍元素
pub struct RightClickUIElementTool {
    handler: Arc<dyn ComputerUseHandler>,
}

impl RightClickUIElementTool {
    pub fn new(handler: Arc<dyn ComputerUseHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for RightClickUIElementTool {
    fn name(&self) -> &str {
        "rightClickUIElement"
    }

    fn description(&self) -> &str {
        "右键点击指定的无障碍元素，用于弹出上下文菜单"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "elementPath",
            "string",
            Some(true),
            "元素的无障碍路径",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let element_path = arguments
            .get("elementPath")
            .or_else(|| arguments.get("element_path"))
            .and_then(|v| v.as_str())
            .unwrap_or("");

        if element_path.is_empty() {
            return FunctionToolResult::failure("elementPath 不能为空", EXECUTOR_ID);
        }

        match self.handler.right_click_element(element_path) {
            Ok(_) => FunctionToolResult::success("元素已右键点击", EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(format!("右键点击失败: {}", e), EXECUTOR_ID),
        }
    }
}

// ─── doubleClickUIElement ──────────────────────────────────────────────

/// 双击指定无障碍元素
pub struct DoubleClickUIElementTool {
    handler: Arc<dyn ComputerUseHandler>,
}

impl DoubleClickUIElementTool {
    pub fn new(handler: Arc<dyn ComputerUseHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for DoubleClickUIElementTool {
    fn name(&self) -> &str {
        "doubleClickUIElement"
    }

    fn description(&self) -> &str {
        "双击指定的无障碍元素（如打开文件、选中单词等）"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "elementPath",
                "string",
                Some(true),
                "元素的无障碍路径",
            ),
            FunctionToolParam::new(
                "offsetX",
                "number",
                Some(false),
                "相对元素左上角的 X 偏移，与 offsetY 成对提供，缺省双击元素中心",
            ),
            FunctionToolParam::new(
                "offsetY",
                "number",
                Some(false),
                "相对元素左上角的 Y 偏移，与 offsetX 成对提供，缺省双击元素中心",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let element_path = arguments
            .get("elementPath")
            .or_else(|| arguments.get("element_path"))
            .and_then(|v| v.as_str())
            .unwrap_or("");

        if element_path.is_empty() {
            return FunctionToolResult::failure("elementPath 不能为空", EXECUTOR_ID);
        }

        let offset = match parse_offset(&arguments) {
            Ok(o) => o,
            Err(e) => return FunctionToolResult::failure(e, EXECUTOR_ID),
        };

        match self.handler.double_click_element(element_path, offset) {
            Ok(_) => FunctionToolResult::success("元素已双击", EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(format!("双击失败: {}", e), EXECUTOR_ID),
        }
    }
}

// ─── mouseMove ─────────────────────────────────────────────────────────

/// 移动鼠标到指定屏幕坐标
pub struct MouseMoveTool {
    handler: Arc<dyn ComputerUseHandler>,
}

impl MouseMoveTool {
    pub fn new(handler: Arc<dyn ComputerUseHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for MouseMoveTool {
    fn name(&self) -> &str {
        "mouseMove"
    }

    fn description(&self) -> &str {
        "移动鼠标到指定屏幕坐标（不点击），可用于触发悬停效果；坐标超出屏幕范围会报错"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("x", "number", Some(true), "屏幕 X 坐标"),
            FunctionToolParam::new("y", "number", Some(true), "屏幕 Y 坐标"),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let x = arguments.get("x").and_then(|v| v.as_i64());
        let y = arguments.get("y").and_then(|v| v.as_i64());
        let (x, y) = match (x, y) {
            (Some(x), Some(y)) => (x as i32, y as i32),
            _ => return FunctionToolResult::failure("x 和 y 不能为空且必须是数字", EXECUTOR_ID),
        };

        if let Err(e) = validate_screen_coords(&self.handler, &[(x, y)]) {
            return FunctionToolResult::failure(e, EXECUTOR_ID);
        }

        match self.handler.mouse_move(x, y) {
            Ok(_) => FunctionToolResult::success(format!("鼠标已移动到 ({}, {})", x, y), EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(format!("移动鼠标失败: {}", e), EXECUTOR_ID),
        }
    }
}

// ─── mouseDrag ─────────────────────────────────────────────────────────

/// 鼠标左键拖拽
pub struct MouseDragTool {
    handler: Arc<dyn ComputerUseHandler>,
}

impl MouseDragTool {
    pub fn new(handler: Arc<dyn ComputerUseHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for MouseDragTool {
    fn name(&self) -> &str {
        "mouseDrag"
    }

    fn description(&self) -> &str {
        "鼠标左键拖拽：从起点坐标按住左键移动到终点坐标后释放，用于拖放、框选等操作；坐标基于全局屏幕，作用于当前光标下的窗口，坐标超出屏幕范围会报错"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("fromX", "number", Some(true), "拖拽起点屏幕 X 坐标"),
            FunctionToolParam::new("fromY", "number", Some(true), "拖拽起点屏幕 Y 坐标"),
            FunctionToolParam::new("toX", "number", Some(true), "拖拽终点屏幕 X 坐标"),
            FunctionToolParam::new("toY", "number", Some(true), "拖拽终点屏幕 Y 坐标"),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let get = |names: [&str; 2]| {
            names
                .iter()
                .find_map(|n| arguments.get(n).and_then(|v| v.as_i64()))
                .map(|v| v as i32)
        };
        let (from_x, from_y, to_x, to_y) = match (
            get(["fromX", "from_x"]),
            get(["fromY", "from_y"]),
            get(["toX", "to_x"]),
            get(["toY", "to_y"]),
        ) {
            (Some(a), Some(b), Some(c), Some(d)) => (a, b, c, d),
            _ => {
                return FunctionToolResult::failure(
                    "fromX、fromY、toX、toY 不能为空且必须是数字",
                    EXECUTOR_ID,
                )
            }
        };

        if let Err(e) = validate_screen_coords(&self.handler, &[(from_x, from_y), (to_x, to_y)]) {
            return FunctionToolResult::failure(e, EXECUTOR_ID);
        }

        match self.handler.mouse_drag(from_x, from_y, to_x, to_y) {
            Ok(_) => FunctionToolResult::success(
                format!("已拖拽 ({}, {}) 到 ({}, {})", from_x, from_y, to_x, to_y),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(format!("拖拽失败: {}", e), EXECUTOR_ID),
        }
    }
}

// ─── takeUIScreenshot ────────────────────────────────────────────────────

/// 截取屏幕截图并加载到上下文
pub struct TakeScreenshotTool {
    handler: Arc<dyn ComputerUseHandler>,
}

impl TakeScreenshotTool {
    pub fn new(handler: Arc<dyn ComputerUseHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for TakeScreenshotTool {
    fn name(&self) -> &str {
        "takeUIScreenshot"
    }

    fn description(&self) -> &str {
        "截取屏幕截图并加载到上下文，加载后即可直接看到屏幕内容；传入 windowId 时截取指定窗口，否则截取整个屏幕；截图会自动压缩（不超过 80KB），分辨率可能降低"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "windowId",
            "string",
            Some(false),
            "窗口唯一标识，不传则截取整个屏幕",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let window_id = arguments
            .get("windowId")
            .or_else(|| arguments.get("window_id"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty());

        match self.handler.screenshot(window_id) {
            Ok(data_url) => {
                let scope = if window_id.is_some() { "窗口" } else { "屏幕" };
                FunctionToolResult::success(format!("已加载{}截图到上下文", scope), EXECUTOR_ID)
                    .with_images(vec![data_url])
            }
            Err(e) => FunctionToolResult::failure(format!("截图失败: {}", e), EXECUTOR_ID),
        }
    }
}
