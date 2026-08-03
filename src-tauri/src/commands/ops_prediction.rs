//! 预测分析 Tauri 命令 — Sprint 2 任务 2.2 / 2.3
//!
//! 预测结果查询、聚合时序查询（趋势图表用）、手动触发预测、容量建议。

use serde::Serialize;
use tauri::State;

use crate::config::AppState;
use crate::error::{AppError, Res};

// ─── 响应 DTO ────────────────────────────────────────────────

/// 趋势时序点（前端折线图用）
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetricSeriesPoint {
    pub label: String,
    pub avg: f64,
    pub min: f64,
    pub max: f64,
    pub p95: f64,
    pub sample_count: i64,
}

// ─── 预测结果查询 ─────────────────────────────────────────────

/// 查询各服务器某指标最近一次预测结果
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_prediction_list_by_metric(
    state: State<'_, AppState>,
    metric: String,
) -> Result<Res<Vec<crab_storage::OpsPredictionResultPo>>, AppError> {
    let list = state
        .ops_prediction_result_mapper
        .select_latest_by_metric(&metric)
        .await?;
    Ok(Res::ok(list))
}

/// 查询某服务器某指标最近一次预测
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_prediction_get(
    state: State<'_, AppState>,
    server_id: String,
    metric: String,
) -> Result<Res<Option<crab_storage::OpsPredictionResultPo>>, AppError> {
    let po = state
        .ops_prediction_result_mapper
        .select_latest(&server_id, &metric)
        .await?;
    Ok(Res::ok(po))
}

/// 查询全部服务器全部指标最近预测（仪表盘预测预警卡片用）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_prediction_all(
    state: State<'_, AppState>,
) -> Result<Res<Vec<crab_storage::OpsPredictionResultPo>>, AppError> {
    let mut all = Vec::new();
    for metric in ["disk", "cpu", "memory", "net_in", "net_out"] {
        match state
            .ops_prediction_result_mapper
            .select_latest_by_metric(metric)
            .await
        {
            Ok(list) => all.extend(list),
            Err(e) => tracing::warn!(metric, error = %e, "[ops] 查询预测结果失败"),
        }
    }
    Ok(Res::ok(all))
}

// ─── 聚合时序查询（趋势图表用）──────────────────────────────

/// 查询日级聚合时序（趋势标签页日粒度数据）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_metric_daily_series(
    state: State<'_, AppState>,
    server_id: String,
    metric: String,
    from_day: String,
    to_day: String,
) -> Result<Res<Vec<MetricSeriesPoint>>, AppError> {
    let rows = state
        .ops_metric_daily_mapper
        .select_series(&server_id, &metric, &from_day, &to_day)
        .await?;
    let points = rows
        .into_iter()
        .map(|d| MetricSeriesPoint {
            label: d.day,
            avg: d.avg,
            min: d.min,
            max: d.max,
            p95: d.p95,
            sample_count: d.sample_count,
        })
        .collect();
    Ok(Res::ok(points))
}

/// 查询月级聚合时序（从 daily 表按月动态聚合）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_metric_monthly_series(
    state: State<'_, AppState>,
    server_id: String,
    metric: String,
    from_day: String,
    to_day: String,
) -> Result<Res<Vec<MetricSeriesPoint>>, AppError> {
    let rows = state
        .ops_metric_daily_mapper
        .select_monthly_series(&server_id, &metric, &from_day, &to_day)
        .await?;
    let points = rows
        .into_iter()
        .map(|r| MetricSeriesPoint {
            label: r.label,
            avg: r.avg,
            min: r.min,
            max: r.max,
            p95: r.p95,
            sample_count: r.sample_count,
        })
        .collect();
    Ok(Res::ok(points))
}

/// 查询年级聚合时序（从 daily 表按年动态聚合）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_metric_yearly_series(
    state: State<'_, AppState>,
    server_id: String,
    metric: String,
    from_day: String,
    to_day: String,
) -> Result<Res<Vec<MetricSeriesPoint>>, AppError> {
    let rows = state
        .ops_metric_daily_mapper
        .select_yearly_series(&server_id, &metric, &from_day, &to_day)
        .await?;
    let points = rows
        .into_iter()
        .map(|r| MetricSeriesPoint {
            label: r.label,
            avg: r.avg,
            min: r.min,
            max: r.max,
            p95: r.p95,
            sample_count: r.sample_count,
        })
        .collect();
    Ok(Res::ok(points))
}

// ─── 手动触发 ────────────────────────────────────────────────

/// 手动触发全量预测（联调/运维用）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_prediction_run(
    state: State<'_, AppState>,
) -> Result<Res<bool>, AppError> {
    state
        .ops_prediction_engine
        .predict_all()
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?;
    Ok(Res::ok(true))
}

/// 手动触发指标聚合（联调用）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_metric_aggregate_now(
    state: State<'_, AppState>,
) -> Result<Res<bool>, AppError> {
    if let Err(e) = state.ops_metric_aggregator.aggregate_hourly().await {
        tracing::warn!(error = %e, "[ops] 手动小时聚合失败");
    }
    if let Err(e) = state.ops_metric_aggregator.aggregate_daily().await {
        tracing::warn!(error = %e, "[ops] 手动日聚合失败");
    }
    Ok(Res::ok(true))
}

// ─── 容量建议 ────────────────────────────────────────────────

/// AI 容量建议工具：返回各服务器磁盘预测结论，供 AI 调用生成建议
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_analysis_capacity(
    state: State<'_, AppState>,
) -> Result<Res<CapacityAdvice>, AppError> {
    let servers = state.ops_server_mapper.select_all().await?;
    let mut items = Vec::new();
    for srv in &servers {
        if let Ok(Some(pred)) = state
            .ops_prediction_result_mapper
            .select_latest(&srv.id, "disk")
            .await
        {
            if let Some(days) = pred.forecast_days {
                items.push(CapacityItem {
                    server_id: srv.id.clone(),
                    server_name: srv.name.clone(),
                    metric: pred.metric,
                    forecast_days: days,
                    trend: pred.trend,
                    confidence: pred.confidence,
                    suggestion: if days <= 7.0 {
                        format!("{} 磁盘预计 {} 天后耗尽，建议扩容或清理", srv.name, days as i64)
                    } else if days <= 30.0 {
                        format!("{} 磁盘预计 {} 天后耗尽，关注容量", srv.name, days as i64)
                    } else {
                        format!("{} 磁盘容量充足", srv.name)
                    },
                });
            }
        }
    }
    items.sort_by(|a, b| a.forecast_days.partial_cmp(&b.forecast_days).unwrap_or(std::cmp::Ordering::Equal));
    Ok(Res::ok(CapacityAdvice { items }))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapacityItem {
    pub server_id: String,
    pub server_name: String,
    pub metric: String,
    pub forecast_days: f64,
    pub trend: String,
    pub confidence: f64,
    pub suggestion: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapacityAdvice {
    pub items: Vec<CapacityItem>,
}
