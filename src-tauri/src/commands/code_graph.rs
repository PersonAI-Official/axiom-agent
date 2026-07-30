//! 代码知识图谱 Tauri 命令
//!
//! 对应前端「代码图谱」管理入口：手动重建、查询索引状态。
//! AI 侧的重建通过 codeRebuildGraph 工具经 CodeGraphHandler 触发，不走此模块。

use tauri::State;

use crate::config::AppState;
use crate::error::{AppError, Res};

/// 触发工作区代码图谱全量重建
///
/// 异步派发、立即返回；同一 workspace 的并发重建由 CodeGraphService 内部互斥锁串行化。
#[tauri::command(rename_all = "camelCase")]
pub async fn reindex_workspace(
    state: State<'_, AppState>,
    workspace_id: String,
) -> Result<Res<bool>, AppError> {
    let service = state.code_graph_service.clone();
    // 后台异步执行，不阻塞 IPC
    tauri::async_runtime::spawn(async move {
        if let Err(e) = service.rebuild_workspace(&workspace_id).await {
            tracing::error!(workspace_id = %workspace_id, error = %e, "codegraph: 全量重建失败");
        }
    });
    Ok(Res::ok(true))
}

/// 查询工作区代码图谱索引状态
#[tauri::command(rename_all = "camelCase")]
pub async fn get_code_graph_status(
    state: State<'_, AppState>,
    workspace_id: String,
) -> Result<Res<crate::config::code_graph_service::CodeGraphStatus>, AppError> {
    let status = state
        .code_graph_service
        .workspace_status(&workspace_id)
        .await;
    Ok(Res::ok(status))
}
