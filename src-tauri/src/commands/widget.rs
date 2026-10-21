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
// window.axiom.getData('http', ...) 经 widgetBridge 转发到本命令，是本机
// 为看板发起外部 HTTP 请求的唯一出口。管控：
// 1. **主机不限制**：任何 http/https 主机都可请求（用户决定：看板组件不必登记域名）
// 2. SSRF 防护：仅 http/https；回环/私网/链路本地/组播/未指定地址默认拒绝（域名先 DNS 解析再逐 IP 校验）；
//    应用为本地单机部署，「允许访问内网地址」默认开启
//    （system_config.widgetHttpAllowIntranet 置 false 关闭），内网服务（如自建监控服务）可直接使用
// 3. 方法白名单 GET/POST；请求头放行集合 = 内置 Authorization / Content-Type / Accept
//    ∪ system_config.widgetHttpHeaderAllowlist（每行一个头名，大小写不敏感，忽略空行与
//    # 注释；**追加放行**——登记业务头不会取消内置头）；未放行的头 → 明确报错并点名，不静默丢弃
// 4. 限制：超时 ≤ 10s、请求体 ≤ 64KB、响应 ≤ 1MB、重定向逐跳重新校验（最多 5 跳）
// 5. 密钥占位符：${name} 在本命令内从密钥管理取值替换（url/请求头/请求体），
//    看板只保存占位符（可安全存储/导出），密钥值不进前端 webview；
//    错误信息一律回显占位符形式，防止密钥经错误消息回流看板

use serde::{Deserialize, Serialize};
use std::net::IpAddr;

/// 系统配置键：是否允许目标解析到内网/保留地址（默认允许，置 "false" 关闭）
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

/// 看板 HTTP 取数请求（参数形状固定，由 widgetBridge 转发传入）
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

/// 校验目标 URL：scheme + （可选）解析后逐 IP SSRF 检查。**不做主机白名单校验**——
/// 主机不受限（用户决定），这里只负责协议与内网/保留地址闸门。
///
/// `display_host` 仅用于错误信息回显（占位符形式的原始 host）：
/// 密钥占位符替换发生在校验前，错误消息若回显解析后的 host 可能携带密钥，
/// 经 iframe 的 catch 回流到看板造成泄露，因此一律以占位符形式展示。
/// `allow_intranet` 为用户在设置中开启的「允许访问内网地址」：开启时跳过
/// DNS 解析与内网地址拒绝（企业内网服务场景）。
async fn validate_http_target(
    url: url::Url,
    display_host: &str,
    allow_intranet: bool,
) -> Result<url::Url, AppError> {
    if url.scheme() != "http" && url.scheme() != "https" {
        return Err(AppError::Validation("仅允许 http/https 协议".into()));
    }
    if allow_intranet {
        // 用户明确放行内网：跳过解析与内网地址拒绝，其余门禁（scheme/重定向校验）照常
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
            "禁止访问内网/保留地址（{display_host} 解析含受限 IP）。如需访问内网服务（如自建监控 / 指标服务），请确认 设置 → 运维配置 → 看板 的「允许访问内网地址」已开启（默认开启）"
        )));
    }
    Ok(url)
}

// ─── 密钥占位符注入（看板只保存 ${name}，密钥值不落看板 HTML/数据库） ───

/// 按名精确读取本次请求用到的密钥值（`name → content`）。每次请求实时读取，改动即时生效。
///
/// **只查真正用到的名字**——不用 `list(limit)`：密钥多于该上限时，靠后的名字会被误报成
/// 「未登记」（假错误）。读库失败 → 明确报错，不静默降级成"没有这个密钥"。
async fn load_secret_map(
    state: &State<'_, AppState>,
    names: &[String],
) -> Result<std::collections::HashMap<String, String>, AppError> {
    load_secret_map_with(&state.secret_key_mapper, names).await
}

