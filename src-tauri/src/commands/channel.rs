//! 渠道 Tauri 命令 — 对应 Java: `ChannelController`

use tauri::State;
use crate::config::AppState;
use crate::error::{AppError, Res};

/// 按 ID 查询通道
#[tauri::command(rename_all = "camelCase")]
pub async fn get_channel_by_id(state: State<'_, AppState>, agent_id: String, channel_type: String) -> Result<Res<Option<crab_storage::ChannelPo>>, AppError> {
    let po = state.channel_mapper.select_by_agent_id_and_type(&agent_id, &channel_type).await?;
    Ok(Res::ok(po))
}

/// 查询通道列表
#[tauri::command(rename_all = "camelCase")]
pub async fn list_channels(state: State<'_, AppState>, agent_id: Option<String>) -> Result<Res<Vec<crab_storage::ChannelPo>>, AppError> {
    let aid = agent_id.unwrap_or_else(|| "default".into());
    let channels = state.channel_mapper.select_by_agent_id(&aid).await?;
    Ok(Res::ok(channels))
}
