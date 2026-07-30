//! 备份管理 Tauri 命令
//!
//! 对应 Java: `BackupController`（文件备份/恢复）
//!
//! 索引读取、内容读取与恢复逻辑委托 [`BackupIndexReader`]，本文件仅做参数校验与 VO 映射。

use serde::Serialize;
use std::collections::HashMap;
use tauri::State;

use crate::config::file_backup::{BackupIndexEntry, BackupIndexReader};
use crate::config::AppState;
use crate::error::{AppError, Res};

// ==================== 响应类型 ====================

/// 备份会话记录
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct BackupConversationVo {
    pub conversation_id: String,
    pub create_time: Option<String>,
    pub message_count: i32,
}

/// 备份文件记录
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct BackupFileVo {
    pub file_uuid: String,
    pub file_name: String,
    pub file_path: String,
    pub file_type: String,
    pub file_size: i64,
    pub change_type: String,
    pub create_time: Option<String>,
    pub last_backup_time: Option<String>,
    pub modify_count: u32,
}

/// 读取备份文件大小（优先 new 版本，其次 old 版本）
fn backup_file_size(backup_dir: &std::path::Path, conversation_id: &str, file_uuid: &str, ext_suffix: &str) -> i64 {
    for version in ["new", "old"] {
        let path = backup_dir.join(format!("{}-{}-{}{}", conversation_id, file_uuid, version, ext_suffix));
        if let Ok(meta) = std::fs::metadata(&path) {
            return meta.len() as i64;
        }
    }
    0
}

/// 由索引条目扩展名推出备份文件后缀（含点）
fn ext_suffix_of(file_extension: &str) -> String {
    if file_extension.is_empty() {
        String::new()
    } else if file_extension.starts_with('.') {
        file_extension.to_string()
    } else {
        format!(".{}", file_extension)
    }
}

/// 按 quest_id 解析所属工作空间绝对路径（quest -> workspace），解析失败返回空串
async fn resolve_workspace_path(state: &AppState, quest_id: &str) -> String {
    let workspace_id = match state.quest_info_mapper.get_by_id(quest_id).await {
        Ok(Some(quest)) => quest.workspace_id,
        _ => return String::new(),
    };
    state
        .workspace_info_mapper
        .get_by_id(&workspace_id)
        .await
        .ok()
        .flatten()
        .and_then(|w| w.absolute_path)
        .unwrap_or_default()
}

// ==================== Tauri Commands ====================

/// 列出该 quest 下的所有会话备份
#[tauri::command(rename_all = "camelCase")]
pub async fn list_backup_conversations(
    state: State<'_, AppState>,
    quest_id: String,
) -> Result<Res<Vec<BackupConversationVo>>, AppError> {
    if quest_id.is_empty() {
        return Err(AppError::Validation("questId不能为空".into()));
    }

    let reader = BackupIndexReader::new(&state.data_dir.to_string_lossy(), &quest_id);
    let backups = reader.read_index();

    let mut order: Vec<String> = Vec::new();
    let mut counts: HashMap<String, i32> = HashMap::new();
    let mut first_times: HashMap<String, String> = HashMap::new();

    for entry in &backups {
        let conv_id = entry.conversation_id.clone();
        if conv_id.is_empty() {
            continue;
        }
        if !counts.contains_key(&conv_id) {
            order.push(conv_id.clone());
            first_times.insert(conv_id.clone(), entry.first_backup_time.clone());
        }
        *counts.entry(conv_id).or_insert(0) += 1;
    }

    let result = order
        .into_iter()
        .map(|conv_id| {
            let count = *counts.get(&conv_id).unwrap_or(&0);
            let create_time = first_times.get(&conv_id).cloned();
            let create_time = match create_time {
                Some(s) if !s.is_empty() => Some(s),
                _ => None,
            };
            BackupConversationVo {
                conversation_id: conv_id,
                create_time,
                message_count: count,
            }
        })
        .collect();

    Ok(Res::ok(result))
}

/// 列出该会话下所有文件备份
#[tauri::command(rename_all = "camelCase")]
pub async fn list_backup_files(
    state: State<'_, AppState>,
    quest_id: String,
    conversation_id: String,
) -> Result<Res<Vec<BackupFileVo>>, AppError> {
    if quest_id.is_empty() {
        return Err(AppError::Validation("questId不能为空".into()));
    }
    if conversation_id.is_empty() {
        return Err(AppError::Validation("conversationId不能为空".into()));
    }

    let reader = BackupIndexReader::new(&state.data_dir.to_string_lossy(), &quest_id);
    let backup_dir = state.data_dir.join("back").join(&quest_id);

    // 按 original_file_path 去重，同一文件多次修改只保留最新条目
    // （最新条目的 modify_count 已为累计次数，first_backup_time 记录首次备份时间）
    let mut latest_by_path: HashMap<String, BackupIndexEntry> = HashMap::new();
    for entry in reader.read_index().into_iter().filter(|e| e.conversation_id == conversation_id) {
        match latest_by_path.get(&entry.original_file_path) {
            Some(existing) if existing.last_backup_time >= entry.last_backup_time => {}
            _ => {
                latest_by_path.insert(entry.original_file_path.clone(), entry);
            }
        }
    }

    let mut result: Vec<BackupFileVo> = latest_by_path
        .into_values()
        .map(|entry| {
            let file_name = std::path::Path::new(&entry.original_file_path)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let create_time = if entry.first_backup_time.is_empty() {
                None
            } else {
                Some(entry.first_backup_time.clone())
            };
            let last_backup_time = if entry.last_backup_time.is_empty() {
                None
            } else {
                Some(entry.last_backup_time.clone())
            };
            let file_size = backup_file_size(
                &backup_dir,
                &conversation_id,
                &entry.file_uuid,
                &ext_suffix_of(&entry.file_extension),
            );
            BackupFileVo {
                file_uuid: entry.file_uuid,
                file_name,
                file_path: entry.original_file_path,
                file_type: entry.file_extension,
                file_size,
                change_type: entry.change_type,
                create_time,
                last_backup_time,
                modify_count: entry.modify_count,
            }
        })
        .collect();
    result.sort_by(|a, b| a.file_path.cmp(&b.file_path));

    Ok(Res::ok(result))
}

