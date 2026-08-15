//! 报表与运营统计 Tauri 命令 — Sprint 3 任务 3.2 / 3.3
//!
//! 报表列表 / 详情 / 手动生成 / Excel 导出。

use serde::Serialize;
use tauri::State;

use chrono::Datelike;

use crate::config::AppState;
use crate::error::{AppError, Res};

/// 报表类型常量
const TYPE_DAILY: &str = "daily";
const TYPE_WEEKLY: &str = "weekly";
const TYPE_MONTHLY: &str = "monthly";

// ─── 响应 DTO ────────────────────────────────────────────────

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportVo {
    pub id: String,
    pub r#type: String,
    pub period_start: String,
    pub period_end: String,
    pub data: Option<serde_json::Value>,
    pub created_at: Option<String>,
}

impl From<crab_storage::OpsReportPo> for ReportVo {
    fn from(po: crab_storage::OpsReportPo) -> Self {
        let data = po
            .data_json
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok());
        Self {
            id: po.id,
            r#type: po.r#type,
            period_start: po.period_start,
            period_end: po.period_end,
            data,
            created_at: po.created_at,
        }
    }
}

// ─── 命令 ────────────────────────────────────────────────────

/// 查询报表列表（按类型，时间倒序）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_report_list(
    state: State<'_, AppState>,
    report_type: String,
    limit: Option<i64>,
) -> Result<Res<Vec<ReportVo>>, AppError> {
    let rows = state
        .ops_report_mapper
        .select_by_type(&report_type, limit.unwrap_or(30))
        .await?;
    Ok(Res::ok(rows.into_iter().map(Into::into).collect()))
}

/// 查询报表详情（含 data JSON）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_report_get(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<ReportVo>, AppError> {
    let po = state
        .ops_report_mapper
        .get_by_id(&id)
        .await?
        .ok_or_else(|| AppError::NotFound("报表不存在".into()))?;
    Ok(Res::ok(po.into()))
}

/// 手动生成报表（指定类型与日期；日期格式 YYYY-MM-DD）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_report_generate(
    state: State<'_, AppState>,
    report_type: String,
    date: String,
) -> Result<Res<ReportVo>, AppError> {
    let day = chrono::NaiveDate::parse_from_str(&date, "%Y-%m-%d")
        .map_err(|e| AppError::Validation(format!("日期格式错误: {e}")))?;
    let po = match report_type.as_str() {
        TYPE_DAILY => state.ops_report_engine.generate_daily(day).await,
        TYPE_WEEKLY => {
            let end = day;
            let start = end - chrono::Duration::days(6);
            state
                .ops_report_engine
                .generate_period(TYPE_WEEKLY, start, end)
                .await
        }
        TYPE_MONTHLY => {
            let end = day;
            let start = end.with_day(1).unwrap_or(end);
            state
                .ops_report_engine
                .generate_period(TYPE_MONTHLY, start, end)
                .await
        }
        _ => return Err(AppError::Validation("未知报表类型".into())),
    }
    .map_err(|e| AppError::Internal(e.to_string()))?;
    Ok(Res::ok(po.into()))
}

/// 手动触发告警分析处理报告（后台执行；完成生成 ops_report(type='alert') 并推送
/// `ops_alert_report_generated` 事件，前端据此自动刷新报表列表）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_alert_report_generate(
    state: State<'_, AppState>,
) -> Result<Res<String>, AppError> {
    let engine = state.ops_alert_report_engine.clone();
    tauri::async_runtime::spawn(async move {
        match engine.run_job().await {
            Ok(Some(po)) => {
                tracing::info!(report_id = %po.id, "[ops] 手动触发告警分析处理报告完成")
            }
            Ok(None) => tracing::info!("[ops] 手动触发告警分析处理：无待处理告警"),
            Err(e) => tracing::warn!(error = %e, "[ops] 手动触发告警分析处理失败"),
        }
    });
    Ok(Res::ok("告警分析处理任务已启动，完成后报表列表自动刷新".to_string()))
}

