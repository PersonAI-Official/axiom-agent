//! Windows 内嵌 WebView 浏览器处理器
//!
//! 通过 Tauri WebviewBuilder 在主窗口内创建子 webview 实现浏览器操作。
//! 每个标签页对应一个独立子 webview，通过 show/hide 切换可见性。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::ThreadId;
use std::time::Duration;

use crab_chatagent::handler::{
    BrowserHandler, BrowserType, ElementInfo, TabInfo, UserSelectedElement, WebviewArea,
};
use serde::Deserialize;
use tauri::{AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, Rect};
use tauri::webview::WebviewBuilder;

struct EmbeddedTabState {
    webview: tauri::Webview,
    url: String,
    title: String,
    window_label: String,
    pick_cancel: Option<Arc<AtomicBool>>,
}

pub struct EmbeddedBrowserHandler {
    app: AppHandle,
    main_thread_id: ThreadId,
    tabs: Arc<Mutex<HashMap<String, EmbeddedTabState>>>,
    active_tab_id: Arc<Mutex<Option<String>>>,
    /// 各窗口的 webview 显示区域（按窗口 label 隔离，多聊天窗口互不干扰）
    areas: Arc<Mutex<HashMap<String, WebviewArea>>>,
}

impl EmbeddedBrowserHandler {
    pub fn new(app: AppHandle) -> Self {
        Self {
            app,
            main_thread_id: std::thread::current().id(),
            tabs: Arc::new(Mutex::new(HashMap::new())),
            active_tab_id: Arc::new(Mutex::new(None)),
            areas: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn get_webview(&self, tab_id: &str) -> Result<tauri::Webview, String> {
        self.tabs
            .lock()
            .unwrap()
            .get(tab_id)
            .map(|s| s.webview.clone())
            .ok_or_else(|| format!("标签页不存在: {}", tab_id))
    }

    fn emit_tabs_changed(&self) {
        if let Ok(tabs) = self.list_tabs() {
            let _ = self.app.emit("browser:tabs-changed", &tabs);
        }
    }

    fn validate_url(url: &str) -> Result<(), String> {
        let parsed = url::Url::parse(url).map_err(|e| format!("URL 无效: {}", e))?;
        match parsed.scheme() {
            "http" | "https" => Ok(()),
            "about" if url == "about:blank" => Ok(()),
            scheme => Err(format!("不允许的 URL scheme: {}（仅支持 http/https/about:blank）", scheme)),
        }
    }

    fn wrap_script(script: &str) -> String {
        // 必须保持同步 IIFE：WebView2 ExecuteScript 不 await Promise，
        // 异步包装会让返回值被序列化为 {}，导致结果解析失败
        format!(
            r#"(function() {{ try {{ return JSON.stringify({{ ok: true, value: eval({}) ?? null }}); }} catch (e) {{ return JSON.stringify({{ ok: false, error: String(e && e.message || e) }}); }} }})()"#,
            serde_json::to_string(script).unwrap_or_else(|_| "''".into())
        )
    }

    fn parse_bridge_result(raw: &str) -> Result<String, String> {
        // 外层：eval_with_callback 将 JS 返回值序列化为 JSON 字符串
        let outer: String = serde_json::from_str(raw)
            .map_err(|e| format!("解析脚本返回值失败: {}", e))?;
        // 内层：IIFE 返回的 { ok, value/error } JSON
        #[derive(Deserialize)]
        struct BridgeResult {
            ok: bool,
            value: Option<serde_json::Value>,
            error: Option<String>,
        }
        let inner: BridgeResult = serde_json::from_str(&outer)
            .map_err(|e| format!("解析脚本结果失败（严格 CSP 站点可能禁止 eval）: {}", e))?;
        if inner.ok {
            Ok(inner
                .value
                .map(|v| match v {
                    serde_json::Value::String(s) => s,
                    other => other.to_string(),
                })
                .unwrap_or_default())
        } else {
            Err(inner.error.unwrap_or_else(|| "未知错误".into()))
        }
    }

    fn exec_with_result(&self, tab_id: &str, script: &str) -> Result<String, String> {
        let webview = self.get_webview(tab_id)?;
        let (tx, rx) = mpsc::channel::<String>();
        let wrapped = Self::wrap_script(script);
        webview
            .eval_with_callback(wrapped, move |raw| {
                let _ = tx.send(raw);
            })
            .map_err(|e| format!("[executeScript] eval 失败: {}", e))?;
        match rx.recv_timeout(Duration::from_secs(10)) {
            Ok(raw) => Self::parse_bridge_result(&raw),
            Err(_) => Err("[executeScript] 脚本执行超时（10s）".into()),
        }
    }

    fn eval_fire_and_forget(&self, tab_id: &str, js: &str) -> Result<(), String> {
        let webview = self.get_webview(tab_id)?;
        webview
            .eval(js)
            .map_err(|e| format!("eval 失败: {}", e))
    }

    fn build_element_info_script(selector: &str) -> String {
        let selector_json = serde_json::to_string(selector).unwrap_or_else(|_| "''".into());
        format!(
            r#"
            (function() {{
                var el = document.querySelector({selector_json});
                if (!el) return {{ error: '未找到元素: ' + {selector_json} }};
                var rect = el.getBoundingClientRect();
                var attrs = {{}};
                for (var i = 0; i < el.attributes.length; i++) {{
                    var attr = el.attributes[i];
                    attrs[attr.name] = attr.value;
                }}
                return {{
                    selector: {selector_json},
                    tagName: el.tagName.toLowerCase(),
                    text: (el.innerText || el.textContent || '').substring(0, 500),
                    attributes: attrs,
                    boundingRect: {{ x: rect.x, y: rect.y, width: rect.width, height: rect.height }}
                }};
            }})()
            "#
        )
    }
}

impl BrowserHandler for EmbeddedBrowserHandler {
    fn open_tab(&self, url: &str, window_label: &str) -> Result<String, String> {
        // Guard: webview creation on main thread causes deadlock (wry#583)
        assert_ne!(
            std::thread::current().id(),
            self.main_thread_id,
            "[openTab] webview creation must run off the main thread"
        );
        Self::validate_url(url)?;
        let tab_id = uuid::Uuid::new_v4().to_string();
        let label = format!("browser-tab-{}", tab_id);
        let parent_window = self
            .app
            .get_window(window_label)
            .or_else(|| self.app.get_window("main"))
            .ok_or("[openTab] 目标窗口未找到")?;
        let parent_label = parent_window.label().to_string();
        let parsed: url::Url = url
            .parse()
            .map_err(|e| format!("[openTab] URL 解析失败: {}", e))?;

        let area = self.areas.lock().unwrap().get(parent_label.as_str()).cloned();
        let (pos, size, hide_initially) = match area {
            Some(a) => (
                LogicalPosition::new(a.x, a.y),
                LogicalSize::new(a.width.max(1.0), a.height.max(1.0)),
                false,
            ),
            None => (
                LogicalPosition::new(0.0, 0.0),
                LogicalSize::new(1.0, 1.0),
                true,
            ),
        };

        let tabs_clone = self.tabs.clone();
        let webview = parent_window
            .add_child(
                WebviewBuilder::new(
                    &label,
                    tauri::WebviewUrl::External(parsed.clone()),
                )
                .on_document_title_changed(move |wv, title| {
                    if let Some(id) = wv.label().strip_prefix("browser-tab-") {
                        if let Some(t) = tabs_clone.lock().unwrap().get_mut(id) {
                            t.title = title;
                        }
                    }
                }),
                pos,
                size,
            )
            .map_err(|e| format!("[openTab] 创建 webview 失败: {}", e))?;

        if hide_initially {
            let _ = webview.hide();
        }

        self.tabs.lock().unwrap().insert(
            tab_id.clone(),
            EmbeddedTabState {
                webview: webview.clone(),
                url: url.into(),
                title: String::new(),
                window_label: parent_label.clone(),
                pick_cancel: None,
            },
        );

        self.activate_tab(&tab_id)?;
        self.emit_tabs_changed();
        // 通知目标窗口前端切换到浏览器面板
        let _ = self.app.emit_to(
            parent_label.as_str(),
            "browser:tab-opened",
            &TabInfo {
                tab_id: tab_id.clone(),
                url: url.into(),
                title: String::new(),
                active: true,
            },
        );
        Ok(tab_id)
    }

    fn close_tab(&self, tab_id: &str) -> Result<(), String> {
        let mut tabs = self.tabs.lock().unwrap();
        // Cancel element picker polling if active
        if let Some(cancel) = tabs.get(tab_id).and_then(|s| s.pick_cancel.clone()) {
            cancel.store(true, Ordering::Relaxed);
        }
        let state = tabs
            .remove(tab_id)
            .ok_or_else(|| format!("标签页不存在: {}", tab_id))?;
        drop(tabs);

        let _ = state.webview.close();

        let mut active = self.active_tab_id.lock().unwrap();
        if active.as_deref() == Some(tab_id) {
            *active = None;
            drop(active);
            let tabs = self.tabs.lock().unwrap();
            if let Some(last_id) = tabs.keys().last() {
                let last_id = last_id.clone();
                drop(tabs);
                let _ = self.activate_tab(&last_id);
            }
        }
        self.emit_tabs_changed();
        Ok(())
    }

    fn list_tabs(&self) -> Result<Vec<TabInfo>, String> {
        let tabs = self.tabs.lock().unwrap();
        let active = self.active_tab_id.lock().unwrap();
        Ok(tabs
            .iter()
            .map(|(id, state)| TabInfo {
                tab_id: id.clone(),
                url: state.url.clone(),
                title: state.title.clone(),
                active: active.as_deref() == Some(id.as_str()),
            })
            .collect())
    }

    fn click_element(&self, tab_id: &str, selector: &str) -> Result<(), String> {
        let selector_json = serde_json::to_string(selector).unwrap_or_else(|_| "''".into());
        let script = format!(
            r#"
            (function() {{
                var el = document.querySelector({selector_json});
                if (!el) throw new Error('未找到元素: ' + {selector_json});
                el.scrollIntoView({{ block: 'center' }});
                el.click();
                return 'ok';
            }})()
            "#
        );
        self.exec_with_result(tab_id, &script)?;
        Ok(())
    }

    fn take_screenshot(&self, tab_id: &str) -> Result<String, String> {
        let webview = self.get_webview(tab_id)?;

        // #4: 非 active / 隐藏的 tab 截图前临时 show，截图后恢复，避免截到主窗口其他内容
        let active_id = self.active_tab_id.lock().unwrap().clone();
        let was_active = active_id.as_deref() == Some(tab_id);
        if !was_active {
            let _ = webview.show();
        }

        // 优先走 CapturePreview 主路径（WebView2 原生，DirectComposition 内容可截到）
        let result = capture_preview_png(&webview);

        // 恢复隐藏状态
        if !was_active {
            let _ = webview.hide();
        }

        let png_bytes = match result {
            Ok(bytes) if !bytes.is_empty() => bytes,
            Ok(_) => {
                // CapturePreview 返回空（极少见，如被遮挡/无新帧）-> 降级 BitBlt
                screenshot_fallback(&self.app, &webview)?
            }
            Err(e) => {
                tracing::warn!("[takeScreenshot] CapturePreview 失败，降级 BitBlt: {}", e);
                screenshot_fallback(&self.app, &webview)?
            }
        };

        super::screenshot_compress::compress_screenshot(&png_bytes)
    }

    fn browser_type(&self) -> BrowserType {
        BrowserType::Embedded
    }

    fn navigate_to(&self, tab_id: &str, url: &str) -> Result<(), String> {
        Self::validate_url(url)?;
        let webview = self.get_webview(tab_id)?;
        let parsed: url::Url = url
            .parse()
            .map_err(|e| format!("[navigateTo] URL 解析失败: {}", e))?;
        webview
            .navigate(parsed)
            .map_err(|e| format!("[navigateTo] 导航失败: {}", e))?;
        if let Some(state) = self.tabs.lock().unwrap().get_mut(tab_id) {
            state.url = url.into();
        }
        Ok(())
    }

    fn scroll_to(&self, tab_id: &str, x: i32, y: i32) -> Result<(), String> {
        let js = format!("window.scrollTo({}, {})", x, y);
        self.eval_fire_and_forget(tab_id, &js)
    }

    fn type_text(&self, tab_id: &str, selector: &str, text: &str) -> Result<(), String> {
        let selector_json = serde_json::to_string(selector).unwrap_or_else(|_| "''".into());
        let text_json = serde_json::to_string(text).unwrap_or_else(|_| "''".into());
        let script = format!(
            r#"
            (function() {{
                var el = document.querySelector({selector_json});
                if (!el) throw new Error('未找到元素: ' + {selector_json});
                el.scrollIntoView({{ block: 'center' }});
                el.focus();
                var setter = Object.getOwnPropertyDescriptor(
                    window.HTMLInputElement.prototype, 'value'
                )?.set
                || Object.getOwnPropertyDescriptor(
                    window.HTMLTextAreaElement.prototype, 'value'
                )?.set;
                if (setter) {{
                    setter.call(el, {text_json});
                }} else {{
                    el.value = {text_json};
                }}
                el.dispatchEvent(new Event('input', {{ bubbles: true }}));
                el.dispatchEvent(new Event('change', {{ bubbles: true }}));
                return 'ok';
            }})()
            "#
        );
        self.exec_with_result(tab_id, &script)?;
        Ok(())
    }

    fn get_page_text(&self, tab_id: &str) -> Result<String, String> {
        self.exec_with_result(tab_id, "document.body.innerText")
    }

    fn execute_script(&self, tab_id: &str, script: &str) -> Result<String, String> {
        if script.trim().is_empty() {
            return Err("[executeScript] script 不能为空".into());
        }
        self.exec_with_result(tab_id, script)
    }

    fn start_element_picker(&self, tab_id: &str) -> Result<(), String> {
        let picker_js = include_str!("../../../resources/browser/element-picker.js");
        self.eval_fire_and_forget(tab_id, picker_js)?;

        let cancel = Arc::new(AtomicBool::new(false));
        let webview = self.get_webview(tab_id)?;
        let app = self.app.clone();
        let cancel_for_task = cancel.clone();

        {
            let mut tabs = self.tabs.lock().unwrap();
            if let Some(state) = tabs.get_mut(tab_id) {
                state.pick_cancel = Some(cancel);
            }
        }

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

                let (tx, rx) = mpsc::channel::<String>();
                let wv = webview.clone();
                let _ = wv.eval_with_callback(poll_script.to_string(), move |raw| {
                    let _ = tx.send(raw);
                });

                match rx.recv_timeout(Duration::from_secs(2)) {
                    Ok(raw) => {
                        // eval_with_callback 对 JS 返回值做 JSON 序列化：
                        // 轮询脚本返回 JSON.stringify(r)（一个字符串），raw 是双重编码
                        // （外层字符串字面量 + 内层 JSON）。需先解外层字符串再解内层对象。
                        // 对 null（无结果）直接跳过。
                        let trimmed = raw.trim();
                        if trimmed == "null" || trimmed.is_empty() || trimmed == "\"\"" {
                            continue;
                        }
                        // 外层：JS 字符串 -> JSON 字符串字面量，解码得到内层 JSON 字符串
                        let inner_json: String = match serde_json::from_str(&raw) {
                            Ok(s) => s,
                            Err(_) => continue,
                        };
                        if let Ok(element) = serde_json::from_str::<UserSelectedElement>(&inner_json)
                        {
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
                    Err(_) => continue,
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

        self.eval_fire_and_forget(
            tab_id,
            "if (window.__elementPickerStop) window.__elementPickerStop();",
        )?;
        Ok(())
    }

    fn get_element_info(&self, tab_id: &str, selector: &str) -> Result<ElementInfo, String> {
        if selector.is_empty() {
            return Err("[getElementInfo] selector 不能为空".into());
        }
        let script = Self::build_element_info_script(selector);
        let raw = self.exec_with_result(tab_id, &script)?;
        let info: ElementInfo = serde_json::from_str(&raw)
            .map_err(|e| format!("[getElementInfo] 解析元素信息失败: {}", e))?;
        Ok(info)
    }

    fn activate_tab(&self, tab_id: &str) -> Result<(), String> {
        let webview = self.get_webview(tab_id)?;

        let mut active = self.active_tab_id.lock().unwrap();
        if let Some(old_id) = active.as_ref() {
            if old_id != tab_id {
                if let Some(old_state) = self.tabs.lock().unwrap().get(old_id) {
                    let _ = old_state.webview.hide();
                }
            }
        }
        *active = Some(tab_id.to_string());
        drop(active);

        let _ = webview.show();
        self.emit_tabs_changed();
        Ok(())
    }

    fn relocate(&self, area: WebviewArea, window_label: &str) -> Result<(), String> {
        // 0 尺寸区域（面板隐藏）不覆盖已记录的有效区域，仅供下方隐藏逻辑使用
        if area.width >= 1.0 && area.height >= 1.0 {
            self.areas
                .lock()
                .unwrap()
                .insert(window_label.to_string(), area.clone());
        }

        let active_id = self.active_tab_id.lock().unwrap().clone();
        let Some(tab_id) = active_id else {
            return Ok(());
        };
        // 仅操作属于调用方窗口的标签页，避免把其他窗口面板的坐标套到本窗口的 webview 上
        let tab_window = self
            .tabs
            .lock()
            .unwrap()
            .get(&tab_id)
            .map(|s| s.window_label.clone());
        if tab_window.as_deref() != Some(window_label) {
            return Ok(());
        }
        let webview = self.get_webview(&tab_id)?;

        // 面板隐藏时前端会上报 0 尺寸区域，此时隐藏 webview，避免遮挡其他面板内容
        if area.width < 1.0 || area.height < 1.0 {
            let _ = webview.hide();
            return Ok(());
        }

        let bounds = Rect {
            position: LogicalPosition::new(area.x, area.y).into(),
            size: LogicalSize::new(area.width, area.height).into(),
        };
        webview
            .set_bounds(bounds)
            .map_err(|e| format!("[relocate] 设置边界失败: {}", e))?;
        let _ = webview.show();
        Ok(())
    }
}

fn capture_preview_png(webview: &tauri::Webview) -> Result<Vec<u8>, String> {
    let (tx, rx) = mpsc::channel::<Result<Vec<u8>, String>>();

    webview
        .with_webview(move |pw| {
            let result = unsafe { capture_preview_sync(&pw) };
            let _ = tx.send(result);
        })
        .map_err(|e| format!("[takeScreenshot] with_webview 失败: {}", e))?;

    rx.recv_timeout(Duration::from_secs(15))
        .map_err(|_| "[takeScreenshot] CapturePreview 超时（15s）".to_string())?
}

unsafe fn capture_preview_sync(
    pw: &tauri::webview::PlatformWebview,
) -> Result<Vec<u8>, String> {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
    };
    use webview2_com::CapturePreviewCompletedHandler;
    use windows::Win32::System::Com::StructuredStorage::{
        CreateStreamOnHGlobal, GetHGlobalFromStream,
    };
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    use windows::Win32::Foundation::HGLOBAL;

    // 1. 取 ICoreWebView2
    let controller = pw.controller();
    let core_wv = controller
        .CoreWebView2()
        .map_err(|e| format!("[takeScreenshot] CoreWebView2 失败: {}", e))?;

    // 2. 创建 IStream（空 HGLOBAL，CapturePreview 填充）
    let stream = CreateStreamOnHGlobal(HGLOBAL::default(), true)
        .map_err(|e| format!("[takeScreenshot] CreateStreamOnHGlobal 失败: {}", e))?;

    // 3. 同步等待 CapturePreview 完成（内部 wait_with_pump 泵消息循环）
    let stream_for_call = stream.clone();
    CapturePreviewCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| {
            core_wv
                .CapturePreview(
                    COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
                    &stream_for_call,
                    &handler,
                )
                .map_err(|e| webview2_com::Error::WindowsError(e))
        }),
        Box::new(|result: windows::core::Result<()>| result),
    )
    .map_err(|e| format!("[takeScreenshot] CapturePreview 失败: {:?}", e))?;

    // 4. 从 IStream 读取字节
    let hglobal = GetHGlobalFromStream(&stream)
        .map_err(|e| format!("[takeScreenshot] GetHGlobalFromStream 失败: {}", e))?;
    let size = GlobalSize(hglobal);
    if size == 0 {
        return Ok(Vec::new());
    }
    let ptr = GlobalLock(hglobal);
    if ptr.is_null() {
        return Err("[takeScreenshot] GlobalLock 失败".into());
    }
    let bytes = std::slice::from_raw_parts(ptr as *const u8, size).to_vec();
    let _ = GlobalUnlock(hglobal);
    Ok(bytes)
}

/// 降级路径：BitBlt 从屏幕 DC 截取 webview bounds 对应区域
fn screenshot_fallback(app: &AppHandle, webview: &tauri::Webview) -> Result<Vec<u8>, String> {
    use windows::Win32::Graphics::Gdi::*;

    let bounds = webview
        .bounds()
        .map_err(|e| format!("[takeScreenshot] 获取边界失败: {}", e))?;

    let main_window = app
        .get_window("main")
        .ok_or("[takeScreenshot] 主窗口未找到")?;
    let scale_factor = main_window.scale_factor().unwrap_or(1.0);

    let (x, y, width, height) = match (&bounds.position, &bounds.size) {
        (tauri::Position::Logical(pos), tauri::Size::Logical(sz)) => (
            (pos.x * scale_factor) as i32,
            (pos.y * scale_factor) as i32,
            (sz.width * scale_factor) as i32,
            (sz.height * scale_factor) as i32,
        ),
        (tauri::Position::Physical(pos), tauri::Size::Physical(sz)) => {
            (pos.x, pos.y, sz.width as i32, sz.height as i32)
        }
        _ => return Err("[takeScreenshot] 不支持的坐标格式".into()),
    };

    if width <= 0 || height <= 0 {
        return Err("[takeScreenshot] 截图区域无效".into());
    }

    // 用屏幕 DC（GetDC(NULL)）而非窗口 DC，避免 WebView2 DirectComposition 内容不进窗口 DC
    unsafe {
        let hdc_screen = GetDC(None);
        if hdc_screen.is_invalid() {
            return Err("[takeScreenshot] GetDC(屏幕) 失败".into());
        }

        let hdc_mem = CreateCompatibleDC(Some(hdc_screen));
        if hdc_mem.is_invalid() {
            ReleaseDC(None, hdc_screen);
            return Err("[takeScreenshot] CreateCompatibleDC 失败".into());
        }

        let hbitmap = CreateCompatibleBitmap(hdc_screen, width, height);
        if hbitmap.is_invalid() {
            let _ = DeleteDC(hdc_mem);
            ReleaseDC(None, hdc_screen);
            return Err("[takeScreenshot] CreateCompatibleBitmap 失败".into());
        }

        let old_obj = SelectObject(hdc_mem, hbitmap.into());

        let blt_result = BitBlt(
            hdc_mem, 0, 0, width, height,
            Some(hdc_screen), x, y, SRCCOPY,
        );

        let outcome = if blt_result.is_ok() {
            let mut bmp = BITMAP {
                bmType: 0, bmWidth: 0, bmHeight: 0, bmWidthBytes: 0,
                bmPlanes: 0, bmBitsPixel: 0, bmBits: std::ptr::null_mut(),
            };
            if GetObjectW(
                hbitmap.into(),
                std::mem::size_of::<BITMAP>() as i32,
                Some(&mut bmp as *mut _ as _),
            ) != 0
            {
                let row_size = bmp.bmWidthBytes;
                let pixel_size = (bmp.bmBitsPixel / 8) as usize;
                let total_size = (row_size as usize) * (bmp.bmHeight as usize);
                let mut pixels = vec![0u8; total_size];

                let mut bmi = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: bmp.bmWidth,
                        biHeight: -bmp.bmHeight,
                        biPlanes: 1,
                        biBitCount: bmp.bmBitsPixel,
                        biCompression: BI_RGB.0,
                        biSizeImage: 0,
                        biXPelsPerMeter: 0,
                        biYPelsPerMeter: 0,
                        biClrUsed: 0,
                        biClrImportant: 0,
                    },
                    bmiColors: [RGBQUAD { rgbRed: 0, rgbGreen: 0, rgbBlue: 0, rgbReserved: 0 }],
                };

                let got = GetDIBits(
                    hdc_mem, hbitmap, 0, bmp.bmHeight as u32,
                    Some(pixels.as_mut_ptr() as _),
                    &mut bmi, DIB_RGB_COLORS,
                );

                if got != 0 {
                    let img = image::RgbaImage::from_fn(
                        bmp.bmWidth as u32, bmp.bmHeight as u32,
                        |px, py| {
                            let offset = (py as usize * row_size as usize) + (px as usize * pixel_size);
                            if pixel_size >= 4 {
                                image::Rgba([pixels[offset + 2], pixels[offset + 1], pixels[offset], pixels[offset + 3]])
                            } else if pixel_size == 3 {
                                image::Rgba([pixels[offset + 2], pixels[offset + 1], pixels[offset], 255])
                            } else {
                                image::Rgba([0, 0, 0, 255])
                            }
                        },
                    );

                    let mut png_bytes = Vec::new();
                    let encoder = image::codecs::png::PngEncoder::new(&mut png_bytes);
                    match image::ImageEncoder::write_image(
                        encoder, &img,
                        bmp.bmWidth as u32, bmp.bmHeight as u32,
                        image::ExtendedColorType::Rgba8,
                    ) {
                        Ok(()) => Ok(png_bytes),
                        Err(e) => Err(format!("[takeScreenshot] PNG 编码失败: {}", e)),
                    }
                } else {
                    Err("[takeScreenshot] GetDIBits 失败".into())
                }
            } else {
                Err("[takeScreenshot] GetObjectW 失败".into())
            }
        } else {
            Err("[takeScreenshot] BitBlt 失败".into())
        };

        let _ = SelectObject(hdc_mem, old_obj);
        let _ = DeleteObject(hbitmap.into());
        let _ = DeleteDC(hdc_mem);
        ReleaseDC(None, hdc_screen);
        outcome
    }
}
