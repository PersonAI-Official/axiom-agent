//! Mac / 备用 CDP 外部浏览器处理器
//!
//! 通过 CDP (Chrome DevTools Protocol) 连接外部有头浏览器实现。
//! 适用于非 Windows 平台；在 Windows 上由 embedded_handler 取代。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crab_chatagent::handler::{
    BrowserHandler, BrowserType, ElementInfo, ElementRect, TabInfo, UserSelectedElement,
    WebviewArea,
};
use headless_chrome::protocol::cdp::Page::CaptureScreenshotFormatOption;
use headless_chrome::{Browser, LaunchOptions, Tab};
use tauri::{AppHandle, Emitter};

struct ExternalTabState {
    tab: Arc<Tab>,
    url: String,
    title: String,
    pick_cancel: Option<Arc<AtomicBool>>,
}

pub struct ExternalBrowserHandler {
    app: AppHandle,
    browser: Mutex<Option<Browser>>,
    tabs: Arc<Mutex<HashMap<String, ExternalTabState>>>,
    active_tab_id: Arc<Mutex<Option<String>>>,
    stream_cancel: Arc<Mutex<Option<Arc<AtomicBool>>>>,
}

impl ExternalBrowserHandler {
    pub fn new(app: AppHandle) -> Self {
        Self {
            app,
            browser: Mutex::new(None),
            tabs: Arc::new(Mutex::new(HashMap::new())),
            active_tab_id: Arc::new(Mutex::new(None)),
            stream_cancel: Arc::new(Mutex::new(None)),
        }
    }

    fn get_tab(&self, tab_id: &str) -> Result<Arc<Tab>, String> {
        self.tabs
            .lock()
            .unwrap()
            .get(tab_id)
            .map(|s| s.tab.clone())
            .ok_or_else(|| format!("标签页不存在: {}", tab_id))
    }

