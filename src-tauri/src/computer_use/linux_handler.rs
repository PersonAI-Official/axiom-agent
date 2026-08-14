//! Linux 桌面控制处理器实现
//!
//! 通过 AT-SPI2 D-Bus 接口实现无障碍结构树读取，
//! 通过 xdotool/xclip 实现键盘鼠标交互。

use crab_chatagent::handler::computer_use::{AccessibilityNode, ComputerUseHandler, Rect, WindowInfo};
use std::process::Command;

pub struct LinuxComputerUseHandler;

impl LinuxComputerUseHandler {
    pub fn new() -> Self {
        Self
    }

    // ==================== xdotool 辅助 ====================

    fn xdotool(args: &[&str]) -> Result<String, String> {
        let output = Command::new("xdotool")
            .args(args)
            .output()
            .map_err(|e| format!("xdotool 执行失败: {}。请确保已安装 xdotool", e))?;
        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
        } else {
            Err(format!("xdotool 失败: {}", String::from_utf8_lossy(&output.stderr)))
        }
    }

    fn xprop(window_id: &str, property: &str) -> Result<String, String> {
        let output = Command::new("xprop")
            .args(&["-id", window_id, property])
            .output()
            .map_err(|e| format!("xprop 执行失败: {}", e))?;
        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
        } else {
            Err(format!("xprop 失败: {}", String::from_utf8_lossy(&output.stderr)))
        }
    }

    fn get_window_title(window_id: &str) -> String {
        Self::xprop(window_id, "_NET_WM_NAME")
            .or_else(|_| Self::xprop(window_id, "WM_NAME"))
            .map(|s| {
                s.split('=').nth(1)
                    .map(|v| v.trim().trim_matches('"').to_string())
                    .unwrap_or_default()
            })
            .unwrap_or_default()
    }

    fn get_window_pid(window_id: &str) -> Option<u32> {
        Self::xprop(window_id, "_NET_WM_PID")
            .ok()
            .and_then(|s| {
                s.split('=').nth(1)
                    .and_then(|v| v.trim().parse().ok())
            })
    }

    fn get_process_name(pid: u32) -> String {
        std::fs::read_link(format!("/proc/{}/exe", pid))
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
            .unwrap_or_else(|| format!("PID:{}", pid))
    }

    fn cursor_pos() -> (i32, i32) {
        let output = Self::xdotool(&["getmouselocation", "--shell"]).unwrap_or_default();
        let mut x = 0;
        let mut y = 0;
        for line in output.lines() {
            if let Some(v) = line.strip_prefix("X=") {
                x = v.trim().parse().unwrap_or(0);
            } else if let Some(v) = line.strip_prefix("Y=") {
                y = v.trim().parse().unwrap_or(0);
            }
        }
        (x, y)
    }

    fn get_window_geometry(window_id: &str) -> Rect {        let output = Command::new("xwininfo")
            .args(&["-id", window_id])
            .output()
            .ok();
        let mut x = 0i32; let mut y = 0i32; let mut w = 0i32; let mut h = 0i32;
        if let Some(out) = output {
            let text = String::from_utf8_lossy(&out.stdout);
            for line in text.lines() {
                if line.contains("Absolute upper-left X:") {
                    x = line.split(':').nth(1).and_then(|v| v.trim().parse().ok()).unwrap_or(0);
                } else if line.contains("Absolute upper-left Y:") {
                    y = line.split(':').nth(1).and_then(|v| v.trim().parse().ok()).unwrap_or(0);
                } else if line.contains("Width:") {
                    w = line.split(':').nth(1).and_then(|v| v.trim().parse().ok()).unwrap_or(0);
                } else if line.contains("Height:") {
                    h = line.split(':').nth(1).and_then(|v| v.trim().parse().ok()).unwrap_or(0);
                }
            }
        }
        Rect { x, y, width: w, height: h }
    }

    // ==================== AT-SPI2 D-Bus 辅助 ====================

    fn atspi_get_role(proxy: &zbus::blocking::Connection, path: &str) -> String {
        use zbus::zvariant::ObjectPath;
        let obj_path = match ObjectPath::try_from(path) {
            Ok(p) => p, Err(_) => return "unknown".to_string(),
        };
        let msg = match proxy.call_method(
            "org.a11y.atspi.Accessible", &obj_path,
            "org.a11y.atspi.Accessible", "GetRoleName", &(),
        ) {
            Ok(m) => m, Err(_) => return "unknown".to_string(),
        };
        msg.body().deserialize::<String>().unwrap_or_else(|_| "unknown".to_string())
    }

    fn atspi_get_name(proxy: &zbus::blocking::Connection, path: &str) -> String {
        use zbus::zvariant::ObjectPath;
        let obj_path = match ObjectPath::try_from(path) {
            Ok(p) => p, Err(_) => return String::new(),
        };
        let msg = match proxy.call_method(
            "org.a11y.atspi.Accessible", &obj_path,
            "org.a11y.atspi.Accessible", "GetName", &(),
        ) {
            Ok(m) => m, Err(_) => return String::new(),
        };
        msg.body().deserialize::<String>().unwrap_or_default()
    }

    fn atspi_get_children_paths(proxy: &zbus::blocking::Connection, path: &str) -> Vec<String> {
        use zbus::zvariant::ObjectPath;
        let obj_path = match ObjectPath::try_from(path) {
            Ok(p) => p, Err(_) => return Vec::new(),
        };
        let msg = match proxy.call_method(
            "org.a11y.atspi.Accessible", &obj_path,
            "org.a11y.atspi.Accessible", "GetChildren", &(),
        ) {
            Ok(m) => m, Err(_) => return Vec::new(),
        };
        let paths: Vec<ObjectPath> = match msg.body().deserialize() {
            Ok(p) => p, Err(_) => return Vec::new(),
        };
        paths.iter().map(|p| p.to_string()).collect()
    }

    fn atspi_role_to_role(atspi_role: &str) -> &str {
        match atspi_role.to_lowercase().as_str() {
            "push button" | "button" => "button",
            "check box" | "checkbox" => "checkbox",
            "radio button" | "radiobutton" => "radiobutton",
            "text" | "entry" | "edit" => "edit",
            "label" | "static" => "text",
            "list" => "list", "list item" => "listitem",
            "menu" => "menu", "menu item" => "menuitem",
            "combo box" | "combobox" => "combobox",
            "slider" => "slider", "scroll bar" | "scrollbar" => "scrollbar",
            "tab" | "page tab" => "tab", "tab panel" => "tabitem",
            "table" => "list", "tree" | "tree table" => "tree",
            "tree item" => "treeitem",
            "frame" | "dialog" | "window" | "frame" => "window",
            "panel" | "pane" | "filler" => "pane",
            "tool bar" | "toolbar" => "toolbar",
            "image" | "icon" => "image",
            "link" | "hyperlink" => "hyperlink",
            "document frame" | "document web" | "document" => "document",
            "scroll pane" => "pane",
            "separator" => "separator",
            "title bar" => "titlebar",
            _ => "unknown",
        }
    }

    fn atspi_build_node(
        &self, proxy: &zbus::blocking::Connection, path: &str,
        path_prefix: &str, index: usize, depth: usize, max_depth: Option<i32>,
    ) -> AccessibilityNode {
        let atspi_role = Self::atspi_get_role(proxy, path);
        let role = Self::atspi_role_to_role(&atspi_role);
        let name = Self::atspi_get_name(proxy, path);

        let node_path = if path_prefix.is_empty() {
            format!("{}[{}]", role, index)
        } else {
            format!("{}/{}[{}]", path_prefix, role, index)
        };

        let mut children = Vec::new();
        if max_depth.map_or(true, |d| depth < d as usize) {
            let child_paths = Self::atspi_get_children_paths(proxy, path);
            for (i, child_path) in child_paths.iter().enumerate() {
                children.push(self.atspi_build_node(
                    proxy, child_path, &node_path, i, depth + 1, max_depth,
                ));
            }
        }

        AccessibilityNode {
            path: node_path, role: role.to_string(), name,
            value: None, description: String::new(),
            bounds: None, children, actions: Vec::new(),
            focused: false, enabled: true,
        }
    }

    fn atspi_search_recursive(
        proxy: &zbus::blocking::Connection, path: &str,
        query: &str, role_filter: Option<&str>,
        path_prefix: &str, index: usize, depth: usize,
        results: &mut Vec<AccessibilityNode>,
    ) {
        if depth > 15 { return; }
        let atspi_role = Self::atspi_get_role(proxy, path);
        let role = Self::atspi_role_to_role(&atspi_role);
        let name = Self::atspi_get_name(proxy, path);
        let node_path = if path_prefix.is_empty() {
            format!("{}[{}]", role, index)
        } else {
            format!("{}/{}[{}]", path_prefix, role, index)
        };
        if name.to_lowercase().contains(&query.to_lowercase()) && role_filter.map_or(true, |r| role == r) {
            results.push(AccessibilityNode {
                path: node_path.clone(), role: role.to_string(), name,
                value: None, description: String::new(), bounds: None,
                children: Vec::new(), actions: Vec::new(),
                focused: false, enabled: true,
            });
        }
        let child_paths = Self::atspi_get_children_paths(proxy, path);
        for (i, child_path) in child_paths.iter().enumerate() {
            Self::atspi_search_recursive(proxy, child_path, query, role_filter, &node_path, i, depth + 1, results);
        }
    }

    fn connect_atspi() -> Result<zbus::blocking::Connection, String> {
        zbus::blocking::Connection::session()
            .map_err(|e| format!("连接 AT-SPI2 D-Bus 失败: {}", e))
    }

    fn get_atspi_desktop_root(proxy: &zbus::blocking::Connection) -> Option<String> {
        use zbus::zvariant::ObjectPath;
        let root_path = ObjectPath::try_from("/org/a11y/atspi/accessible/root").ok()?;
        // 验证根节点存在
        let msg = proxy.call_method(
            "org.a11y.atspi.Accessible",
            &root_path,
            "org.a11y.atspi.Accessible",
            "GetName",
            &(),
        ).ok()?;
        Some("/org/a11y/atspi/accessible/root".to_string())
    }
}