/// `load_secret_map` 的实现体（按名精确查；单独一层便于单测注入替身 mapper）
async fn load_secret_map_with(
    mapper: &std::sync::Arc<dyn crab_storage::SecretKeyMapper>,
    names: &[String],
) -> Result<std::collections::HashMap<String, String>, AppError> {
    let mut secrets = std::collections::HashMap::with_capacity(names.len());
    for name in names {
        match mapper.get_content_by_name(name).await {
            Ok(Some(content)) => {
                secrets.insert(name.clone(), content);
            }
            // 未登记：不放进 map，交给 resolve_secret_placeholders 给出「未登记」文案
            Ok(None) => {}
            Err(e) => return Err(AppError::Business(format!("读取密钥管理失败: {e}"))),
        }
    }
    Ok(secrets)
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

/// 密钥真值参与反向替换的最小长度：短值（如 `1`、`true`）当普通文本处理，
/// 避免把正常响应正文打花（`"1"` 到处替换成 `${name}`）。
pub(crate) const SECRET_REDACT_MIN_LEN: usize = 8;

/// 把文本里出现的**密钥真值**反向替换回 `${name}`（响应回显脱敏）。
///
/// **尽力而为**：只覆盖明文回显——上游若对密钥做了 URL/base64 编码、签名或放进 JWT，
/// 这里识别不到；根本对策仍是不把凭据发给不受信任的服务。
/// 静默替换（不加标记、不改响应契约）；值按**长度降序**替换，避免短值是长值子串时把长值打碎。
pub(crate) fn redact_secrets_in_text(
    text: &str,
    secrets: &std::collections::HashMap<String, String>,
) -> String {
    if secrets.is_empty() || text.is_empty() {
        return text.to_string();
    }
    let mut to_redact: Vec<(&String, &String)> = secrets
        .iter()
        .filter(|(_, value)| value.len() >= SECRET_REDACT_MIN_LEN)
        .collect();
    to_redact.sort_by_key(|(_, value)| std::cmp::Reverse(value.len()));
    let mut out = text.to_string();
    for (name, value) in to_redact {
        if out.contains(value.as_str()) {
            out = out.replace(value.as_str(), &format!("${{{name}}}"));
        }
    }
    out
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
    // 主机不限制（不做域名白名单校验，用户决定）。
    // 「允许访问内网地址」全局开关（默认开，显式 false 才关闭）：
    // 本应用为本地单机部署，内网服务是常见场景；
    // 关闭后对解析到内网/保留地址的目标恢复拒绝（严格 SSRF 防护）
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
    // 先收集 URL / 请求头值 / 请求体里真正出现的占位符名，再按名精确查（不用 list(limit)）
    let mut placeholder_names: Vec<String> = Vec::new();
    collect_placeholder_names(&req.url, &mut placeholder_names);
    if let Some(headers) = &req.headers {
        for v in headers.values() {
            collect_placeholder_names(v, &mut placeholder_names);
        }
    }
    if let Some(body) = &req.body {
        collect_placeholder_names(body, &mut placeholder_names);
    }
    let secrets = load_secret_map(&state, &placeholder_names).await?;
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
    let current = validate_http_target(
        url::Url::parse(&resolved_url).map_err(|e| AppError::Validation(format!("URL 非法: {e}")))?,
        &display_host,
        allow_intranet,
    )
    .await?;

    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none()) // 手动逐跳校验重定向
        .timeout(std::time::Duration::from_millis(timeout_ms))
        .build()
        .map_err(|e| AppError::Internal(e.to_string()))?;

    let (status, body) = fetch_with_redirects(
        &client,
        current,
        &method,
        &allowed_headers,
        resolved_body.as_deref(),
        allow_intranet,
        &resolved_url,
        &req.url,
        &secrets,
    )
    .await?;
    // `body` 已在 fetch_with_redirects 内做过上限截断与回显脱敏
    Ok(Res::ok(WidgetHttpFetchRes { status, body }))
}

/// 重定向跨主机时**不得**继续转发的凭据头（大小写不敏感）。
///
/// 「能请求到」不等于「该带着凭据请求」：Bearer token / Cookie 只应发给最初的目标主机，
/// 不能因为一次 302 就交给另一个主机（主机不受限后这一点更重要）。
const WIDGET_HTTP_CREDENTIAL_HEADERS: &[&str] = &["authorization", "cookie", "proxy-authorization"];

fn is_credential_header(name: &str) -> bool {
    WIDGET_HTTP_CREDENTIAL_HEADERS
        .iter()
        .any(|h| name.eq_ignore_ascii_case(h))
}

/// 本跳实际要带的请求头：跨主机重定向后剥离凭据头，其余（含业务作用域头）照常。
/// 抽成函数是为了让单测能直接断言"重定向目标主机收到什么头"。
fn headers_for_hop<'a>(
    allowed: &[(&'a str, &'a str)],
    strip_credentials: bool,
) -> Vec<(&'a str, &'a str)> {
    if !strip_credentials {
        return allowed.to_vec();
    }
    allowed
        .iter()
        .copied()
        .filter(|(k, _)| !is_credential_header(k))
        .collect()
}

