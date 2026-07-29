//! 应用设置：settings 表 key-value 存储。

use crate::db::{self, Db};
use crate::types::Settings;
use rusqlite::Connection;
use tauri::State;
use crate::state::AppState;

const KEY_BASE_URL: &str = "llm_base_url";
const KEY_API_KEY: &str = "llm_api_key";
const KEY_MODEL: &str = "llm_model";
const KEY_TIMEOUT: &str = "exec_timeout_secs";

pub fn load_settings(conn: &Connection) -> Settings {
    let defaults = Settings::default();
    Settings {
        llm_base_url: db::get_setting(conn, KEY_BASE_URL).unwrap_or(defaults.llm_base_url),
        llm_api_key: db::get_setting(conn, KEY_API_KEY).unwrap_or(defaults.llm_api_key),
        llm_model: db::get_setting(conn, KEY_MODEL).unwrap_or(defaults.llm_model),
        exec_timeout_secs: db::get_setting(conn, KEY_TIMEOUT)
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(defaults.exec_timeout_secs),
    }
}

/// 异步加载（供其他命令模块复用）
pub async fn load_settings_with(db: &Db) -> Settings {
    db.call(|c| Ok(load_settings(c)))
        .await
        .unwrap_or_default()
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Settings {
    state
        .db
        .with_conn(|c| Ok(load_settings(c)))
        .unwrap_or_else(|e| {
            tracing::error!("get_settings 失败: {}", e);
            Settings::default()
        })
}

#[tauri::command]
pub async fn update_settings(state: State<'_, AppState>, settings: Settings) -> Result<(), String> {
    state
        .db
        .call(move |c| {
            db::set_setting(c, KEY_BASE_URL, &settings.llm_base_url)?;
            db::set_setting(c, KEY_API_KEY, &settings.llm_api_key)?;
            db::set_setting(c, KEY_MODEL, &settings.llm_model)?;
            db::set_setting(c, KEY_TIMEOUT, &settings.exec_timeout_secs.to_string())
        })
        .await
}
