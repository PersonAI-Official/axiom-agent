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
use tauri::{AppHandle, Emitter, Runtime};
use tokio::io::AsyncWriteExt;
use tokio::sync::Mutex;

use crate::config::AppState;
use crate::error::AppError;

/// 更新状态变更事件名
pub const UPDATE_STATUS_EVENT: &str = "update:status-changed";

/// 桌面端产品编码（版本查询按产品隔离；网关/授权请求亦随 `X-Product-Code` 头上报，用于用量来源统计）
pub const PRODUCT_CODE: &str = "axiom-agent";

/// 桌面端产品版本号（与产品编码搭配，随 `X-Product-Version` 头上报，用于用量来源统计；
/// 取 Cargo 包版本，与发版版本号同源，避免手写常量与服务端最低版本校验脱节）
pub const PRODUCT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// 更新状态机
#[derive(Debug, Clone, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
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
    /// 正在应用更新；安装完成后自动重启（Linux 需要系统授权）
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
        .with_product_code(PRODUCT_CODE)
        .with_product_version(PRODUCT_VERSION);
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
            version,
            version_id,
            ..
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
        &shared,
        &data_dir,
        &server_url,
        &token,
        &app_handle,
        &version,
        &version_id,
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
        .with_product_code(PRODUCT_CODE)
        .with_product_version(PRODUCT_VERSION);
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
        "linux" => "deb",
        _ => "AppImage",
    };
    let file_path = updates_dir.join(format!("axiom-agent_{}.{}", version, ext));
    let mut file = tokio::fs::File::create(&file_path).await?;

    let mut downloaded: u64 = 0;
    let mut last_emitted: f64 = 0.0;
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk =
            chunk.map_err(|e| AppError::Business(format!("下载更新中断: {}", error_chain(&e))))?;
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
pub async fn pending_install(
    shared: &Arc<Mutex<UpdateStatus>>,
) -> Result<(String, String), AppError> {
    match &*shared.lock().await {
        UpdateStatus::Downloaded { version, file_path } => Ok((version.clone(), file_path.clone())),
        _ => Err(AppError::Validation("当前没有可安装的更新".into())),
    }
}

/// 应用已下载的更新：macOS 打开标准 DMG 安装界面；Windows 静默安装；Linux 通过系统授权安装 DEB。
pub async fn apply<R: Runtime>(
    shared: Arc<Mutex<UpdateStatus>>,
    app_handle: AppHandle<R>,
) -> Result<(), AppError> {
    let (version, file_path) = pending_install(&shared).await?;

    let installer = std::path::PathBuf::from(&file_path);
    if !installer.is_file() {
        return Err(AppError::Validation("更新包文件不存在，请重新下载".into()));
    }

    #[cfg(target_os = "macos")]
    {
        let opened = std::process::Command::new("open")
            .arg(&installer)
            .status()?;
        if !opened.success() {
            return Err(AppError::Business("打开更新 DMG 失败".into()));
        }
        update_shared_status(&shared, UpdateStatus::Installing { version }, &app_handle).await;

        // 等 Finder 收到打开 DMG 的请求后再退出，避免旧 .app 占用，
        // 让用户可以直接拖拽新版本覆盖 Applications 中的旧应用。
        let exit_handle = app_handle.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(600));
            exit_handle.exit(0);
        });
        return Ok(());
    }

    #[cfg(not(target_os = "macos"))]
    {
        let current_exe = std::env::current_exe()?;
        let installer_str = installer.to_string_lossy().to_string();
        let child = std::process::Command::new(&current_exe)
            .args(["--_apply-update", installer_str.as_str()])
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
}

/// 更新助手入口（main.rs 通过 `--_apply-update` 分发到这里）。参数：`[installer_path]`
pub fn run_apply_update(args: Vec<String>) -> i32 {
    #[cfg(target_os = "macos")]
    if let Ok(code) = spawn_macos_update_helper(&args) {
        return code;
    }
    match apply_update_in_place(&args) {
        Ok(()) => 0,
        Err(e) => {
            write_apply_log(&format!("更新应用失败: {}", e));
            1
        }
    }
}