    fn emit_tabs_changed(&self) {
        if let Ok(tabs) = self.list_tabs() {
            let _ = self.app.emit("browser:tabs-changed", &tabs);
        }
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

    fn stop_stream(&self) {
        if let Some(cancel) = self.stream_cancel.lock().unwrap().take() {
            cancel.store(true, Ordering::Relaxed);
        }
    }

    fn start_stream(&self, tab: Arc<Tab>) {
        let cancel = Arc::new(AtomicBool::new(false));
        *self.stream_cancel.lock().unwrap() = Some(cancel.clone());
        let app = self.app.clone();
        let cancel_for_task = cancel.clone();
        tauri::async_runtime::spawn(async move {
            use base64::Engine;
            loop {
                if cancel_for_task.load(Ordering::Relaxed) {
                    return;
                }
                match tab.capture_screenshot(
                    CaptureScreenshotFormatOption::Jpeg,
                    Some(60),
                    None,
                    true,
                ) {
                    Ok(bytes) => {
                        if !bytes.is_empty() {
                            let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
                            let _ = app.emit("browser:screenshot-update", &b64);
                        }
                    }
                    Err(_) => {}
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        });
    }
}

impl BrowserHandler for ExternalBrowserHandler {
    fn open_tab(&self, url: &str, _window_label: &str) -> Result<String, String> {
        Self::validate_url(url)?;
        let tab = {
            let mut guard = self.browser.lock().unwrap();
            if guard.is_none() {
                let options = LaunchOptions::default_builder()
                    .headless(false)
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
            ExternalTabState {
                tab: tab.clone(),
                url: url.to_string(),
                title: String::new(),
                pick_cancel: None,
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
        if let Some(cancel) = state.pick_cancel {
            cancel.store(true, Ordering::Relaxed);
        }

        let was_active = self
            .active_tab_id
            .lock()
            .unwrap()
            .as_deref()
            .map(|id| id == tab_id)
            .unwrap_or(false);
        if was_active {
            self.stop_stream();
            *self.active_tab_id.lock().unwrap() = None;
            let next = self.tabs.lock().unwrap().keys().last().cloned();
            if let Some(id) = next {
                let _ = self.activate_tab(&id);
            }
        }
        self.emit_tabs_changed();
        Ok(())
    }

    fn list_tabs(&self) -> Result<Vec<TabInfo>, String> {
        let active = self.active_tab_id.lock().unwrap().clone();
        let mut tabs = self.tabs.lock().unwrap();
        let mut result = Vec::new();
        for (id, state) in tabs.iter_mut() {
            let url = state.tab.get_url();
            let title = state.tab.get_title();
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
        self.stop_stream();
        self.start_stream(tab);
        self.emit_tabs_changed();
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
            r#"(function(){{var el=document.querySelector({s}); if(!el) return null; var rect=el.getBoundingClientRect(); var attrs={{}; for(var i=0;i<el.attributes.length;i++){{var a=el.attributes[i]; attrs[a.name]=a.value;}} return JSON.stringify({{tagName:el.tagName.toLowerCase(), text:(el.innerText||el.textContent||'').substring(0,500), attributes:attrs, x:rect.x, y:rect.y, width:rect.width, height:rect.height}});}})()"#,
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

    fn start_element_picker(&self, tab_id: &str) -> Result<(), String> {
        let tab = self.get_tab(tab_id)?;
        let picker_js = include_str!("../../../resources/browser/element-picker.js");
        tab.evaluate(picker_js, false)
            .map_err(|e| format!("[startElementPicker] 注入脚本失败: {}", e))?;

        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut tabs = self.tabs.lock().unwrap();
            if let Some(state) = tabs.get_mut(tab_id) {
                state.pick_cancel = Some(cancel.clone());
            }
        }

        let app = self.app.clone();
        let cancel_for_task = cancel.clone();
        let tab_id_owned = tab_id.to_string();
        tauri::async_runtime::spawn(async move {
            let poll_script =
                "var r=window.__pa_picked_result; window.__pa_picked_result=null; r ? JSON.stringify(r) : null;";
            let start = std::time::Instant::now();
            loop {
                if cancel_for_task.load(Ordering::Relaxed) {
                    return;
                }
                if start.elapsed() > Duration::from_secs(120) {
                    let _ = app.emit("browser:pick-mode-timeout", &tab_id_owned);
                    return;
                }
                tokio::time::sleep(Duration::from_millis(400)).await;
                if cancel_for_task.load(Ordering::Relaxed) {
                    return;
                }
                match tab.evaluate(poll_script, false) {
                    Ok(obj) => {
                        if let Some(serde_json::Value::String(s)) = obj.value {
                            if let Ok(element) = serde_json::from_str::<UserSelectedElement>(&s) {
                                #[derive(serde::Serialize)]
                                #[serde(rename_all = "camelCase")]
                                struct ElementPickedPayload {
                                    #[serde(flatten)]
                                    element: UserSelectedElement,
                                    tab_id: String,
                                }
                                let payload = ElementPickedPayload {
                                    element,
                                    tab_id: tab_id_owned.clone(),
                                };
                                let _ = app.emit("browser:element-picked", &payload);
                                return;
                            }
                        }
                    }
                    Err(_) => {}
                }
            }
        });
        Ok(())
    }

    fn stop_element_picker(&self, tab_id: &str) -> Result<(), String> {
        let cancel = {
            let mut tabs = self.tabs.lock().unwrap();
            tabs.get_mut(tab_id)
                .and_then(|s| s.pick_cancel.take())
                .ok_or_else(|| format!("标签页 {} 未在选择模式中", tab_id))?
        };
        cancel.store(true, Ordering::Relaxed);
        let tab = self.get_tab(tab_id)?;
        tab.evaluate(
            "window.__elementPickerStop && window.__elementPickerStop()",
            false,
        )
        .map_err(|e| format!("[stopElementPicker] 停止失败: {}", e))?;
        Ok(())
    }

    fn browser_type(&self) -> BrowserType {
        BrowserType::External
    }

    fn stop_screencast(&self) -> Result<(), String> {
        self.stop_stream();
        Ok(())
    }

    fn relocate(&self, _area: WebviewArea, _window_label: &str) -> Result<(), String> {
        Ok(())
    }
}
