//! 看板组件 Tauri 命令
//!
//! 看板页（BoardPage）对组件的管理操作：列表/删除/重命名/固定/排序，
//! 以及「固定到桌面」独立窗口的创建/关闭与启动恢复。
//! 组件内容的生成与修改走智能体工具（createWidget/updateWidget），不在此层。

use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};

use crate::config::AppState;
use crate::error::{AppError, Res};

/// 组件变更后通知前端刷新（与智能体工具侧事件同名，看板页统一监听）
fn notify_widget_changed(app: &AppHandle) {
    if let Err(e) = app.emit("ops-widget-changed", ()) {
        tracing::warn!("[widget] emit ops-widget-changed 事件失败: {}", e);
    }
}

/// 看板组件列表（按 sort_order 排列，含固定状态与窗口几何）
#[tauri::command(rename_all = "camelCase")]
pub async fn widget_list(state: State<'_, AppState>) -> Result<Res<Vec<crab_storage::OpsWidgetPo>>, AppError> {
    Ok(Res::ok(state.ops_widget_mapper.select_all().await?))
}

/// 获取单个组件详情（含完整 HTML，供看板页 iframe 渲染与独立窗口加载）
#[tauri::command(rename_all = "camelCase")]
pub async fn widget_get(state: State<'_, AppState>, id: String) -> Result<Res<crab_storage::OpsWidgetPo>, AppError> {
    let po = state
        .ops_widget_mapper
        .get_by_id(&id)
        .await?
        .ok_or_else(|| AppError::NotFound("组件不存在".into()))?;
    Ok(Res::ok(po))
}

/// 删除组件（若固定在桌面，前端负责关闭其窗口后再调用）
#[tauri::command(rename_all = "camelCase")]
pub async fn widget_delete(state: State<'_, AppState>, app: AppHandle, id: String) -> Result<Res<bool>, AppError> {
    state.ops_widget_mapper.delete(&id).await?;
    notify_widget_changed(&app);
    Ok(Res::ok(true))
}

/// 重命名看板（已打开的桌面窗口标题同步更新）
#[tauri::command(rename_all = "camelCase")]
pub async fn widget_rename(
    state: State<'_, AppState>,
    app: AppHandle,
    id: String,
    name: String,
) -> Result<Res<bool>, AppError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(AppError::Validation("看板名称不能为空".into()));
    }
    if name.chars().count() > 100 {
        return Err(AppError::Validation("看板名称不能超过 100 字".into()));
    }
    state.ops_widget_mapper.set_name(&id, name).await?;
    if let Some(win) = app.get_webview_window(widget_window_label(&id).as_str()) {
        let _ = win.set_title(&format!("组件 · {name}"));
    }
    notify_widget_changed(&app);
    Ok(Res::ok(true))
}

/// 固定/取消固定到桌面（独立窗口的创建与关闭由前端发起，此命令只同步状态）
#[tauri::command(rename_all = "camelCase")]
pub async fn widget_set_pinned(
    state: State<'_, AppState>,
    app: AppHandle,
    id: String,
    pinned: bool,
) -> Result<Res<bool>, AppError> {
    state.ops_widget_mapper.set_pinned(&id, pinned).await?;
    notify_widget_changed(&app);
    Ok(Res::ok(true))
}

/// 持久化固定窗口的位置与尺寸（窗口移动/缩放时由前端调用）
#[tauri::command(rename_all = "camelCase")]
pub async fn widget_set_geometry(
    state: State<'_, AppState>,
    id: String,
    x: i64,
    y: i64,
    w: i64,
    h: i64,
) -> Result<Res<bool>, AppError> {
    state.ops_widget_mapper.set_window(&id, x, y, w, h).await?;
    Ok(Res::ok(true))
}

/// 桌面窗口置顶开关：持久化并对已打开的窗口即时生效（恢复窗口时按此状态创建）
#[tauri::command(rename_all = "camelCase")]
pub async fn widget_set_always_on_top(
    state: State<'_, AppState>,
    app: AppHandle,
    id: String,
    always_on_top: bool,
) -> Result<Res<bool>, AppError> {
    state
        .ops_widget_mapper
        .set_always_on_top(&id, always_on_top)
        .await?;
    if let Some(win) = app.get_webview_window(widget_window_label(&id).as_str()) {
        let _ = win.set_always_on_top(always_on_top);
    }
    Ok(Res::ok(true))
}

/// 看板排序：按传入的组件 ID 顺序重排 sort_order（拖拽排序后调用）
#[tauri::command(rename_all = "camelCase")]
pub async fn widget_reorder(
    state: State<'_, AppState>,
    app: AppHandle,
    ordered_ids: Vec<String>,
) -> Result<Res<bool>, AppError> {
    for (index, id) in ordered_ids.iter().enumerate() {
        state
            .ops_widget_mapper
            .set_sort_order(id, (index + 1) as i64)
            .await?;
    }
    notify_widget_changed(&app);
    Ok(Res::ok(true))
}

// ==================== 桌面独立窗口（二期） ====================

/// 看板组件桌面窗口的默认尺寸（逻辑像素）
const WIDGET_WINDOW_DEFAULT_W: f64 = 560.0;
const WIDGET_WINDOW_DEFAULT_H: f64 = 420.0;

/// 窗口 label：widget-<组件 id>（id 为 uuid，字符集合法）
pub fn widget_window_label(id: &str) -> String {
    format!("widget-{}", id)
}

