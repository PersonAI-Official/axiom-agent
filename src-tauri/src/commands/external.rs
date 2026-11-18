//! 打开外部链接（系统默认浏览器）
//!
//! 为什么不直接用 `@tauri-apps/plugin-opener`：该插件的 `open_url` 是 async 命令，
//! 会在异步工作线程上调用 `ShellExecuteExW`（未设置 `SEE_MASK_NOASYNC`）。Windows
//! 文档要求这种调用所在线程持续泵消息，否则会出现「返回成功但浏览器根本没有拉起」，
//! 表现为点击登录后页面停在「等待浏览器授权」而浏览器毫无反应。
//!
//! 本模块先用 `ShellExecuteExW`（`SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI`）取 Shell
//! 的真实返回值与 `SE_ERR_*` 错误码，失败时再交给独立系统进程（其主线程自带消息循环）
//! 兜底。调用方据此把「浏览器到底有没有打开」如实反映到界面。

use crate::error::{AppError, Res};

/// 打开结果。
///
/// - `Verified`：Shell 明确返回成功（浏览器已被拉起）；
/// - `Unverified`：Shell 调用失败，仅回退进程启动成功，无法确认浏览器窗口真的弹出。
///
/// 登录流程只有 `Verified` 才算「浏览器已打开」，其余情况由前端引导用户复制链接手动
/// 打开 —— 否则安全软件静默拦截时会一直停在「等待浏览器授权」而用户无事可做。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OpenOutcome {
    Verified,
    Unverified,
}

/// 用系统默认浏览器打开 http/https 链接（Tauri 命令）。
#[tauri::command(rename_all = "camelCase")]
pub async fn open_external_url(url: String) -> Result<Res<bool>, AppError> {
    let url = url.trim().to_string();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(AppError::Validation("仅支持打开 http/https 链接".into()));
    }
    open_url_in_default_browser(&url)?;
    Ok(Res::ok(true))
}

// ─── Windows ──────────────────────────────────────────────

/// 打开链接并返回打开结果（Windows）。
///
/// 1. `ShellExecuteExW`：同步执行（`SEE_MASK_NOASYNC`），失败可拿到 Shell 错误码；
/// 2. 失败回退到独立系统进程（`rundll32` / `explorer.exe`），不依赖调用线程消息泵；
/// 3. 两条路径都不可用才返回错误。
#[cfg(target_os = "windows")]
pub(crate) fn open_url_in_default_browser(url: &str) -> Result<OpenOutcome, AppError> {
    match shell_execute_ex_w(url) {
        Ok(()) => {
            tracing::info!("[open] ShellExecuteExW 已拉起默认浏览器: {url}");
            Ok(OpenOutcome::Verified)
        }
        Err(error) => {
            tracing::warn!("[open] ShellExecuteExW 打开外部链接失败: {error}; 尝试独立进程回退");
            match spawn_shell_helper(url) {
                Ok(program) => {
                    tracing::warn!(
                        "[open] 已通过回退进程 {program} 触发打开，但无法确认浏览器窗口（链接: {url}）"
                    );
                    Ok(OpenOutcome::Unverified)
                }
                Err(last_error) => Err(AppError::Io(std::io::Error::new(
                    std::io::ErrorKind::Other,
                    format!("打开系统浏览器失败（{error}；回退进程也失败：{last_error}）"),
                ))),
            }
        }
    }
}

