//! CLI 无头浏览器处理器
//!
//! 基于 `headless_chrome` 的无头模式实现，供 CLI 模式使用。
//! 不依赖 Tauri `AppHandle`，事件通知改为日志输出。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crab_chatagent::handler::{
    BrowserHandler, BrowserType, ElementInfo, ElementRect, TabInfo, WebviewArea,
};
use headless_chrome::protocol::cdp::Page::CaptureScreenshotFormatOption;
use headless_chrome::{Browser, LaunchOptions, Tab};

struct HeadlessTabState {
    tab: Arc<Tab>,
    url: String,
    title: String,
}

pub struct HeadlessBrowserHandler {
    browser: Mutex<Option<Browser>>,
    tabs: Arc<Mutex<HashMap<String, HeadlessTabState>>>,
    active_tab_id: Arc<Mutex<Option<String>>>,
}

impl Default for HeadlessBrowserHandler {
    fn default() -> Self {
        Self::new()
    }
}

impl HeadlessBrowserHandler {
    pub fn new() -> Self {
        Self {
            browser: Mutex::new(None),
            tabs: Arc::new(Mutex::new(HashMap::new())),
            active_tab_id: Arc::new(Mutex::new(None)),
        }
    }

    fn get_tab(&self, tab_id: &str) -> Result<Arc<Tab>, String> {        self.tabs
            .lock()
            .unwrap()
            .get(tab_id)
            .map(|s| s.tab.clone())
            .ok_or_else(|| format!("标签页不存在: {}", tab_id))
    }

    fn validate_url(url: &str) -> Result<(), String> {
        let parsed = url::Url::parse(url).map_err(|e| format!("[openTab] URL 无效: {}", e))?;
        match parsed.scheme() {
            "http" | "https" => Ok(()),
            "about" if url == "about:blank" => Ok(()),
            scheme => Err(format!(
                "[openTab] 不允许的 URL scheme: {}（仅支持 http/https/about:blank）",
                scheme
            )),
        }
    }

    fn eval_value(
        &self,
        tab_id: &str,
        script: &str,
        await_promise: bool,
        method: &str,
    ) -> Result<serde_json::Value, String> {
        let tab = self.get_tab(tab_id)?;
        let obj = tab
            .evaluate(script, await_promise)
            .map_err(|e| format!("[{}] 执行失败: {}", method, e))?;
        obj.value.ok_or_else(|| format!("[{}] 无返回值", method))
    }
}

impl BrowserHandler for HeadlessBrowserHandler {
    fn open_tab(&self, url: &str, _window_label: &str) -> Result<String, String> {
        Self::validate_url(url)?;
        let tab = {
            let mut guard = self.browser.lock().unwrap();
            if guard.is_none() {
                let options = LaunchOptions::default_builder()
                    .headless(true)
                    .build()
                    .map_err(|e| format!("[openTab] 构建启动参数失败: {}", e))?;
                let browser = Browser::new(options).map_err(|e| {
                    format!(
                        "[openTab] 启动 Chrome/Edge 失败: {}. 请安装 Chrome/Edge，或设置 CHROME 环境变量指向浏览器可执行文件",
                        e
                    )
                })?;
                *guard = Some(browser);
            }
            let new_tab_result = guard.as_ref().unwrap().new_tab();
            match new_tab_result {
                Ok(t) => t,
                Err(e) => {
                    *guard = None;
                    return Err(format!("[openTab] 新建标签页失败: {}", e));
                }
            }
        };
        if let Err(e) = tab.navigate_to(url) {
            let _ = tab.close(false);
            return Err(format!("[openTab] 导航失败: {}", e));
        }
        if let Err(e) = tab.wait_until_navigated() {
            let _ = tab.close(false);
            return Err(format!("[openTab] 等待导航完成失败: {}", e));
        }

        let tab_id = uuid::Uuid::new_v4().to_string();
        self.tabs.lock().unwrap().insert(
            tab_id.clone(),
            HeadlessTabState {
                tab: tab.clone(),
                url: url.to_string(),
                title: String::new(),
            },
        );
        self.activate_tab(&tab_id)?;
        Ok(tab_id)
    }

