//! Windows 桌面控制集成测试 - 打开浏览器百度搜索、滚动、关闭
//!
//! 运行方式: cargo run --example computer_use_test -p axiom-agent-desktop

use axiom_agent_desktop_lib::computer_use::windows_handler::WindowsComputerUseHandler;
use crab_chatagent::handler::computer_use::ComputerUseHandler;
use std::process::Command;
use std::thread;
use std::time::Duration;

fn main() {
    println!("=== Windows 桌面控制集成测试 ===\n");

    let handler = WindowsComputerUseHandler::new();

    // 1. 列出当前桌面窗口
    println!("[1] 获取桌面窗口列表...");
    let windows = handler.get_desktop_tree().expect("获取桌面窗口失败");
    println!("    当前窗口数量: {}", windows.len());
    for w in &windows {
        println!("    - {} | {} | id={}", w.title, w.app_name, w.window_id);
    }

    // 2. 打开默认浏览器访问百度
    println!("\n[2] 打开浏览器访问百度...");
    let result = Command::new("cmd")
        .args(&["/C", "start", "https://www.baidu.com"])
        .spawn();
    match result {
        Ok(_) => println!("    已启动浏览器"),
        Err(e) => { println!("    启动浏览器失败: {}", e); return; }
    }

    // 等待页面加载
    println!("    等待页面加载 (5秒)...");
    thread::sleep(Duration::from_secs(5));

    // 3. 重新获取窗口列表，找到浏览器窗口
    println!("\n[3] 查找浏览器窗口...");
    let windows = handler.get_desktop_tree().expect("获取桌面窗口失败");
    let browser_window = windows.iter().find(|w| {
        let title_lower = w.title.to_lowercase();
        let app_lower = w.app_name.to_lowercase();
        title_lower.contains("百度") || title_lower.contains("baidu")
            || app_lower.contains("chrome") || app_lower.contains("edge")
            || app_lower.contains("firefox") || app_lower.contains("msedge")
    });

    let window_id = match browser_window {
        Some(w) => {
            println!("    找到浏览器窗口: {} | {}", w.title, w.app_name);
            w.window_id.clone()
        }
        None => {
            println!("    未找到浏览器窗口，尝试使用第一个可见窗口...");
            if let Some(w) = windows.first() {
                println!("    使用窗口: {} | {}", w.title, w.app_name);
                w.window_id.clone()
            } else {
                println!("    没有找到任何窗口，退出");
                return;
            }
        }
    };

    // 4. 获取浏览器无障碍树
    println!("\n[4] 获取浏览器无障碍结构树...");
    match handler.get_accessibility_tree(&window_id, Some(6)) {
        Ok(tree) => {
            println!("    根节点: {} | role={}", tree.name, tree.role);
            println!("    子节点数: {}", tree.children.len());
            for child in &tree.children {
                println!("      - {} | role={} | path={}", child.name, child.role, child.path);
            }
        }
        Err(e) => println!("    获取无障碍树失败: {}", e),
    }

    // 5. 搜索搜索框元素
    println!("\n[5] 搜索搜索框元素...");
    let search_results = handler.find_elements("搜索", Some("edit"), Some(&window_id))
        .unwrap_or_default();
    println!("    找到 {} 个匹配元素", search_results.len());
    for r in &search_results {
        println!("    - name={} | path={} | bounds={:?}", r.name, r.path, r.bounds);
    }

    // 如果没找到搜索框，尝试更宽泛的搜索
    let search_box = if search_results.is_empty() {
        println!("    尝试更宽泛的搜索...");
        let results = handler.find_elements("百度", None, Some(&window_id))
            .unwrap_or_default();
        println!("    找到 {} 个匹配元素", results.len());
        for r in &results {
            println!("    - name={} | role={} | path={}", r.name, r.role, r.path);
        }
        results.into_iter().next()
    } else {
        search_results.into_iter().next()
    };

    // 6. 点击搜索框并输入
    if let Some(ref element) = search_box {
        println!("\n[6] 点击搜索框: path={}", element.path);
        if let Err(e) = handler.click_element(&element.path, None) {
            println!("    点击失败: {}，尝试直接点击坐标", e);
            if let Some(ref bounds) = element.bounds {
                let cx = bounds.x + bounds.width / 2;
                let cy = bounds.y + bounds.height / 2;
                println!("    点击坐标: ({}, {})", cx, cy);
                // 直接点击坐标
                let _ = handler.click_element(&element.path, None);
            }
        }
    } else {
        println!("\n[6] 未找到搜索框，尝试通过键盘快捷键聚焦...");
        // 尝试 Ctrl+L 聚焦地址栏，然后输入 URL
        let _ = handler.keyboard_hotkey(&["ctrl".to_string(), "l".to_string()]);
    }

    thread::sleep(Duration::from_millis(500));

    println!("    输入 '重庆天气'...");
    if let Err(e) = handler.type_text("重庆天气") {
        println!("    输入失败: {}", e);
    } else {
        println!("    输入完成");
    }

    // 7. 按回车搜索
    thread::sleep(Duration::from_millis(500));
    println!("\n[7] 按回车搜索...");
    if let Err(e) = handler.keyboard_key_press("enter") {
        println!("    按回车失败: {}", e);
    } else {
        println!("    已按回车");
    }

    // 等待搜索结果加载
    thread::sleep(Duration::from_secs(3));

    // 8. 滚动页面
    println!("\n[8] 滚动页面...");
    // 直接用鼠标滚轮滚动（使用桌面根元素）
    let scroll_results = handler.find_elements("百度", None, None).unwrap_or_default();
    if let Some(el) = scroll_results.first() {
        println!("    在元素 {} 上滚动", el.name);
        if let Err(e) = handler.scroll_element(&el.path, "down", 3) {
            println!("    滚动失败: {}", e);
        } else {
            println!("    向下滚动完成");
        }
    } else {
        // 尝试直接在页面上滚动 - 使用键盘 PageDown
        println!("    未找到可滚动元素，使用 PageDown 键滚动...");
        let _ = handler.keyboard_key_press("page_down");
        thread::sleep(Duration::from_millis(500));
        let _ = handler.keyboard_key_press("page_down");
        println!("    已按 PageDown 两次");
    }

    thread::sleep(Duration::from_secs(2));

    // 9. 再次滚动向上
    println!("\n[9] 向上滚动...");
    let _ = handler.keyboard_key_press("page_up");
    println!("    已按 PageUp");

    thread::sleep(Duration::from_secs(1));

    // 10. 关闭浏览器标签页
    println!("\n[10] 关闭浏览器标签页 (Ctrl+W)...");
    if let Err(e) = handler.keyboard_hotkey(&["ctrl".to_string(), "w".to_string()]) {
        println!("    关闭失败: {}", e);
    } else {
        println!("    已发送 Ctrl+W");
    }

    thread::sleep(Duration::from_secs(1));

    // 11. 验证窗口状态
    println!("\n[11] 验证窗口状态...");
    let windows_after = handler.get_desktop_tree().expect("获取桌面窗口失败");
    let still_open = windows_after.iter().any(|w| {
        w.title.to_lowercase().contains("百度") || w.title.to_lowercase().contains("baidu")
    });
    if still_open {
        println!("    浏览器窗口仍然打开（可能有多个标签）");
    } else {
        println!("    百度页面已关闭");
    }

    println!("\n=== 测试完成 ===");
}
