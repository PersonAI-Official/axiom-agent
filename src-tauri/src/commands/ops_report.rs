//! 报表与运营统计 Tauri 命令 — Sprint 3 任务 3.2 / 3.3
//!
//! 报表列表 / 详情 / 手动生成 / Excel 导出。

use serde::Serialize;
use tauri::State;

use chrono::Datelike;

use crate::config::ops_alert_report::{TYPE_ALERT, TYPE_DB_ALERT};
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

/// 根据服务器 ID 反查名称与 IP（host），查询失败时名称回退为服务器 ID、IP 为 None
async fn server_label(state: &AppState, server_id: &str) -> (String, Option<String>) {
    match state.ops_server_mapper.get_by_id(server_id).await {
        Ok(Some(server)) => (server.name, Some(server.host)),
        _ => (server_id.to_string(), None),
    }
}

/// 根据数据源 ID 反查（名称 / db_type / 库名），§5.3b 数据源告警报告原始告警卡展示用；
/// 查询失败时名称回退为数据源 ID
async fn datasource_label(
    state: &AppState,
    datasource_id: &str,
) -> (String, Option<String>, Option<String>) {
    match state.ops_datasource_mapper.get_by_id(datasource_id).await {
        Ok(Some(ds)) => (ds.name, Some(ds.db_type), Some(ds.database)),
        _ => (datasource_id.to_string(), None, None),
    }
}

/// Excel 数据库指标 Sheet 辅助：可空指标写数值，None（周期内未采集）写 "-"，
/// 与 SLA 表 MTTR 列的空值处理一致
fn write_opt_metric(
    sheet: &mut rust_xlsxwriter::Worksheet,
    row: u32,
    col: u16,
    v: &serde_json::Value,
) -> Result<(), AppError> {
    match v.as_f64() {
        Some(n) => {
            sheet.write_number(row, col, n)?;
        }
        None => {
            sheet.write_string(row, col, "-")?;
        }
    }
    Ok(())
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

/// 组装报告 VO（含 data JSON；告警分析类报告附上来源告警的原始告警内容）
async fn build_report_vo(state: &AppState, id: &str) -> Result<ReportVo, AppError> {
    let po = state
        .ops_report_mapper
        .get_by_id(id)
        .await?
        .ok_or_else(|| AppError::NotFound("报表不存在".into()))?;

    let mut vo: ReportVo = po.clone().into();

    // 告警分析报告：附上来源告警的原始告警内容（经 ops_alert_report 关联反查），
    // 供前端在分析结果之前展示原始告警。
    // §5.3b：db_alert 报告的 alert.server_id 即 datasource_id，反查数据源名 + db_type/库名。
    if po.r#type == TYPE_ALERT || po.r#type == TYPE_DB_ALERT {
        let is_db = po.r#type == TYPE_DB_ALERT;
        let alert_ids = state
            .ops_alert_report_mapper
            .select_alert_ids_by_report(&po.id)
            .await?;
        let mut alerts = Vec::with_capacity(alert_ids.len());
        for alert_id in alert_ids {
            let Some(alert) = state.ops_alert_mapper.get_by_id(&alert_id).await? else {
                continue;
            };
            let (server_name, server_ip, db_type, database) = if is_db {
                let (name, db_type, database) = datasource_label(&state, &alert.server_id).await;
                (name, None, db_type, database)
            } else {
                let (name, ip) = server_label(&state, &alert.server_id).await;
                (name, ip, None, None)
            };
            alerts.push(serde_json::json!({
                "id": alert.id,
                "serverId": alert.server_id,
                "serverName": server_name,
                "serverIp": server_ip,
                "dbType": db_type,
                "database": database,
                "level": alert.level,
                "message": alert.message,
                "resolved": alert.resolved,
                "analyzeStatus": alert.analyze_status,
                "analysis": alert.analysis,
                "createTime": alert.create_time,
            }));
        }
        let mut data = vo.data.take().unwrap_or_else(|| serde_json::json!({}));
        if let Some(obj) = data.as_object_mut() {
            obj.insert("alerts".to_string(), serde_json::json!(alerts));
        }
        vo.data = Some(data);
    }

    Ok(vo)
}

/// 查询报表详情（含 data JSON）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_report_get(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<ReportVo>, AppError> {
    Ok(Res::ok(build_report_vo(&state, &id).await?))
}

