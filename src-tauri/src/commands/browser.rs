//! 浏览器操作 Tauri 命令
//!
//! 提供前端调用的浏览器操作 IPC 命令，包括：
//! - 标签页管理（打开/关闭/列表/激活）
//! - 页面操作（导航/点击/输入/截图/滚动/获取文本/执行脚本）
//! - 元素选择（进入/退出选择模式/获取信息）
//! - webview 区域重定位

use std::sync::Arc;
use tauri::State;

use crab_chatagent::handler::{
    BrowserHandler, BrowserType, ElementInfo, TabInfo, WebviewArea,
};

use crate::config::AppState;

fn get_handler(state: &AppState) -> Result<Arc<dyn BrowserHandler>, String> {
    state.browser_handler.lock().unwrap().clone()
        .ok_or_else(|| "浏览器处理器未初始化".into())
}

/// 打开标签页
#[tauri::command]
pub async fn browser_open_tab(
    url: String,
    window_label: String,
    state: State<'_, AppState>,
) -> Result<TabInfo, String> {
    let handler = get_handler(&state)?;
    let tab_id = handler.open_tab(&url, &window_label)?;
    let tabs = handler.list_tabs()?;
    tabs.into_iter()
        .find(|t| t.tab_id == tab_id)
        .ok_or_else(|| "打开标签页后未找到对应信息".into())
}

/// 关闭标签页
#[tauri::command]
pub async fn browser_close_tab(
    tab_id: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    get_handler(&state)?.close_tab(&tab_id)
}

/// 列出所有标签页
#[tauri::command]
pub async fn browser_list_tabs(
    state: State<'_, AppState>,
) -> Result<Vec<TabInfo>, String> {
    get_handler(&state)?.list_tabs()
}

/// 激活标签页
#[tauri::command]
pub async fn browser_activate_tab(
    tab_id: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    get_handler(&state)?.activate_tab(&tab_id)
}

/// 重新定位 webview 区域
#[tauri::command]
pub async fn browser_relocate(
    area: WebviewArea,
    window_label: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    get_handler(&state)?.relocate(area, &window_label)
}

/// 导航到 URL
#[tauri::command]
pub async fn browser_navigate_to(
    tab_id: String,
    url: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    get_handler(&state)?.navigate_to(&tab_id, &url)
}

/// 点击元素
#[tauri::command]
pub async fn browser_click_element(
    tab_id: String,
    selector: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    get_handler(&state)?.click_element(&tab_id, &selector)
}

/// 输入文字
#[tauri::command]
pub async fn browser_type_text(
    tab_id: String,
    selector: String,
    text: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    get_handler(&state)?.type_text(&tab_id, &selector, &text)
}

/// 获取页面文本
#[tauri::command]
pub async fn browser_get_page_text(
    tab_id: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    get_handler(&state)?.get_page_text(&tab_id)
}

/// 执行 JavaScript
#[tauri::command]
pub async fn browser_execute_script(
    tab_id: String,
    script: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    get_handler(&state)?.execute_script(&tab_id, &script)
}

/// 截图
#[tauri::command]
pub async fn browser_take_screenshot(
    tab_id: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    get_handler(&state)?.take_screenshot(&tab_id)
}

/// 进入元素选择模式
#[tauri::command]
pub async fn browser_enter_pick_mode(
    tab_id: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    get_handler(&state)?.start_element_picker(&tab_id)
}

/// 退出元素选择模式
#[tauri::command]
pub async fn browser_exit_pick_mode(
    tab_id: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    get_handler(&state)?.stop_element_picker(&tab_id)
}

/// 获取元素信息
#[tauri::command]
pub async fn browser_get_element_info(
    tab_id: String,
    selector: String,
    state: State<'_, AppState>,
) -> Result<ElementInfo, String> {
    get_handler(&state)?.get_element_info(&tab_id, &selector)
}

/// 获取浏览器类型
#[tauri::command]
pub async fn browser_get_type(
    state: State<'_, AppState>,
) -> Result<BrowserType, String> {
    Ok(get_handler(&state)?.browser_type())
}

/// 停止截图流（仅 External 模式有效）
#[tauri::command]
pub async fn browser_stop_screencast(
    state: State<'_, AppState>,
) -> Result<(), String> {
    get_handler(&state)?.stop_screencast()
}