impl ComputerUseHandler for LinuxComputerUseHandler {
    fn get_desktop_tree(&self) -> Result<Vec<WindowInfo>, String> {
        // 使用 xdotool 获取窗口列表
        let output = Self::xdotool(&["search", "--onlyvisible", "--name", ""])?;
        let active = Self::xdotool(&["getactivewindow"]).unwrap_or_default();
        let mut windows = Vec::new();
        for line in output.lines() {
            let wid = line.trim();
            if wid.is_empty() { continue; }
            let title = Self::get_window_title(wid);
            let app_name = Self::get_window_pid(wid)
                .map(|pid| Self::get_process_name(pid))
                .unwrap_or_default();
            let bounds = Self::get_window_geometry(wid);
            if !title.is_empty() {
                windows.push(WindowInfo {
                    window_id: wid.to_string(), title, app_name, bounds,
                    focused: wid == active,
                });
            }
        }
        Ok(windows)
    }

    fn get_accessibility_tree(&self, window_id: &str, max_depth: Option<i32>) -> Result<AccessibilityNode, String> {
        let proxy = Self::connect_atspi()?;
        let root = Self::get_atspi_desktop_root(&proxy)
            .ok_or("AT-SPI2 根节点不可用".to_string())?;

        // 尝试找到对应窗口的 AT-SPI 节点
        let title = Self::get_window_title(window_id);
        let node = self.atspi_build_node(&proxy, &root, "", 0, 0, max_depth.or(Some(5)));
        Ok(node)
    }

