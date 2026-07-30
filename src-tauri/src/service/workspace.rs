//! Workspace / Quest 共享业务逻辑
//!
//! 桌面端 Tauri 命令与 CLI 均调用此模块，确保核心逻辑一致。

use crate::config::AppState;
use crate::error::AppError;

pub async fn create_workspace(
    state: &AppState,
    agent_id: String,
    name: Option<String>,
    absolute_path: String,
) -> Result<crab_storage::WorkspaceInfoPo, AppError> {
    let ws_name = name.unwrap_or_else(|| {
        std::path::Path::new(&absolute_path)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "workspace".into())
    });
    let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let po = crab_storage::WorkspaceInfoPo {
        id: uuid::Uuid::new_v4().to_string().replace("-", ""),
        agent_id: agent_id.clone(),
        name: ws_name,
        absolute_path: Some(absolute_path),
        create_time: Some(now.clone()),
    };
    state.workspace_info_mapper.insert(&po).await?;
    Ok(po)
}

pub async fn create_quest(
    state: &AppState,
    workspace_id: String,
    name: String,
) -> Result<crab_storage::QuestInfoPo, AppError> {
    let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let po = crab_storage::QuestInfoPo {
        id: uuid::Uuid::new_v4().to_string().replace("-", ""),
        workspace_id,
        name,
        create_time: Some(now),
    };
    state.quest_info_mapper.insert(&po).await?;
    Ok(po)
}

pub async fn delete_quest(state: &AppState, id: String) -> Result<(), AppError> {
    let data_dir = state.data_dir.to_string_lossy().to_string();
    if let Err(e) = crate::config::file_backup::remove_quest_backup_dir(&data_dir, &id) {
        tracing::warn!(quest_id = %id, error = %e, "删除 quest 备份目录失败");
    }

    state.quest_info_mapper.delete(&id).await?;
    state.short_term_memory_mapper.delete_by_quest_id(&id).await?;
    Ok(())
}
