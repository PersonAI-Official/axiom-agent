//! Windows 桌面控制处理器实现
//!
//! 通过 Windows UI Automation (UIA) COM 接口实现无障碍结构树读取和元素交互。

use crab_chatagent::handler::computer_use::{AccessibilityNode, ComputerUseHandler, Rect, WindowInfo};
use windows::core::{BSTR, Interface};
use windows::Win32::Foundation::{GetLastError, HWND, LPARAM, POINT};
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
    SRCCOPY,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationInvokePattern,
    IUIAutomationScrollPattern, IUIAutomationTreeWalker, IUIAutomationValuePattern,
    UIA_InvokePatternId, UIA_ScrollPatternId, UIA_ValuePatternId,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_KEYUP, MOUSEINPUT, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_MOVE,
    MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, VIRTUAL_KEY, VK_BACK,
    VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_LWIN, VK_MENU,
    VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, DrawIconEx, EnumWindows, GetCursorInfo, GetCursorPos, GetForegroundWindow,
    GetIconInfo, GetSystemMetrics, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId,
    IsIconic, IsWindowVisible, SetForegroundWindow, ShowWindow, CURSORINFO, CURSOR_SHOWING,
    DI_NORMAL, ICONINFO, PW_RENDERFULLCONTENT, SM_CXSCREEN, SM_CYSCREEN, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_RESTORE,
};

pub struct WindowsComputerUseHandler;

impl WindowsComputerUseHandler {
    pub fn new() -> Self {
        Self
    }

    fn ensure_com(&self) {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    }