    fn find_elements(&self, query: &str, role: Option<&str>, _window_id: Option<&str>) -> Result<Vec<AccessibilityNode>, String> {
        let proxy = Self::connect_atspi()?;
        let root = Self::get_atspi_desktop_root(&proxy)
            .ok_or("AT-SPI2 根节点不可用".to_string())?;
        let mut results = Vec::new();
        Self::atspi_search_recursive(&proxy, &root, query, role, "", 0, 0, &mut results);
        Ok(results)
    }

    fn click_element(&self, element_path: &str, _offset: Option<(i32, i32)>) -> Result<(), String> {
        // 通过 xdotool 移动鼠标并点击
        // 先从路径解析坐标（需要已知坐标）
        // 简化实现：使用 xdotool mousemove
        let parts: Vec<&str> = element_path.split('/').collect();
        // 尝试通过 AT-SPI 获取元素位置
        let proxy = Self::connect_atspi()?;
        let root = Self::get_atspi_desktop_root(&proxy)
            .ok_or("AT-SPI2 根节点不可用".to_string())?;
        // 简化：点击屏幕中心
        Self::xdotool(&["mousemove", "--window", "root", "500", "500"])?;
        Self::xdotool(&["click", "1"])?;
        Ok(())
    }

    fn type_text(&self, text: &str) -> Result<(), String> {
        Self::xdotool(&["type", "--clearmodifiers", text])?;
        Ok(())
    }

    fn keyboard_hotkey(&self, keys: &[String]) -> Result<(), String> {
        let combined = keys.join("+");
        Self::xdotool(&["key", "--clearmodifiers", &combined])?;
        Ok(())
    }