/// macOS 的更新助手必须脱离旧 `.app`，否则替换应用包时助手自身也会被删除。
#[cfg(target_os = "macos")]
fn spawn_macos_update_helper(args: &[String]) -> Result<i32, AppError> {
    let current = std::env::current_exe()?;
    let helper =
        std::env::temp_dir().join(format!("axiom-agent-update-helper-{}", std::process::id()));
    std::fs::copy(&current, &helper)?;
    let mut child = std::process::Command::new(&helper)
        .args([
            "--_apply-update-helper",
            args.first()
                .ok_or_else(|| AppError::Validation("更新助手参数不足".into()))?,
        ])
        .stdin(std::process::Stdio::inherit())
        .spawn()
        .map_err(|e| AppError::Internal(format!("启动 macOS 更新助手失败: {e}")))?;
    let status = child.wait()?;
    let _ = std::fs::remove_file(helper);
    Ok(status.code().unwrap_or(1))
}

/// 由临时副本执行 macOS DMG 挂载、应用替换和重启。
pub fn run_apply_update_helper(args: Vec<String>) -> i32 {
    #[cfg(target_os = "macos")]
    {
        return match apply_macos_dmg(&args) {
            Ok(()) => 0,
            Err(e) => {
                write_apply_log(&format!("macOS 更新失败: {e}"));
                1
            }
        };
    }
    #[cfg(not(target_os = "macos"))]
    {
        match apply_update_in_place(&args) {
            Ok(()) => 0,
            Err(e) => {
                write_apply_log(&format!("更新应用失败: {e}"));
                1
            }
        }
    }
}

#[cfg(target_os = "macos")]
fn apply_macos_dmg(args: &[String]) -> Result<(), AppError> {
    use std::process::Command;
    let installer = std::path::Path::new(
        args.first()
            .ok_or_else(|| AppError::Validation("更新助手参数不足".into()))?,
    );
    let mount =
        std::env::temp_dir().join(format!("axiom-agent-update-mount-{}", std::process::id()));
    std::fs::create_dir_all(&mount)?;
    wait_for_launcher_exit();
    let attach = Command::new("hdiutil")
        .args(["attach", "-nobrowse", "-readonly", "-mountpoint"])
        .arg(&mount)
        .arg(installer)
        .output()?;
    if !attach.status.success() {
        return Err(AppError::Business(format!(
            "挂载更新 DMG 失败: {}",
            String::from_utf8_lossy(&attach.stderr)
        )));
    }
    let result = (|| {
        let app = std::fs::read_dir(&mount)?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .find(|path| path.extension().and_then(|v| v.to_str()) == Some("app"))
            .ok_or_else(|| AppError::Business("更新 DMG 中未找到 .app".into()))?;
        let current = std::env::current_exe()?;
        let bundle = current
            .parent()
            .and_then(|p| p.parent())
            .and_then(|p| p.parent())
            .ok_or_else(|| AppError::Business("无法定位当前应用目录".into()))?
            .to_path_buf();
        let staging = bundle.with_extension("app.update");
        let _ = std::fs::remove_dir_all(&staging);
        let copied = Command::new("ditto")
            .arg("--rsrc")
            .arg(&app)
            .arg(&staging)
            .status()?;
        if !copied.success() {
            return Err(AppError::Business("复制新应用失败".into()));
        }
        std::fs::remove_dir_all(&bundle)?;
        std::fs::rename(&staging, &bundle)?;
        let launched = Command::new("open").arg(&bundle).status()?;
        if !launched.success() {
            return Err(AppError::Business("重启新应用失败".into()));
        }
        Ok(())
    })();
    let _ = Command::new("hdiutil")
        .args(["detach"])
        .arg(&mount)
        .status();
    let _ = std::fs::remove_dir_all(&mount);
    result
}