    fn create_automation(&self) -> Result<IUIAutomation, String> {
        self.ensure_com();
        unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }
            .map_err(|e| format!("UI Automation 初始化失败: {}", e))
    }

    fn try_get_value_pattern(&self, element: &IUIAutomationElement) -> Option<IUIAutomationValuePattern> {
        unsafe {
            let unknown = element.GetCurrentPattern(UIA_ValuePatternId).ok()?;
            Interface::cast(&unknown).ok()
        }
    }

    fn try_get_invoke_pattern(&self, element: &IUIAutomationElement) -> Option<IUIAutomationInvokePattern> {
        unsafe {
            let unknown = element.GetCurrentPattern(UIA_InvokePatternId).ok()?;
            Interface::cast(&unknown).ok()
        }
    }

    fn try_get_scroll_pattern(&self, element: &IUIAutomationElement) -> Option<IUIAutomationScrollPattern> {
        unsafe {
            let unknown = element.GetCurrentPattern(UIA_ScrollPatternId).ok()?;
            Interface::cast(&unknown).ok()
        }
    }

    /// 从目标元素向上查找最近的支持滚动的祖先（含自身），返回其 ScrollPattern。
    fn find_scrollable_ancestor(
        &self,
        automation: &IUIAutomation,
        element: &IUIAutomationElement,
    ) -> Option<IUIAutomationScrollPattern> {
        let walker = unsafe { automation.RawViewWalker() }.ok()?;
        let mut current = element.clone();
        loop {
            if let Some(pattern) = self.try_get_scroll_pattern(&current) {
                return Some(pattern);
            }
            match unsafe { walker.GetParentElement(&current) } {
                Ok(parent) if !parent.as_raw().is_null() => current = parent,
                _ => return None,
            }
        }
    }

    fn bstr_to_string(bstr: windows::core::Result<BSTR>) -> String {
        bstr.ok().map(|b| b.to_string()).unwrap_or_default()
    }

    /// 判断是否为 tooltip 等瞬态元素。
    /// 这类元素随鼠标悬停出现/消失，会导致兄弟索引漂移使无障碍路径失效，
    /// 生成与解析路径时统一跳过以保持索引稳定。
    fn is_transient_element(element: &IUIAutomationElement) -> bool {
        let type_id = unsafe { element.CurrentControlType() }.unwrap_or_default().0;
        if type_id == 50022 {
            return true;
        }
        Self::bstr_to_string(unsafe { element.CurrentClassName() }) == "tooltips_class32"
    }

    fn element_to_node(
        &self, element: &IUIAutomationElement, path_prefix: &str, index: usize,
        role: &str, depth: usize, max_depth: Option<i32>, walker: &IUIAutomationTreeWalker,
    ) -> Result<AccessibilityNode, String> {
        let name = Self::bstr_to_string(unsafe { element.CurrentName() });
        let class_name = Self::bstr_to_string(unsafe { element.CurrentClassName() });
        let automation_id = Self::bstr_to_string(unsafe { element.CurrentAutomationId() });

        // hwnd: 前缀表示路径锚定在指定窗口句柄上（见 find_element_by_path），
        // 根节点路径即锚点本身，子节点在其下按 role[index] 逐级展开
        let node_path = if path_prefix.is_empty() {
            format!("{}[{}]", role, index)
        } else if path_prefix.starts_with("hwnd:") && !path_prefix.contains('/') {
            path_prefix.to_string()
        } else {
            format!("{}/{}[{}]", path_prefix, role, index)
        };

        let description = if !class_name.is_empty() && !automation_id.is_empty() {
            format!("{} {}", class_name, automation_id)
        } else if !class_name.is_empty() {
            class_name.clone()
        } else {
            automation_id.clone()
        };

        let value = self.try_get_value_pattern(element)
            .and_then(|p| unsafe { p.CurrentValue() }.ok())
            .map(|b| b.to_string());

        let focused = unsafe { element.CurrentHasKeyboardFocus() }.unwrap_or_default().as_bool();
        let enabled = unsafe { element.CurrentIsEnabled() }.unwrap_or(windows::core::BOOL(1)).as_bool();

        let bounds = unsafe { element.CurrentBoundingRectangle() }.ok().map(|r| Rect {
            x: r.left as i32, y: r.top as i32,
            width: (r.right - r.left) as i32, height: (r.bottom - r.top) as i32,
        });

        let mut actions = Vec::new();
        if self.try_get_invoke_pattern(element).is_some() { actions.push("invoke".to_string()); }
        if value.is_some() { actions.push("setValue".to_string()); }

        let mut children = Vec::new();
        if max_depth.map_or(true, |d| depth < d as usize) {
            if let Ok(child) = unsafe { walker.GetFirstChildElement(element) } {
                let mut child_idx = 0;
                let mut current = child;
                loop {
                    if !Self::is_transient_element(&current) {
                        let child_role = self.get_element_role(&current);
                        if let Ok(node) = self.element_to_node(
                            &current, &node_path, child_idx, &child_role,
                            depth + 1, max_depth, walker,
                        ) {
                            children.push(node);
                        }
                        child_idx += 1;
                    }
                    match unsafe { walker.GetNextSiblingElement(&current) } {
                        Ok(next) if !next.as_raw().is_null() => current = next,
                        _ => break,
                    }
                }
            }
        }

        Ok(AccessibilityNode {
            path: node_path, role: role.to_string(), name, value, description,
            bounds, children, actions, focused, enabled,
        })
    }

    fn get_element_role(&self, element: &IUIAutomationElement) -> String {
        let type_id = unsafe { element.CurrentControlType() }.unwrap_or_default().0;
        match type_id {
            50000 => "button", 50002 => "checkbox", 50003 => "combobox",
            50004 => "edit", 50005 => "hyperlink", 50006 => "image",
            50007 => "listitem", 50008 => "list", 50009 => "menu",
            50010 => "menubar", 50011 => "menuitem", 50012 => "progressbar",
            50013 => "radiobutton", 50014 => "scrollbar", 50015 => "slider",
            50018 => "tab", 50019 => "tabitem", 50020 => "text",
            50021 => "toolbar", 50022 => "tooltip", 50023 => "tree", 50024 => "treeitem",
            50030 => "document", 50032 => "window", 50033 => "pane",
            50037 => "titlebar", 50038 => "separator",
            _ => "unknown",
        }.to_string()
    }

    fn find_element_by_path(&self, automation: &IUIAutomation, element_path: &str) -> Result<IUIAutomationElement, String> {
        let walker = unsafe { automation.RawViewWalker() }.map_err(|e| format!("获取 TreeWalker 失败: {}", e))?;

        // hwnd: 锚定路径直接从目标窗口句柄解析，避免按桌面根导航时
        // 顶层窗口 z-order 变化导致解析到错误窗口（路径静默漂移）
        if let Some(rest) = element_path.strip_prefix("hwnd:") {
            let (id_str, sub_path) = match rest.split_once('/') {
                Some((id, sub)) => (id, sub),
                None => (rest, ""),
            };
            let hwnd_val: isize = id_str.parse().map_err(|_| format!("无效的元素路径 '{}'", element_path))?;
            let element = unsafe { automation.ElementFromHandle(HWND(hwnd_val as *mut _)) }
                .map_err(|e| format!("获取窗口元素失败（窗口可能已关闭）: {}", e))?;
            if sub_path.is_empty() {
                return Ok(element);
            }
            let parts: Vec<&str> = sub_path.split('/').filter(|s| !s.is_empty()).collect();
            return self.navigate_path(&element, &walker, &parts, element_path);
        }

        let root = unsafe { automation.GetRootElement() }.map_err(|e| format!("获取根元素失败: {}", e))?;
        let parts: Vec<&str> = element_path.split('/').filter(|s| !s.is_empty()).collect();

        // 尝试从桌面根元素开始导航
        if let Ok(el) = self.navigate_path(&root, &walker, &parts, element_path) {
            return Ok(el);
        }

        // 如果失败，尝试从每个顶层窗口开始导航（处理相对路径）
        if let Ok(first_window) = unsafe { walker.GetFirstChildElement(&root) } {
            let mut current = first_window;
            loop {
                if let Ok(el) = self.navigate_path(&current, &walker, &parts, element_path) {
                    return Ok(el);
                }
                match unsafe { walker.GetNextSiblingElement(&current) } {
                    Ok(next) if !next.as_raw().is_null() => current = next,
                    _ => break,
                }
            }
        }

        Err(format!("路径 '{}' 中未找到匹配元素", element_path))
    }

    fn navigate_path(
        &self, start: &IUIAutomationElement, walker: &IUIAutomationTreeWalker,
        parts: &[&str], full_path: &str,
    ) -> Result<IUIAutomationElement, String> {
        let mut current = start.clone();
        for part in parts {
            let p: &str = part;
            let (role, idx_str): (&str, &str) = if let Some(bp) = p.rfind('[') {
                (&p[..bp], &p[bp + 1..p.len() - 1])
            } else { (p, "0") };
            let target_idx: usize = idx_str.parse().unwrap_or(0);
            let mut found = false;
            if let Ok(child) = unsafe { walker.GetFirstChildElement(&current) } {
                let mut child_idx = 0;
                let mut iter = child;
                loop {
                    // 索引语义与 element_to_node 的路径生成保持一致：对所有兄弟节点计数（跳过瞬态元素）
                    if !Self::is_transient_element(&iter) {
                        if child_idx == target_idx && self.get_element_role(&iter) == role {
                            current = iter;
                            found = true;
                            break;
                        }
                        child_idx += 1;
                    }
                    match unsafe { walker.GetNextSiblingElement(&iter) } {
                        Ok(next) if !next.as_raw().is_null() => iter = next,
                        _ => break,
                    }
                }
            }
            if !found { return Err(format!("路径 '{}' 中未找到元素 '{}'", full_path, part)); }
        }
        Ok(current)
    }

    fn mouse_input(dx: i32, dy: i32, flags: windows::Win32::UI::Input::KeyboardAndMouse::MOUSE_EVENT_FLAGS, data: u32) -> INPUT {
        INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT {
            dx, dy, mouseData: data, dwFlags: flags, time: 0, dwExtraInfo: 0,
        } } }
    }

    /// 将虚拟屏幕像素坐标转换为 SendInput 绝对坐标（0..=65535）
    fn abs_mouse_input(x: i32, y: i32, flags: windows::Win32::UI::Input::KeyboardAndMouse::MOUSE_EVENT_FLAGS, data: u32) -> INPUT {
        let (vx, vy, vw, vh) = unsafe {
            (
                GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN),
            )
        };
        let dx = ((x - vx) as i64 * 65535 / (vw as i64 - 1).max(1)) as i32;
        let dy = ((y - vy) as i64 * 65535 / (vh as i64 - 1).max(1)) as i32;
        Self::mouse_input(dx, dy, flags | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK, data)
    }

    /// 发送输入事件并校验系统实际接收数量，被拦截（如 UIPI 权限隔离）时返回错误而非假成功
    fn send_inputs(inputs: &[INPUT]) -> Result<(), String> {
        let sent = unsafe { SendInput(inputs, std::mem::size_of::<INPUT>() as i32) };
        if sent as usize != inputs.len() {
            let err = unsafe { GetLastError() };
            return Err(format!(
                "输入事件被系统拒绝（{}/{} 已注入），目标进程可能以更高权限运行: {:?}",
                sent, inputs.len(), err
            ));
        }
        Ok(())
    }

    fn cursor_pos() -> (i32, i32) {
        let mut point = POINT::default();
        unsafe { let _ = GetCursorPos(&mut point); }
        (point.x, point.y)
    }

    fn click_at(&self, x: i32, y: i32, right: bool, times: u32) -> Result<(), String> {
        let mut rng = super::SimpleRng::new();
        self.human_move_to(x, y, &mut rng)?;
        let (down, up) = if right {
            (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP)
        } else {
            (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP)
        };
        for i in 0..times {
            Self::send_inputs(&[Self::mouse_input(0, 0, down, 0), Self::mouse_input(0, 0, up, 0)])?;
            if i + 1 < times {
                rng.sleep_ms(70, 120);
            }
        }
        Ok(())
    }

    /// 以拟人轨迹（弧线 + 缓动 + 抖动 + 随机间隔）将鼠标移动到目标坐标。
    /// 使用绝对坐标注入，避免相对移动受指针加速影响产生落点漂移（拖拽场景下会导致按下位置错误）。
    fn human_move_to(&self, x: i32, y: i32, rng: &mut super::SimpleRng) -> Result<(), String> {
        let (cx, cy) = Self::cursor_pos();
        for (px, py) in super::human_path((cx, cy), (x, y), rng) {
            Self::send_inputs(&[Self::abs_mouse_input(px, py, MOUSEEVENTF_MOVE, 0)])?;
            rng.sleep_ms(4, 14);
        }
        Ok(())
    }

    fn element_point(&self, element_path: &str, offset: Option<(i32, i32)>) -> Result<(i32, i32), String> {
        let automation = self.create_automation()?;
        let element = self.find_element_by_path(&automation, element_path)?;
        let rect = unsafe { element.CurrentBoundingRectangle() }.map_err(|e| format!("获取元素边界失败: {}", e))?;
        Ok(match offset {
            Some((ox, oy)) => (rect.left + ox, rect.top + oy),
            None => ((rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2),
        })
    }

    fn validate_coords(&self, coords: &[(i32, i32)]) -> Result<(), String> {
        let Some(bounds) = self.screen_bounds() else { return Ok(()) };
        let (left, top) = (bounds.x, bounds.y);
        let (right, bottom) = (bounds.x + bounds.width, bounds.y + bounds.height);
        for &(x, y) in coords {
            if x < left || x >= right || y < top || y >= bottom {
                return Err(format!(
                    "坐标 ({}, {}) 超出屏幕范围 ({}, {}) - ({}, {})",
                    x, y, left, top, right - 1, bottom - 1
                ));
            }
        }
        Ok(())
    }

    fn key_from_name(name: &str) -> VIRTUAL_KEY {
        match name.to_lowercase().as_str() {
            "enter" | "return" => VK_RETURN, "tab" => VK_TAB,
            "escape" | "esc" => VK_ESCAPE, "backspace" | "back" => VK_BACK,
            "delete" | "del" => VK_DELETE, "space" => VK_SPACE,
            "up" => VK_UP, "down" => VK_DOWN, "left" => VK_LEFT, "right" => VK_RIGHT,
            "home" => VK_HOME, "end" => VK_END,
            "pageup" | "page_up" => VIRTUAL_KEY(0x21),
            "pagedown" | "page_down" => VIRTUAL_KEY(0x22),
            "ctrl" | "control" => VK_CONTROL, "alt" => VK_MENU,
            "shift" => VK_SHIFT, "win" | "meta" => VK_LWIN,
            s if s.len() == 1 => {
                let ch = s.chars().next().unwrap();
                if ch.is_ascii_alphabetic() { VIRTUAL_KEY(ch.to_ascii_uppercase() as u16) }
                else if ch.is_ascii_digit() { VIRTUAL_KEY(ch as u16) }
                else { VIRTUAL_KEY(0) }
            }
            _ => VIRTUAL_KEY(0),
        }
    }

    fn key_input(vk: VIRTUAL_KEY, down: bool) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 { ki: KEYBDINPUT {
                wVk: vk, wScan: 0,
                dwFlags: if down { KEYBD_EVENT_FLAGS(0) } else { KEYBD_EVENT_FLAGS(KEYEVENTF_KEYUP.0) },
                time: 0, dwExtraInfo: 0,
            } },
        }
    }

    fn search_recursive(
        &self, walker: &IUIAutomationTreeWalker, element: &IUIAutomationElement,
        query: &str, role_filter: Option<&str>, path_prefix: &str,
        index: usize, depth: usize, results: &mut Vec<AccessibilityNode>,
    ) {
        if depth > 15 { return; }
        let name = Self::bstr_to_string(unsafe { element.CurrentName() });
        let element_role = self.get_element_role(element);
        let node_path = if path_prefix.is_empty() {
            format!("{}[{}]", element_role, index)
        } else if path_prefix.starts_with("hwnd:") && !path_prefix.contains('/') {
            path_prefix.to_string()
        } else {
            format!("{}/{}[{}]", path_prefix, element_role, index)
        };
        if name.to_lowercase().contains(&query.to_lowercase()) && role_filter.map_or(true, |r| element_role == r) {
            let bounds = unsafe { element.CurrentBoundingRectangle() }.ok().map(|r| Rect {
                x: r.left as i32, y: r.top as i32,
                width: (r.right - r.left) as i32, height: (r.bottom - r.top) as i32,
            });
            let value = self.try_get_value_pattern(element)
                .and_then(|p| unsafe { p.CurrentValue() }.ok())
                .map(|b| b.to_string());
            let focused = unsafe { element.CurrentHasKeyboardFocus() }.unwrap_or_default().as_bool();
            let enabled = unsafe { element.CurrentIsEnabled() }.unwrap_or(windows::core::BOOL(1)).as_bool();
            results.push(AccessibilityNode {
                path: node_path.clone(), role: element_role.clone(), name,
                value, description: String::new(), bounds,
                children: Vec::new(), actions: Vec::new(),
                focused, enabled,
            });
        }
        if let Ok(child) = unsafe { walker.GetFirstChildElement(element) } {
            let mut child_idx = 0;
            let mut current = child;
            loop {
                if !Self::is_transient_element(&current) {
                    self.search_recursive(walker, &current, query, role_filter, &node_path, child_idx, depth + 1, results);
                    child_idx += 1;
                }
                match unsafe { walker.GetNextSiblingElement(&current) } {
                    Ok(next) if !next.as_raw().is_null() => current = next,
                    _ => break,
                }
            }
        }
    }
}

