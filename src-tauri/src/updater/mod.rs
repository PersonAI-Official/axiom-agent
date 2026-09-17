//! 应用更新模块 — 检查新版本 + 后台静默下载
//!
//! 基于 crab-serverapi `version` 模块：
//! `GET /api/v1/versions/latest?product_code=axiom-agent` 查询最新版本及各平台安装包，
//! `GET /api/v1/versions/{versionId}/download?os_type=...` 获取签名下载地址（自动计数 +1）。
//! 签名下载地址为临时地址，下载时实时获取，不缓存复用。

use std::cmp::Ordering;
use std::sync::Arc;

use crab_serverapi::version::{os_type, VersionClient};
use crab_serverapi::{AuthorizedClientContext, ServerApiError};
use futures_util::StreamExt;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, Runtime};
use tokio::io::AsyncWriteExt;
use tokio::sync::Mutex;

use crate::config::AppState;
use crate::error::AppError;

/// 更新状态变更事件名
pub const UPDATE_STATUS_EVENT: &str = "update:status-changed";

/// 桌面端产品编码（版本查询按产品隔离；网关/授权请求亦随 `X-Product-Code` 头上报，用于用量来源统计）
pub const PRODUCT_CODE: &str = "axiom-agent";

/// 更新状态机
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum UpdateStatus {
    Idle,
    Checking,
    UpToDate,
    UpdateAvailable {
        version: String,
        version_id: String,
        release_date: String,
    },
    Downloading {
        version: String,
        progress: f64,
    },
    Downloaded {
        version: String,
        file_path: String,
    },
    /// 已开始应用更新（运行安装包 → 自动重启）
    Installing {
        version: String,
    },
    Error {
        message: String,
    },
}

/// 当前平台 os_type 编码（编译期确定，见 crab-serverapi `version::os_type`）
pub fn current_os_type() -> i32 {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        os_type::WINDOWS_X64
    }
    #[cfg(all(target_os = "windows", target_arch = "x86"))]
    {
        os_type::WINDOWS_X86
    }
    #[cfg(all(target_os = "windows", target_arch = "aarch64"))]
    {
        os_type::WINDOWS_ARM64
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        os_type::MACOS_X64
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        os_type::MACOS_ARM64
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        os_type::LINUX_X64
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    {
        os_type::LINUX_ARM64
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        os_type::GENERIC
    }
}

/// 更新共享状态并向前端推送事件
pub async fn update_shared_status<R: Runtime>(
    shared: &Arc<Mutex<UpdateStatus>>,
    status: UpdateStatus,
    app_handle: &AppHandle<R>,
) {
    *shared.lock().await = status.clone();
    if let Err(e) = app_handle.emit(UPDATE_STATUS_EVENT, &status) {
        tracing::warn!(error = %e, "更新状态事件推送失败");
    }
}

