use super::*;
use tauri::State;

use crate::config::AppState;
use crate::error::{AppError, Res};

/// 远程备份列表（serverId / filePath 过滤）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_backup_list(
    state: State<'_, AppState>,
    server_id: Option<String>,
    file_path: Option<String>,
) -> Result<Res<Vec<crab_chatagent::handler::OpsRemoteBackupEntryVo>>, AppError> {
    let entries = state
        .ops_handlers
        .backup_handler()
        .list_remote_backups(server_id.as_deref(), file_path.as_deref())
        .map_err(AppError::Business)?;
    Ok(Res::ok(entries))
}

/// 远程备份版本内容（version: old / new）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_backup_content(
    state: State<'_, AppState>,
    file_uuid: String,
    version: String,
) -> Result<Res<String>, AppError> {
    let content = state
        .ops_handlers
        .backup_handler()
        .get_remote_backup_content(&file_uuid, &version)
        .map_err(AppError::Business)?;
    Ok(Res::ok(content))
}

/// 页面直连恢复：跳过对话确认流（页面按钮发起无人确认会 5 分钟超时失败），
/// 仍保留恢复前再备份与审计（confirmed_by='user'）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_backup_restore(
    state: State<'_, AppState>,
    file_uuid: String,
    version: String,
    intent: Option<String>,
) -> Result<Res<bool>, AppError> {
    state
        .ops_handlers
        .restore_remote_backup_direct(&file_uuid, &version, intent.as_deref().unwrap_or(""))
        .map_err(AppError::Business)?;
    Ok(Res::ok(true))
}