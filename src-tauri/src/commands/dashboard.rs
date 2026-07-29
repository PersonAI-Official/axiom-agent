//! 仪表盘：告警列表 + 指标时间序列。

use crate::commands::now_ms;
use crate::db;
use crate::state::AppState;
use crate::types::{Alert, MetricPoint};
use tauri::State;

#[tauri::command]
pub fn list_alerts(state: State<'_, AppState>) -> Vec<Alert> {
    state
        .db
        .with_conn(move |c| {
            let mut alerts: Vec<Alert> = Vec::new();

            // 1. 非在线服务器 → 告警
            for s in db::list_servers(c)? {
                if s.status != "online" {
                    let (level, msg) = match s.status.as_str() {
                        "offline" => ("critical", format!("服务器 {} 离线", s.name)),
                        _ => ("warning", format!("服务器 {} 状态异常：{}", s.name, s.status)),
                    };
                    alerts.push(Alert {
                        id: format!("srv-{}", s.id),
                        ts: now_ms(),
                        level: level.to_string(),
                        server: s.name,
                        message: msg,
                    });
                }
            }

            // 2. 审计中 failed/blocked 近 20 条 → 告警
            let failed = db::list_audit_logs(c, None, None, None, Some("failed"), 20)?;
            let blocked = db::list_audit_logs(c, None, None, None, Some("blocked"), 20)?;
            for log in failed.into_iter().chain(blocked.into_iter()) {
                let (level, desc) = match log.status.as_str() {
                    "failed" => ("warning", "执行失败"),
                    _ => ("info", "被安全策略拦截"),
                };
                alerts.push(Alert {
                    id: format!("audit-{}", log.id),
                    ts: log.ts,
                    level: level.to_string(),
                    server: log.server,
                    message: format!("命令 `{}` {}", log.command, desc),
                });
            }

            alerts.sort_by(|a, b| b.ts.cmp(&a.ts));
            alerts.truncate(40);
            Ok(alerts)
        })
        .unwrap_or_else(|e| {
            tracing::error!("list_alerts 失败: {}", e);
            Vec::new()
        })
}

#[tauri::command]
pub fn get_metric_series(state: State<'_, AppState>) -> Vec<MetricPoint> {
    state
        .db
        .with_conn(move |c| {
            let points = db::recent_metric_points(c, 12)?;
            Ok(points
                .into_iter()
                .map(|(ts, cpu, mem, _disk)| {
                    let dt = chrono::DateTime::from_timestamp_millis(ts)
                        .map(|d| d.with_timezone(&chrono::Local));
                    let t = dt
                        .map(|d| d.format("%H:%M").to_string())
                        .unwrap_or_default();
                    MetricPoint {
                        t,
                        cpu,
                        memory: mem,
                        // net 暂不采集，恒为 0
                        net: 0.0,
                    }
                })
                .collect())
        })
        .unwrap_or_else(|e| {
            tracing::error!("get_metric_series 失败: {}", e);
            Vec::new()
        })
}