/// 按告警 ID 反查最新一份告警分析报告（告警详情抽屉「分析处理报告」精确跳转）；
/// 该告警尚未生成报告（排查未完成/失败）时返回 None，前端回落按日期定位
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_alert_report_by_alert(
    state: State<'_, AppState>,
    alert_id: String,
) -> Result<Res<Option<ReportVo>>, AppError> {
    let ids = state
        .ops_alert_report_mapper
        .select_report_ids_by_alert(&alert_id)
        .await?;
    match ids.first() {
        Some(id) => Ok(Res::ok(Some(build_report_vo(&state, id).await?))),
        None => Ok(Res::ok(None)),
    }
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

    // Sheet5: 数据库指标（日报/周报/月报的 databaseMetrics 区块；告警分析报告无此区块）
    let db_sheet = workbook.add_worksheet();
    db_sheet.set_name("数据库指标")?;
    let db_headers = [
        "数据源",
        "类型",
        "库名",
        "状态",
        "平均QPS",
        "峰值QPS",
        "平均TPS",
        "峰值TPS",
        "慢查询峰值",
        "连接使用率均值%",
        "连接使用率峰值%",
        "缓冲池命中率%",
        "主从延迟峰值s",
        "死锁峰值",
        "回滚率峰值%",
        "数据大小MB",
        "告警数",
    ];
    for (col, h) in db_headers.iter().enumerate() {
        db_sheet.write_string_with_format(0, col as u16, *h, &bold)?;
    }
    if let Some(arr) = data
        .get("databaseMetrics")
        .and_then(|v| v.get("datasources"))
        .and_then(|v| v.as_array())
    {
        for (i, item) in arr.iter().enumerate() {
            let r = (i + 1) as u32;
            db_sheet.write_string(r, 0, item["name"].as_str().unwrap_or(""))?;
            db_sheet.write_string(r, 1, item["dbType"].as_str().unwrap_or(""))?;
            db_sheet.write_string(r, 2, item["database"].as_str().unwrap_or(""))?;
            db_sheet.write_string(r, 3, item["status"].as_str().unwrap_or(""))?;
            write_opt_metric(db_sheet, r, 4, &item["avgQps"])?;
            write_opt_metric(db_sheet, r, 5, &item["maxQps"])?;
            write_opt_metric(db_sheet, r, 6, &item["avgTps"])?;
            write_opt_metric(db_sheet, r, 7, &item["maxTps"])?;
            write_opt_metric(db_sheet, r, 8, &item["slowQueriesMax"])?;
            write_opt_metric(db_sheet, r, 9, &item["connUsedPctAvg"])?;
            write_opt_metric(db_sheet, r, 10, &item["connUsedPctMax"])?;
            write_opt_metric(db_sheet, r, 11, &item["bufferPoolHitRatioAvg"])?;
            write_opt_metric(db_sheet, r, 12, &item["replLagSecMax"])?;
            write_opt_metric(db_sheet, r, 13, &item["deadlocksMax"])?;
            write_opt_metric(db_sheet, r, 14, &item["rollbackRateMax"])?;
            write_opt_metric(db_sheet, r, 15, &item["dataSizeMb"])?;
            db_sheet.write_number(r, 16, item["alertCount"].as_f64().unwrap_or(0.0))?;
        }
    }

    // 写入文件
    let export_dir = state.data_dir.join("exports");
    let _ = std::fs::create_dir_all(&export_dir);
    let file_name = format!(
        "report_{}_{}_{}.xlsx",
        po.r#type,
        po.period_start,
        po.id.get(..8).unwrap_or("report")
    );
    let file_path = export_dir.join(&file_name);
    workbook
        .save(&file_path)
        .map_err(|e| AppError::Internal(format!("导出 Excel 失败: {e}")))?;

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

    // 告警分析报告正文即智能体最终回答，导出原文；并在分析结果前附上原始告警内容
    let mut md = String::new();
    if po.r#type == TYPE_ALERT || po.r#type == TYPE_DB_ALERT {
        let is_db = po.r#type == TYPE_DB_ALERT;
        let alert_ids = state
            .ops_alert_report_mapper
            .select_alert_ids_by_report(&po.id)
            .await?;
        if !alert_ids.is_empty() {
            md.push_str("## 原始告警\n\n");
            for alert_id in alert_ids {
                let Some(alert) = state.ops_alert_mapper.get_by_id(&alert_id).await? else {
                    continue;
                };
                let level_label = match alert.level.as_str() {
                    "critical" => "严重",
                    "warning" => "警告",
                    "info" => "提示",
                    other => other,
                };
                let resolved_label = if alert.resolved == 1 {
                    "已恢复"
                } else {
                    "未恢复"
                };
                if is_db {
                    // §5.3b：db_alert 报告的 alert.server_id 即 datasource_id
                    let (ds_name, db_type, database) =
                        datasource_label(&state, &alert.server_id).await;
                    md.push_str(&format!("- **数据源**：{ds_name}\n"));
                    let db_detail = [db_type, database]
                        .into_iter()
                        .flatten()
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join(" / ");
                    if !db_detail.is_empty() {
                        md.push_str(&format!("- **类型/库名**：{db_detail}\n"));
                    }
                } else {
                    let (server_name, server_ip) = server_label(&state, &alert.server_id).await;
                    md.push_str(&format!("- **服务器**：{server_name}\n"));
                    if let Some(ip) = server_ip.as_deref().filter(|s| !s.is_empty()) {
                        md.push_str(&format!("- **服务器IP**：{ip}\n"));
                    }
                }
                md.push_str(&format!("- **级别**：{level_label}\n"));
                if let Some(t) = &alert.create_time {
                    md.push_str(&format!("- **时间**：{t}\n"));
                }
                md.push_str(&format!("- **状态**：{resolved_label}\n"));
                md.push_str(&format!("- **告警内容**：{}\n\n", alert.message));
            }
        }
    }
    md.push_str("## 分析结果\n\n");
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