impl ComputerUseHandler for WindowsComputerUseHandler {
    fn get_desktop_tree(&self) -> Result<Vec<WindowInfo>, String> {
        self.ensure_com();
        let _ = self.create_automation()?;
        let mut windows_list = Vec::new();
        let mut ctx = EnumWindowsCtx {
            list: &mut windows_list,
            foreground: unsafe { GetForegroundWindow() },
        };
        unsafe {
            let _ = EnumWindows(
                Some(enum_windows_proc),
                LPARAM(&mut ctx as *mut EnumWindowsCtx as isize),
            );
        }
        Ok(windows_list)
    }

    fn get_accessibility_tree(&self, window_id: &str, max_depth: Option<i32>) -> Result<AccessibilityNode, String> {
        let automation = self.create_automation()?;
        let walker = unsafe { automation.RawViewWalker() }.map_err(|e| format!("获取 TreeWalker 失败: {}", e))?;
        let hwnd_val: isize = window_id.parse().map_err(|_| "无效的 windowId".to_string())?;
        let element = unsafe { automation.ElementFromHandle(HWND(hwnd_val as *mut _)) }
            .map_err(|e| format!("获取窗口元素失败: {}", e))?;
        let role = self.get_element_role(&element);
        self.element_to_node(&element, &format!("hwnd:{}", hwnd_val), 0, &role, 0, max_depth.or(Some(3)), &walker)
    }

