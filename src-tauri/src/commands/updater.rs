//! 检查更新 Tauri 命令

use tauri::{AppHandle, State};

use crate::config::AppState;
use crate::error::{AppError, Res};
use crate::updater::{self, UpdateStatus};

/// 获取当前系统版本号（取自 config::app_config::APP_VERSION，编译期读 Cargo.toml）
#[tauri::command(rename_all = "camelCase")]
pub async fn get_app_version() -> Result<Res<String>, AppError> {
    Ok(Res::ok(crate::config::app_config::APP_VERSION.to_string()))
}

/// 检查新版本
#[tauri::command(rename_all = "camelCase")]
pub async fn check_update(
    state: State<'_, AppState>,
    app_handle: AppHandle,
) -> Result<Res<UpdateStatus>, AppError> {
    updater::update_shared_status(&state.update_status, UpdateStatus::Checking, &app_handle).await;
    match updater::check(&state).await {
        Ok(status) => {
            updater::update_shared_status(&state.update_status, status.clone(), &app_handle).await;
            Ok(Res::ok(status))
        }
        Err(e) => {
            updater::update_shared_status(
                &state.update_status,
                UpdateStatus::Error {
                    message: e.to_string(),
                },
                &app_handle,
            )
            .await;
            Err(e)
        }
    }
}

/// 立即开始下载更新（后台执行，进度通过 update:status-changed 事件推送）
#[tauri::command(rename_all = "camelCase")]
pub async fn start_download_update(
    state: State<'_, AppState>,
    app_handle: AppHandle,
) -> Result<Res<bool>, AppError> {
    {
        let current = state.update_status.lock().await;
        if !matches!(*current, UpdateStatus::UpdateAvailable { .. }) {
            return Err(AppError::Validation("当前没有可下载的更新".into()));
        }
    }

    let server_url = state
        .get_config_value("serverurl")
        .await
        .ok_or_else(|| AppError::Business("服务端基础地址未配置".into()))?;
    let token = state
        .get_config_value("serverAuthToken")
        .await
        .filter(|t| !t.is_empty())
        .ok_or_else(|| AppError::Business("客户端授权token不存在，请先登录".into()))?;

    let shared = state.update_status.clone();
    let data_dir = state.data_dir.clone();
    tokio::spawn(async move {
        if let Err(e) =
            updater::download(shared, data_dir, server_url, token, app_handle).await
        {
            tracing::warn!(error = %e, "更新包下载失败");
        }
    });
    Ok(Res::ok(true))
}

/// 应用已下载的更新：运行安装包并自动重启
#[tauri::command(rename_all = "camelCase")]
pub async fn apply_update(
    state: State<'_, AppState>,
    app_handle: AppHandle,
) -> Result<Res<bool>, AppError> {
    {
        let current = state.update_status.lock().await;
        if !matches!(*current, UpdateStatus::Downloaded { .. }) {
            return Err(AppError::Validation("当前没有可安装的更新".into()));
        }
    }
    updater::apply(state.update_status.clone(), app_handle).await?;
    Ok(Res::ok(true))
}

/// 获取当前更新状态
#[tauri::command(rename_all = "camelCase")]
pub async fn get_update_status(state: State<'_, AppState>) -> Result<Res<UpdateStatus>, AppError> {
    let status = state.update_status.lock().await.clone();
    Ok(Res::ok(status))
}
