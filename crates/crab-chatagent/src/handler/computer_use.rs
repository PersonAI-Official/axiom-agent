//! 桌面控制处理器模块
//!
//! 提供通过操作系统无障碍 API（Accessibility Tree）控制桌面的能力。
//! 支持读取 UI 元素结构树和与元素交互。

use serde::{Deserialize, Serialize};

/// 无障碍节点（结构树中的一个元素）
///
/// 对应操作系统无障碍 API 中的一个 UI 元素，
/// 包含角色、名称、值、边界等信息。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccessibilityNode {
    /// 唯一路径标识，如 "window[0]/pane[1]/button[2]"
    pub path: String,
    /// 角色：button, textfield, checkbox, menu, list...
    pub role: String,
    /// 名称/标签
    pub name: String,
    /// 当前值
    pub value: Option<String>,
    /// 描述信息
    pub description: String,
    /// 屏幕坐标边界
    pub bounds: Option<Rect>,
    /// 子节点
    pub children: Vec<AccessibilityNode>,
    /// 可用操作列表
    pub actions: Vec<String>,
    /// 是否聚焦
    pub focused: bool,
    /// 是否可用
    pub enabled: bool,
}

/// 屏幕坐标矩形
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// 窗口信息
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowInfo {
    /// 窗口唯一标识
    pub window_id: String,
    /// 窗口标题
    pub title: String,
    /// 应用名称
    pub app_name: String,
    /// 窗口边界
    pub bounds: Rect,
    /// 是否为焦点窗口
    pub focused: bool,
}

/// 桌面控制处理器
///
/// 提供通过操作系统无障碍 API 读取 UI 结构树和与元素交互的能力。
/// 由上层模块（如 Tauri 应用）提供具体实现并注入。
pub trait ComputerUseHandler: Send + Sync {
    /// 获取桌面顶层窗口列表
    fn get_desktop_tree(&self) -> Result<Vec<WindowInfo>, String>;

    /// 获取指定窗口的无障碍结构树
    ///
    /// # 参数
    /// - `window_id` - 窗口唯一标识
    /// - `max_depth` - 最大遍历深度，None 表示不限制
    fn get_accessibility_tree(
        &self,
        window_id: &str,
        max_depth: Option<i32>,
    ) -> Result<AccessibilityNode, String>;

    /// 按角色/名称/文本模糊搜索 UI 元素
    ///
    /// # 参数
    /// - `query` - 搜索关键字
    /// - `role` - 可选的角色过滤
    /// - `window_id` - 可选的窗口范围限制
    fn find_elements(
        &self,
        query: &str,
        role: Option<&str>,
        window_id: Option<&str>,
    ) -> Result<Vec<AccessibilityNode>, String>;

    /// 点击指定无障碍元素
    ///
    /// # 参数
    /// - `element_path` - 元素的无障碍路径
    fn click_element(&self, element_path: &str) -> Result<(), String>;

    /// 向焦点元素输入文字
    ///
    /// # 参数
    /// - `text` - 要输入的文字
    fn type_text(&self, text: &str) -> Result<(), String>;

    /// 按下组合键
    ///
    /// # 参数
    /// - `keys` - 按键列表，如 ["ctrl", "c"]
    fn keyboard_hotkey(&self, keys: &[String]) -> Result<(), String>;

    /// 按下单个键
    ///
    /// # 参数
    /// - `key` - 按键名称，如 "enter", "tab", "escape"
    fn keyboard_key_press(&self, key: &str) -> Result<(), String>;

    /// 滚动指定元素
    ///
    /// # 参数
    /// - `element_path` - 元素的无障碍路径
    /// - `direction` - 滚动方向：up, down, left, right
    /// - `amount` - 滚动量
    fn scroll_element(
        &self,
        element_path: &str,
        direction: &str,
        amount: i32,
    ) -> Result<(), String>;

    /// 设置元素的值
    ///
    /// # 参数
    /// - `element_path` - 元素的无障碍路径
    /// - `value` - 要设置的值
    fn set_element_value(&self, element_path: &str, value: &str) -> Result<(), String>;
}