    fn find_elements(&self, query: &str, role: Option<&str>, window_id: Option<&str>) -> Result<Vec<AccessibilityNode>, String> {
        let automation = self.create_automation()?;
        let walker = unsafe { automation.RawViewWalker() }.map_err(|e| format!("获取 TreeWalker 失败: {}", e))?;
        let (root, path_prefix) = if let Some(wid) = window_id {
            let hwnd_val: isize = wid.parse().map_err(|_| "无效的 windowId".to_string())?;
            let element = unsafe { automation.ElementFromHandle(HWND(hwnd_val as *mut _)) }.map_err(|e| format!("获取窗口元素失败: {}", e))?;
            (element, format!("hwnd:{}", hwnd_val))
        } else {
            let element = unsafe { automation.GetRootElement() }.map_err(|e| format!("获取根元素失败: {}", e))?;
            (element, String::new())
        };
        let mut results = Vec::new();
        self.search_recursive(&walker, &root, query, role, &path_prefix, 0, 10, &mut results);
        Ok(results)
    }

    fn click_element(&self, element_path: &str, offset: Option<(i32, i32)>) -> Result<(), String> {
        let (cx, cy) = self.element_point(element_path, offset)?;
        self.click_at(cx, cy, false, 1)
    }

    fn type_text(&self, text: &str) -> Result<(), String> {
        self.ensure_com();
        for ch in text.chars() {
            let mut inputs = [INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(0), wScan: ch as u16,
                dwFlags: KEYBD_EVENT_FLAGS(0x0004), time: 0, dwExtraInfo: 0,
            } } }];
            Self::send_inputs(&inputs)?;
            inputs[0].Anonymous.ki.dwFlags = KEYBD_EVENT_FLAGS(0x0004 | KEYEVENTF_KEYUP.0);
            Self::send_inputs(&inputs)?;
        }
        Ok(())
    }

    fn keyboard_hotkey(&self, keys: &[String]) -> Result<(), String> {
        let mut vks = Vec::with_capacity(keys.len());
        for key in keys {
            let vk = Self::key_from_name(key);
            if vk.0 == 0 { return Err(format!("未知的按键: {}", key)); }
            vks.push(vk);
        }
        let mut inputs = Vec::new();
        for vk in &vks { inputs.push(Self::key_input(*vk, true)); }
        for vk in vks.iter().rev() { inputs.push(Self::key_input(*vk, false)); }
        Self::send_inputs(&inputs)
    }

    fn keyboard_key_press(&self, key: &str) -> Result<(), String> {
        let vk = Self::key_from_name(key);
        if vk.0 == 0 { return Err(format!("未知的按键: {}", key)); }
        Self::send_inputs(&[Self::key_input(vk, true), Self::key_input(vk, false)])
    }

    fn scroll_element(&self, element_path: &str, direction: &str, amount: i32) -> Result<(), String> {
        let automation = self.create_automation()?;
        let element = self.find_element_by_path(&automation, element_path)?;

        // 校验元素（或其祖先）是否支持在请求方向上滚动，避免对不可滚动元素假成功
        let scroll_pattern = self
            .find_scrollable_ancestor(&automation, &element)
            .ok_or_else(|| format!("元素 '{}' 不可滚动", element_path))?;
        let axis_scrollable = unsafe {
            match direction {
                "up" | "down" => scroll_pattern
                    .CurrentVerticallyScrollable()
                    .unwrap_or(windows::core::BOOL(0))
                    .as_bool(),
                "left" | "right" => scroll_pattern
                    .CurrentHorizontallyScrollable()
                    .unwrap_or(windows::core::BOOL(0))
                    .as_bool(),
                _ => false,
            }
        };
        if !axis_scrollable {
            return Err(format!("元素 '{}' 不支持{}方向滚动", element_path, direction));
        }

        let rect = unsafe { element.CurrentBoundingRectangle() }
            .map_err(|e| format!("获取元素边界失败: {}", e))?;
        let (cx, cy) = ((rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2);

        let mut rng = super::SimpleRng::new();
        self.human_move_to(cx, cy, &mut rng)?;
        let (wheel, flags) = match direction {
            "up" => (amount * 120, MOUSEEVENTF_WHEEL),
            "down" => (-(amount * 120), MOUSEEVENTF_WHEEL),
            "right" => (amount * 120, MOUSEEVENTF_HWHEEL),
            "left" => (-(amount * 120), MOUSEEVENTF_HWHEEL),
            _ => return Err("仅支持 up/down/left/right".to_string()),
        };
        Self::send_inputs(&[Self::mouse_input(0, 0, flags, wheel as u32)])
    }

    fn set_element_value(&self, element_path: &str, value: &str) -> Result<(), String> {
        let automation = self.create_automation()?;
        let element = self.find_element_by_path(&automation, element_path)?;
        let pattern = self.try_get_value_pattern(&element).ok_or_else(|| "元素不支持 setValue 操作".to_string())?;
        unsafe { pattern.SetValue(&BSTR::from(value)).map_err(|e| format!("设置值失败: {}", e))?; }
        Ok(())
    }

    fn activate_window(&self, window_id: &str) -> Result<(), String> {
        let hwnd_val: isize = window_id.parse().map_err(|_| "无效的 windowId".to_string())?;
        let hwnd = HWND(hwnd_val as *mut _);
        unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = BringWindowToTop(hwnd);
            if SetForegroundWindow(hwnd).as_bool() && GetForegroundWindow() == hwnd {
                return Ok(());
            }
            // 前台锁定时通过模拟 Alt 按键获取前台权限，等待输入被系统处理后重试
            Self::send_inputs(&[Self::key_input(VK_MENU, true)])?;
            Self::send_inputs(&[Self::key_input(VK_MENU, false)])?;
            std::thread::sleep(std::time::Duration::from_millis(50));
            if SetForegroundWindow(hwnd).as_bool() && GetForegroundWindow() == hwnd {
                return Ok(());
            }
            // Alt 注入无效时，附加到前台线程输入队列绕过前台锁定
            let foreground = GetForegroundWindow();
            let current_thread = GetCurrentThreadId();
            let foreground_thread = GetWindowThreadProcessId(foreground, None);
            let target_thread = GetWindowThreadProcessId(hwnd, None);
            let attached_foreground = foreground_thread != 0 && foreground_thread != current_thread
                && AttachThreadInput(current_thread, foreground_thread, true).as_bool();
            let attached_target = target_thread != 0 && target_thread != current_thread
                && AttachThreadInput(current_thread, target_thread, true).as_bool();
            let _ = SetForegroundWindow(hwnd);
            if attached_target {
                let _ = AttachThreadInput(current_thread, target_thread, false);
            }
            if attached_foreground {
                let _ = AttachThreadInput(current_thread, foreground_thread, false);
            }
            if GetForegroundWindow() != hwnd {
                return Err("窗口未能切换到前台（可能被系统前台锁定）".to_string());
            }
        }
        Ok(())
    }

    fn right_click_element(&self, element_path: &str) -> Result<(), String> {
        let (cx, cy) = self.element_point(element_path, None)?;
        self.click_at(cx, cy, true, 1)
    }

    fn double_click_element(&self, element_path: &str, offset: Option<(i32, i32)>) -> Result<(), String> {
        let (cx, cy) = self.element_point(element_path, offset)?;
        self.click_at(cx, cy, false, 2)
    }

    fn mouse_move(&self, x: i32, y: i32) -> Result<(), String> {
        self.validate_coords(&[(x, y)])?;
        let mut rng = super::SimpleRng::new();
        self.human_move_to(x, y, &mut rng)
    }

    fn mouse_drag(&self, from_x: i32, from_y: i32, to_x: i32, to_y: i32) -> Result<(), String> {
        self.validate_coords(&[(from_x, from_y), (to_x, to_y)])?;
        let mut rng = super::SimpleRng::new();
        self.human_move_to(from_x, from_y, &mut rng)?;
        // 校验光标确实到达起点再在原地按下左键，避免落点漂移导致在错误位置拖拽、事后假成功
        let (cx, cy) = Self::cursor_pos();
        if (cx - from_x).abs() > 3 || (cy - from_y).abs() > 3 {
            return Err(format!(
                "光标未能到达拖拽起点 ({}, {})，实际位于 ({}, {})，已取消拖拽",
                from_x, from_y, cx, cy
            ));
        }
        rng.sleep_ms(40, 90);
        Self::send_inputs(&[Self::mouse_input(0, 0, MOUSEEVENTF_LEFTDOWN, 0)])?;
        rng.sleep_ms(30, 80);
        // 按住左键沿轨迹移动到终点（绝对坐标保证路径精确），随后释放
        if let Err(e) = self.human_move_to(to_x, to_y, &mut rng) {
            let _ = Self::send_inputs(&[Self::mouse_input(0, 0, MOUSEEVENTF_LEFTUP, 0)]);
            return Err(e);
        }
        rng.sleep_ms(20, 60);
        Self::send_inputs(&[Self::mouse_input(0, 0, MOUSEEVENTF_LEFTUP, 0)])
    }

    fn screen_bounds(&self) -> Option<Rect> {
        unsafe {
            Some(Rect {
                x: GetSystemMetrics(SM_XVIRTUALSCREEN),
                y: GetSystemMetrics(SM_YVIRTUALSCREEN),
                width: GetSystemMetrics(SM_CXVIRTUALSCREEN),
                height: GetSystemMetrics(SM_CYVIRTUALSCREEN),
            })
        }
    }

    fn screenshot(&self, window_id: Option<&str>) -> Result<String, String> {
        let (hwnd, x, y, width, height) = match window_id {
            Some(wid) => {
                let hwnd_val: isize = wid.parse().map_err(|_| "无效的 windowId".to_string())?;
                let hwnd = HWND(hwnd_val as *mut _);
                let mut rect = windows::Win32::Foundation::RECT::default();
                unsafe { GetWindowRect(hwnd, &mut rect) }
                    .map_err(|e| format!("获取窗口位置失败: {}", e))?;
                (Some(hwnd), rect.left, rect.top, rect.right - rect.left, rect.bottom - rect.top)
            }
            None => (None, 0, 0, unsafe { GetSystemMetrics(SM_CXSCREEN) }, unsafe { GetSystemMetrics(SM_CYSCREEN) }),
        };
        if width <= 0 || height <= 0 {
            return Err(format!("无效的截图区域: {}x{}", width, height));
        }

        unsafe {
            let screen_dc = GetDC(None);
            if screen_dc.is_invalid() { return Err("获取屏幕 DC 失败".to_string()); }
            let mem_dc = CreateCompatibleDC(Some(screen_dc));
            if mem_dc.is_invalid() {
                ReleaseDC(None, screen_dc);
                return Err("创建内存 DC 失败".to_string());
            }
            let bitmap = CreateCompatibleBitmap(screen_dc, width, height);
            if bitmap.is_invalid() {
                let _ = DeleteDC(mem_dc);
                ReleaseDC(None, screen_dc);
                return Err("创建位图失败".to_string());
            }
            let old = SelectObject(mem_dc, HGDIOBJ(bitmap.0));

            // 窗口截图优先用 PrintWindow 直接从窗口绘制，目标窗口被遮挡或不在前台时也能捕获真实内容；
            // 部分硬件加速窗口不支持时回退 BitBlt 屏幕拷贝
            let printed = hwnd.is_some_and(|h| {
                PrintWindow(h, mem_dc, PRINT_WINDOW_FLAGS(PW_RENDERFULLCONTENT)).as_bool()
            });
            let blt = if printed {
                Ok(())
            } else {
                BitBlt(mem_dc, 0, 0, width, height, Some(screen_dc), x, y, SRCCOPY)
            };

            // BitBlt 不包含光标，手动把当前光标绘制到位图上（含热点校正）；PrintWindow 路径不需要
            if !printed {
                let mut cursor_info = CURSORINFO {
                    cbSize: std::mem::size_of::<CURSORINFO>() as u32,
                    ..Default::default()
                };
                if GetCursorInfo(&mut cursor_info).is_ok() && cursor_info.flags == CURSOR_SHOWING {
                    let hicon = windows::Win32::UI::WindowsAndMessaging::HICON(cursor_info.hCursor.0);
                    let mut icon_info = ICONINFO::default();
                    if GetIconInfo(hicon, &mut icon_info).is_ok() {
                        let _ = DrawIconEx(
                            mem_dc,
                            cursor_info.ptScreenPos.x - x - icon_info.xHotspot as i32,
                            cursor_info.ptScreenPos.y - y - icon_info.yHotspot as i32,
                            hicon,
                            0, 0, 0, None, DI_NORMAL,
                        );
                        if !icon_info.hbmMask.is_invalid() {
                            let _ = DeleteObject(HGDIOBJ(icon_info.hbmMask.0));
                        }
                        if !icon_info.hbmColor.is_invalid() {
                            let _ = DeleteObject(HGDIOBJ(icon_info.hbmColor.0));
                        }
                    }
                }
            }

            let mut bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bgra = vec![0u8; (width * height * 4) as usize];
            let lines = GetDIBits(
                mem_dc, bitmap, 0, height as u32,
                Some(bgra.as_mut_ptr() as *mut _),
                &mut bmi, DIB_RGB_COLORS,
            );

            SelectObject(mem_dc, old);
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
            let _ = DeleteDC(mem_dc);
            ReleaseDC(None, screen_dc);

            blt.map_err(|e| format!("截图失败: {}", e))?;
            if lines == 0 { return Err("读取位图数据失败".to_string()); }

            for px in bgra.chunks_exact_mut(4) {
                px.swap(0, 2);
                px[3] = 255;
            }
            let img = image::RgbaImage::from_raw(width as u32, height as u32, bgra)
                .ok_or_else(|| "构建图像失败".to_string())?;
            let mut png_bytes = Vec::new();
            image::DynamicImage::ImageRgba8(img)
                .write_to(&mut std::io::Cursor::new(&mut png_bytes), image::ImageFormat::Png)
                .map_err(|e| format!("PNG 编码失败: {}", e))?;
            super::screenshot_to_data_url(&png_bytes, None, (0, 0))
        }
    }
}