/// 拼接错误及其完整原因链（顶层消息 + 各级 source），便于定位 TLS/DNS 等底层失败
fn error_chain(err: &(dyn std::error::Error + 'static)) -> String {
    let mut msg = err.to_string();
    let mut source = err.source();
    while let Some(e) = source {
        msg.push_str(&format!(" -> {}", e));
        source = e.source();
    }
    msg
}

/// 宽松版本号比较：v1.2.0 / 1.2 / 1. 均可解析，逐段取数字比较，缺段按 0
pub fn compare_versions(a: &str, b: &str) -> Ordering {
    fn segments(s: &str) -> Vec<u64> {
        s.trim()
            .trim_start_matches(['v', 'V'])
            .split('.')
            .map(|seg| {
                let digits: String = seg.chars().take_while(|c| c.is_ascii_digit()).collect();
                digits.parse().unwrap_or(0)
            })
            .collect()
    }
    let pa = segments(a);
    let pb = segments(b);
    for i in 0..pa.len().max(pb.len()) {
        let x = pa.get(i).copied().unwrap_or(0);
        let y = pb.get(i).copied().unwrap_or(0);
        match x.cmp(&y) {
            Ordering::Equal => continue,
            ord => return ord,
        }
    }
    Ordering::Equal
}

/// 检查新版本（读取系统配置后委托 `check_remote`）
pub async fn check(state: &AppState) -> Result<UpdateStatus, AppError> {
    let server_url = state
        .get_config_value("serverurl")
        .await
        .ok_or_else(|| AppError::Business("服务端基础地址未配置".into()))?;
    let token = state
        .get_config_value("serverAuthToken")
        .await
        .filter(|t| !t.is_empty())
        .ok_or_else(|| AppError::Business("客户端授权token不存在，请先登录".into()))?;
    check_remote(crate::config::app_config::APP_VERSION, &server_url, &token).await
}

/// 检查新版本核心逻辑（与 AppState / Tauri 运行时解耦，便于单元测试直连 mock 服务端）
pub async fn check_remote(
    current_version: &str,
    server_url: &str,
    token: &str,
) -> Result<UpdateStatus, AppError> {
    let context = AuthorizedClientContext::new()
        .with_token(token)
        .with_product_code(PRODUCT_CODE);
    let client = VersionClient::new(server_url)?;
    let latest = match client
        .latest_with_product_code(&context, Some(PRODUCT_CODE))
        .await
    {
        Ok(latest) => latest,
        Err(ServerApiError::Business { code: 404, .. }) => return Ok(UpdateStatus::UpToDate),
        Err(e) => return Err(AppError::from(e)),
    };

    let version_number = latest
        .version_number
        .unwrap_or_default()
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_string();
    if version_number.is_empty() {
        return Err(AppError::Business("服务端版本信息缺少版本号".into()));
    }
    if compare_versions(&version_number, current_version) != Ordering::Greater {
        return Ok(UpdateStatus::UpToDate);
    }

    let os = current_os_type();
    let packages = latest.packages.unwrap_or_default();
    if !packages.iter().any(|p| p.os_type == Some(os)) {
        return Err(AppError::Business("当前平台暂无更新包".into()));
    }
    let version_id = latest
        .id
        .ok_or_else(|| AppError::Business("服务端版本信息缺少版本ID".into()))?;

    Ok(UpdateStatus::UpdateAvailable {
        version: version_number,
        version_id,
        release_date: latest.release_date.unwrap_or_default(),
    })
}

/// 后台下载更新包到 `{data_dir}/updates/`，过程更新共享状态并推送进度事件
pub async fn download<R: Runtime>(
    shared: Arc<Mutex<UpdateStatus>>,
    data_dir: std::path::PathBuf,
    server_url: String,
    token: String,
    app_handle: AppHandle<R>,
) -> Result<(), AppError> {
    let current = shared.lock().await.clone();
    let (version, version_id) = match current {
        UpdateStatus::UpdateAvailable {
            version, version_id, ..
        } => (version, version_id),
        _ => return Err(AppError::Validation("当前没有可下载的更新".into())),
    };

    update_shared_status(
        &shared,
        UpdateStatus::Downloading {
            version: version.clone(),
            progress: 0.0,
        },
        &app_handle,
    )
    .await;

    let result = do_download(
        &shared, &data_dir, &server_url, &token, &app_handle, &version, &version_id,
    )
    .await;

    if let Err(e) = &result {
        update_shared_status(
            &shared,
            UpdateStatus::Error {
                message: e.to_string(),
            },
            &app_handle,
        )
        .await;
    }
    result
}

async fn do_download<R: Runtime>(
    shared: &Arc<Mutex<UpdateStatus>>,
    data_dir: &std::path::Path,
    server_url: &str,
    token: &str,
    app_handle: &AppHandle<R>,
    version: &str,
    version_id: &str,
) -> Result<(), AppError> {
    let context = AuthorizedClientContext::new()
        .with_token(token)
        .with_product_code(PRODUCT_CODE);
    let client = VersionClient::new(server_url)?;
    let download_url = client
        .download(&context, version_id, current_os_type())
        .await?
        .download_url
        .ok_or_else(|| AppError::Business("服务端未返回下载地址".into()))?;

    // 对象存储签名直链，无需鉴权头。
    // CDN 自定义域名可能未配置 HTTPS 证书（握手即失败），此时降级为 http 重试
    let client = reqwest::Client::new();
    let mut urls = vec![download_url.clone()];
    if let Some(rest) = download_url.strip_prefix("https://") {
        urls.push(format!("http://{}", rest));
    }
    let mut response = None;
    let mut last_err: Option<reqwest::Error> = None;
    for url in &urls {
        match client.get(url).send().await {
            Ok(resp) => {
                if url != &download_url {
                    tracing::warn!(url = %url, "HTTPS 下载失败，已降级为 HTTP 下载");
                }
                response = Some(resp);
                break;
            }
            Err(e) => {
                tracing::warn!(url = %url, error = %error_chain(&e), "更新包下载请求失败");
                last_err = Some(e);
            }
        }
    }
    let response = match response {
        Some(resp) => resp,
        None => {
            return Err(AppError::Business(format!(
                "下载更新失败: {}",
                last_err
                    .as_ref()
                    .map(|e| error_chain(e))
                    .unwrap_or_default()
            )));
        }
    };
    if !response.status().is_success() {
        return Err(AppError::Business(format!(
            "下载更新失败: HTTP {}",
            response.status()
        )));
    }
    let total = response.content_length();

    let updates_dir = data_dir.join("updates");
    tokio::fs::create_dir_all(&updates_dir).await?;
    let ext = match std::env::consts::OS {
        "windows" => "exe",
        "macos" => "dmg",
        _ => "AppImage",
    };
    let file_path = updates_dir.join(format!("axiom-agent_{}.{}", version, ext));
    let mut file = tokio::fs::File::create(&file_path).await?;

    let mut downloaded: u64 = 0;
    let mut last_emitted: f64 = 0.0;
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| AppError::Business(format!("下载更新中断: {}", error_chain(&e))))?;
        file.write_all(&chunk).await?;
        downloaded += chunk.len() as u64;
        if let Some(total) = total {
            if total > 0 {
                let progress = (downloaded as f64 / total as f64 * 100.0).min(100.0);
                if progress - last_emitted >= 1.0 || progress >= 100.0 {
                    last_emitted = progress;
                    update_shared_status(
                        shared,
                        UpdateStatus::Downloading {
                            version: version.to_string(),
                            progress,
                        },
                        app_handle,
                    )
                    .await;
                }
            }
        }
    }
    file.flush().await?;

    update_shared_status(
        shared,
        UpdateStatus::Downloaded {
            version: version.to_string(),
            file_path: file_path.to_string_lossy().to_string(),
        },
        app_handle,
    )
    .await;
    Ok(())
}

