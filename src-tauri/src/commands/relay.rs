//! 移动端中继配置 Tauri 命令

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::config::AppState;
use crate::error::{AppError, Res};

/// 中继配置 VO
#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct RelayConfigVo {
    pub enabled: Option<bool>,
    pub device_name: Option<String>,
}

/// 中继状态 VO
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct RelayStatusVo {
    pub enabled: bool,
    pub connected: bool,
    pub server_url: String,
    pub client_id: String,
    pub device_name: String,
}

/// 配置键
const CONFIG_KEY_RELAY_ENABLED: &str = "relayEnabled";
const CONFIG_KEY_RELAY_DEVICE_NAME: &str = "relayDeviceName";

/// 获取移动端中继配置
#[tauri::command(rename_all = "camelCase")]
pub async fn get_relay_config(state: State<'_, AppState>) -> Result<Res<RelayConfigVo>, AppError> {
    let enabled = state
        .get_config_value(CONFIG_KEY_RELAY_ENABLED)
        .await
        .map(|v| v == "true")
        .unwrap_or(false);
    let device_name = state
        .get_config_value(CONFIG_KEY_RELAY_DEVICE_NAME)
        .await
        .unwrap_or_default();
    Ok(Res::ok(RelayConfigVo {
        enabled: Some(enabled),
        device_name: Some(device_name),
    }))
}

/// 更新移动端中继配置（并按需启停连接）
#[tauri::command(rename_all = "camelCase")]
pub async fn update_relay_config(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    config: RelayConfigVo,
) -> Result<Res<bool>, AppError> {
    let enabled = config.enabled.unwrap_or(false);
    let device_name = config.device_name.unwrap_or_default();

    // 持久化到 system_config
    upsert_sys_config(&state, CONFIG_KEY_RELAY_ENABLED, &enabled.to_string()).await?;
    upsert_sys_config(&state, CONFIG_KEY_RELAY_DEVICE_NAME, &device_name).await?;
    state.refresh_config_cache().await;

    // 应用配置变更（启停 / 重启）
    let run_data = state.extract_run_data();
    state
        .relay_runtime
        .update_config(app, run_data, enabled, &device_name)
        .await;

    Ok(Res::ok(true))
}

/// 查询中继连接状态
#[tauri::command(rename_all = "camelCase")]
pub async fn get_relay_status(state: State<'_, AppState>) -> Result<Res<RelayStatusVo>, AppError> {
    let run_data = state.extract_run_data();
    let status = state.relay_runtime.status(&run_data).await;
    Ok(Res::ok(RelayStatusVo {
        enabled: status.enabled,
        connected: status.connected,
        server_url: status.server_url,
        client_id: status.client_id,
        device_name: status.device_name,
    }))
}

/// 写入或更新 system_config 键值
async fn upsert_sys_config(state: &AppState, key: &str, value: &str) -> Result<(), AppError> {
    let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
    if let Some(mut po) = state.system_config_mapper.select_by_key(key).await? {
        po.config_value = Some(value.to_string());
        po.update_time = Some(now);
        state.system_config_mapper.update(&po).await?;
    } else {
        let po = crab_storage::SystemConfigPo {
            id: uuid::Uuid::new_v4().to_string(),
            config_key: key.to_string(),
            config_value: Some(value.to_string()),
            config_desc: None,
            create_time: Some(now.clone()),
            update_time: Some(now),
        };
        state.system_config_mapper.insert(&po).await?;
    }
    Ok(())
}