/// 创建（或聚焦已存在的）组件桌面窗口；窗口内容由 widget-host.html 页面自加载渲染
///
/// 几何优先级：DB 持久化的 win_x/y/w/h → 主屏右下角默认位置。
pub fn open_widget_window(
    app: &AppHandle,
    po: &crab_storage::OpsWidgetPo,
) -> tauri::Result<bool> {
    let label = widget_window_label(&po.id);
    if let Some(existing) = app.get_webview_window(&label) {
        let _ = existing.show();
        let _ = existing.set_focus();
        return Ok(false);
    }

    // 几何全程使用逻辑像素（builder 的 position/inner_size 语义）：
    // monitor.size() 是物理像素，HiDPI 屏必须除以 scale_factor，否则默认位置
    // 会跑到屏幕外；持久化几何（前端按逻辑像素回写）也钳制回屏内，
    // 防护跨不同分辨率/缩放屏幕保存的旧几何超屏或出屏
    let (mut x, mut y) = (100.0_f64, 100.0_f64);
    let (mut w, mut h) = (WIDGET_WINDOW_DEFAULT_W, WIDGET_WINDOW_DEFAULT_H);
    if let Ok(Some(monitor)) = app.primary_monitor() {
        let scale = monitor.scale_factor().max(1.0);
        let screen_w = monitor.size().width as f64 / scale;
        let screen_h = monitor.size().height as f64 / scale;
        x = (screen_w - WIDGET_WINDOW_DEFAULT_W - 40.0).max(0.0);
        y = (screen_h - WIDGET_WINDOW_DEFAULT_H - 60.0).max(0.0);
        if let (Some(gx), Some(gy), Some(gw), Some(gh)) = (po.win_x, po.win_y, po.win_w, po.win_h) {
            w = (gw.max(160) as f64).min(screen_w);
            h = (gh.max(120) as f64).min(screen_h);
            x = (gx as f64).clamp(0.0, (screen_w - w).max(0.0));
            y = (gy as f64).clamp(0.0, (screen_h - h).max(0.0));
        }
    } else if let (Some(gx), Some(gy), Some(gw), Some(gh)) = (po.win_x, po.win_y, po.win_w, po.win_h) {
        x = gx as f64;
        y = gy as f64;
        w = gw.max(160) as f64;
        h = gh.max(120) as f64;
    }

    WebviewWindowBuilder::new(
        app,
        &label,
        WebviewUrl::App("widget-host.html".into()),
    )
    .title(format!("组件 · {}", po.name))
    .inner_size(w, h)
    .position(x, y)
    .min_inner_size(160.0, 120.0)
    .resizable(true)
    .decorations(true)
    .always_on_top(po.always_on_top != 0)
    // 看板内容经初始化脚本直接注入（window.__WIDGET_BOOT__），宿主页不再依赖 IPC 拉取
    .initialization_script(&format!(
        "window.__WIDGET_BOOT__ = {};",
        serde_json::json!({ "id": po.id, "name": po.name, "html": po.html })
    ))
    .build()?;
    Ok(true)
}

/// 固定到桌面：为组件创建独立窗口（已存在时聚焦）；固定状态与窗口生命周期
/// 由 widget-host 页面 onCloseRequested / 看板页操作双向同步（幂等）
#[tauri::command(rename_all = "camelCase")]
pub async fn widget_open_desktop_window(
    state: State<'_, AppState>,
    app: AppHandle,
    id: String,
) -> Result<Res<bool>, AppError> {
    let po = state
        .ops_widget_mapper
        .get_by_id(&id)
        .await?
        .ok_or_else(|| AppError::NotFound("组件不存在".into()))?;
    let created = open_widget_window(&app, &po).map_err(|e| AppError::Internal(e.to_string()))?;
    Ok(Res::ok(created))
}

/// 取消固定时关闭组件桌面窗口（窗口不存在时静默成功）
#[tauri::command(rename_all = "camelCase")]
pub async fn widget_close_desktop_window(app: AppHandle, id: String) -> Result<Res<bool>, AppError> {
    if let Some(win) = app.get_webview_window(widget_window_label(&id).as_str()) {
        let _ = win.close();
    }
    Ok(Res::ok(true))
}

/// 启动恢复：把 pinned=1 的组件桌面窗口重建出来（数据库就绪后调用）
pub async fn restore_pinned_windows(
    app: &AppHandle,
    mapper: &std::sync::Arc<dyn crab_storage::OpsWidgetMapper>,
) {
    let Ok(widgets) = mapper.select_all().await else {
        return;
    };
    for po in widgets.iter().filter(|w| w.pinned != 0) {
        match open_widget_window(app, po) {
            Ok(_) => tracing::info!("[widget] 已恢复桌面窗口: {} ({})", po.name, po.id),
            Err(e) => tracing::warn!("[widget] 恢复桌面窗口失败 {}: {}", po.id, e),
        }
    }
}

