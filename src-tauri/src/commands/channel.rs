//! 渠道 Tauri 命令 — 对应 Java: `ChannelController`

use tauri::State;
use crate::config::AppState;
use crate::error::{AppError, Res};

#[tauri::command(rename_all = "camelCase")]
pub async fn get_channel_by_id(state: State<'_, AppState>, channel_type: String) -> Result<Res<Option<crab_storage::ChannelPo>>, AppError> {
    let po = state.channel_mapper.select_by_type(&channel_type).await?;
    Ok(Res::ok(po))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn list_channels(state: State<'_, AppState>) -> Result<Res<Vec<crab_storage::ChannelPo>>, AppError> {
    let channels = state.channel_mapper.select_all().await?;
    Ok(Res::ok(channels))
}
