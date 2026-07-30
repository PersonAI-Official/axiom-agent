//! 浏览器操作处理器模块
//!
//! 对应 Java: `browser/BrowserManagerHandler`
//!
//! 提供浏览器标签页管理和网页操作能力，通过 CDP (Chrome DevTools Protocol) 实现。
//! 支持智能体与用户协同操作浏览器：AI 操作直观可见，用户可选元素发送给 AI。
use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// 浏览器标签页信息
///
/// 对应 Java: `browser/TabInfo`
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TabInfo {
    /// 标签页唯一标识
    pub tab_id: String,
    /// 标签页 URL
    pub url: String,
    /// 标签页标题
    pub title: String,
    /// 是否为活动标签页
    pub active: bool,
}

/// 浏览器操作处理器
///
/// 对应 Java: `browser/BrowserManagerHandler`
///
/// 提供浏览器标签页的打开、关闭、列表及网页元素操作能力。
/// 由上层模块（如 Tauri 应用）提供具体实现并注入。
pub trait BrowserHandler: Send + Sync {
    /// 打开网页并返回标签页 ID
    ///
    /// # 参数
    /// - `url` - 要打开的网页 URL
    ///
    /// # 返回
    /// 标签页 ID
    fn open_tab(&self, url: &str, window_label: &str) -> Result<String, String>;

    /// 关闭指定标签页
    ///
    /// # 参数
    /// - `tab_id` - 标签页 ID
    fn close_tab(&self, tab_id: &str) -> Result<(), String>;

    /// 列出所有打开的标签页
    fn list_tabs(&self) -> Result<Vec<TabInfo>, String>;

    /// 点击网页元素
    ///
    /// # 参数
    /// - `tab_id` - 标签页 ID
    /// - `selector` - CSS 选择器
    fn click_element(&self, tab_id: &str, selector: &str) -> Result<(), String>;

    /// 对标签页截图
    ///
    /// # 参数
    /// - `tab_id` - 标签页 ID
    ///
    /// # 返回
    /// Base64 编码的 PNG 图片数据
    fn take_screenshot(&self, tab_id: &str) -> Result<String, String>;

    /// 返回浏览器类型
    fn browser_type(&self) -> BrowserType;

    /// 导航到指定 URL
    fn navigate_to(&self, tab_id: &str, url: &str) -> Result<(), String>;

    /// 滚动页面到指定坐标
    fn scroll_to(&self, tab_id: &str, x: i32, y: i32) -> Result<(), String>;

    /// 在输入框中输入文字
    fn type_text(&self, tab_id: &str, selector: &str, text: &str) -> Result<(), String>;

    /// 获取页面文本内容
    fn get_page_text(&self, tab_id: &str) -> Result<String, String>;

    /// 执行 JavaScript 并返回结果
    fn execute_script(&self, tab_id: &str, script: &str) -> Result<String, String>;

    /// 启动元素选择模式
    fn start_element_picker(&self, tab_id: &str) -> Result<(), String>;

    /// 停止元素选择模式
    fn stop_element_picker(&self, tab_id: &str) -> Result<(), String>;

    /// 获取元素详细信息
    fn get_element_info(&self, tab_id: &str, selector: &str) -> Result<ElementInfo, String>;

    /// 激活指定标签页（将其设为活动标签页）
    fn activate_tab(&self, tab_id: &str) -> Result<(), String>;

    /// 重新定位 webview 区域（内嵌模式）或刷新截图（外部模式）
    ///
    /// # 参数
    /// - `area` - webview 显示区域（逻辑像素坐标，相对于调用方窗口）
    /// - `window_label` - 调用方窗口 label，内嵌模式下仅对属于该窗口的标签页生效
    fn relocate(&self, area: WebviewArea, window_label: &str) -> Result<(), String>;

    /// 停止截图流（仅 External 模式有效）
    ///
    /// 当浏览器面板关闭时，前端应调用此方法停止截图流
    fn stop_screencast(&self) -> Result<(), String> {
        Ok(())
    }
}

// ─── 浏览器类型 ────────────────────────────────────────────────────────

/// 浏览器类型
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BrowserType {
    /// Windows 内嵌 WebView
    Embedded,
    /// Mac / 备用 CDP 外部浏览器
    External,
}

// ─── 元素信息 ──────────────────────────────────────────────────────────

/// 元素信息
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ElementInfo {
    /// CSS 选择器
    pub selector: String,
    /// 标签名
    pub tag_name: String,
    /// 元素文本内容
    pub text: String,
    /// 元素属性
    pub attributes: HashMap<String, String>,
    /// 元素边界矩形
    pub bounding_rect: ElementRect,
}

/// 元素边界矩形
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ElementRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// webview 区域（逻辑像素坐标）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebviewArea {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// 用户选中的元素（发送到对话框）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserSelectedElement {
    /// CSS 选择器
    pub selector: String,
    /// 元素 className
    #[serde(default)]
    pub class_name: String,
    /// DOM 层级路径（包含每级 className）
    #[serde(default)]
    pub dom_path: String,
    /// 页面 URL
    pub page_url: String,
    /// 页面标题
    pub page_title: String,
    /// 元素截图 Base64
    pub screenshot_base64: String,
    /// 用户备注
    pub note: String,
    /// 时间戳
    pub timestamp: i64,
}
