//! macOS 桌面控制处理器实现
//!
//! 通过 macOS Accessibility (AXUIElement) API 和 CoreGraphics Event 实现
//! 无障碍结构树读取和元素交互。

use crab_chatagent::handler::computer_use::{AccessibilityNode, ComputerUseHandler, Rect, WindowInfo};
use core_foundation::array::{CFArrayGetCount, CFArrayGetValueAtIndex, CFArrayRef};
use core_foundation::base::{CFRelease, CFTypeRef, TCFType, ToVoid};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::CFDictionary;
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};
use std::ffi::c_void;
use std::ptr;

// ==================== AXUIElement FFI ====================

type AXUIElementRef = *mut c_void;
type AXError = i32;

const K_AXERROR_SUCCESS: AXError = 0;

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXUIElementCreateApplication(pid: i32) -> AXUIElementRef;
    fn AXUIElementCreateSystemWide() -> AXUIElementRef;
    fn AXUIElementCopyAttributeValue(
        element: AXUIElementRef, attribute: CFStringRef, value: *mut CFTypeRef,
    ) -> AXError;
    fn AXUIElementCopyAttributeNames(
        element: AXUIElementRef, names: *mut CFArrayRef,
    ) -> AXError;
    fn AXUIElementSetAttributeValue(
        element: AXUIElementRef, attribute: CFStringRef, value: CFTypeRef,
    ) -> AXError;
    fn AXUIElementCopyAttributeValues(
        element: AXUIElementRef, attribute: CFStringRef,
        index: usize, max_values: usize, values: *mut CFArrayRef,
    ) -> AXError;
    fn AXUIElementPerformAction(element: AXUIElementRef, action: CFStringRef) -> AXError;
    fn AXUIElementCopyMultipleValues(
        element: AXUIElementRef, attributes: CFArrayRef, values: *mut CFArrayRef,
    ) -> AXError;
}

// ==================== CGEvent FFI ====================

type CGEventRef = *mut c_void;
type CGEventSourceRef = *mut c_void;
type CGEventTapLocation = u32;
type CGEventType = u32;
type CGEventFlags = u64;
type CGKeyCode = u16;
type CGMouseButton = u32;