    fn close_tab(&self, tab_id: &str) -> Result<(), String> {
        let state = {
            let mut tabs = self.tabs.lock().unwrap();
            tabs.remove(tab_id)
                .ok_or_else(|| format!("标签页不存在: {}", tab_id))?
        };
        let _ = state.tab.close(false);

        let was_active = self
            .active_tab_id
            .lock()
            .unwrap()
            .as_deref()
            .map(|id| id == tab_id)
            .unwrap_or(false);
        if was_active {
            *self.active_tab_id.lock().unwrap() = None;
            let next = self.tabs.lock().unwrap().keys().last().cloned();
            if let Some(id) = next {
                let _ = self.activate_tab(&id);
            }
        }
        Ok(())
    }

    fn list_tabs(&self) -> Result<Vec<TabInfo>, String> {
        let active = self.active_tab_id.lock().unwrap().clone();
        let mut tabs = self.tabs.lock().unwrap();
        let mut result = Vec::new();
        for (id, state) in tabs.iter_mut() {
            let url = state.tab.get_url();
            let title = state.tab.get_title().unwrap_or_else(|_| String::new());
            state.url = url.clone();
            state.title = title.clone();
            result.push(TabInfo {
                tab_id: id.clone(),
                url,
                title,
                active: active.as_deref() == Some(id.as_str()),
            });
        }
        Ok(result)
    }

    fn activate_tab(&self, tab_id: &str) -> Result<(), String> {
        let tab = self.get_tab(tab_id)?;
        tab.activate()
            .map_err(|e| format!("[activateTab] 激活失败: {}", e))?;
        *self.active_tab_id.lock().unwrap() = Some(tab_id.to_string());
        Ok(())
    }

    fn navigate_to(&self, tab_id: &str, url: &str) -> Result<(), String> {
        Self::validate_url(url)?;
        let tab = self.get_tab(tab_id)?;
        tab.navigate_to(url)
            .map_err(|e| format!("[navigateTo] 导航失败: {}", e))?;
        tab.wait_until_navigated()
            .map_err(|e| format!("[navigateTo] 等待导航完成失败: {}", e))?;
        if let Some(state) = self.tabs.lock().unwrap().get_mut(tab_id) {
            state.url = url.to_string();
        }
        Ok(())
    }

    fn scroll_to(&self, tab_id: &str, x: i32, y: i32) -> Result<(), String> {
        let tab = self.get_tab(tab_id)?;
        let script = format!("window.scrollTo({}, {})", x, y);
        tab.evaluate(&script, false)
            .map_err(|e| format!("[scrollTo] 滚动失败: {}", e))?;
        Ok(())
    }

    fn click_element(&self, tab_id: &str, selector: &str) -> Result<(), String> {
        let tab = self.get_tab(tab_id)?;
        let primary = tab
            .wait_for_element(selector)
            .and_then(|el| el.click().map(|_| ()));
        if primary.is_err() {
            let selector_json = serde_json::to_string(selector).unwrap_or_else(|_| "''".into());
            let script = format!(
                r#"(function(){{var el=document.querySelector({s}); if(!el) throw new Error('未找到元素: '+{s}); el.scrollIntoView({{block:'center'}}); el.click();}})()"#,
                s = selector_json
            );
            tab.evaluate(&script, false)
                .map_err(|e| format!("[clickElement] 点击失败: {}", e))?;
        }
        Ok(())
    }

    fn type_text(&self, tab_id: &str, selector: &str, text: &str) -> Result<(), String> {
        let tab = self.get_tab(tab_id)?;
        let selector_json = serde_json::to_string(selector).unwrap_or_else(|_| "''".into());
        let text_json = serde_json::to_string(text).unwrap_or_else(|_| "''".into());
        let script = format!(
            r#"(function(){{var el=document.querySelector({s}); if(!el) throw new Error('未找到元素: '+{s}); el.scrollIntoView({{block:'center'}}); el.focus(); var setter=Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype,'value')?.set||Object.getOwnPropertyDescriptor(window.HTMLTextAreaElement.prototype,'value')?.set; if(setter){{setter.call(el,{t});}}else{{el.value={t};}} el.dispatchEvent(new Event('input',{{bubbles:true}})); el.dispatchEvent(new Event('change',{{bubbles:true}}));}})()"#,
            s = selector_json,
            t = text_json
        );
        tab.evaluate(&script, false)
            .map_err(|e| format!("[typeText] 输入失败: {}", e))?;
        Ok(())
    }