/// 列出该会话下指定文件的所有历史备份版本
///
/// 与 [`list_backup_files`] 不同，本命令按 `file_path` 精确匹配，
/// 返回该文件的所有索引条目（每次修改一条），按 `last_backup_time` 倒序排列。
#[tauri::command(rename_all = "camelCase")]
pub async fn list_backup_versions(
    state: State<'_, AppState>,
    quest_id: String,
    conversation_id: String,
    file_path: String,
) -> Result<Res<Vec<BackupFileVo>>, AppError> {
    if quest_id.is_empty() {
        return Err(AppError::Validation("questId不能为空".into()));
    }
    if conversation_id.is_empty() {
        return Err(AppError::Validation("conversationId不能为空".into()));
    }
    if file_path.is_empty() {
        return Err(AppError::Validation("filePath不能为空".into()));
    }

    let reader = BackupIndexReader::new(&state.data_dir.to_string_lossy(), &quest_id);
    let backup_dir = state.data_dir.join("back").join(&quest_id);

    let mut result: Vec<BackupFileVo> = reader
        .read_index()
        .into_iter()
        .filter(|e| e.conversation_id == conversation_id && e.original_file_path == file_path)
        .map(|entry| {
            let file_name = std::path::Path::new(&entry.original_file_path)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let create_time = if entry.first_backup_time.is_empty() {
                None
            } else {
                Some(entry.first_backup_time.clone())
            };
            let last_backup_time = if entry.last_backup_time.is_empty() {
                None
            } else {
                Some(entry.last_backup_time.clone())
            };
            let file_size = backup_file_size(
                &backup_dir,
                &conversation_id,
                &entry.file_uuid,
                &ext_suffix_of(&entry.file_extension),
            );
            BackupFileVo {
                file_uuid: entry.file_uuid,
                file_name,
                file_path: entry.original_file_path,
                file_type: entry.file_extension,
                file_size,
                change_type: entry.change_type,
                create_time,
                last_backup_time,
                modify_count: entry.modify_count,
            }
        })
        .collect();
    result.sort_by(|a, b| b.last_backup_time.cmp(&a.last_backup_time));

    Ok(Res::ok(result))
}

/// 获取备份文件内容
#[tauri::command(rename_all = "camelCase")]
pub async fn get_backup_content(
    state: State<'_, AppState>,
    quest_id: String,
    conversation_id: String,
    file_uuid: String,
    _type: String,
) -> Result<Res<String>, AppError> {
    if quest_id.is_empty() {
        return Err(AppError::Validation("questId不能为空".into()));
    }
    if conversation_id.is_empty() {
        return Err(AppError::Validation("conversationId不能为空".into()));
    }
    if file_uuid.is_empty() {
        return Err(AppError::Validation("fileUuid不能为空".into()));
    }

    let reader = BackupIndexReader::new(&state.data_dir.to_string_lossy(), &quest_id);
    let content = reader
        .read_content(&conversation_id, &file_uuid, &_type)
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .unwrap_or_default();

    Ok(Res::ok(content))
}

/// 将备份内容写回原文件路径
#[tauri::command(rename_all = "camelCase")]
pub async fn restore_backup(
    state: State<'_, AppState>,
    quest_id: String,
    conversation_id: String,
    file_uuid: String,
    _type: String,
) -> Result<Res<bool>, AppError> {
    if quest_id.is_empty() {
        return Err(AppError::Validation("questId不能为空".into()));
    }
    if conversation_id.is_empty() {
        return Err(AppError::Validation("conversationId不能为空".into()));
    }
    if file_uuid.is_empty() {
        return Err(AppError::Validation("fileUuid不能为空".into()));
    }

    let workspace = resolve_workspace_path(&state, &quest_id).await;
    let reader = BackupIndexReader::new(&state.data_dir.to_string_lossy(), &quest_id);

    match reader.restore(&conversation_id, &file_uuid, &_type, &workspace) {
        Ok(_) => Ok(Res::ok(true)),
        Err(e) => {
            tracing::warn!("[backup] 恢复失败 {}/{}: {}", conversation_id, file_uuid, e);
            Ok(Res::ok(false))
        }
    }
}
