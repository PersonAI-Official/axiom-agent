//! 打开外部链接（系统默认浏览器）

use crate::error::{AppError, Res};

/// 用系统默认浏览器打开 http/https 链接
///
/// 为什么不让前端直接用 `@tauri-apps/plugin-opener`：
/// 该插件的 `open_url` 是 async 命令，会在异步工作线程上调用
/// `ShellExecuteExW`（未设置 `SEE_MASK_NOASYNC`）。Windows 文档要求这种调用
/// 所在线程持续泵消息，否则会出现「返回成功但浏览器根本没有拉起」，
/// 表现为点击登录后页面停在「等待浏览器授权」而浏览器毫无反应。
/// 这里改为拉起一个独立的系统进程完成 Shell 激活，由该进程的主线程
/// 处理消息，规避上述问题。
#[tauri::command(rename_all = "camelCase")]
pub async fn open_external_url(url: String) -> Result<Res<bool>, AppError> {
    let url = url.trim().to_string();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(AppError::Validation("仅支持打开 http/https 链接".into()));
    }
    open_url_in_default_browser(&url)?;
    Ok(Res::ok(true))
}

/// 拉起系统进程打开链接（按可用性依次回退）
///
/// 供登录流程等后端命令复用（不经过前端插件/ACL，也不依赖调用线程的消息泵）。
#[cfg(target_os = "windows")]
pub(crate) fn open_url_in_default_browser(url: &str) -> Result<(), AppError> {
    use std::os::windows::process::CommandExt;
    /// 不弹黑框
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    // 直接传参给目标进程（不经过 cmd 解析，避免 URL 里的 & / % 被解释）
    let candidates: [(&str, Vec<String>); 2] = [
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
            Ok(_) => {
                tracing::info!("[open] 已通过 {} 打开外部链接: {}", program, url);
                return Ok(());
            }
            Err(error) => {
                last_error = format!("{}: {}", program, error);
                tracing::warn!("[open] 通过 {} 打开外部链接失败: {}", program, error);
            }
        }
    }

    Err(AppError::Io(std::io::Error::new(
        std::io::ErrorKind::Other,
        format!("打开系统浏览器失败（{}）", last_error),
    )))
}

/// 非 Windows 平台回退到系统命令
#[cfg(not(target_os = "windows"))]
pub(crate) fn open_url_in_default_browser(url: &str) -> Result<(), AppError> {
    #[cfg(target_os = "macos")]
    let program = "open";
    #[cfg(not(target_os = "macos"))]
    let program = "xdg-open";

    std::process::Command::new(program)
        .arg(url)
        .spawn()
        .map(|_| ())
        .map_err(|error| {
            AppError::Io(std::io::Error::new(
                std::io::ErrorKind::Other,
                format!("打开系统浏览器失败（{}: {}）", program, error),
            ))
        })
}
