//! Windows 桌面控制处理器实现
//!
//! 通过 Windows UI Automation (UIA) COM 接口实现无障碍结构树读取和元素交互。

use crab_chatagent::handler::computer_use::{AccessibilityNode, ComputerUseHandler, Rect, WindowInfo};
use windows::core::{BSTR, Interface};
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationInvokePattern,
    IUIAutomationTreeWalker, IUIAutomationValuePattern, UIA_InvokePatternId, UIA_ValuePatternId,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_KEYUP, MOUSEINPUT, MOUSEEVENTF_WHEEL, VIRTUAL_KEY, VK_BACK,
    VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_LWIN, VK_MENU,
    VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
    SetCursorPos,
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

    fn bstr_to_string(bstr: windows::core::Result<BSTR>) -> String {
        bstr.ok().map(|b| b.to_string()).unwrap_or_default()
    }

    fn element_to_node(
        &self, element: &IUIAutomationElement, path_prefix: &str, index: usize,
        role: &str, depth: usize, max_depth: Option<i32>, walker: &IUIAutomationTreeWalker,
    ) -> Result<AccessibilityNode, String> {
        let name = Self::bstr_to_string(unsafe { element.CurrentName() });
        let class_name = Self::bstr_to_string(unsafe { element.CurrentClassName() });
        let automation_id = Self::bstr_to_string(unsafe { element.CurrentAutomationId() });

        let node_path = if path_prefix.is_empty() {
            format!("{}[{}]", role, index)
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
                    let child_role = self.get_element_role(&current);
                    if let Ok(node) = self.element_to_node(
                        &current, &node_path, child_idx, &child_role,
                        depth + 1, max_depth, walker,
                    ) {
                        children.push(node);
                    }
                    child_idx += 1;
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
            50021 => "toolbar", 50023 => "tree", 50024 => "treeitem",
            50030 => "document", 50032 => "window", 50033 => "pane",
            50037 => "titlebar", 50038 => "separator",
            _ => "unknown",
        }.to_string()
    }

    fn find_element_by_path(&self, automation: &IUIAutomation, element_path: &str) -> Result<IUIAutomationElement, String> {
        let root = unsafe { automation.GetRootElement() }.map_err(|e| format!("获取根元素失败: {}", e))?;
        let walker = unsafe { automation.RawViewWalker() }.map_err(|e| format!("获取 TreeWalker 失败: {}", e))?;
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
                    if self.get_element_role(&iter) == role {
                        if child_idx == target_idx { current = iter; found = true; break; }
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

    fn click_at(&self, x: i32, y: i32) -> Result<(), String> {
        unsafe {
            SetCursorPos(x, y).map_err(|e| format!("设置鼠标位置失败: {}", e))?;
            let inputs = [
                INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: 0, dwFlags: windows::Win32::UI::Input::KeyboardAndMouse::MOUSEEVENTF_LEFTDOWN, time: 0, dwExtraInfo: 0 } } },
                INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: 0, dwFlags: windows::Win32::UI::Input::KeyboardAndMouse::MOUSEEVENTF_LEFTUP, time: 0, dwExtraInfo: 0 } } },
            ];
            SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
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
        } else {
            format!("{}/{}[{}]", path_prefix, element_role, index)
        };
        if name.to_lowercase().contains(&query.to_lowercase()) && role_filter.map_or(true, |r| element_role == r) {
            let bounds = unsafe { element.CurrentBoundingRectangle() }.ok().map(|r| Rect {
                x: r.left as i32, y: r.top as i32,
                width: (r.right - r.left) as i32, height: (r.bottom - r.top) as i32,
            });
            results.push(AccessibilityNode {
                path: node_path.clone(), role: element_role.clone(), name,
                value: None, description: String::new(), bounds,
                children: Vec::new(), actions: Vec::new(),
                focused: false, enabled: true,
            });
        }
        if let Ok(child) = unsafe { walker.GetFirstChildElement(element) } {
            let mut child_idx = 0;
            let mut current = child;
            loop {
                self.search_recursive(walker, &current, query, role_filter, &node_path, child_idx, depth + 1, results);
                child_idx += 1;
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
        unsafe {
            let _ = EnumWindows(
                Some(enum_windows_proc),
                LPARAM(&mut windows_list as *mut Vec<WindowInfo> as isize),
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
        self.element_to_node(&element, "", 0, &role, 0, max_depth.or(Some(3)), &walker)
    }

    fn find_elements(&self, query: &str, role: Option<&str>, window_id: Option<&str>) -> Result<Vec<AccessibilityNode>, String> {
        let automation = self.create_automation()?;
        let walker = unsafe { automation.RawViewWalker() }.map_err(|e| format!("获取 TreeWalker 失败: {}", e))?;
        let root = if let Some(wid) = window_id {
            let hwnd_val: isize = wid.parse().map_err(|_| "无效的 windowId".to_string())?;
            unsafe { automation.ElementFromHandle(HWND(hwnd_val as *mut _)) }.map_err(|e| format!("获取窗口元素失败: {}", e))?
        } else {
            unsafe { automation.GetRootElement() }.map_err(|e| format!("获取根元素失败: {}", e))?
        };
        let mut results = Vec::new();
        self.search_recursive(&walker, &root, query, role, "", 0, 10, &mut results);
        Ok(results)
    }

    fn click_element(&self, element_path: &str) -> Result<(), String> {
        let automation = self.create_automation()?;
        let element = self.find_element_by_path(&automation, element_path)?;
        let rect = unsafe { element.CurrentBoundingRectangle() }.map_err(|e| format!("获取元素边界失败: {}", e))?;
        self.click_at((rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2)
    }

    fn type_text(&self, text: &str) -> Result<(), String> {
        self.ensure_com();
        for ch in text.chars() {
            let mut inputs = [INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(0), wScan: ch as u16,
                dwFlags: KEYBD_EVENT_FLAGS(0x0004), time: 0, dwExtraInfo: 0,
            } } }];
            unsafe {
                SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
                inputs[0].Anonymous.ki.dwFlags = KEYBD_EVENT_FLAGS(0x0004 | KEYEVENTF_KEYUP.0);
                SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
            }
        }
        Ok(())
    }

    fn keyboard_hotkey(&self, keys: &[String]) -> Result<(), String> {
        let vks: Vec<VIRTUAL_KEY> = keys.iter().map(|k| Self::key_from_name(k)).collect();
        let mut inputs = Vec::new();
        for vk in &vks { inputs.push(Self::key_input(*vk, true)); }
        for vk in vks.iter().rev() { inputs.push(Self::key_input(*vk, false)); }
        unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
        Ok(())
    }

    fn keyboard_key_press(&self, key: &str) -> Result<(), String> {
        let vk = Self::key_from_name(key);
        if vk.0 == 0 { return Err(format!("未知的按键: {}", key)); }
        let inputs = [Self::key_input(vk, true), Self::key_input(vk, false)];
        unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
        Ok(())
    }

    fn scroll_element(&self, element_path: &str, direction: &str, amount: i32) -> Result<(), String> {
        let automation = self.create_automation()?;
        let element = self.find_element_by_path(&automation, element_path)?;
        let rect = unsafe { element.CurrentBoundingRectangle() }.map_err(|e| format!("获取元素边界失败: {}", e))?;
        let cx = (rect.left + rect.right) / 2;
        let cy = (rect.top + rect.bottom) / 2;
        unsafe { SetCursorPos(cx, cy).map_err(|e| format!("设置鼠标位置失败: {}", e))?; }
        let wheel = match direction {
            "up" => amount * 120, "down" => -(amount * 120),
            _ => return Err("仅支持 up/down 滚动".to_string()),
        };
        let input = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT {
            dx: 0, dy: 0, mouseData: wheel as u32, dwFlags: MOUSEEVENTF_WHEEL, time: 0, dwExtraInfo: 0,
        } } };
        unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) };
        Ok(())
    }

    fn set_element_value(&self, element_path: &str, value: &str) -> Result<(), String> {
        let automation = self.create_automation()?;
        let element = self.find_element_by_path(&automation, element_path)?;
        let pattern = self.try_get_value_pattern(&element).ok_or_else(|| "元素不支持 setValue 操作".to_string())?;
        unsafe { pattern.SetValue(&BSTR::from(value)).map_err(|e| format!("设置值失败: {}", e))?; }
        Ok(())
    }
}

unsafe extern "system" fn enum_windows_proc(hwnd: HWND, lparam: LPARAM) -> windows::core::BOOL {
    let list = &mut *(lparam.0 as *mut Vec<WindowInfo>);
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
        focused: false,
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