struct EnumWindowsCtx<'a> {
    list: &'a mut Vec<WindowInfo>,
    foreground: HWND,
}

unsafe extern "system" fn enum_windows_proc(hwnd: HWND, lparam: LPARAM) -> windows::core::BOOL {
    let ctx = &mut *(lparam.0 as *mut EnumWindowsCtx);
    let list = &mut *ctx.list;
    if !unsafe { IsWindowVisible(hwnd) }.as_bool() { return windows::core::BOOL(1); }
    let mut buf = [0u16; 512];
    let len = unsafe { GetWindowTextW(hwnd, &mut buf) };
    let title = String::from_utf16_lossy(&buf[..len as usize]);
    if title.is_empty() { return windows::core::BOOL(1); }
    let mut pid: u32 = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    let app_name = get_process_name(pid);
    let mut rect = windows::Win32::Foundation::RECT::default();
    let _ = unsafe { GetWindowRect(hwnd, &mut rect) };
    list.push(WindowInfo {
        window_id: (hwnd.0 as isize).to_string(), title, app_name,
        bounds: Rect { x: rect.left, y: rect.top, width: rect.right - rect.left, height: rect.bottom - rect.top },
        focused: hwnd == ctx.foreground,
    });
    windows::core::BOOL(1)
}

fn get_process_name(pid: u32) -> String {
    unsafe {
        if let Ok(handle) = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, false, pid) {
            let mut buf = [0u16; 260];
            let mut size = buf.len() as u32;
            let result = QueryFullProcessImageNameW(handle, PROCESS_NAME_FORMAT(0), windows::core::PWSTR(buf.as_mut_ptr()), &mut size);
            let _ = CloseHandle(handle);
            if result.is_ok() { return String::from_utf16_lossy(&buf[..size as usize]); }
        }
    }
    format!("PID:{}", pid)
}