// ==================== 更新应用（运行安装包 → 重启） ====================

/// 取已下载完成的更新包信息（`apply` 的前置校验，与 Tauri 运行时解耦，可独立测试）
pub async fn pending_install(shared: &Arc<Mutex<UpdateStatus>>) -> Result<(String, String), AppError> {
    match &*shared.lock().await {
        UpdateStatus::Downloaded {
            version,
            file_path,
        } => Ok((version.clone(), file_path.clone())),
        _ => Err(AppError::Validation("当前没有可安装的更新".into())),
    }
}

/// 应用已下载的更新：拉起同可执行文件的助手进程后退出。
/// 助手进程等待本进程退出后运行已下载的 NSIS 安装包（静默），随后重启新版本。
pub async fn apply<R: Runtime>(
    shared: Arc<Mutex<UpdateStatus>>,
    app_handle: AppHandle<R>,
) -> Result<(), AppError> {
    let (version, file_path) = pending_install(&shared).await?;

    let installer = std::path::PathBuf::from(&file_path);
    if !installer.is_file() {
        return Err(AppError::Validation("更新包文件不存在，请重新下载".into()));
    }

    let current_exe = std::env::current_exe()?;
    let installer_str = installer.to_string_lossy().to_string();
    // 附加产品名：安装包未在当前路径重建 exe 时（开发模式自更新），助手据此查
    // 注册表卸载信息定位安装目录，启动更新后的正式版
    let product_name = app_handle.config().product_name.clone().unwrap_or_default();
    let child = std::process::Command::new(&current_exe)
        .args([
            "--_apply-update",
            installer_str.as_str(),
            product_name.as_str(),
        ])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| AppError::Internal(format!("启动更新助手失败: {}", e)))?;
    // 保留 stdin 写端句柄直至本进程退出（退出时 OS 关闭句柄 → 助手读完 EOF 后开始安装）
    std::mem::forget(child);

    update_shared_status(&shared, UpdateStatus::Installing { version }, &app_handle).await;

    let exit_handle = app_handle.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(600));
        exit_handle.exit(0);
    });

    Ok(())
}

/// 更新助手入口（main.rs 通过 `--_apply-update` 分发到这里）。参数：`[installer_path] [product_name]`
pub fn run_apply_update(args: Vec<String>) -> i32 {
    match apply_update_in_place(&args) {
        Ok(()) => 0,
        Err(e) => {
            write_apply_log(&format!("更新应用失败: {}", e));
            1
        }
    }
}