    fn take_screenshot(&self, tab_id: &str) -> Result<String, String> {
        let tab = self.get_tab(tab_id)?;
        let bytes = tab
            .capture_screenshot(CaptureScreenshotFormatOption::Png, None, None, true)
            .map_err(|e| format!("[takeScreenshot] 截图失败: {}", e))?;
        super::screenshot_compress::compress_screenshot(&bytes)
    }

    fn get_page_text(&self, tab_id: &str) -> Result<String, String> {
        let val = self.eval_value(tab_id, "document.body.innerText", false, "getPageText")?;
        match val {
            serde_json::Value::String(s) => Ok(s),
            other => Ok(other.to_string()),
        }
    }

    fn execute_script(&self, tab_id: &str, script: &str) -> Result<String, String> {
        if script.trim().is_empty() {
            return Err("[executeScript] script 不能为空".into());
        }
        let val = self.eval_value(tab_id, script, true, "executeScript")?;
        match val {
            serde_json::Value::String(s) => Ok(s),
            other => Ok(other.to_string()),
        }
    }

    fn get_element_info(&self, tab_id: &str, selector: &str) -> Result<ElementInfo, String> {
        if selector.is_empty() {
            return Err("[getElementInfo] selector 不能为空".into());
        }
        let selector_json = serde_json::to_string(selector).unwrap_or_else(|_| "''".into());
        let script = format!(
            r#"(function(){{var el=document.querySelector({s}); if(!el) return null; var rect=el.getBoundingClientRect(); var attrs={{}}; for(var i=0;i<el.attributes.length;i++){{var a=el.attributes[i]; attrs[a.name]=a.value;}} return JSON.stringify({{tagName:el.tagName.toLowerCase(), text:(el.innerText||el.textContent||'').substring(0,500), attributes:attrs, x:rect.x, y:rect.y, width:rect.width, height:rect.height}});}})()"#,
            s = selector_json
        );
        let val = self.eval_value(tab_id, &script, false, "getElementInfo")?;
        let raw = match val {
            serde_json::Value::Null => {
                return Err(format!("[getElementInfo] 未找到元素: {}", selector));
            }
            serde_json::Value::String(s) => s,
            other => return Err(format!("[getElementInfo] 意外返回值: {}", other)),
        };
        let v: serde_json::Value = serde_json::from_str(&raw)
            .map_err(|e| format!("[getElementInfo] 解析元素信息失败: {}", e))?;
        let attributes = v
            .get("attributes")
            .and_then(|a| a.as_object())
            .map(|m| {
                m.iter()
                    .map(|(k, val)| (k.clone(), val.as_str().unwrap_or("").to_string()))
                    .collect::<HashMap<String, String>>()
            })
            .unwrap_or_default();
        Ok(ElementInfo {
            selector: selector.to_string(),
            tag_name: v
                .get("tagName")
                .and_then(|t| t.as_str())
                .unwrap_or("")
                .to_string(),
            text: v
                .get("text")
                .and_then(|t| t.as_str())
                .unwrap_or("")
                .to_string(),
            attributes,
            bounding_rect: ElementRect {
                x: v.get("x").and_then(|n| n.as_f64()).unwrap_or(0.0),
                y: v.get("y").and_then(|n| n.as_f64()).unwrap_or(0.0),
                width: v.get("width").and_then(|n| n.as_f64()).unwrap_or(0.0),
                height: v.get("height").and_then(|n| n.as_f64()).unwrap_or(0.0),
            },
        })
    }

    fn start_element_picker(&self, _tab_id: &str) -> Result<(), String> {
        Err("无头模式不支持元素选择器".into())
    }

    fn stop_element_picker(&self, _tab_id: &str) -> Result<(), String> {
        Err("无头模式不支持元素选择器".into())
    }

    fn browser_type(&self) -> BrowserType {
        BrowserType::External
    }

    fn relocate(&self, _area: WebviewArea, _window_label: &str) -> Result<(), String> {
        Ok(())
    }
}