const K_CGEVENT_TAP_CGHID_EVENT_TAP: CGEventTapLocation = 0;
const K_CGEVENT_MOUSE_MOVED: CGEventType = 5;
const K_CGEVENT_LEFT_MOUSE_DOWN: CGEventType = 1;
const K_CGEVENT_LEFT_MOUSE_UP: CGEventType = 2;
const K_CGEVENT_RIGHT_MOUSE_DOWN: CGEventType = 3;
const K_CGEVENT_RIGHT_MOUSE_UP: CGEventType = 4;
const K_CGEVENT_LEFT_MOUSE_DRAGGED: CGEventType = 6;
const K_CGEVENT_SCROLL_WHEEL: CGEventType = 22;
const K_CGEVENT_KEY_DOWN: CGEventType = 10;
const K_CGEVENT_KEY_UP: CGEventType = 11;
const K_CGEVENT_FLAG_MASK_SHIFT: CGEventFlags = 0x00020000;
const K_CGEVENT_FLAG_MASK_CONTROL: CGEventFlags = 0x00040000;
const K_CGEVENT_FLAG_MASK_ALTERNATE: CGEventFlags = 0x00080000;
const K_CGEVENT_FLAG_MASK_COMMAND: CGEventFlags = 0x00100000;
const K_CGMOUSE_EVENT_CLICK_STATE: u32 = 23;
const K_CGMOUSE_BUTTON_LEFT: CGMouseButton = 0;
const K_CGMOUSE_BUTTON_RIGHT: CGMouseButton = 1;

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGEventSourceCreate(source_state_id: u32) -> CGEventSourceRef;
    fn CGEventCreate(source: CGEventSourceRef) -> CGEventRef;
    fn CGEventGetLocation(event: CGEventRef) -> CGPoint;
    fn CGEventCreateMouseEvent(
        source: CGEventSourceRef, mouse_type: CGEventType,
        point: CGPoint, mouse_button: CGMouseButton,
    ) -> CGEventRef;
    fn CGEventCreateScrollWheelEvent(
        source: CGEventSourceRef, units: u32, wheel_count: u32, wheel1: i32, ...
    ) -> CGEventRef;
    fn CGEventCreateKeyboardEvent(
        source: CGEventSourceRef, virtual_key: CGKeyCode, key_down: bool,
    ) -> CGEventRef;
    fn CGEventSetFlags(event: CGEventRef, flags: CGEventFlags);
    fn CGEventSetIntegerValueField(event: CGEventRef, field: u32, value: i64);
    fn CGEventPost(tap: CGEventTapLocation, event: CGEventRef);
    fn CGEventCreateCopy(source: CGEventRef) -> CGEventRef;
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CGPoint {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CGRect {
    origin: CGPoint,
    size: CGSize,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CGSize {
    width: f64,
    height: f64,
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGWindowListCopyWindowInfo(options: u32, window_id: u32) -> CFArrayRef;
}

const K_CG_WINDOW_LIST_OPTION_ON_SCREEN_ONLY: u32 = 1;

// ==================== Process FFI ====================

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrusted() -> bool;
}

extern "C" {
    fn NSRunningApplication_currentApplication() -> *mut c_void;
}

// ==================== 处理器实现 ====================

pub struct MacComputerUseHandler {
    event_source: CGEventSourceRef,
}

impl MacComputerUseHandler {
    pub fn new() -> Self {
        let event_source = unsafe { CGEventSourceCreate(0) };
        Self { event_source }
    }

    fn ax_get_string(element: AXUIElementRef, attr: &str) -> Option<String> {
        let attr_cf = CFString::new(attr);
        let mut value: CFTypeRef = ptr::null();
        let err = unsafe {
            AXUIElementCopyAttributeValue(element, attr_cf.as_concrete_TypeRef(), &mut value)
        };
        if err != K_AXERROR_SUCCESS || value.is_null() { return None; }
        let result = unsafe {
            let cf_str = value as CFStringRef;
            CFString::wrap_under_get_rule(cf_str).to_string()
        };
        unsafe { CFRelease(value); }
        Some(result)
    }

    fn ax_get_bool(element: AXUIElementRef, attr: &str) -> bool {
        let attr_cf = CFString::new(attr);
        let mut value: CFTypeRef = ptr::null();
        let err = unsafe {
            AXUIElementCopyAttributeValue(element, attr_cf.as_concrete_TypeRef(), &mut value)
        };
        if err != K_AXERROR_SUCCESS || value.is_null() { return false; }
        let result = unsafe {
            CFBoolean::wrap_under_get_rule(value as _).unwrap() == CFBoolean::true_value()
        };
        unsafe { CFRelease(value); }
        result
    }

    fn ax_get_rect(element: AXUIElementRef) -> Option<Rect> {
        let pos_attr = CFString::new("AXPosition");
        let size_attr = CFString::new("AXSize");
        let mut pos_val: CFTypeRef = ptr::null();
        let mut size_val: CFTypeRef = ptr::null();
        let err1 = unsafe {
            AXUIElementCopyAttributeValue(element, pos_attr.as_concrete_TypeRef(), &mut pos_val)
        };
        let err2 = unsafe {
            AXUIElementCopyAttributeValue(element, size_attr.as_concrete_TypeRef(), &mut size_val)
        };
        if err1 != K_AXERROR_SUCCESS || err2 != K_AXERROR_SUCCESS { return None; }
        // AXValue 包含 CGPoint 和 CGSize
        let rect = unsafe {
            let mut point = CGPoint { x: 0.0, y: 0.0 };
            let mut size = CGSize { width: 0.0, height: 0.0 };
            // AXValueGetValue
            extern "C" {
                fn AXValueGetValue(value: CFTypeRef, value_type: u32, out: *mut c_void) -> bool;
            }
            AXValueGetValue(pos_val, 1, &mut point as *mut _ as *mut c_void); // kAXValueCGPointType = 1
            AXValueGetValue(size_val, 3, &mut size as *mut _ as *mut c_void); // kAXValueCGSizeType = 3
            CFRelease(pos_val);
            CFRelease(size_val);
            Rect {
                x: point.x as i32, y: point.y as i32,
                width: size.width as i32, height: size.height as i32,
            }
        };
        Some(rect)
    }

    fn ax_get_children(element: AXUIElementRef) -> Vec<AXUIElementRef> {
        let attr = CFString::new("AXChildren");
        let mut value: CFTypeRef = ptr::null();
        let err = unsafe {
            AXUIElementCopyAttributeValue(element, attr.as_concrete_TypeRef(), &mut value)
        };
        if err != K_AXERROR_SUCCESS || value.is_null() { return Vec::new(); }
        let array = value as CFArrayRef;
        let count = unsafe { CFArrayGetCount(array) } as usize;
        extern "C" { fn CFRetain(cf: CFTypeRef) -> CFTypeRef; }
        let mut children = Vec::with_capacity(count);
        for i in 0..count {
            let child = unsafe { CFArrayGetValueAtIndex(array, i as isize) } as AXUIElementRef;
            if !child.is_null() {
                unsafe { CFRetain(child as CFTypeRef); }
                children.push(child);
            }
        }
        unsafe { CFRelease(value); }
        children
    }

    fn ax_get_role(element: AXUIElementRef) -> String {
        Self::ax_get_string(element, "AXRole").unwrap_or_else(|| "unknown".to_string())
    }

    fn ax_role_to_role(ax_role: &str) -> &str {
        match ax_role {
            "AXButton" => "button", "AXCheckBox" => "checkbox",
            "AXRadioButton" => "radiobutton", "AXTextField" => "edit",
            "AXTextArea" => "edit", "AXStaticText" => "text",
            "AXList" => "list", "AXRow" => "listitem",
            "AXMenu" => "menu", "AXMenuItem" => "menuitem",
            "AXMenuBar" => "menubar", "AXPopUpButton" => "combobox",
            "AXSlider" => "slider", "AXScrollBar" => "scrollbar",
            "AXTabGroup" => "tab", "AXTable" => "list",
            "AXOutline" => "tree", "AXWindow" => "window",
            "AXScrollArea" => "pane", "AXGroup" => "pane",
            "AXSplitGroup" => "pane", "AXToolbar" => "toolbar",
            "AXImage" => "image", "AXLink" => "hyperlink",
            "AXWebArea" => "document", "AXSheet" => "window",
            "AXDrawer" => "window", "AXApplication" => "window",
            _ => "unknown",
        }
    }

    fn element_to_node(
        &self, element: AXUIElementRef, path_prefix: &str, index: usize,
        role: &str, depth: usize, max_depth: Option<i32>,
    ) -> AccessibilityNode {
        let name = Self::ax_get_string(element, "AXTitle")
            .or_else(|| Self::ax_get_string(element, "AXDescription"))
            .unwrap_or_default();
        let description = Self::ax_get_string(element, "AXHelp").unwrap_or_default();
        let value = Self::ax_get_string(element, "AXValue");
        let focused = Self::ax_get_bool(element, "AXFocused");
        let enabled = Self::ax_get_bool(element, "AXEnabled");
        let bounds = Self::ax_get_rect(element);

        let node_path = if path_prefix.is_empty() {
            format!("{}[{}]", role, index)
        } else {
            format!("{}/{}[{}]", path_prefix, role, index)
        };

        let mut actions = Vec::new();
        // 检查可用操作
        let actions_attr = CFString::new("AXActions");
        let mut actions_val: CFTypeRef = ptr::null();
        if unsafe { AXUIElementCopyAttributeValue(element, actions_attr.as_concrete_TypeRef(), &mut actions_val) } == K_AXERROR_SUCCESS {
            if !actions_val.is_null() {
                let arr = actions_val as CFArrayRef;
                let count = unsafe { CFArrayGetCount(arr) } as usize;
                for i in 0..count {
                    let action_name = unsafe {
                        let s = CFArrayGetValueAtIndex(arr, i as isize) as CFStringRef;
                        CFString::wrap_under_get_rule(s).to_string()
                    };
                    actions.push(action_name);
                }
                unsafe { CFRelease(actions_val); }
            }
        }
        if value.is_some() { actions.push("setValue".to_string()); }

        let mut children = Vec::new();
        if max_depth.map_or(true, |d| depth < d as usize) {
            let child_elements = Self::ax_get_children(element);
            for (i, child) in child_elements.iter().enumerate() {
                let child_role = Self::ax_role_to_role(&Self::ax_get_role(*child));
                children.push(self.element_to_node(
                    *child, &node_path, i, child_role, depth + 1, max_depth,
                ));
                unsafe { CFRelease(*child as CFTypeRef); }
            }
        }

        AccessibilityNode {
            path: node_path, role: role.to_string(), name, value, description,
            bounds, children, actions, focused, enabled,
        }
    }

    fn find_element_by_path(element: AXUIElementRef, path: &str) -> Result<AXUIElementRef, String> {
        let parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
        let mut current = element;
        extern "C" { fn CFRetain(cf: CFTypeRef) -> CFTypeRef; }
        extern "C" { fn CFRelease(cf: CFTypeRef); }

        for part in &parts {
            let (role, idx_str): (&str, &str) = if let Some(bp) = part.rfind('[') {
                (&part[..bp], &part[bp + 1..part.len() - 1])
            } else { (part, "0") };
            let target_idx: usize = idx_str.parse().unwrap_or(0);
            let children = Self::ax_get_children(current);
            let mut found = false;
            let mut child_idx = 0;
            for child in &children {
                let child_role_name = Self::ax_role_to_role(&Self::ax_get_role(*child));
                if child_role_name == role {
                    if child_idx == target_idx {
                        current = *child;
                        found = true;
                        // retain the one we keep, release the rest
                        unsafe { CFRetain(current as CFTypeRef); }
                        break;
                    }
                    child_idx += 1;
                }
            }
            for child in &children { unsafe { CFRelease(*child as CFTypeRef); } }
            if !found { return Err(format!("路径 '{}' 中未找到元素 '{}'", path, part)); }
        }
        Ok(current)
    }

    fn search_recursive(
        element: AXUIElementRef, query: &str, role_filter: Option<&str>,
        path_prefix: &str, index: usize, depth: usize, results: &mut Vec<AccessibilityNode>,
    ) {
        if depth > 15 { return; }
        let ax_role = Self::ax_get_role(element);
        let role = Self::ax_role_to_role(&ax_role);
        let name = Self::ax_get_string(element, "AXTitle")
            .or_else(|| Self::ax_get_string(element, "AXDescription"))
            .unwrap_or_default();
        let node_path = if path_prefix.is_empty() {
            format!("{}[{}]", role, index)
        } else {
            format!("{}/{}[{}]", path_prefix, role, index)
        };
        if name.to_lowercase().contains(&query.to_lowercase()) && role_filter.map_or(true, |r| role == r) {
            let bounds = Self::ax_get_rect(element);
            let value = Self::ax_get_string(element, "AXValue");
            let focused = Self::ax_get_bool(element, "AXFocused");
            let enabled = Self::ax_get_bool(element, "AXEnabled");
            results.push(AccessibilityNode {
                path: node_path.clone(), role: role.to_string(), name,
                value, description: String::new(), bounds,
                children: Vec::new(), actions: Vec::new(),
                focused, enabled,
            });
        }
        let children = Self::ax_get_children(element);
        extern "C" { fn CFRelease(cf: CFTypeRef); }
        for (i, child) in children.iter().enumerate() {
            Self::search_recursive(*child, query, role_filter, &node_path, i, depth + 1, results);
            unsafe { CFRelease(*child as CFTypeRef); }
        }
    }

    fn key_to_keycode(key: &str) -> CGKeyCode {
        match key.to_lowercase().as_str() {
            "enter" | "return" => 36, "tab" => 48,
            "escape" | "esc" => 53, "backspace" | "back" => 51,
            "delete" | "del" => 117, "space" => 49,
            "up" => 126, "down" => 125, "left" => 123, "right" => 124,
            "home" => 115, "end" => 119,
            "pageup" | "page_up" => 116, "pagedown" | "page_down" => 121,
            "a" => 0, "b" => 11, "c" => 8, "d" => 2, "e" => 14,
            "f" => 3, "g" => 5, "h" => 4, "i" => 34, "j" => 38,
            "k" => 40, "l" => 37, "m" => 46, "n" => 45, "o" => 31,
            "p" => 35, "q" => 12, "r" => 15, "s" => 1, "t" => 17,
            "u" => 32, "v" => 9, "w" => 13, "x" => 7, "y" => 16, "z" => 6,
            "0" => 29, "1" => 18, "2" => 19, "3" => 20, "4" => 21,
            "5" => 23, "6" => 22, "7" => 26, "8" => 28, "9" => 25,
            _ => 0xFFFF,
        }
    }

    fn key_to_flags(key: &str) -> CGEventFlags {
        match key.to_lowercase().as_str() {
            "shift" => K_CGEVENT_FLAG_MASK_SHIFT,
            "ctrl" | "control" => K_CGEVENT_FLAG_MASK_CONTROL,
            "alt" | "option" => K_CGEVENT_FLAG_MASK_ALTERNATE,
            "cmd" | "command" | "meta" | "win" => K_CGEVENT_FLAG_MASK_COMMAND,
            _ => 0,
        }
    }

    fn element_point(&self, element_path: &str, offset: Option<(i32, i32)>) -> Result<(i32, i32), String> {
        let system_wide = unsafe { AXUIElementCreateSystemWide() };
        if system_wide.is_null() { return Err("创建系统级 AXUIElement 失败".to_string()); }
        let element = Self::find_element_by_path(system_wide, element_path)?;
        let bounds = Self::ax_get_rect(element).ok_or("获取元素边界失败")?;
        unsafe {
            CFRelease(system_wide as CFTypeRef);
            CFRelease(element as CFTypeRef);
        }
        Ok(match offset {
            Some((ox, oy)) => (bounds.x + ox, bounds.y + oy),
            None => (bounds.x + bounds.width / 2, bounds.y + bounds.height / 2),
        })
    }

    fn post_mouse(&self, event_type: CGEventType, x: i32, y: i32, button: CGMouseButton, click_state: i64) {
        let point = CGPoint { x: x as f64, y: y as f64 };
        unsafe {
            let event = CGEventCreateMouseEvent(self.event_source, event_type, point, button);
            if click_state > 0 {
                CGEventSetIntegerValueField(event, K_CGMOUSE_EVENT_CLICK_STATE, click_state);
            }
            CGEventPost(K_CGEVENT_TAP_CGHID_EVENT_TAP, event);
            CFRelease(event as CFTypeRef);
        }
    }

    fn click_at(&self, x: i32, y: i32, right: bool, times: u32) {
        let mut rng = super::SimpleRng::new();
        self.human_move_to(x, y, &mut rng);
        let (down, up, button) = if right {
            (K_CGEVENT_RIGHT_MOUSE_DOWN, K_CGEVENT_RIGHT_MOUSE_UP, K_CGMOUSE_BUTTON_RIGHT)
        } else {
            (K_CGEVENT_LEFT_MOUSE_DOWN, K_CGEVENT_LEFT_MOUSE_UP, K_CGMOUSE_BUTTON_LEFT)
        };
        for i in 1..=times {
            self.post_mouse(down, x, y, button, i as i64);
            self.post_mouse(up, x, y, button, i as i64);
            if i < times {
                rng.sleep_ms(70, 120);
            }
        }
    }

    fn cursor_pos(&self) -> (i32, i32) {
        unsafe {
            let event = CGEventCreate(ptr::null());
            if event.is_null() {
                return (0, 0);
            }
            let p = CGEventGetLocation(event);
            CFRelease(event as CFTypeRef);
            (p.x as i32, p.y as i32)
        }
    }

    /// 以拟人轨迹（弧线 + 缓动 + 抖动 + 随机间隔）将鼠标移动到目标坐标
    fn human_move_to(&self, x: i32, y: i32, rng: &mut super::SimpleRng) {
        let from = self.cursor_pos();
        for (px, py) in super::human_path(from, (x, y), rng) {
            self.post_mouse(K_CGEVENT_MOUSE_MOVED, px, py, K_CGMOUSE_BUTTON_LEFT, 0);
            rng.sleep_ms(4, 14);
        }
    }

    fn window_owner_name(window_id: &str) -> Result<String, String> {
        let target: i64 = window_id.parse().map_err(|_| "无效的 windowId".to_string())?;
        let window_list = unsafe {
            CGWindowListCopyWindowInfo(K_CG_WINDOW_LIST_OPTION_ON_SCREEN_ONLY, 0)
        };
        if window_list.is_null() { return Err("获取窗口列表失败".to_string()); }
        let count = unsafe { CFArrayGetCount(window_list) } as usize;
        let mut owner = None;
        for i in 0..count {
            let dict_ref = unsafe { CFArrayGetValueAtIndex(window_list, i as isize) } as CFTypeRef;
            if dict_ref.is_null() { continue; }
            let dict: CFDictionary = unsafe { CFDictionary::wrap_under_get_rule(dict_ref as _) };
            let wid = dict.find("kCGWindowNumber".to_void())
                .and_then(|v| {
                    let n = *v as CFTypeRef;
                    if !n.is_null() {
                        let mut val: i64 = 0;
                        extern "C" { fn CFNumberGetValue(n: CFTypeRef, t: i32, v: *mut c_void) -> bool; }
                        unsafe { CFNumberGetValue(n, 4, &mut val as *mut _ as *mut c_void); }
                        Some(val)
                    } else { None }
                });
            if wid == Some(target) {
                owner = dict.find("kCGWindowOwnerName".to_void())
                    .map(|v| unsafe { CFString::wrap_under_get_rule(*v as CFStringRef).to_string() });
                break;
            }
        }
        unsafe { CFRelease(window_list as CFTypeRef); }
        owner.ok_or_else(|| format!("未找到窗口 {}", window_id))
    }
}

impl Drop for MacComputerUseHandler {
    fn drop(&mut self) {
        if !self.event_source.is_null() {
            unsafe { CFRelease(self.event_source as CFTypeRef); }
        }
    }
}

impl ComputerUseHandler for MacComputerUseHandler {
    fn get_desktop_tree(&self) -> Result<Vec<WindowInfo>, String> {
        let window_list = unsafe {
            CGWindowListCopyWindowInfo(K_CG_WINDOW_LIST_OPTION_ON_SCREEN_ONLY, 0)
        };
        if window_list.is_null() { return Ok(Vec::new()); }
        let count = unsafe { CFArrayGetCount(window_list) } as usize;
        let mut windows = Vec::new();
        for i in 0..count {
            let dict_ref = unsafe { CFArrayGetValueAtIndex(window_list, i as isize) } as CFTypeRef;
            if dict_ref.is_null() { continue; }
            let dict: CFDictionary = unsafe { CFDictionary::wrap_under_get_rule(dict_ref as _) };
            // 获取窗口信息
            let title = dict.find("kCGWindowName".to_void())
                .map(|v| unsafe { CFString::wrap_under_get_rule(*v as CFStringRef).to_string() })
                .unwrap_or_default();
            let owner = dict.find("kCGWindowOwnerName".to_void())
                .map(|v| unsafe { CFString::wrap_under_get_rule(*v as CFStringRef).to_string() })
                .unwrap_or_default();
            let layer = dict.find("kCGWindowLayer".to_void())
                .and_then(|v| {
                    let n = *v as CFTypeRef;
                    if !n.is_null() {
                        let mut val: i64 = 0;
                        extern "C" { fn CFNumberGetValue(n: CFTypeRef, t: i32, v: *mut c_void) -> bool; }
                        unsafe { CFNumberGetValue(n, 4, &mut val as *mut _ as *mut c_void); }
                        Some(val)
                    } else { None }
                })
                .unwrap_or(0);
            if layer != 0 || title.is_empty() { continue; }
            let bounds_key = "kCGWindowBounds".to_void();
            let bounds = dict.find(bounds_key).and_then(|v| {
                extern "C" {
                    fn AXValueGetValue(value: CFTypeRef, value_type: u32, out: *mut c_void) -> bool;
                }
                let mut rect = CGRect { origin: CGPoint { x: 0.0, y: 0.0 }, size: CGSize { width: 0.0, height: 0.0 } };
                let ok = unsafe { AXValueGetValue(*v as CFTypeRef, 2, &mut rect as *mut _ as *mut c_void) };
                if ok {
                    Some(Rect { x: rect.origin.x as i32, y: rect.origin.y as i32, width: rect.size.width as i32, height: rect.size.height as i32 })
                } else { None }
            });
            let wid = dict.find("kCGWindowNumber".to_void())
                .and_then(|v| {
                    let n = *v as CFTypeRef;
                    if !n.is_null() {
                        let mut val: i64 = 0;
                        extern "C" { fn CFNumberGetValue(n: CFTypeRef, t: i32, v: *mut c_void) -> bool; }
                        unsafe { CFNumberGetValue(n, 4, &mut val as *mut _ as *mut c_void); }
                        Some(val.to_string())
                    } else { None }
                })
                .unwrap_or_else(|| i.to_string());
            windows.push(WindowInfo {
                window_id: wid, title, app_name: owner,
                bounds: bounds.unwrap_or(Rect { x: 0, y: 0, width: 0, height: 0 }),
                // CGWindowList 按前后顺序返回，第一个 layer 0 窗口即前台焦点窗口
                focused: windows.is_empty(),
            });
        }
        unsafe { CFRelease(window_list as CFTypeRef); }
        Ok(windows)
    }

    fn get_accessibility_tree(&self, window_id: &str, max_depth: Option<i32>) -> Result<AccessibilityNode, String> {
        // 通过 window_id 找到对应的进程并创建 AXUIElement
        let system_wide = unsafe { AXUIElementCreateSystemWide() };
        if system_wide.is_null() { return Err("创建系统级 AXUIElement 失败".to_string()); }
        let role = "window";
        let node = self.element_to_node(system_wide, "", 0, role, 0, max_depth.or(Some(5)));
        unsafe { CFRelease(system_wide as CFTypeRef); }
        Ok(node)
    }

    fn find_elements(&self, query: &str, role: Option<&str>, _window_id: Option<&str>) -> Result<Vec<AccessibilityNode>, String> {
        let system_wide = unsafe { AXUIElementCreateSystemWide() };
        if system_wide.is_null() { return Err("创建系统级 AXUIElement 失败".to_string()); }
        let mut results = Vec::new();
        Self::search_recursive(system_wide, query, role, "", 0, 0, &mut results);
        unsafe { CFRelease(system_wide as CFTypeRef); }
        Ok(results)
    }

    fn click_element(&self, element_path: &str, offset: Option<(i32, i32)>) -> Result<(), String> {
        let (cx, cy) = self.element_point(element_path, offset)?;
        self.click_at(cx, cy, false, 1);
        Ok(())
    }

    fn type_text(&self, text: &str) -> Result<(), String> {
        // 使用 AXUIElement 设置值或直接键盘输入
        for ch in text.chars() {
            // macOS 没有直接的 Unicode 输入，需要通过 AXUIElement 或 CGEventPostString
            // 使用 kCGEventKeyDown + Unicode 字符串
            let key_str = CFString::new(&ch.to_string());
            extern "C" {
                fn CGEventKeyboardSetUnicodeString(event: CGEventRef, length: usize, string: *const u16);
            }
            unsafe {
                let event = CGEventCreateKeyboardEvent(self.event_source, 0, true);
                let utf16: Vec<u16> = ch.encode_utf16().collect();
                CGEventKeyboardSetUnicodeString(event, utf16.len(), utf16.as_ptr());
                CGEventPost(K_CGEVENT_TAP_CGHID_EVENT_TAP, event);
                CFRelease(event as CFTypeRef);
            }
        }
        Ok(())
    }

    fn keyboard_hotkey(&self, keys: &[String]) -> Result<(), String> {
        let mut flags: CGEventFlags = 0;
        let mut main_key: Option<CGKeyCode> = None;

        for key in keys {
            let flag = Self::key_to_flags(key);
            if flag != 0 {
                flags |= flag;
            } else {
                let keycode = Self::key_to_keycode(key);
                if keycode == 0xFFFF { return Err(format!("未知的按键: {}", key)); }
                main_key = Some(keycode);
            }
        }

        if let Some(keycode) = main_key {
            unsafe {
                let event = CGEventCreateKeyboardEvent(self.event_source, keycode, true);
                CGEventSetFlags(event, flags);
                CGEventPost(K_CGEVENT_TAP_CGHID_EVENT_TAP, event);
                let up_event = CGEventCreateKeyboardEvent(self.event_source, keycode, false);
                CGEventSetFlags(up_event, flags);
                CGEventPost(K_CGEVENT_TAP_CGHID_EVENT_TAP, up_event);
                CFRelease(event as CFTypeRef);
                CFRelease(up_event as CFTypeRef);
            }
        }
        Ok(())
    }

    fn keyboard_key_press(&self, key: &str) -> Result<(), String> {
        let keycode = Self::key_to_keycode(key);
        if keycode == 0xFFFF { return Err(format!("未知的按键: {}", key)); }
        unsafe {
            let down = CGEventCreateKeyboardEvent(self.event_source, keycode, true);
            let up = CGEventCreateKeyboardEvent(self.event_source, keycode, false);
            CGEventPost(K_CGEVENT_TAP_CGHID_EVENT_TAP, down);
            CGEventPost(K_CGEVENT_TAP_CGHID_EVENT_TAP, up);
            CFRelease(down as CFTypeRef);
            CFRelease(up as CFTypeRef);
        }
        Ok(())
    }

    fn scroll_element(&self, element_path: &str, direction: &str, amount: i32) -> Result<(), String> {
        let (cx, cy) = self.element_point(element_path, None)?;

        // 先移动鼠标到元素位置
        let point = CGPoint { x: cx as f64, y: cy as f64 };
        unsafe {
            let move_event = CGEventCreateMouseEvent(self.event_source, K_CGEVENT_MOUSE_MOVED, point, 0);
            CGEventPost(K_CGEVENT_TAP_CGHID_EVENT_TAP, move_event);
            CFRelease(move_event as CFTypeRef);
        }

        let (v_wheel, h_wheel) = match direction {
            "up" => (amount * 3, 0),
            "down" => (-(amount * 3), 0),
            "right" => (0, amount * 3),
            "left" => (0, -(amount * 3)),
            _ => return Err("仅支持 up/down/left/right".to_string()),
        };
        unsafe {
            let scroll = CGEventCreateScrollWheelEvent(self.event_source, 0, 2, v_wheel, h_wheel);
            CGEventPost(K_CGEVENT_TAP_CGHID_EVENT_TAP, scroll);
            CFRelease(scroll as CFTypeRef);
        }
        Ok(())
    }

    fn set_element_value(&self, element_path: &str, value: &str) -> Result<(), String> {
        let system_wide = unsafe { AXUIElementCreateSystemWide() };
        if system_wide.is_null() { return Err("创建系统级 AXUIElement 失败".to_string()); }
        let element = Self::find_element_by_path(system_wide, element_path)?;
        let attr = CFString::new("AXValue");
        let value_cf = CFString::new(value);
        let err = unsafe {
            AXUIElementSetAttributeValue(element, attr.as_concrete_TypeRef(), value_cf.as_CFTypeRef())
        };
        unsafe { CFRelease(system_wide as CFTypeRef); }
        unsafe { CFRelease(element as CFTypeRef); }
        if err != K_AXERROR_SUCCESS { return Err(format!("设置值失败, AXError: {}", err)); }
        Ok(())
    }

    fn activate_window(&self, window_id: &str) -> Result<(), String> {
        let owner = Self::window_owner_name(window_id)?;
        let script = format!("tell application \"{}\" to activate", owner.replace('"', "\\\""));
        let output = std::process::Command::new("osascript")
            .args(["-e", &script])
            .output()
            .map_err(|e| format!("osascript 执行失败: {}", e))?;
        if !output.status.success() {
            return Err(format!("激活窗口失败: {}", String::from_utf8_lossy(&output.stderr)));
        }
        Ok(())
    }

    fn right_click_element(&self, element_path: &str) -> Result<(), String> {
        let (cx, cy) = self.element_point(element_path, None)?;
        self.click_at(cx, cy, true, 1);
        Ok(())
    }

    fn double_click_element(&self, element_path: &str, offset: Option<(i32, i32)>) -> Result<(), String> {
        let (cx, cy) = self.element_point(element_path, offset)?;
        self.click_at(cx, cy, false, 2);
        Ok(())
    }

    fn mouse_move(&self, x: i32, y: i32) -> Result<(), String> {
        let mut rng = super::SimpleRng::new();
        self.human_move_to(x, y, &mut rng);
        Ok(())
    }

    fn mouse_drag(&self, from_x: i32, from_y: i32, to_x: i32, to_y: i32) -> Result<(), String> {
        let mut rng = super::SimpleRng::new();
        self.human_move_to(from_x, from_y, &mut rng);
        rng.sleep_ms(40, 90);
        self.post_mouse(K_CGEVENT_LEFT_MOUSE_DOWN, from_x, from_y, K_CGMOUSE_BUTTON_LEFT, 0);
        rng.sleep_ms(30, 80);
        for (px, py) in super::human_path((from_x, from_y), (to_x, to_y), &mut rng) {
            self.post_mouse(K_CGEVENT_LEFT_MOUSE_DRAGGED, px, py, K_CGMOUSE_BUTTON_LEFT, 0);
            rng.sleep_ms(8, 20);
        }
        rng.sleep_ms(20, 60);
        self.post_mouse(K_CGEVENT_LEFT_MOUSE_UP, to_x, to_y, K_CGMOUSE_BUTTON_LEFT, 0);
        Ok(())
    }

    fn screenshot(&self, window_id: Option<&str>) -> Result<String, String> {
        let path = std::env::temp_dir().join(format!("axiom-agent-screenshot-{}.png", uuid::Uuid::new_v4()));
        // -x 静音，-C 捕获光标
        let mut args = vec!["-x".to_string(), "-C".to_string()];
        if let Some(wid) = window_id {
            args.push(format!("-l{}", wid));
        }
        args.push(path.to_string_lossy().to_string());
        let output = std::process::Command::new("screencapture")
            .args(&args)
            .output()
            .map_err(|e| format!("screencapture 执行失败: {}", e))?;
        if !output.status.success() {
            return Err(format!("截图失败: {}", String::from_utf8_lossy(&output.stderr)));
        }
        let bytes = std::fs::read(&path).map_err(|e| format!("读取截图文件失败: {}", e))?;
        let _ = std::fs::remove_file(&path);
        super::screenshot_to_data_url(&bytes, None, (0, 0))
    }
}
