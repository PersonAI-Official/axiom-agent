//! 宸ヤ綔绌洪棿涓庝换鍔?Tauri 鍛戒护 鈥?瀵瑰簲 Java: `WorkspaceInfoController` + `QuestInfoController`

use serde::{Deserialize, Serialize};
use tauri::State;
use crate::config::AppState;
use crate::error::{AppError, Res};
use std::fs;
use std::path::Path;

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceTreeNode {
    pub id: String,
    pub name: String,
    pub parent_id: Option<String>,
    pub r#type: String, // "workspace" | "quest"
    pub absolute_path: Option<String>,
    pub create_time: Option<String>,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFileInfo {
    pub name: String,
    pub relative_path: String,
    pub absolute_path: String,
    pub is_dir: bool,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
#[allow(dead_code)]
pub struct CreateQuestRequest {
    pub workspace_id: String,
    pub name: String,
}

fn list_files_recursive(dir: &Path, base: &Path, depth: u32, files: &mut Vec<WorkspaceFileInfo>) {
    if depth > 5 {
        return;
    }
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name == "node_modules" || name == "target" || name == "dist" {
            continue;
        }
        let relative_path = path.strip_prefix(base).unwrap_or(&path).to_string_lossy().to_string();
        let is_dir = path.is_dir();
        files.push(WorkspaceFileInfo {
            name: name.clone(),
            relative_path: relative_path.clone(),
            absolute_path: path.to_string_lossy().to_string(),
            is_dir,
        });
        if is_dir {
            list_files_recursive(&path, base, depth + 1, files);
        }
    }
}

#[tauri::command(rename_all = "camelCase")]
pub async fn list_workspace_files(
    state: State<'_, AppState>,
    agent_id: String,
    keyword: Option<String>,
) -> Result<Res<Vec<WorkspaceFileInfo>>, AppError> {
    let workspaces = state.workspace_info_mapper.select_by_agent_id(&agent_id).await?;
    let mut all_files: Vec<WorkspaceFileInfo> = Vec::new();
    for ws in &workspaces {
        if let Some(ref abs_path) = ws.absolute_path {
            let base = Path::new(abs_path);
            if base.exists() && base.is_dir() {
                list_files_recursive(base, base, 0, &mut all_files);
            }
        }
    }
    let kw = keyword.unwrap_or_default().to_lowercase();
    if !kw.is_empty() {
        all_files.retain(|f| f.name.to_lowercase().contains(&kw) || f.relative_path.to_lowercase().contains(&kw));
    }
    all_files.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    if all_files.len() > 50 {
        all_files.truncate(50);
    }
    Ok(Res::ok(all_files))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn create_workspace(state: State<'_, AppState>, agent_id: String, name: Option<String>, absolute_path: String) -> Result<Res<crab_storage::WorkspaceInfoPo>, AppError> {
    let po = crate::service::workspace::create_workspace(&state, agent_id, name, absolute_path).await?;

    let service = state.code_graph_service.clone();
    let workspace_id = po.id.clone();
    tauri::async_runtime::spawn(async move {
        tracing::info!(workspace_id = %workspace_id, "codegraph: 新建工作区，派发后台全量索引");
        if let Err(e) = service.rebuild_workspace(&workspace_id).await {
            tracing::warn!(workspace_id = %workspace_id, error = %e, "codegraph: 新建工作区全量索引失败");
        }
    });

    Ok(Res::ok(po))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn get_workspace_tree(state: State<'_, AppState>, agent_id: String) -> Result<Res<Vec<WorkspaceTreeNode>>, AppError> {
    let workspaces = state.workspace_info_mapper.select_by_agent_id(&agent_id).await?;
    // QuestInfoMapper 无 select_by_agent_id，从所有 workspace 下查询
    let mut all_quests: Vec<crab_storage::QuestInfoPo> = Vec::new();
    for ws in &workspaces {
        let qs = state.quest_info_mapper.select_by_workspace_id(&ws.id).await?;
        all_quests.extend(qs);
    }
    let mut nodes: Vec<WorkspaceTreeNode> = Vec::new();
    for ws in &workspaces {
        nodes.push(WorkspaceTreeNode { id: ws.id.clone(), name: ws.name.clone(), parent_id: None, r#type: "workspace".into(), absolute_path: ws.absolute_path.clone(), create_time: ws.create_time.clone() });
    }
    for q in &all_quests {
        nodes.push(WorkspaceTreeNode { id: q.id.clone(), name: q.name.clone(), parent_id: Some(q.workspace_id.clone()), r#type: "quest".into(), absolute_path: None, create_time: q.create_time.clone() });
    }
    Ok(Res::ok(nodes))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn create_quest(state: State<'_, AppState>, workspace_id: String, name: String) -> Result<Res<crab_storage::QuestInfoPo>, AppError> {
    let po = crate::service::workspace::create_quest(&state, workspace_id, name).await?;
    Ok(Res::ok(po))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn delete_quest(state: State<'_, AppState>, id: String) -> Result<Res<bool>, AppError> {
    crate::service::workspace::delete_quest(&state, id).await?;
    Ok(Res::ok(true))
}