/// 导出报表为 Excel 文件，返回文件路径（前端调用系统打开）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_report_export_excel(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<String>, AppError> {
    use rust_xlsxwriter::{Format, Workbook};

    let po = state
        .ops_report_mapper
        .get_by_id(&id)
        .await?
        .ok_or_else(|| AppError::NotFound("报表不存在".into()))?;
    let data: serde_json::Value = po
        .data_json
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .ok_or_else(|| AppError::Business("报表数据为空".into()))?;

    let mut workbook = Workbook::new();
    let bold = Format::new().set_bold();

    // Sheet1: 概览
    let overview = workbook.add_worksheet();
    overview.set_name("概览")?;
    overview.write_string_with_format(0, 0, "报表类型", &bold)?;
    overview.write_string(0, 1, &po.r#type)?;
    overview.write_string_with_format(1, 0, "周期起", &bold)?;
    overview.write_string(1, 1, &po.period_start)?;
    overview.write_string_with_format(2, 0, "周期止", &bold)?;
    overview.write_string(2, 1, &po.period_end)?;
    if let Some(ov) = data.get("overview") {
        let mut row = 4u32;
        overview.write_string_with_format(row, 0, "运营概览", &bold)?;
        row += 1;
        if let Some(obj) = ov.as_object() {
            for (k, v) in obj {
                overview.write_string(row, 0, k)?;
                overview.write_string(row, 1, &v.to_string())?;
                row += 1;
            }
        }
    }

    // Sheet2: SLA
    let sla = workbook.add_worksheet();
    sla.set_name("SLA统计")?;
    sla.write_string_with_format(0, 0, "服务器", &bold)?;
    sla.write_string_with_format(0, 1, "可用率%", &bold)?;
    sla.write_string_with_format(0, 2, "告警数", &bold)?;
    sla.write_string_with_format(0, 3, "MTTR(分钟)", &bold)?;
    if let Some(arr) = data.get("sla").and_then(|v| v.as_array()) {
        for (i, item) in arr.iter().enumerate() {
            let r = (i + 1) as u32;
            sla.write_string(r, 0, item["serverName"].as_str().unwrap_or(""))?;
            sla.write_number(r, 1, item["availability"].as_f64().unwrap_or(0.0))?;
            sla.write_number(r, 2, item["alertCount"].as_f64().unwrap_or(0.0))?;
            if let Some(mttr) = item["mttrMin"].as_f64() {
                sla.write_number(r, 3, mttr)?;
            } else {
                sla.write_string(r, 3, "-")?;
            }
        }
    }

    // Sheet3: 操作热度
    let heat = workbook.add_worksheet();
    heat.set_name("操作热度")?;
    heat.write_string_with_format(0, 0, "TOP 命令", &bold)?;
    heat.write_string_with_format(0, 1, "次数", &bold)?;
    if let Some(cmds) = data
        .get("operationHeat")
        .and_then(|v| v.get("topCommands"))
        .and_then(|v| v.as_array())
    {
        for (i, item) in cmds.iter().enumerate() {
            let r = (i + 1) as u32;
            heat.write_string(r, 0, item["command"].as_str().unwrap_or(""))?;
            heat.write_number(r, 1, item["count"].as_f64().unwrap_or(0.0))?;
        }
    }
    let heat_row = data
        .get("operationHeat")
        .and_then(|v| v.get("topCommands"))
        .and_then(|v| v.as_array())
        .map(|a| a.len() as u32 + 2)
        .unwrap_or(2);
    heat.write_string_with_format(heat_row, 0, "告警最多服务器", &bold)?;
    heat.write_string_with_format(heat_row, 1, "告警数", &bold)?;
    if let Some(srvs) = data
        .get("operationHeat")
        .and_then(|v| v.get("topAlertServers"))
        .and_then(|v| v.as_array())
    {
        for (i, item) in srvs.iter().enumerate() {
            let r = heat_row + 1 + i as u32;
            heat.write_string(r, 0, item["serverName"].as_str().unwrap_or(""))?;
            heat.write_number(r, 1, item["alertCount"].as_f64().unwrap_or(0.0))?;
        }
    }

    // Sheet4: 告警趋势
    let trend = workbook.add_worksheet();
    trend.set_name("告警趋势")?;
    trend.write_string_with_format(0, 0, "日期", &bold)?;
    trend.write_string_with_format(0, 1, "告警数", &bold)?;
    if let Some(obj) = data.get("alertTrend").and_then(|v| v.as_object()) {
        let mut sorted: Vec<(&String, &serde_json::Value)> = obj.iter().collect();
        sorted.sort_by(|a, b| a.0.cmp(b.0));
        for (i, (day, count)) in sorted.iter().enumerate() {
            let r = (i + 1) as u32;
            trend.write_string(r, 0, day.as_str())?;
            trend.write_number(r, 1, count.as_f64().unwrap_or(0.0))?;
        }
    }

    // 写入文件
    let export_dir = state.data_dir.join("exports");
    let _ = std::fs::create_dir_all(&export_dir);
    let file_name = format!(
        "report_{}_{}_{}.xlsx",
        po.r#type, po.period_start, po.id.get(..8).unwrap_or("report")
    );
    let file_path = export_dir.join(&file_name);
    workbook.save(&file_path).map_err(|e| {
        AppError::Internal(format!("导出 Excel 失败: {e}"))
    })?;

    Ok(Res::ok(file_path.to_string_lossy().to_string()))
}

/// 导出告警分析报告内容为 Markdown 文件到用户指定路径，返回文件路径（前端调用系统打开）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_report_export_markdown(
    state: State<'_, AppState>,
    id: String,
    save_path: String,
) -> Result<Res<String>, AppError> {
    let po = state
        .ops_report_mapper
        .get_by_id(&id)
        .await?
        .ok_or_else(|| AppError::NotFound("报表不存在".into()))?;
    let data: serde_json::Value = po
        .data_json
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .ok_or_else(|| AppError::Business("报表数据为空".into()))?;
    let content = data
        .get("content")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::Business("报表内容为空".into()))?;

    let mut md = format!("# 告警分析报告（{} ~ {}）\n\n", po.period_start, po.period_end);
    if let Some(summary) = data.get("summary") {
        let total = summary["total"].as_i64().unwrap_or(0);
        let handled = summary["handled"].as_i64().unwrap_or(0);
        let skipped = summary["skipped"].as_i64().unwrap_or(0);
        let failed = summary["failed"].as_i64().unwrap_or(0);
        let mode = if data.get("mode").and_then(|v| v.as_str()) == Some("auto") {
            "自动处理"
        } else {
            "仅分析"
        };
        md.push_str(&format!(
            "> 共 {total} 条，已处理 {handled} / 重复跳过 {skipped} / 失败 {failed}，模式：{mode}\n\n"
        ));
    }
    md.push_str(content);
    md.push('\n');

    let file_path = std::path::PathBuf::from(&save_path);
    if let Some(parent) = file_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| AppError::Internal(format!("创建导出目录失败: {e}")))?;
        }
    }
    std::fs::write(&file_path, md)
        .map_err(|e| AppError::Internal(format!("导出 Markdown 失败: {e}")))?;

    Ok(Res::ok(file_path.to_string_lossy().to_string()))
}