// ==================== 看板 HTTP 数据源代理（受控外网取数） ====================
//
// 看板 HTML 是模型生成代码，运行在 sandbox iframe（无网络依赖、无 IPC 能力），
// window.axiom.getData('http', ...) 经 widgetBridge 白名单转发到本命令，是本机
// 为看板发起外部 HTTP 请求的唯一出口。管控：
// 1. 域名白名单：system_config.widgetHttpAllowlist（每行一条：host 或 scheme://host[:port]），空 = 全部拒绝
// 2. SSRF 防护：仅 http/https；回环/私网/链路本地/组播/未指定地址默认拒绝（域名先 DNS 解析再逐 IP 校验）；
//    应用为本地单机部署、白名单即用户信任清单，「允许访问内网地址」默认开启
//    （system_config.widgetHttpAllowIntranet 置 false 关闭），内网服务（如内网波塞冬）可直接使用
// 3. 方法白名单 GET/POST；请求头放行集合 = 内置 Authorization / Content-Type / Accept
//    ∪ system_config.widgetHttpHeaderAllowlist（每行一个头名，大小写不敏感，忽略空行与
//    # 注释；**追加放行**——登记业务头不会取消内置头）；未放行的头 → 明确报错并点名，不静默丢弃
// 4. 限制：超时 ≤ 10s、请求体 ≤ 64KB、响应 ≤ 1MB、重定向逐跳重新校验（最多 5 跳）
// 5. 密钥占位符：${name} 在本命令内从密钥管理取值替换（url/请求头/请求体），
//    看板只保存占位符（可安全存储/导出），密钥值不进前端 webview；
//    错误信息一律回显占位符形式，防止密钥经错误消息回流看板

use serde::{Deserialize, Serialize};
use std::net::IpAddr;

/// 系统配置键：看板 HTTP 数据源域名白名单
pub const WIDGET_HTTP_ALLOWLIST_KEY: &str = "widgetHttpAllowlist";

/// 系统配置键：是否允许白名单目标解析到内网/保留地址（默认允许，置 "false" 关闭）
pub const WIDGET_HTTP_ALLOW_INTRANET_KEY: &str = "widgetHttpAllowIntranet";

/// 系统配置键：看板 HTTP 请求头放行名单（每行一个头名，大小写不敏感，忽略空行与 `#` 注释；
/// 空/未配置 = 回退 `DEFAULT_WIDGET_HTTP_HEADER_ALLOWLIST`，保证既有看板向后兼容）
pub const WIDGET_HTTP_HEADER_ALLOWLIST_KEY: &str = "widgetHttpHeaderAllowlist";

/// 未配置请求头放行名单时放行的头（历史行为，勿改：改了会让既有看板突然报错）
const DEFAULT_WIDGET_HTTP_HEADER_ALLOWLIST: &[&str] = &["authorization", "content-type", "accept"];

/// 请求体大小上限（字节）
const WIDGET_HTTP_MAX_BODY_BYTES: usize = 64 * 1024;
/// 响应大小上限（字节）
const WIDGET_HTTP_MAX_RESPONSE_BYTES: usize = 1024 * 1024;
/// 超时上限（毫秒）
const WIDGET_HTTP_MAX_TIMEOUT_MS: u64 = 10_000;
/// 重定向最大跳数
const WIDGET_HTTP_MAX_REDIRECTS: usize = 5;

/// 看板 HTTP 取数请求（参数形状固定，由 widgetBridge 白名单化后传入）
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WidgetHttpFetchReq {
    pub url: String,
    /// 仅 GET / POST，缺省 GET
    #[serde(default)]
    pub method: Option<String>,
    /// 请求头（放行集合 = Authorization / Content-Type / Accept ∪
    /// system_config.widgetHttpHeaderAllowlist，大小写不敏感；未放行的头会明确报错）
    #[serde(default)]
    pub headers: Option<std::collections::HashMap<String, String>>,
    #[serde(default)]
    pub body: Option<String>,
    /// 超时（毫秒），钳制到 100..10000，缺省 10000
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

/// 看板 HTTP 取数响应（仅文本/JSON 语义，二进制不代理）
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WidgetHttpFetchRes {
    pub status: u16,
    pub body: String,
}

/// 解析白名单配置文本为条目列表（小写、去空行）
fn parse_http_allowlist(raw: &str) -> Vec<String> {
    raw.lines()
        .map(|l| l.trim().to_ascii_lowercase())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect()
}

/// 解析请求头放行配置文本（每行一个头名：小写、trim、忽略空行与 `#` 注释行）
fn parse_header_allowlist(raw: &str) -> Vec<String> {
    raw.lines()
        .map(|l| l.trim().to_ascii_lowercase())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect()
}

/// 请求头放行名单（生效值）= **内置默认三头 ∪ 配置项**（大小写不敏感去重，内置在前）。
///
/// 语义是「**追加放行**」：登记一个业务头（如 `x-<vendor>-project`）**不会**影响
/// `authorization` / `content-type` / `accept`——避免"加了业务头反而把带 token 的头打死"。
/// 配置为空 / 未配置 / 全为注释行 → 只剩内置三头（向后兼容既有看板）。
fn effective_header_allowlist(raw: Option<&str>) -> Vec<String> {
    let mut out: Vec<String> = DEFAULT_WIDGET_HTTP_HEADER_ALLOWLIST
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    for item in parse_header_allowlist(raw.unwrap_or("")) {
        if !out.iter().any(|existing| existing.eq_ignore_ascii_case(&item)) {
            out.push(item);
        }
    }
    out
}

/// 请求头放行校验：`allowed` 内的头（大小写不敏感，比较前 trim）原样保留下发；
/// 存在未放行的头时**一次性列全**并返回明确 `Validation` 错误（绝不静默丢弃）。
/// 返回顺序按头名小写排序，保证行为确定（HashMap 迭代顺序随机）。
fn filter_allowed_headers<'a>(
    headers: &'a std::collections::HashMap<String, String>,
    allowed: &[String],
) -> Result<Vec<(&'a str, &'a str)>, AppError> {
    let mut kept: Vec<(&str, &str)> = Vec::new();
    let mut rejected: Vec<&str> = Vec::new();
    for (k, v) in headers {
        if allowed.iter().any(|a| a.eq_ignore_ascii_case(k.trim())) {
            kept.push((k.as_str(), v.as_str()));
        } else {
            rejected.push(k.as_str());
        }
    }
    if !rejected.is_empty() {
        rejected.sort_unstable();
        return Err(AppError::Validation(format!(
            "看板 HTTP 请求头未放行：{}（请在 设置 → 运维配置 → 看板 → 请求头白名单 中追加登记，每行一个头名，大小写不敏感；{} 始终放行）",
            rejected.join("、"),
            DEFAULT_WIDGET_HTTP_HEADER_ALLOWLIST.join(" / ")
        )));
    }
    kept.sort_by_key(|(k, _)| k.to_ascii_lowercase());
    Ok(kept)
}