fn apply_update_in_place(args: &[String]) -> Result<(), AppError> {
    if args.is_empty() {
        return Err(AppError::Validation("更新助手参数不足".into()));
    }
    let installer = std::path::PathBuf::from(&args[0]);

    write_apply_log("assistant started, waiting for launcher exit");
    wait_for_launcher_exit();
    write_apply_log("launcher exited, launching installer");

    let current_exe = std::env::current_exe()?;
    let exe_dir = current_exe
        .parent()
        .map(|p| p.to_path_buf())
        .ok_or_else(|| AppError::Internal("无法定位应用安装目录".into()))?;
    let exe_name = current_exe
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let backup = exe_dir.join(format!("{}.old", exe_name));

    // 「让位」：重命名运行中的 exe，释放路径供安装包覆盖（Windows 允许重命名运行中的 exe）
    let _ = remove_path(&backup);
    if let Err(e) = std::fs::rename(&current_exe, &backup) {
        write_apply_log(&format!("重命名当前 exe 失败: {}", e));
    }

    // 静默安装
    match std::process::Command::new(&installer).arg("/S").status() {
        Ok(s) if s.success() => {}
        Ok(s) => {
            let _ = std::fs::rename(&backup, &current_exe);
            return Err(AppError::Business(format!("安装包执行失败: {}", s)));
        }
        Err(e) => {
            let _ = std::fs::rename(&backup, &current_exe);
            return Err(AppError::Io(e));
        }
    }

    // 重启新版本：正式场景安装包会在当前路径就地重建 exe；开发模式（exe 位于
    // target/debug 等）安装包装到注册表记录的安装目录，当前路径不会重建 ——
    // 此时从卸载注册表定位更新后的正式版并启动；均失败则回滚旧 exe。
    let mut relaunched = false;
    if current_exe.exists() {
        match std::process::Command::new(&current_exe)
            .current_dir(&exe_dir)
            .spawn()
        {
            Ok(_) => {
                relaunched = true;
                write_apply_log(&format!("relaunching new version: {}", current_exe.display()));
            }
            Err(e) => write_apply_log(&format!("重启当前路径新版本失败: {}", e)),
        }
    }

    #[cfg(target_os = "windows")]
    if !relaunched {
        let product = args.get(1).map(|s| s.trim()).unwrap_or_default();
        match locate_installed_exe(product) {
            Some(installed_exe) => {
                let work_dir = installed_exe
                    .parent()
                    .map(|p| p.to_path_buf())
                    .unwrap_or_else(|| exe_dir.clone());
                match std::process::Command::new(&installed_exe)
                    .current_dir(&work_dir)
                    .spawn()
                {
                    Ok(_) => {
                        relaunched = true;
                        write_apply_log(&format!(
                            "已启动安装目录的更新版本: {}",
                            installed_exe.display()
                        ));
                    }
                    Err(e) => write_apply_log(&format!("启动安装目录新版本失败: {}", e)),
                }
            }
            None => write_apply_log("未能在注册表卸载信息中定位更新后的程序"),
        }
    }

    if !relaunched {
        write_apply_log("更新后未能重启程序，回滚旧版本 exe");
    }
    // 当前路径未重建 exe 时恢复旧文件（遗留 .old 由下次启动的 cleanup_stale_update_files 清理）
    if !current_exe.exists() {
        let _ = std::fs::rename(&backup, &current_exe);
    }

    Ok(())
}

/// 从 HKCU 卸载注册表定位正式安装的可执行文件（Tauri NSIS 写入 InstallLocation /
/// MainBinaryName）。开发模式自更新时安装目录不是当前运行目录，需据此启动更新后的正式版。
#[cfg(target_os = "windows")]
fn locate_installed_exe(product_name: &str) -> Option<std::path::PathBuf> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::WIN32_ERROR;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};

    let product = product_name.trim();
    if product.is_empty() {
        return None;
    }
    let subkey: Vec<u16> = format!(
        "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{}",
        product
    )
    .encode_utf16()
    .chain(std::iter::once(0))
    .collect();

    let read_sz = |value_name: &str| -> Option<String> {
        let name: Vec<u16> = value_name
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut buf = [0u8; 2048];
        let mut size = buf.len() as u32;
        let result = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey.as_ptr()),
                PCWSTR(name.as_ptr()),
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        if result != WIN32_ERROR(0) || size == 0 || size as usize > buf.len() {
            return None;
        }
        let wide: Vec<u16> = buf[..size as usize]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|&u| u != 0)
            .collect();
        String::from_utf16(&wide)
            .ok()
            .map(|s| s.trim().trim_matches('"').to_string())
    };

    let install_dir = read_sz("InstallLocation")?;
    let main_binary = read_sz("MainBinaryName")?;
    if install_dir.is_empty() || main_binary.is_empty() {
        return None;
    }
    let exe = std::path::PathBuf::from(install_dir).join(main_binary);
    if exe.is_file() {
        Some(exe)
    } else {
        None
    }
}

fn wait_for_launcher_exit() {
    use std::io::Read;
    let mut buf = [0u8; 1];
    let _ = std::io::stdin().read(&mut buf);
}

fn remove_path(path: &std::path::Path) -> std::io::Result<()> {
    if path.is_dir() {
        std::fs::remove_dir_all(path)
    } else if path.exists() {
        std::fs::remove_file(path)
    } else {
        Ok(())
    }
}

/// 将更新助手日志写入 `{exe_dir}/data/logs/updater.log`（GUI 子系统无控制台）
fn write_apply_log(msg: &str) {
    let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
    else {
        return;
    };
    let log = exe_dir.join("data").join("logs").join("updater.log");
    if let Some(dir) = log.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(log) {
        let _ = f.write_all(format!("{}\n", msg).as_bytes());
    }
}