fn apply_update_in_place(args: &[String]) -> Result<(), AppError> {
    if args.is_empty() {
        return Err(AppError::Validation("更新助手参数不足".into()));
    }
    let installer = std::path::PathBuf::from(&args[0]);

    write_apply_log("assistant started, waiting for launcher exit");
    wait_for_launcher_exit();
    write_apply_log("launcher exited, launching installer");

    #[cfg(target_os = "linux")]
    {
        return install_linux_deb_and_restart(&installer);
    }

    #[cfg(target_os = "windows")]
    {
        // NSIS 静默安装（/S）；/R 使安装包在安装成功后（.onInstSuccess）以原用户
        // 身份拉起 $INSTDIR 下的新版本主程序，重启完全交给安装包完成。
        // 注意：安装包在复制新 exe 前会按主程序名结束仍在运行的进程
        // （CheckIfAppIsRunning，静默模式下直接查杀），而本助手进程正是以主程序名
        // 运行的，一旦等待安装结果必被查杀，因此拉起安装包后须立即退出让位。
        let mut command = std::process::Command::new(&installer);
        command.arg("/S");
        #[cfg(target_os = "windows")]
        command.arg("/R");
        if let Err(e) = command.spawn() {
            return Err(AppError::Io(e));
        }

        write_apply_log("installer spawned, assistant exiting");
        Ok(())
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        Err(AppError::Validation("当前平台暂不支持该更新包格式".into()))
    }
}

/// 使用 PolicyKit 请求桌面授权，通过 apt 安装本地 Tauri .deb，并以原用户身份重启。
#[cfg(target_os = "linux")]
fn install_linux_deb_and_restart(installer: &std::path::Path) -> Result<(), AppError> {
    use std::process::Command;

    let current_exe = std::env::current_exe()?;
    if installer.extension().and_then(|ext| ext.to_str()) != Some("deb") {
        let _ = Command::new(&current_exe).spawn();
        return Err(AppError::Validation(
            "Linux 自动更新仅支持 Tauri .deb 安装包".into(),
        ));
    }
    write_apply_log(&format!(
        "requesting authorization to install {}",
        installer.display()
    ));

    let result = Command::new("pkexec")
        .args(["apt-get", "install", "--yes", "--"])
        .arg(installer)
        .output();

    match result {
        Ok(output) if output.status.success() => {
            write_apply_log("deb installation succeeded; restarting application");
        }
        Ok(output) => {
            write_apply_log(&format!(
                "deb installation failed ({}): {}{}",
                output.status,
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr),
            ));
            // 即使用户取消授权或 apt 失败，也恢复当前版本，避免应用保持关闭。
            let _ = Command::new(&current_exe).spawn();
            return Err(AppError::Business(format!(
                "Linux 更新安装未完成（pkexec/apt-get 状态：{}）",
                output.status
            )));
        }
        Err(error) => {
            write_apply_log(&format!("failed to start pkexec: {error}"));
            let _ = Command::new(&current_exe).spawn();
            return Err(AppError::Internal(format!(
                "无法启动系统授权安装器: {error}"
            )));
        }
    }

    Command::new(&current_exe)
        .spawn()
        .map_err(|e| AppError::Internal(format!("更新已安装，但重启应用失败: {e}")))?;
    Ok(())
}

fn wait_for_launcher_exit() {
    use std::io::Read;
    let mut buf = [0u8; 1];
    let _ = std::io::stdin().read(&mut buf);
}

/// 将更新助手日志写入用户应用数据目录（GUI 子系统无控制台）。
fn write_apply_log(msg: &str) {
    #[cfg(target_os = "macos")]
    let log = std::env::var_os("HOME").map(std::path::PathBuf::from)
        .map(|home| home.join("Library/Application Support/cn.com.pucong.axiom.agent.desktop/data/logs/updater.log"));
    #[cfg(target_os = "linux")]
    let log = {
        let data_home = std::env::var_os("XDG_DATA_HOME")
            .map(std::path::PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME")
                    .map(std::path::PathBuf::from)
                    .map(|home| home.join(".local").join("share"))
            });
        data_home.map(|dir| {
            dir.join("cn.com.pucong.axiom.agent.desktop")
                .join("data")
                .join("logs")
                .join("updater.log")
        })
    };
    #[cfg(target_os = "windows")]
    let log = std::env::current_exe().ok().and_then(|p| {
        p.parent()
            .map(|dir| dir.join("data").join("logs").join("updater.log"))
    });
    let Some(log) = log else {
        return;
    };
    if let Some(dir) = log.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log)
    {
        let _ = f.write_all(format!("{}\n", msg).as_bytes());
    }
}