/// 白名单匹配：条目为 `scheme://host[:port]` 时要求 scheme+host+port 全等（条目省略端口则不限端口）；
/// 条目为裸 host 时仅匹配 host（不限 scheme/端口）
fn allowlist_allows(entries: &[String], url: &url::Url) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    entries.iter().any(|entry| {
        if let Some(rest) = entry
            .strip_prefix("http://")
            .or_else(|| entry.strip_prefix("https://"))
        {
            // 带 scheme 条目：scheme 必须一致
            let entry_scheme = if entry.starts_with("http://") { "http" } else { "https" };
            if entry_scheme != url.scheme() {
                return false;
            }
            let (entry_host, entry_port) = split_host_port(rest);
            if !entry_host.eq_ignore_ascii_case(host) {
                return false;
            }
            match entry_port {
                Some(p) => url.port_or_known_default() == Some(p),
                None => true,
            }
        } else {
            // 裸 host 条目不允许携带路径等杂质
            !rest_has_path_or_scheme(entry) && split_host_port(entry).0.eq_ignore_ascii_case(host)
        }
    })
}

fn rest_has_path_or_scheme(entry: &str) -> bool {
    entry.contains('/') || entry.contains("://")
}

/// `host:port` 拆分（IPv6 形如 `[::1]:8080`）；端口非法按无端口处理
fn split_host_port(s: &str) -> (&str, Option<u16>) {
    if s.starts_with('[') {
        if let Some(end) = s.find(']') {
            let host = &s[..end + 1];
            let port = s[end + 1..]
                .strip_prefix(':')
                .and_then(|p| p.parse::<u16>().ok());
            return (host, port);
        }
        return (s, None);
    }
    match s.rsplit_once(':') {
        Some((h, p)) => match p.parse::<u16>() {
            Ok(port) => (h, Some(port)),
            Err(_) => (s, None),
        },
        None => (s, None),
    }
}

/// SSRF：是否属于禁止访问的地址（回环/私网/链路本地/组播/未指定；v4-mapped v6 按其 v4 判断）
fn ip_is_blocked(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_multicast()
                || v4.is_unspecified()
                || v4.octets()[0] == 0 // 0.0.0.0/8
        }
        IpAddr::V6(v6) => {
            if v6.is_loopback() || v6.is_unspecified() || v6.is_multicast() {
                return true;
            }
            // fc00::/7 唯一本地地址
            if v6.segments()[0] & 0xfe00 == 0xfc00 {
                return true;
            }
            // ::ffff:a.b.c.d 映射的 v4 地址按其 v4 判断
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return ip_is_blocked(IpAddr::V4(mapped));
            }
            false
        }
    }
}

/// 校验目标 URL：scheme + 白名单 + （可选）解析后逐 IP SSRF 检查。
///
/// `display_host` 仅用于错误信息回显（占位符形式的原始 host）：
/// 密钥占位符替换发生在校验前，错误消息若回显解析后的 host 可能携带密钥，
/// 经 iframe 的 catch 回流到看板造成泄露，因此一律以占位符形式展示。
/// `allow_intranet` 为用户在设置中开启的「允许访问内网地址」：开启时跳过
/// DNS 解析与内网地址拒绝（仅对已过白名单的目标生效，企业内网服务场景）。
async fn validate_http_target(
    url: url::Url,
    display_host: &str,
    entries: &[String],
    allow_intranet: bool,
) -> Result<url::Url, AppError> {
    if url.scheme() != "http" && url.scheme() != "https" {
        return Err(AppError::Validation("仅允许 http/https 协议".into()));
    }
    if !allowlist_allows(entries, &url) {
        return Err(AppError::Validation(format!(
            "目标 {display_host} 不在看板 HTTP 域名白名单中（请在 设置 → 运维配置 → 看板 → 域名白名单 中添加，每行一条：裸 host 或 scheme://host[:port]）"
        )));
    }
    if allow_intranet {
        // 用户明确放行内网：跳过解析与内网地址拒绝，其余门禁（scheme/白名单/重定向校验）照常
        return Ok(url);
    }
    let host = url
        .host_str()
        .ok_or_else(|| AppError::Validation("URL 缺少主机名".into()))?;
    // IP 字面量直接判断；域名解析后校验全部结果（防 DNS 指向内网）
    let ips: Vec<IpAddr> = match host.trim_matches(['[', ']']).parse::<IpAddr>() {
        Ok(ip) => vec![ip],
        Err(_) => {
            let port = url
                .port_or_known_default()
                .ok_or_else(|| AppError::Validation("无法确定目标端口".into()))?;
            let addrs = tokio::net::lookup_host((host, port))
                .await
                .map_err(|e| AppError::Validation(format!("域名解析失败 {display_host}: {e}")))?;
            addrs.map(|a| a.ip()).collect()
        }
    };
    if ips.is_empty() {
        return Err(AppError::Validation(format!("域名无解析结果：{display_host}")));
    }
    if ips.iter().any(|ip| ip_is_blocked(*ip)) {
        return Err(AppError::Validation(format!(
            "禁止访问内网/保留地址（{display_host} 解析含受限 IP）。如需访问内网服务（如内网部署的 Prometheus、SkyWalking 这类自建服务），请确认 设置 → 运维配置 → 看板 的「允许访问内网地址」已开启（默认开启）"
        )));
    }
    Ok(url)
}

