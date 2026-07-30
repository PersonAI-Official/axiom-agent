//! 创建智能体命令

use tauri::State;

use crate::config::AppState;
use crate::error::{AppError, Res};

use super::CreateAgentRequest;

/// 创建智能体（对应 `POST /api/agent/create`）
#[tauri::command(rename_all = "camelCase")]
pub async fn create_agent(
    state: State<'_, AppState>,
    req: CreateAgentRequest,
) -> Result<Res<String>, AppError> {
    let agent_id = crate::service::agent::create_agent(
        &state,
        req.role_name,
        req.description,
        req.is_custom,
        req.skip_init,
        None,
        None,
    )
    .await?;

    Ok(Res::ok(agent_id))
}
