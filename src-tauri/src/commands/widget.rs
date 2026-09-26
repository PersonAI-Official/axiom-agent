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

    // 默认位置：主屏右下角留边放置；有持久化几何则恢复
    let (mut x, mut y) = (100.0_f64, 100.0_f64);
    let (mut w, mut h) = (WIDGET_WINDOW_DEFAULT_W, WIDGET_WINDOW_DEFAULT_H);
    if let Ok(Some(monitor)) = app.primary_monitor() {
        let size = monitor.size();
        x = (size.width as f64 - WIDGET_WINDOW_DEFAULT_W - 40.0).max(0.0);
        y = (size.height as f64 - WIDGET_WINDOW_DEFAULT_H - 60.0).max(0.0);
    }
    if let (Some(gx), Some(gy), Some(gw), Some(gh)) = (po.win_x, po.win_y, po.win_w, po.win_h) {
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

// ==================== 桌面快捷方式（三期 b） ====================

/// 从启动参数解析看板 id：支持 `--board <id>` 与 `--board=<id>`
pub fn board_id_from_args(args: &[String]) -> Option<String> {
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if let Some(rest) = a.strip_prefix("--board=") {
            let id = rest.trim();
            if !id.is_empty() {
                return Some(id.to_string());
            }
            continue;
        }
        if a == "--board" {
            if let Some(id) = it.next() {
                let id = id.trim();
                if !id.is_empty() {
                    return Some(id.to_string());
                }
            }
        }
    }
    None
}

/// 打开指定看板的展示窗口（快捷方式 / 启动参数共用）；看板不存在时仅记录日志
pub async fn open_board_window_by_id(
    app: &AppHandle,
    mapper: &std::sync::Arc<dyn crab_storage::OpsWidgetMapper>,
    id: &str,
) {
    match mapper.get_by_id(id).await {
        Ok(Some(po)) => match open_widget_window(app, &po) {
            Ok(created) => tracing::info!(
                "[widget] 已打开看板窗口 {} ({}) created={created}",
                po.name,
                po.id
            ),
            Err(e) => tracing::warn!("[widget] 打开看板窗口失败 {}: {}", id, e),
        },
        Ok(None) => tracing::warn!("[widget] 快捷方式指向的看板不存在: {}", id),
        Err(e) => tracing::warn!("[widget] 查询看板失败 {}: {}", id, e),
    }
}

/// 过滤文件名非法字符（快捷方式文件名用）
fn sanitize_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { ' ' } else { c })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "看板".to_string()
    } else {
        trimmed.to_string()
    }
}

/// 把看板固定为桌面快捷方式：双击直接打开应用并展示该看板（只读）
///
/// Windows 生成 .lnk（经 PowerShell WScript.Shell，无额外依赖）；
/// macOS 生成 .command 脚本；Linux 生成 .desktop 文件。
#[tauri::command(rename_all = "camelCase")]
pub async fn widget_create_desktop_shortcut(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<String>, AppError> {
    let po = state
        .ops_widget_mapper
        .get_by_id(&id)
        .await?
        .ok_or_else(|| AppError::NotFound("看板不存在".into()))?;

    let exe = std::env::current_exe().map_err(|e| AppError::Internal(e.to_string()))?;
    let name = sanitize_file_name(&po.name);
    let exe_str = exe.to_string_lossy().to_string();
    let exe_dir = exe
        .parent()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();

    #[cfg(target_os = "windows")]
    let result: Result<String, AppError> = async {
        // 生成 + 回读自校验：Save 后重读 TargetPath，为空说明快捷方式未写成功（exit 2）
        let script = format!(
            "[Console]::OutputEncoding = [Text.Encoding]::UTF8; \
             $ws = New-Object -ComObject WScript.Shell; \
             $desktop = [Environment]::GetFolderPath('Desktop'); \
             $lnk = Join-Path $desktop '{}.lnk'; \
             if (Test-Path -LiteralPath $lnk) {{ Remove-Item -LiteralPath $lnk -Force }}; \
             $s = $ws.CreateShortcut($lnk); \
             $s.TargetPath = '{}'; \
             $s.Arguments = '--board {}'; \
             $s.IconLocation = '{},0'; \
             $s.WorkingDirectory = '{}'; \
             $s.Save(); \
             $chk = $ws.CreateShortcut($lnk); \
             if ([string]::IsNullOrEmpty($chk.TargetPath)) {{ exit 2 }}; \
             Write-Output $lnk",
            name,
            exe_str.replace('\'', "''"),
            po.id,
            exe_str.replace('\'', "''"),
            exe_dir.replace('\'', "''"),
        );
        // 经 -EncodedCommand（UTF-16LE Base64）传脚本：不受命令行引号转义与控制台代码页影响，
        // 中文名/特殊字符不会破坏脚本结构（此前 -Command 直传曾产出属性为空的坏 .lnk）
        use base64::Engine as _;
        let utf16le: Vec<u8> = script
            .encode_utf16()
            .flat_map(|u| u.to_le_bytes())
            .collect();
        let encoded = base64::engine::general_purpose::STANDARD.encode(utf16le);
        let output = tokio::process::Command::new("powershell")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-EncodedCommand", &encoded])
            .output()
            .await
            .map_err(|e| AppError::Internal(format!("启动 PowerShell 失败: {e}")))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            tracing::warn!(
                "[widget] 创建桌面快捷方式失败 name={} code={:?} stderr={stderr}",
                name,
                output.status.code()
            );
            let detail = if output.status.code() == Some(2) {
                "快捷方式写入后校验为空".to_string()
            } else {
                stderr
            };
            return Err(AppError::Internal(format!("创建桌面快捷方式失败: {detail}")));
        }
        let lnk_path = String::from_utf8_lossy(&output.stdout).trim().to_string();
        tracing::info!("[widget] 已创建桌面快捷方式 {lnk_path} (board={})", po.id);
        Ok(format!("已在桌面创建快捷方式「{name}」"))
    }
    .await;

    #[cfg(target_os = "macos")]
    let result: Result<String, AppError> = (|| {
        let home = std::env::var("HOME").unwrap_or_default();
        let path = format!("{home}/Desktop/{name}.command");
        let content = format!(
            "#!/bin/sh\nopen -na '{}' --args --board {}\n",
            exe_str.replace('\'', "'\\''"),
            po.id
        );
        std::fs::write(&path, content).map_err(|e| AppError::Internal(e.to_string()))?;
        let _ = std::process::Command::new("chmod").args(["+x", &path]).status();
        Ok(format!("已在桌面创建快捷方式「{name}」"))
    })();

    #[cfg(all(unix, not(target_os = "macos")))]
    let result: Result<String, AppError> = (|| {
        let home = std::env::var("HOME").unwrap_or_default();
        let path = format!("{home}/Desktop/{}.desktop", sanitize_file_name(&po.id));
        let content = format!(
            "[Desktop Entry]\nType=Application\nName={name}\nExec={exe_str} --board {}\nIcon={exe_str}\nTerminal=false\n",
            po.id
        );
        std::fs::write(&path, content).map_err(|e| AppError::Internal(e.to_string()))?;
        Ok(format!("已在桌面创建快捷方式「{name}」"))
    })();

    result.map(|msg| Res::ok(msg))
}