// ─── 密钥占位符注入（看板只保存 ${name}，密钥值不落看板 HTML/数据库） ───

/// 读取密钥管理全部密钥（name → content）。每次请求实时读取，改动即时生效。
async fn load_secret_map(state: &State<'_, AppState>) -> std::collections::HashMap<String, String> {
    state
        .secret_key_mapper
        .list(100)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|po| (po.name, po.content))
        .collect()
}

/// 解析字符串中的密钥占位符：`${name}`（name 限 ASCII 字母数字下划线）替换为密钥值。
///
/// - 未登记的名称 → 报错（不静默发送占位符原文，避免上游把占位符当凭证造成困惑）
/// - 名称为空或含其他字符的 `${...}` → 视为普通文本原样保留
/// - 只做单趟替换，密钥值中的 `${...}` 不再展开（防递归注入）
pub(crate) fn resolve_secret_placeholders(
    input: &str,
    secrets: &std::collections::HashMap<String, String>,
) -> Result<String, AppError> {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        if let Some((name, remain)) = take_placeholder_name(after) {
            match secrets.get(name) {
                Some(value) => out.push_str(value),
                None => {
                    return Err(AppError::Validation(format!(
                        "密钥占位符 ${{{name}}} 未在密钥管理中登记，请先在 设置-密钥管理 中添加"
                    )))
                }
            }
            rest = remain;
            continue;
        }
        // 非法占位符形态：原样输出 "${" 并继续扫描其余部分
        out.push_str("${");
        rest = after;
    }
    out.push_str(rest);
    Ok(out)
}

/// 从 `${` 之后的内容里取出一个合法占位符名：名称非空且仅字母数字下划线。
/// 返回 `(名称, 剩余串)`；形态非法（空名 / 含非法字符 / 无 `}`）→ None（由调用方按普通文本处理）。
/// 占位符名的字符集口径在此**单点定义**，解析与预扫描共用，避免两处规则漂移。
fn take_placeholder_name(rest: &str) -> Option<(&str, &str)> {
    let end = rest.find('}')?;
    let name = &rest[..end];
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    Some((name, &rest[end + 1..]))
}

/// 预扫描：收集文本中出现的全部 `${name}` 占位符名（去重、保持出现顺序）。
/// 用于**按名精确查库**——避免 `list(limit)` 因条数截断把靠后的密钥误报成「未登记」。
pub(crate) fn collect_placeholder_names(input: &str, out: &mut Vec<String>) {
    let mut rest = input;
    while let Some(start) = rest.find("${") {
        let after = &rest[start + 2..];
        match take_placeholder_name(after) {
            Some((name, remain)) => {
                if !out.iter().any(|n| n == name) {
                    out.push(name.to_string());
                }
                rest = remain;
            }
            None => rest = after,
        }
    }
}

/// 错误消息脱敏：reqwest 错误通常内嵌完整请求 URL（含替换后的密钥），
/// 将解析后的 URL 整串替换回占位符形式，防止密钥经错误消息回流到看板。
pub(crate) fn sanitize_error_message(msg: String, resolved_url: &str, placeholder_url: &str) -> String {
    if resolved_url != placeholder_url {
        msg.replace(resolved_url, placeholder_url)
    } else {
        msg
    }
}