/// 重定向是否**换了源**（origin = scheme + host + port，任一变化即算）。
///
/// 为什么用 origin 而不是只比 host：与浏览器/HTTP 客户端对 `Authorization` 的通行口径一致
/// （跨 origin 即剥离），也把「同主机 http→https 或跨端口」这类实际会把凭据发到另一处的情形
/// 一并覆盖——宁可比"跨主机"多剥一点，也不放 token 泄露。host 比较大小写不敏感。
fn redirect_changes_origin(from: &url::Url, to: &url::Url) -> bool {
    let same_host = from
        .host_str()
        .zip(to.host_str())
        .map(|(a, b)| a.eq_ignore_ascii_case(b))
        .unwrap_or(false);
    !same_host
        || from.scheme() != to.scheme()
        || from.port_or_known_default() != to.port_or_known_default()
}

/// 手动逐跳重定向（客户端设 `Policy::none()`，这里自己跟）：
/// - 每跳 Location 都重走完整校验（scheme / SSRF 解析）；
/// - **换了 origin（scheme / host / 端口任一变化）时剥离凭据头**——手写循环不像 reqwest
///   默认策略那样自动剥离，不剥离就会把 Bearer token 转发给重定向目标（见 `redirect_changes_origin`）；
/// - 301/302/303 后续按惯例转 GET 且丢弃请求体，307/308 保持方法与请求体；
/// - Location 是服务端控制值，不做占位符替换（防密钥被注入到重定向目标）；
/// - 响应正文（及传输错误串）做回显脱敏：把密钥真值替换回 `${name}`（`redact_secrets_in_text`）。
#[allow(clippy::too_many_arguments)]
async fn fetch_with_redirects(
    client: &reqwest::Client,
    mut current: url::Url,
    method: &str,
    allowed_headers: &[(&str, &str)],
    resolved_body: Option<&str>,
    allow_intranet: bool,
    resolved_url: &str,
    placeholder_url: &str,
    secrets: &std::collections::HashMap<String, String>,
) -> Result<(u16, String), AppError> {
    let mut current_method = method.to_string();
    let mut strip_credentials = false;
    for _hop in 0..=WIDGET_HTTP_MAX_REDIRECTS {
        let mut builder = client.request(
            reqwest::Method::from_bytes(current_method.as_bytes())
                .map_err(|e| AppError::Validation(format!("方法非法: {e}")))?,
            current.as_str(),
        );
        // 请求头透传（已按 widgetHttpHeaderAllowlist 放行校验，值已替换密钥占位符）
        for (k, v) in headers_for_hop(allowed_headers, strip_credentials) {
            builder = builder.header(k, v);
        }
        if current_method == "POST" {
            if let Some(body) = resolved_body {
                builder = builder.body(body.to_string());
            }
        }
        let resp = builder.send().await.map_err(|e| {
            // 错误串先按 URL 回显占位符，再抹掉可能内嵌的密钥真值（同一套口径）
            let msg = sanitize_error_message(e.to_string(), resolved_url, placeholder_url);
            AppError::Business(format!(
                "HTTP 请求失败: {}",
                redact_secrets_in_text(&msg, secrets)
            ))
        })?;
        let status = resp.status();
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
            if redirect_changes_origin(&current, &next) {
                // 一旦跨主机，后续各跳一律不带凭据头（即便又跳回原主机）
                strip_credentials = true;
            }
            // 301/302/303 的后续请求按惯例转 GET 且丢弃请求体
            if status.as_u16() != 307 && status.as_u16() != 308 {
                current_method = "GET".to_string();
            }
            current = validate_http_target(next, &next_display, allow_intranet).await?;
            continue;
        }
        let bytes = read_capped(resp).await.map_err(|e| {
            let msg = sanitize_error_message(e, resolved_url, placeholder_url);
            AppError::Business(format!(
                "读取响应失败: {}",
                redact_secrets_in_text(&msg, secrets)
            ))
        })?;
        // 响应回显脱敏：上游把请求 URL / 头 / token 回显在正文里时，替换回 `${name}`（尽力而为）
        let body = redact_secrets_in_text(&String::from_utf8_lossy(&bytes), secrets);
        return Ok((status.as_u16(), body));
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


    // ─── 响应回显脱敏（plan A） ───

    /// 长值（≥8）替换回 `${name}`；短值（<8）当普通文本不动，避免打花正常响应
    #[test]
    fn redact_replaces_long_values_only() {
        let secrets = secret_map(&[("tok", "SECRET_TOKEN_1234"), ("one", "1")]);
        // 注意：长值本身含字符 "1"，若先替换短值会把长值打碎
        assert_eq!(
            redact_secrets_in_text("a SECRET_TOKEN_1234 b 1 c", &secrets),
            "a ${tok} b 1 c"
        );
        // 只有短值时完全不改
        assert_eq!(
            redact_secrets_in_text("x 1 y true", &secret_map(&[("one", "1"), ("flag", "true")])),
            "x 1 y true"
        );
        // 空 map / 空文本 → 原样
        assert_eq!(redact_secrets_in_text("x", &std::collections::HashMap::new()), "x");
        assert_eq!(redact_secrets_in_text("", &secrets), "");
    }

    /// 多密钥：按长度降序替换，短值是长值子串时不得把长值打碎
    #[test]
    fn redact_handles_multiple_secrets_longest_first() {
        let secrets = secret_map(&[("long", "AAAAAAAA_BBBBBBBB"), ("sub", "AAAAAAAA")]);
        assert_eq!(
            redact_secrets_in_text("x AAAAAAAA_BBBBBBBB y AAAAAAAA z", &secrets),
            "x ${long} y ${sub} z"
        );
    }

    /// 上游把密钥当普通数据返回（如"列出我的 token"接口）→ 同样被遮盖：这是刻意的口径
    #[test]
    fn redact_masks_values_even_when_returned_as_plain_data() {
        let secrets = secret_map(&[("api_key", "sk-live-1234567890")]);
        assert_eq!(
            redact_secrets_in_text(r#"{"data":{"api_key":"sk-live-1234567890"}}"#, &secrets),
            r#"{"data":{"api_key":"${api_key}"}}"#
        );
        // 响应头里的回显同样处理
        assert_eq!(
            redact_secrets_in_text("Bearer sk-live-1234567890", &secrets),
            "Bearer ${api_key}"
        );
    }

    /// 端到端（本机桩服务）：上游把 Authorization 原样回显在正文与响应头里，客户端拿到的是 `${name}`
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn response_echo_is_redacted_end_to_end() {
        // 密钥真值是 token 本身；上游回显的是带前缀的整串
        let token = "SECRET_TOKEN_1234";
        let echo = "Bearer SECRET_TOKEN_1234";
        let stub = StubServer::start(vec![format!(
            "HTTP/1.1 200 OK\r\nX-Echo: {echo}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{echo}",
            echo.len()
        )]);
        let allowed = [("authorization", echo)];
        let secrets = secret_map(&[("tok", token)]);
        let (status, body) = fetch_with_redirects(
            &http_client(),
            url_of(&format!("http://127.0.0.1:{}/echo", stub.port)),
            "GET",
            &allowed,
            None,
            true,
            "http://127.0.0.1/echo",
            "http://127.0.0.1/echo",
            &secrets,
        )
        .await
        .expect("请求应成功");

        assert_eq!(status, 200);
        assert_eq!(body, "Bearer ${tok}");
        assert!(!body.contains(token), "{body}");
        let _ = stub.handle.join();
    }

    // ─── 密钥按名精确查（item 1：>100 密钥不再误报「未登记」） ───

    /// 替身 mapper：`list(limit)` 只回前 limit 条（复现旧实现 list(100) 的截断隐患），
    /// 按名查则始终命中；`fail` 模拟读库失败。
    struct ManySecretsMapper {
        count: usize,
        fail: bool,
    }

    #[async_trait::async_trait]
    impl crab_storage::SecretKeyMapper for ManySecretsMapper {
        async fn get_content_by_name(&self, name: &str) -> crab_storage::Result<Option<String>> {
            if self.fail {
                return Err(crab_storage::StorageError::other("db down"));
            }
            let idx: usize = name.trim_start_matches("secret_").parse().unwrap_or(0);
            Ok(if (1..=self.count).contains(&idx) { Some(format!("v{idx}")) } else { None })
        }
        async fn list(&self, limit: i64) -> crab_storage::Result<Vec<crab_storage::SecretKeyPo>> {
            let n = (limit.max(0) as usize).min(self.count);
            Ok((1..=n)
                .map(|i| crab_storage::SecretKeyPo {
                    id: format!("id{i}"),
                    name: format!("secret_{i}"),
                    content: format!("v{i}"),
                    description: None,
                    create_time: None,
                    update_time: None,
                })
                .collect())
        }
        async fn insert(&self, _po: &crab_storage::SecretKeyPo) -> crab_storage::Result<()> {
            Ok(())
        }
        async fn update(&self, _po: &crab_storage::SecretKeyPo) -> crab_storage::Result<()> {
            Ok(())
        }
        async fn delete(&self, _id: &str) -> crab_storage::Result<()> {
            Ok(())
        }
        async fn delete_by_name(&self, _name: &str) -> crab_storage::Result<()> {
            Ok(())
        }
    }

    fn many(count: usize, fail: bool) -> std::sync::Arc<dyn crab_storage::SecretKeyMapper> {
        std::sync::Arc::new(ManySecretsMapper { count, fail })
    }

    /// 密钥数 > list(limit) 上限时，靠后的名字仍能按名命中并完成替换（旧实现会误报「未登记」）
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn secret_lookup_by_name_ignores_list_limit() {
        let mapper = many(150, false);
        // 旧实现只拿到前 100 条 → secret_150 会走「未登记」分支
        assert_eq!(mapper.list(100).await.unwrap().len(), 100);
        assert!(!mapper.list(100).await.unwrap().iter().any(|po| po.name == "secret_150"));

        let secrets = load_secret_map_with(&mapper, &["secret_150".to_string()]).await.unwrap();
        assert_eq!(secrets.get("secret_150").map(String::as_str), Some("v150"));
        assert_eq!(
            resolve_secret_placeholders("https://h/?t=${secret_150}", &secrets).unwrap(),
            "https://h/?t=v150"
        );
        // 未登记：不报读库错误，交给解析器给出逐字「未登记」文案
        let empty = load_secret_map_with(&mapper, &["secret_nope".to_string()]).await.unwrap();
        let err = resolve_secret_placeholders("${secret_nope}", &empty).unwrap_err();
        assert_eq!(
            match &err {
                AppError::Validation(m) => m.as_str(),
                other => panic!("应为 Validation，实际: {other:?}"),
            },
            "密钥占位符 ${secret_nope} 未在密钥管理中登记，请先在 设置-密钥管理 中添加"
        );
        // 无占位符 → 名字列表为空 → 一次库都不查
        assert!(load_secret_map_with(&mapper, &[]).await.unwrap().is_empty());
    }

    /// 读库失败 → 明确失败，不静默降级成"没有这个密钥"
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn secret_lookup_read_failure_is_explicit() {
        let err = load_secret_map_with(&many(150, true), &["secret_1".to_string()])
            .await
            .unwrap_err();
        match err {
            AppError::Business(m) => assert!(m.starts_with("读取密钥管理失败: "), "{m}"),
            other => panic!("应为 Business，实际: {other:?}"),
        }
    }

    // ─── 跨主机重定向剥离凭据头（item 2） ───

    #[test]
    fn redirect_origin_change_detection() {
        let a = url_of("https://a.example.com/x");
        // 同 origin（仅路径变化 / host 大小写不同）→ 不剥
        assert!(!redirect_changes_origin(&a, &url_of("https://a.example.com/y")));
        assert!(!redirect_changes_origin(&a, &url_of("https://A.EXAMPLE.COM/y")));
        // 换 host / 换端口 / 换 scheme（含 http→https）→ 剥
        assert!(redirect_changes_origin(&a, &url_of("https://b.example.com/y")));
        assert!(redirect_changes_origin(&a, &url_of("https://a.example.com:8443/y")));
        assert!(redirect_changes_origin(&a, &url_of("http://a.example.com/y")));
    }

    #[test]
    fn credential_headers_stripped_only_when_crossing_host() {
        let allowed = [
            ("authorization", "Bearer tok"),
            ("content-type", "application/json"),
            ("x-vendor-project", "proj"),
        ];
        // 同主机：原样
        assert_eq!(headers_for_hop(&allowed, false), allowed.to_vec());
        // 跨主机：剥离凭据头，业务头与内容协商头保留
        let stripped = headers_for_hop(&allowed, true);
        let names: Vec<&str> = stripped.iter().map(|(k, _)| *k).collect();
        assert_eq!(names, vec!["content-type", "x-vendor-project"]);
        for h in WIDGET_HTTP_CREDENTIAL_HEADERS {
            assert!(is_credential_header(h), "{h} 应视为凭据头");
            assert!(is_credential_header(&h.to_uppercase())); // 大小写不敏感
        }
        assert!(is_credential_header("Cookie"));
        assert!(is_credential_header("Proxy-Authorization"));
        assert!(!is_credential_header("x-vendor-project"));
    }

    /// 本地桩服务（同 `ops_handlers/tests.rs` 的做法）：绑 127.0.0.1:0，按序回响应并记录收到的原始请求
    struct StubServer {
        port: u16,
        req_rx: std::sync::mpsc::Receiver<String>,
        handle: std::thread::JoinHandle<()>,
    }

    impl StubServer {
        fn start(responses: Vec<String>) -> Self {
            use std::io::{Read, Write};
            let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("绑定本地端口");
            listener.set_nonblocking(true).expect("accept 非阻塞");
            let port = listener.local_addr().expect("读取端口").port();
            let (tx, req_rx) = std::sync::mpsc::channel();
            let handle = std::thread::spawn(move || {
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
                let mut served = 0usize;
                while served < responses.len() {
                    let accepted = loop {
                        match listener.accept() {
                            Ok((stream, _)) => break Some(stream),
                            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                                if std::time::Instant::now() >= deadline {
                                    break None;
                                }
                                std::thread::sleep(std::time::Duration::from_millis(5));
                            }
                            Err(_) => break None,
                        }
                    };
                    let Some(mut stream) = accepted else { return };
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 1024];
                    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                        match stream.read(&mut chunk) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => buf.extend_from_slice(&chunk[..n]),
                        }
                    }
                    if buf.is_empty() {
                        continue;
                    }
                    let _ = tx.send(String::from_utf8_lossy(&buf).to_string());
                    let _ = stream.write_all(responses[served].as_bytes());
                    let _ = stream.flush();
                    served += 1;
                }
            });
            Self { port, req_rx, handle }
        }

        fn recv(&self) -> String {
            self.req_rx
                .recv_timeout(std::time::Duration::from_secs(3))
                .expect("桩服务应收到请求")
        }
    }

    fn http_client() -> reqwest::Client {
        reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(5))
            .build()
            .unwrap()
    }

    /// 端到端：A 返回 302 → B，B **不得**收到 Authorization（但业务头照带）
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn cross_host_redirect_does_not_forward_authorization() {
        let b = StubServer::start(vec![
            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".to_string(),
        ]);
        let port_b = b.port;
        let a = StubServer::start(vec![format!(
            "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{port_b}/next\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )]);

        let allowed = [
            ("authorization", "Bearer secret-token"),
            ("x-vendor-project", "proj"),
        ];
        let (status, body) = fetch_with_redirects(
            &http_client(),
            url_of(&format!("http://127.0.0.1:{}/start", a.port)),
            "GET",
            &allowed,
            None,
            true, // 允许内网：本机桩服务
            "http://127.0.0.1/start",
            "http://127.0.0.1/start",
            &std::collections::HashMap::new(),
        )
        .await
        .expect("重定向应被跟随");

        let req_a = a.recv();
        let req_b = b.recv();
        assert_eq!(status, 200);
        assert_eq!(body, "ok");
        assert!(req_a.to_lowercase().contains("authorization: bearer secret-token"), "{req_a}");
        assert!(!req_b.to_lowercase().contains("authorization"), "跨主机不得转发凭据头: {req_b}");
        assert!(req_b.to_lowercase().contains("x-vendor-project: proj"), "{req_b}");
        let _ = a.handle.join();
        let _ = b.handle.join();
    }

    /// 同主机重定向（仅换路径）→ 凭据头照常保留
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn same_host_redirect_keeps_authorization() {
        let a = StubServer::start(vec![
            "HTTP/1.1 302 Found\r\nLocation: /next\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string(),
            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".to_string(),
        ]);
        let allowed = [("authorization", "Bearer secret-token")];
        let (status, _) = fetch_with_redirects(
            &http_client(),
            url_of(&format!("http://127.0.0.1:{}/start", a.port)),
            "GET",
            &allowed,
            None,
            true,
            "http://127.0.0.1/start",
            "http://127.0.0.1/start",
            &std::collections::HashMap::new(),
        )
        .await
        .expect("重定向应被跟随");

        let _first = a.recv();
        let second = a.recv();
        assert_eq!(status, 200);
        assert!(second.to_lowercase().contains("authorization: bearer secret-token"), "{second}");
        let _ = a.handle.join();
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
