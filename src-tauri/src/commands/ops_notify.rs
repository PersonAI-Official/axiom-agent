//! 通知渠道管理 Tauri 命令 — Sprint 1 任务 1.2
//!
//! 通知渠道 CRUD / 测试 / 通知记录查询 / 服务器级渠道配置。
//! 对应前端「设置 → 通知」页面与服务器详情页的渠道多选字段。

use serde::Deserialize;
use tauri::State;

use crate::config::AppState;
use crate::error::{AppError, Res};

// ─── 请求 / 响应 DTO ──────────────────────────────────────────

/// 新增通知渠道请求
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateNotifyChannelRequest {
    pub name: String,
    /// desktop / webhook / email / relay
    pub channel_type: String,
    /// JSON 配置字符串（按 channel_type 解释）
    pub config: Option<String>,
    pub enabled: Option<bool>,
    pub rate_limit_per_min: Option<i64>,
    /// 静默时段 JSON 数组字符串 `[{"start":"HH:MM","end":"HH:MM"}]`
    pub silent_periods: Option<String>,
}

/// 更新通知渠道请求
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateNotifyChannelRequest {
    pub id: String,
    pub name: Option<String>,
    pub channel_type: Option<String>,
    pub config: Option<String>,
    pub enabled: Option<bool>,
    pub rate_limit_per_min: Option<i64>,
    pub silent_periods: Option<String>,
}

/// 测试通知渠道请求
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestNotifyChannelRequest {
    /// 渠道类型（desktop / webhook / email / relay）
    pub channel_type: String,
    /// JSON 配置字符串（使用前端表单当前值，不落库）
    pub config: Option<String>,
}

// ─── 通知渠道 CRUD ────────────────────────────────────────────

/// 查询全部通知渠道
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_notify_channel_list(
    state: State<'_, AppState>,
) -> Result<Res<Vec<crab_storage::OpsNotifyChannelPo>>, AppError> {
    let channels = state.ops_notify_channel_mapper.select_all().await?;
    Ok(Res::ok(channels))
}

/// 新增通知渠道
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_notify_channel_create(
    state: State<'_, AppState>,
    req: CreateNotifyChannelRequest,
) -> Result<Res<crab_storage::OpsNotifyChannelPo>, AppError> {
    // 输入校验
    let name = req.name.trim().to_string();
    if name.is_empty() {
        return Err(AppError::Business("渠道名称不能为空".into()));
    }
    let channel_type = req.channel_type.trim().to_string();
    if !matches!(
        channel_type.as_str(),
        "desktop" | "webhook" | "email" | "relay"
    ) {
        return Err(AppError::Business(format!(
            "未知渠道类型: {channel_type}（仅支持 desktop/webhook/email/relay）"
        )));
    }
    if let Some(config) = &req.config {
        if !config.trim().is_empty() {
            serde_json::from_str::<serde_json::Value>(config)
                .map_err(|e| AppError::Business(format!("配置 JSON 解析失败: {e}")))?;
        }
    }
    let rate_limit = req.rate_limit_per_min.unwrap_or(10);
    if rate_limit <= 0 {
        return Err(AppError::Business("每分钟限流必须大于 0".into()));
    }

    let po = crab_storage::OpsNotifyChannelPo {
        id: uuid::Uuid::new_v4().to_string(),
        name,
        channel_type,
        config: req.config,
        enabled: req.enabled.unwrap_or(true),
        rate_limit_per_min: rate_limit,
        silent_periods: req.silent_periods,
        create_time: None,
        update_time: None,
    };
    state.ops_notify_channel_mapper.insert(&po).await?;
    Ok(Res::ok(po))
}

/// 更新通知渠道
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_notify_channel_update(
    state: State<'_, AppState>,
    req: UpdateNotifyChannelRequest,
) -> Result<Res<crab_storage::OpsNotifyChannelPo>, AppError> {
    let mut po = state
        .ops_notify_channel_mapper
        .get_by_id(&req.id)
        .await?
        .ok_or_else(|| AppError::NotFound("通知渠道不存在".into()))?;
    if let Some(name) = req.name {
        po.name = name.trim().to_string();
    }
    if let Some(ct) = req.channel_type {
        po.channel_type = ct;
    }
    if let Some(config) = req.config {
        po.config = Some(config);
    }
    if let Some(enabled) = req.enabled {
        po.enabled = enabled;
    }
    if let Some(rate) = req.rate_limit_per_min {
        po.rate_limit_per_min = rate;
    }
    if let Some(silent) = req.silent_periods {
        po.silent_periods = Some(silent);
    }
    state.ops_notify_channel_mapper.update(&po).await?;
    Ok(Res::ok(po))
}

/// 启用/停用通知渠道
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_notify_channel_set_enabled(
    state: State<'_, AppState>,
    id: String,
    enabled: bool,
) -> Result<Res<bool>, AppError> {
    state.ops_notify_channel_mapper.set_enabled(&id, enabled).await?;
    Ok(Res::ok(true))
}

/// 删除通知渠道
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_notify_channel_delete(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<bool>, AppError> {
    state.ops_notify_channel_mapper.delete(&id).await?;
    Ok(Res::ok(true))
}

/// 测试通知渠道（不落库，直接用前端传入的配置发送一条测试通知）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_notify_channel_test(
    state: State<'_, AppState>,
    req: TestNotifyChannelRequest,
) -> Result<Res<bool>, AppError> {
    let config_json = req.config.as_deref().unwrap_or("");
    state
        .notify_dispatcher
        .test_channel(&req.channel_type, config_json)
        .await
        .map_err(AppError::Business)?;
    Ok(Res::ok(true))
}

// ─── 通知记录查询 ─────────────────────────────────────────────

/// 通知记录分页查询（按渠道，时间倒序）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_notify_log_list(
    state: State<'_, AppState>,
    channel_id: String,
    limit: Option<i64>,
    offset: Option<i64>,
) -> Result<Res<Vec<crab_storage::OpsNotifyLogPo>>, AppError> {
    let logs = state
        .ops_notify_log_mapper
        .select_by_channel(&channel_id, limit.unwrap_or(50), offset.unwrap_or(0))
        .await?;
    Ok(Res::ok(logs))
}

/// 按告警 ID 查询通知记录
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_notify_log_by_alert(
    state: State<'_, AppState>,
    alert_id: String,
) -> Result<Res<Vec<crab_storage::OpsNotifyLogPo>>, AppError> {
    let logs = state.ops_notify_log_mapper.select_by_alert(&alert_id).await?;
    Ok(Res::ok(logs))
}

// ─── 服务器级通知渠道配置 ─────────────────────────────────────

/// 更新服务器的通知渠道配置（覆盖全局默认）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_server_update_notify_channels(
    state: State<'_, AppState>,
    id: String,
    // 渠道 ID 列表（空数组表示继承全局配置）
    channel_ids: Vec<String>,
) -> Result<Res<bool>, AppError> {
    let json = if channel_ids.is_empty() {
        String::new()
    } else {
        serde_json::to_string(&channel_ids)
            .map_err(|e| AppError::Business(format!("序列化渠道 ID 列表失败: {e}")))?
    };
    state
        .ops_server_mapper
        .update_notify_channels(&id, &json)
        .await?;
    Ok(Res::ok(true))
}