/// 看板 HTTP 数据源代理命令（widgetBridge 的 `http` 数据源经此出网）
///
/// 密钥占位符注入：看板 HTML/数据库中只保存 `${name}` 形式的占位符，
/// url / 请求头 / 请求体在此处（Rust 进程内）从密钥管理取值替换后再发请求，
/// 密钥值不进入前端 webview、不落看板内容；错误信息一律回显占位符形式防泄露。
#[tauri::command(rename_all = "camelCase")]
pub async fn widget_http_fetch(
    state: State<'_, AppState>,
    req: WidgetHttpFetchReq,
) -> Result<Res<WidgetHttpFetchRes>, AppError> {
    let raw_allowlist = state.get_config_value(WIDGET_HTTP_ALLOWLIST_KEY).await;
    let entries = parse_http_allowlist(raw_allowlist.as_deref().unwrap_or(""));
    if entries.is_empty() {
        return Err(AppError::Validation(
            "看板 HTTP 域名白名单为空：请先在 设置 → 运维配置 → 看板 → 域名白名单 中添加允许的域名（每行一条：裸 host 或 scheme://host[:port]）".into(),
        ));
    }
    // 「允许访问内网地址」全局开关（默认开，显式 false 才关闭）：
    // 本应用为本地单机部署，白名单本身即用户 curated 的信任清单，内网服务是常见场景；
    // 关闭后对解析到内网/保留地址的白名单目标恢复拒绝（严格 SSRF 防护）
    let allow_intranet = state
        .get_config_value(WIDGET_HTTP_ALLOW_INTRANET_KEY)
        .await
        .as_deref()
        != Some("false");

    let method = req.method.clone().unwrap_or_else(|| "GET".into()).to_ascii_uppercase();
    if method != "GET" && method != "POST" {
        return Err(AppError::Validation("仅允许 GET / POST 方法".into()));
    }

    // ── 密钥占位符解析（占位符形式的原始值保留用于错误回显与脱敏） ──
    let secrets = load_secret_map(&state).await;
    let resolved_url = resolve_secret_placeholders(&req.url, &secrets)?;
    let resolved_headers: Option<std::collections::HashMap<String, String>> = match &req.headers {
        Some(headers) => {
            let mut resolved = std::collections::HashMap::with_capacity(headers.len());
            for (k, v) in headers {
                resolved.insert(k.clone(), resolve_secret_placeholders(v, &secrets)?);
            }
            Some(resolved)
        }
        None => None,
    };
    let resolved_body = match &req.body {
        Some(body) => Some(resolve_secret_placeholders(body, &secrets)?),
        None => None,
    };
    // ── 请求头放行校验（未放行的头一次性列全并明确报错，不静默丢弃） ──
    // 放在任何网络动作之前：未放行即失败，避免"请求发出去了但头没带"的无声故障
    let header_allowlist = effective_header_allowlist(
        state
            .get_config_value(WIDGET_HTTP_HEADER_ALLOWLIST_KEY)
            .await
            .as_deref(),
    );
    let allowed_headers: Vec<(&str, &str)> = match &resolved_headers {
        Some(headers) => filter_allowed_headers(headers, &header_allowlist)?,
        None => Vec::new(),
    };
    // 请求体大小以替换后的为准（密钥值可能远长于占位符）
    if let Some(body) = &resolved_body {
        if body.len() > WIDGET_HTTP_MAX_BODY_BYTES {
            return Err(AppError::Validation("请求体超过 64KB 上限".into()));
        }
    }
    let timeout_ms = req.timeout_ms.unwrap_or(WIDGET_HTTP_MAX_TIMEOUT_MS).clamp(100, WIDGET_HTTP_MAX_TIMEOUT_MS);

    // 错误回显用占位符形式的 host（占位符在 host 位置时原 URL 可能无法解析，回退 "?"）
    let display_host = url::Url::parse(&req.url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_string()))
        .unwrap_or_else(|| "?".into());
    let mut current = validate_http_target(
        url::Url::parse(&resolved_url).map_err(|e| AppError::Validation(format!("URL 非法: {e}")))?,
        &display_host,
        &entries,
        allow_intranet,
    )
    .await?;
    let mut current_method = method.as_str();

    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none()) // 手动逐跳校验重定向
        .timeout(std::time::Duration::from_millis(timeout_ms))
        .build()
        .map_err(|e| AppError::Internal(e.to_string()))?;

    for _hop in 0..=WIDGET_HTTP_MAX_REDIRECTS {
        let mut builder = client.request(
            reqwest::Method::from_bytes(current_method.as_bytes())
                .map_err(|e| AppError::Validation(format!("方法非法: {e}")))?,
            current.as_str(),
        );
        // 请求头透传（已按 widgetHttpHeaderAllowlist 放行校验，值已替换密钥占位符）
        for (k, v) in &allowed_headers {
            builder = builder.header(*k, *v);
        }
        if matches!(current_method, "POST") {
            if let Some(body) = &resolved_body {
                builder = builder.body(body.clone());
            }
        }
        let resp = builder
            .send()
            .await
            .map_err(|e| {
                AppError::Business(format!(
                    "HTTP 请求失败: {}",
                    sanitize_error_message(e.to_string(), &resolved_url, &req.url)
                ))
            })?;
        let status = resp.status();
        // 3xx：Location 重新走完整校验（scheme/白名单/SSRF）后跟随；
        // Location 是服务端控制值，不做占位符替换（防止密钥被注入到重定向目标）
        if status.is_redirection() {
            let location = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| AppError::Business("重定向响应缺少 Location".into()))?;
            let next = current
                .join(location)
                .map_err(|e| AppError::Business(format!("重定向地址非法: {e}")))?;
            let next_display = next.host_str().unwrap_or("?").to_string();
            // 301/302/303 的后续请求按惯例转 GET 且丢弃请求体
            if status.as_u16() != 307 && status.as_u16() != 308 {
                current_method = "GET";
            }
            current = validate_http_target(next, &next_display, &entries, allow_intranet).await?;
            continue;
        }
        // 响应体限 1MB，逐块读取
        let bytes = read_capped(resp)
            .await
            .map_err(|e| {
                AppError::Business(format!(
                    "读取响应失败: {}",
                    sanitize_error_message(e, &resolved_url, &req.url)
                ))
            })?;
        return Ok(Res::ok(WidgetHttpFetchRes {
            status: status.as_u16(),
            body: String::from_utf8_lossy(&bytes).into_owned(),
        }));
    }
    Err(AppError::Business("重定向次数超过上限".into()))
}