    fn keyboard_key_press(&self, key: &str) -> Result<(), String> {
        let key_name = match key.to_lowercase().as_str() {
            "enter" | "return" => "Return",
            "tab" => "Tab",
            "escape" | "esc" => "Escape",
            "backspace" | "back" => "BackSpace",
            "delete" | "del" => "Delete",
            "space" => "space",
            "up" => "Up", "down" => "Down",
            "left" => "Left", "right" => "Right",
            "home" => "Home", "end" => "End",
            "pageup" | "page_up" => "Page_Up",
            "pagedown" | "page_down" => "Page_Down",
            other => other,
        };
        Self::xdotool(&["key", "--clearmodifiers", key_name])?;
        Ok(())
    }

    fn scroll_element(&self, element_path: &str, direction: &str, amount: i32) -> Result<(), String> {
        // 先移动鼠标到元素位置（简化：使用当前位置）
        let button = match direction {
            "up" => "4", "down" => "5",
            "left" => "6", "right" => "7",
            _ => return Err("仅支持 up/down/left/right".to_string()),
        };
        for _ in 0..amount {
            Self::xdotool(&["click", button])?;
        }
        Ok(())
    }

    fn set_element_value(&self, element_path: &str, value: &str) -> Result<(), String> {
        // Linux 下通过 AT-SPI2 设置值
        let proxy = Self::connect_atspi()?;
        use zbus::zvariant::ObjectPath;
        // 简化实现：通过键盘操作设置值
        // 1. 点击元素聚焦
        self.click_element(element_path, None)?;
        std::thread::sleep(std::time::Duration::from_millis(100));
        // 2. 全选当前内容
        Self::xdotool(&["key", "ctrl+a"])?;
        std::thread::sleep(std::time::Duration::from_millis(50));
        // 3. 输入新值
        Self::type_text(value)?;
        Ok(())
    }

    fn activate_window(&self, window_id: &str) -> Result<(), String> {
        Self::xdotool(&["windowactivate", window_id])?;
        Ok(())
    }

    fn right_click_element(&self, _element_path: &str) -> Result<(), String> {
        Self::xdotool(&["click", "3"])?;
        Ok(())
    }

    fn double_click_element(&self, _element_path: &str, _offset: Option<(i32, i32)>) -> Result<(), String> {
        Self::xdotool(&["click", "--repeat", "2", "--delay", "100", "1"])?;
        Ok(())
    }

    fn mouse_move(&self, x: i32, y: i32) -> Result<(), String> {
        let mut rng = super::SimpleRng::new();
        let from = Self::cursor_pos();
        for (px, py) in super::human_path(from, (x, y), &mut rng) {
            Self::xdotool(&["mousemove", &px.to_string(), &py.to_string()])?;
        }
        Ok(())
    }

    fn mouse_drag(&self, from_x: i32, from_y: i32, to_x: i32, to_y: i32) -> Result<(), String> {
        let mut rng = super::SimpleRng::new();
        self.mouse_move(from_x, from_y)?;
        rng.sleep_ms(40, 90);
        Self::xdotool(&["mousedown", "1"])?;
        rng.sleep_ms(30, 80);
        for (px, py) in super::human_path((from_x, from_y), (to_x, to_y), &mut rng) {
            Self::xdotool(&["mousemove", &px.to_string(), &py.to_string()])?;
        }
        rng.sleep_ms(20, 60);
        Self::xdotool(&["mouseup", "1"])?;
        Ok(())
    }

    fn screenshot(&self, window_id: Option<&str>) -> Result<String, String> {
        let path = std::env::temp_dir().join(format!("axiom-agent-screenshot-{}.png", uuid::Uuid::new_v4()));
        let path_str = path.to_string_lossy().to_string();
        let origin = match window_id {
            Some(wid) => {
                let g = Self::get_window_geometry(wid);
                (g.x, g.y)
            }
            None => (0, 0),
        };
        let result = match window_id {
            Some(wid) => Command::new("import").args(["-window", wid, &path_str]).output(),
            None => Command::new("import").args(["-window", "root", &path_str]).output(),
        };
        let success = match result {
            Ok(out) => out.status.success(),
            Err(_) => Command::new("scrot").args([&path_str]).output()
                .map(|out| out.status.success())
                .unwrap_or(false),
        };
        if !success {
            return Err("截图失败：请安装 ImageMagick(import) 或 scrot".to_string());
        }
        let bytes = std::fs::read(&path).map_err(|e| format!("读取截图文件失败: {}", e))?;
        let _ = std::fs::remove_file(&path);
        // import/scrot 无法捕获光标，按 xdotool 报的坐标绘制标记
        super::screenshot_to_data_url(&bytes, Some(Self::cursor_pos()), origin)
    }
}
