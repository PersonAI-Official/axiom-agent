//! 密钥管理 Tauri 命令 — 对应 Java: `SecretKeyController` + `SecretKeyManager`

use serde::Serialize;
use tauri::State;
use crate::config::AppState;
use crate::error::{AppError, Res};

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct SecretKeyListVo {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub create_time: Option<String>,
}

#[tauri::command(rename_all = "camelCase")]
pub async fn add_secret_key(state: State<'_, AppState>, name: String, content: String, description: Option<String>) -> Result<Res<String>, AppError> {
    if !name.chars().all(|c| c.is_ascii_alphabetic() || c == '_') { return Err(AppError::Validation("密钥名称仅允许英文字母和下划线".into())); }
    let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let id = uuid::Uuid::new_v4().to_string().replace("-", "");
    let po = crab_storage::SecretKeyPo { id: id.clone(), name: name.clone(), content, description, create_time: Some(now.clone()), update_time: Some(now) };
    state.secret_key_mapper.insert(&po).await?;
    Ok(Res::ok(id))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn update_secret_key_basic(state: State<'_, AppState>, id: String, name: Option<String>, description: Option<String>) -> Result<Res<bool>, AppError> {
    let mut po = state.secret_key_mapper.list(100).await?.into_iter().find(|p| p.id == id).ok_or_else(|| AppError::NotFound("密钥不存在".into()))?;
    if let Some(n) = name {
        if !n.chars().all(|c| c.is_ascii_alphabetic() || c == '_') { return Err(AppError::Validation("密钥名称仅允许英文字母和下划线".into())); }
        po.name = n;
    }
    if let Some(d) = description { po.description = Some(d); }
    po.update_time = Some(chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string());
    state.secret_key_mapper.update(&po).await?;
    Ok(Res::ok(true))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn update_secret_key_content(state: State<'_, AppState>, id: String, content: String) -> Result<Res<bool>, AppError> {
    let mut po = state.secret_key_mapper.list(100).await?.into_iter().find(|p| p.id == id).ok_or_else(|| AppError::NotFound("密钥不存在".into()))?;
    po.content = content;
    po.update_time = Some(chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string());
    state.secret_key_mapper.update(&po).await?;
    Ok(Res::ok(true))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn delete_secret_key(state: State<'_, AppState>, id: String) -> Result<Res<bool>, AppError> {
    let _ = state.secret_key_mapper.list(100).await?.into_iter().find(|p| p.id == id).ok_or_else(|| AppError::NotFound("密钥不存在".into()))?;
    state.secret_key_mapper.delete(&id).await?;
    Ok(Res::ok(true))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn list_secret_keys(state: State<'_, AppState>) -> Result<Res<Vec<SecretKeyListVo>>, AppError> {
    let keys = state.secret_key_mapper.list(100).await?;
    let list = keys.into_iter().map(|po| SecretKeyListVo { id: po.id, name: po.name, description: po.description, create_time: po.create_time }).collect();
    Ok(Res::ok(list))
}