/// 逐块读取响应体，超过上限即报错（错误为原始消息文本，由调用方脱敏后包装）
async fn read_capped(
    mut resp: reqwest::Response,
) -> Result<Vec<u8>, String> {
    if let Some(len) = resp.content_length() {
        if len > WIDGET_HTTP_MAX_RESPONSE_BYTES as u64 {
            return Err("响应超过 1MB 上限".into());
        }
    }
    let mut buf = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| e.to_string())?
    {
        if buf.len() + chunk.len() > WIDGET_HTTP_MAX_RESPONSE_BYTES {
            return Err("响应超过 1MB 上限".into());
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

#[cfg(test)]
mod http_fetch_tests {
    use super::*;

    fn url_of(s: &str) -> url::Url {
        url::Url::parse(s).unwrap()
    }

    #[test]
    fn allowlist_parsing_and_matching() {
        let entries = parse_http_allowlist(
            "# 注释\n  prom.example.com \nhttps://api.internal.io:8443\nlocalhost.local\n",
        );
        assert_eq!(entries.len(), 3);
        // 裸 host：不限 scheme/端口
        assert!(allowlist_allows(&entries, &url_of("https://prom.example.com/api/v1/query")));
        assert!(allowlist_allows(&entries, &url_of("http://prom.example.com:9090/x")));
        // scheme://host:port：三段全等
        assert!(allowlist_allows(&entries, &url_of("https://api.internal.io:8443/q")));
        assert!(!allowlist_allows(&entries, &url_of("https://api.internal.io/q")));
        assert!(!allowlist_allows(&entries, &url_of("http://api.internal.io:8443/q")));
        // 未登记域名与子域名伪装
        assert!(!allowlist_allows(&entries, &url_of("https://evil.com/")));
        assert!(!allowlist_allows(&entries, &url_of("https://evil.com/prom.example.com")));
        assert!(!allowlist_allows(&entries, &url_of("https://sub.prom.example.com/")));
    }

    #[test]
    fn blocked_ips() {
        let blocked = [
            "127.0.0.1", "10.1.2.3", "172.16.0.9", "192.168.1.1", "169.254.1.1",
            "0.0.0.0", "224.0.0.1", "::1", "fc00::1", "fd12:3456::7", "ff02::1",
            "::ffff:127.0.0.1", "::ffff:192.168.0.1",
        ];
        for s in blocked {
            assert!(ip_is_blocked(s.parse::<IpAddr>().unwrap()), "{s} 应被拒绝");
        }
        let allowed = ["8.8.8.8", "1.1.1.1", "172.32.0.1", "100.64.0.1", "2606:4700::1136"];
        for s in allowed {
            assert!(!ip_is_blocked(s.parse::<IpAddr>().unwrap()), "{s} 应放行");
        }
    }

    #[test]
    fn split_host_port_cases() {
        assert_eq!(split_host_port("example.com"), ("example.com", None));
        assert_eq!(split_host_port("example.com:8443"), ("example.com", Some(8443)));
        // 端口非法：整体作为 host 返回（条目永远匹配不上任何真实 host，等于无效条目，安全）
        assert_eq!(split_host_port("example.com:http"), ("example.com:http", None));
        assert_eq!(split_host_port("[::1]:8080"), ("[::1]", Some(8080)));
        assert_eq!(split_host_port("[::1]"), ("[::1]", None));
    }

    fn secret_map(pairs: &[(&str, &str)]) -> std::collections::HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn secret_placeholder_resolution() {
        let secrets = secret_map(&[("poseidon_token", "SECRET_TOK"), ("api_key2", "k-2")]);

        // 单个/多个占位符替换，前后文本保留
        assert_eq!(
            resolve_secret_placeholders("https://api.io/q?token=${poseidon_token}", &secrets).unwrap(),
            "https://api.io/q?token=SECRET_TOK"
        );
        assert_eq!(
            resolve_secret_placeholders("Bearer ${poseidon_token} tail ${api_key2}", &secrets).unwrap(),
            "Bearer SECRET_TOK tail k-2"
        );
        // 密钥值中的占位符不做递归展开
        let recursive = secret_map(&[("a", "${a}x")]);
        assert_eq!(
            resolve_secret_placeholders("${a}", &recursive).unwrap(),
            "${a}x"
        );
        // 名称含非法字符 / 空 / 无右花括号 → 按普通文本保留
        assert_eq!(
            resolve_secret_placeholders("${not-a-secret} ${} ${unclosed", &secrets).unwrap(),
            "${not-a-secret} ${} ${unclosed"
        );
        // 无占位符
        assert_eq!(
            resolve_secret_placeholders("plain text", &secrets).unwrap(),
            "plain text"
        );

        // 未登记的合法名称 → 报错且点名
        let err = resolve_secret_placeholders("${missing_key}", &secrets).unwrap_err();
        let msg = match err {
            AppError::Validation(m) => m,
            other => panic!("应为 Validation 错误，实际: {other:?}"),
        };
        assert!(msg.contains("missing_key"), "错误信息应包含占位符名: {msg}");
    }

    #[test]
    fn error_message_sanitization() {
        // reqwest 错误内嵌完整 URL（含密钥）→ 替换回占位符形式
        let msg = format!("error sending request for url (https://api.io/q?token=SECRET_TOK)");
        let sanitized = sanitize_error_message(
            msg,
            "https://api.io/q?token=SECRET_TOK",
            "https://api.io/q?token=${poseidon_token}",
        );
        assert_eq!(
            sanitized,
            "error sending request for url (https://api.io/q?token=${poseidon_token})"
        );
        assert!(!sanitized.contains("SECRET_TOK"));
        // URL 与占位符一致（无密钥替换）时原样返回
        assert_eq!(
            sanitize_error_message("x".into(), "https://a.io/", "https://a.io/"),
            "x"
        );
    }

    // ─── 请求头白名单（system_config.widgetHttpHeaderAllowlist） ───

    fn header_map(pairs: &[(&str, &str)]) -> std::collections::HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn header_allowlist_parsing_and_fallback() {
        // 每行一个头名：trim + 小写；忽略空行与 # 注释行（前端已按此语义对齐校验，勿改）
        assert_eq!(
            parse_header_allowlist("# 注释\n X-Vendor-Project \n\n x-vendor-env\n"),
            vec!["x-vendor-project", "x-vendor-env"]
        );
        // 空 / 未配置 / 全为注释 → 只剩内置三头（既有看板向后兼容，行为不变）
        for raw in [None, Some(""), Some("   \n# 只有注释\n")] {
            assert_eq!(
                effective_header_allowlist(raw),
                vec!["authorization", "content-type", "accept"],
                "{raw:?}"
            );
        }
        // 配置非空 → 内置三头 ∪ 配置（追加放行；重复项去重、大小写不敏感、内置在前）
        assert_eq!(
            effective_header_allowlist(Some("X-Vendor-Project\n# 说明\nauthorization\n")),
            vec!["authorization", "content-type", "accept", "x-vendor-project"]
        );
        // 脚枪回归：只登记业务头时，内置的 Authorization 等必须**仍然放行**
        let only_business = effective_header_allowlist(Some("x-vendor-project"));
        for builtin in DEFAULT_WIDGET_HTTP_HEADER_ALLOWLIST {
            assert!(
                only_business.iter().any(|h| h == builtin),
                "内置头 {builtin} 不得被配置项取代: {only_business:?}"
            );
        }
        assert!(only_business.iter().any(|h| h == "x-vendor-project"));
    }

    #[test]
    fn header_filter_case_insensitive_and_lists_all_rejected() {
        let headers = header_map(&[
            ("X-Vendor-Project", "p1"),
            ("content-TYPE", "application/json"),
            ("X-Other-One", "a"),
            ("x-other-two", "b"),
        ]);
        // 未放行的头一次性列全（排序确定），错误里给出设置入口
        let err = filter_allowed_headers(
            &headers,
            &["x-vendor-project".to_string(), "content-type".to_string()],
        )
        .unwrap_err();
        let msg = match err {
            AppError::Validation(m) => m,
            other => panic!("应为 Validation 错误，实际: {other:?}"),
        };
        assert!(
            msg.to_lowercase().contains("x-other-one") && msg.to_lowercase().contains("x-other-two"),
            "未放行的头必须列全: {msg}"
        );
        assert!(msg.contains("设置 → 运维配置 → 看板 → 请求头白名单"), "{msg}");
        // 逐字锁定（front-obs 的 mock / 前端提示与此逐字对齐，改动必须双方同步）
        assert_eq!(
            msg,
            "看板 HTTP 请求头未放行：X-Other-One、x-other-two（请在 设置 → 运维配置 → 看板 → 请求头白名单 中追加登记，每行一个头名，大小写不敏感；authorization / content-type / accept 始终放行）"
        );
        assert!(
            !msg.contains("vendor-project"),
            "已放行的头不得出现在拒绝清单: {msg}"
        );
        // 全部放行：大小写不敏感命中，原头名保留，顺序按小写头名确定
        let allowed: Vec<String> = ["x-vendor-project", "content-type", "x-other-one", "x-other-two"]
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        assert_eq!(
            filter_allowed_headers(&headers, &allowed).unwrap(),
            vec![
                ("content-TYPE", "application/json"),
                ("X-Other-One", "a"),
                ("x-other-two", "b"),
                ("X-Vendor-Project", "p1"),
            ]
        );
        // 无请求头 → 空且不报错
        assert!(filter_allowed_headers(&std::collections::HashMap::new(), &[])
            .unwrap()
            .is_empty());
    }

    /// 回归：业务网关的作用域头（如 `x-<vendor>-project`）在默认配置下**明确报错**，
    /// 而不是像修复前那样被静默丢弃；配置放行后即可下发。
    #[test]
    fn business_scope_header_rejected_by_default_then_allowed() {
        let headers = header_map(&[("x-vendor-project", "p1")]);
        let err = filter_allowed_headers(&headers, &effective_header_allowlist(None)).unwrap_err();
        let msg = match err {
            AppError::Validation(m) => m,
            other => panic!("应为 Validation 错误，实际: {other:?}"),
        };
        assert!(msg.contains("x-vendor-project"), "{msg}");
        assert!(msg.contains("始终放行"), "{msg}");

        let allowed = effective_header_allowlist(Some("# 业务网关作用域\nx-vendor-project\n"));
        assert_eq!(
            filter_allowed_headers(&headers, &allowed).unwrap(),
            vec![("x-vendor-project", "p1")]
        );
    }
}