/// 调用 `ShellExecuteExW` 打开链接，返回 Shell 的真实结果。
///
/// `SEE_MASK_NOASYNC`：同步等待 Shell 激活完成，调用线程不需要额外泵消息；
/// `SEE_MASK_FLAG_NO_UI`：禁止 Shell 弹「选择打开方式」之类系统对话框，
/// 由调用方用登录链接兜底，避免应用里冒出无关的系统 UI。
#[cfg(target_os = "windows")]
fn shell_execute_ex_w(url: &str) -> Result<(), String> {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::UI::Shell::{
        ShellExecuteExW, SHELLEXECUTEINFOW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC,
        SEE_MASK_NOCLOSEPROCESS,
    };
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let verb = HSTRING::from("open");
    let file = HSTRING::from(url);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC | SEE_MASK_NOCLOSEPROCESS,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };

    // SAFETY: info 已完整初始化（cbSize 必填）；verb/file 两个 HSTRING 在调用期间存活，
    // lpVerb/lpFile 指向它们的缓冲区。
    let result = unsafe { ShellExecuteExW(&mut info) };

    // SEE_MASK_NOCLOSEPROCESS 成功时返回进程句柄，必须关闭，否则句柄泄漏。
    if !info.hProcess.is_invalid() {
        unsafe {
            let _ = CloseHandle(info.hProcess);
        }
    }

    result.map_err(|error| {
        // Shell 失败时 hInstApp 携带 SE_ERR_* 码（<= 32），比 HRESULT 更能定位问题。
        let shell_code = info.hInstApp.0 as usize;
        format!(
            "{error}（Shell 错误码 {shell_code}：{}）",
            describe_shell_error(shell_code)
        )
    })
}

/// 把 Shell 的 `SE_ERR_*` 错误码翻译成可读原因（日志与错误提示用）。
#[cfg(target_os = "windows")]
fn describe_shell_error(code: usize) -> &'static str {
    match code {
        0 => "Shell 未执行（内存不足或调用被拒绝）",
        2 => "找不到关联程序（文件不存在）",
        3 => "找不到关联程序所在路径",
        5 => "访问被拒绝（常见于安全软件拦截）",
        26 => "文件共享冲突",
        27 => "URL 协议关联不完整（关联信息损坏）",
        28 => "DDE 超时",
        29 => "DDE 失败",
        30 => "DDE 忙",
        31 => "系统没有为 http/https 关联默认浏览器（关联被修改）",
        32 => "无法加载关联程序的动态库",
        _ => "未知 Shell 错误",
    }
}

/// 由独立系统进程完成 Shell 激活（按可用性依次回退）。
///
/// 子进程的主线程自带消息泵，可规避「调用线程不泵消息导致浏览器不弹出」；
/// 直接传参给目标进程（不经过 cmd 解析），避免 URL 里的 `&` / `%` 被解释。
#[cfg(target_os = "windows")]
fn spawn_shell_helper(url: &str) -> Result<&'static str, String> {
    use std::os::windows::process::CommandExt;
    /// 不弹黑框
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let candidates: [(&'static str, Vec<String>); 2] = [
        (
            "rundll32.exe",
            vec!["url.dll,FileProtocolHandler".to_string(), url.to_string()],
        ),
        ("explorer.exe", vec![url.to_string()]),
    ];

    let mut last_error = String::new();
    for (program, args) in candidates {
        match std::process::Command::new(program)
            .args(&args)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
        {
            Ok(_) => return Ok(program),
            Err(error) => {
                last_error = format!("{program}: {error}");
                tracing::warn!("[open] 通过 {program} 打开外部链接失败: {error}");
            }
        }
    }
    Err(last_error)
}

// ─── 非 Windows ───────────────────────────────────────────

/// 打开链接（非 Windows）：系统命令成功启动即视为已打开。
#[cfg(not(target_os = "windows"))]
pub(crate) fn open_url_in_default_browser(url: &str) -> Result<OpenOutcome, AppError> {
    #[cfg(target_os = "macos")]
    let program = "open";
    #[cfg(not(target_os = "macos"))]
    let program = "xdg-open";

    std::process::Command::new(program)
        .arg(url)
        .spawn()
        .map(|_| OpenOutcome::Verified)
        .map_err(|error| {
            AppError::Io(std::io::Error::new(
                std::io::ErrorKind::Other,
                format!("打开系统浏览器失败（{program}: {error}）"),
            ))
        })
}
