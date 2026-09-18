//! 报表引擎（Sprint 3 任务 3.2）
//!
//! - 报表类型：daily / weekly / monthly
//! - 报表数据结构（JSON）：概览 / 告警趋势 / SLA 统计 / 操作热度 / 服务器健康度排名 / 数据库指标
//! - 数据库指标：数据源概览（总数/在线/告警）+ 每数据源周期内 QPS、慢查询、连接使用率、
//!   缓冲池命中率、主从延迟、死锁、回滚率、数据规模等关键指标（取自日聚合表）
//! - 定时生成：日报每日 00:05、周报每周一 00:10、月报每月 1 日 00:15
//!   （时刻分别由 `opsReportDailyTime` / `opsReportWeeklyTime` / `opsReportMonthlyTime`
//!   可配，每轮检查重读、修改即时生效；周报固定周一、月报固定每月 1 日不变）
//! - 存储：`ops_report` 表（type + period_start 幂等）
//! - 数据来源：聚合表 / 告警 / 审计 / 状态日志，统一口径

use std::collections::HashMap;
use std::sync::Arc;

use chrono::Datelike;

use crab_storage::{
    OpsAlertMapper, OpsAlertPo, OpsAuditLogMapper, OpsAuditLogPage, OpsAuditQueryFilter,
    OpsDatasourceMapper, OpsDatasourceMetricDailyMapper, OpsDatasourceMetricDailyPo,
    OpsDatasourcePo, OpsMetricDailyMapper, OpsReportMapper, OpsReportPo, OpsServerMapper,
    OpsServerPo, OpsServerStatusLogMapper, SystemConfigMapper,
};

/// 报表类型
pub const TYPE_DAILY: &str = "daily";
pub const TYPE_WEEKLY: &str = "weekly";
pub const TYPE_MONTHLY: &str = "monthly";

/// 检查节拍（秒）：需小于 1 分钟粒度，避免目标分钟落在两次检查之间被错过
const TICK_SECS: u64 = 60;
/// 日报默认生成时刻
const DEFAULT_DAILY_TIME: &str = "00:05";
/// 周报默认生成时刻
const DEFAULT_WEEKLY_TIME: &str = "00:10";
/// 月报默认生成时刻
const DEFAULT_MONTHLY_TIME: &str = "00:15";

/// 报表引擎
pub struct OpsReportEngine {
    ops_server_mapper: Arc<dyn OpsServerMapper>,
    ops_alert_mapper: Arc<dyn OpsAlertMapper>,
    ops_audit_log_mapper: Arc<dyn OpsAuditLogMapper>,
    ops_server_status_log_mapper: Arc<dyn OpsServerStatusLogMapper>,
    ops_metric_daily_mapper: Arc<dyn OpsMetricDailyMapper>,
    ops_report_mapper: Arc<dyn OpsReportMapper>,
    system_config_mapper: Arc<dyn SystemConfigMapper>,
    ops_datasource_mapper: Arc<dyn OpsDatasourceMapper>,
    ops_datasource_metric_daily_mapper: Arc<dyn OpsDatasourceMetricDailyMapper>,
}

impl OpsReportEngine {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        ops_server_mapper: Arc<dyn OpsServerMapper>,
        ops_alert_mapper: Arc<dyn OpsAlertMapper>,
        ops_audit_log_mapper: Arc<dyn OpsAuditLogMapper>,
        ops_server_status_log_mapper: Arc<dyn OpsServerStatusLogMapper>,
        ops_metric_daily_mapper: Arc<dyn OpsMetricDailyMapper>,
        ops_report_mapper: Arc<dyn OpsReportMapper>,
        system_config_mapper: Arc<dyn SystemConfigMapper>,
        ops_datasource_mapper: Arc<dyn OpsDatasourceMapper>,
        ops_datasource_metric_daily_mapper: Arc<dyn OpsDatasourceMetricDailyMapper>,
    ) -> Self {
        Self {
            ops_server_mapper,
            ops_alert_mapper,
            ops_audit_log_mapper,
            ops_server_status_log_mapper,
            ops_metric_daily_mapper,
            ops_report_mapper,
            system_config_mapper,
            ops_datasource_mapper,
            ops_datasource_metric_daily_mapper,
        }
    }

    /// 后台周期运行：每 60 秒检查一次是否到达生成时点（生成时刻每轮重读配置，即时生效）
    pub async fn run(self: &Arc<Self>) {
        tracing::info!("[ops] 报表引擎已启动");
        // 启动时补生成最近一份日报（避免当日定时点已过；使用等级守卫：报表链路仅高级运行）
        if self.usage_level_advanced().await {
            let today = chrono::Local::now().date_naive() - chrono::Duration::days(1);
            match self.generate_daily(today).await {
                Ok(report) => tracing::info!(report_id = %report.id, "[ops] 启动补生成日报完成"),
                Err(e) => tracing::warn!(error = %e, "[ops] 启动补生成日报失败"),
            }
        }
        loop {
            // 节拍需小于 1 分钟粒度，避免目标分钟落在两次检查之间被错过
            tokio::time::sleep(std::time::Duration::from_secs(TICK_SECS)).await;
            // 使用等级守卫：非高级跳过本轮（等级切换后下一轮生效，无需重启）
            if !self.usage_level_advanced().await {
                continue;
            }
            let now = chrono::Local::now();
            let hhmm = now.format("%H:%M").to_string();
            let weekday = now.weekday();
            let day = now.day();
            let yesterday = now.date_naive() - chrono::Duration::days(1);
            // 每轮重读生成时刻配置（HH:MM，解析失败回退默认）
            let daily_time = self
                .read_hhmm_config("opsReportDailyTime", DEFAULT_DAILY_TIME)
                .await;
            let weekly_time = self
                .read_hhmm_config("opsReportWeeklyTime", DEFAULT_WEEKLY_TIME)
                .await;
            let monthly_time = self
                .read_hhmm_config("opsReportMonthlyTime", DEFAULT_MONTHLY_TIME)
                .await;
            // 日报（默认 00:05）
            if hhmm == daily_time {
                match self.generate_daily(yesterday).await {
                    Ok(report) => tracing::info!(report_id = %report.id, "[ops] 日报生成完成"),
                    Err(e) => tracing::warn!(error = %e, "[ops] 日报生成失败"),
                }
            }
            // 周报 周一（默认 00:10）
            if hhmm == weekly_time && weekday == chrono::Weekday::Mon {
                let week_start = yesterday - chrono::Duration::days(6);
                match self.generate_period(TYPE_WEEKLY, week_start, yesterday).await {
                    Ok(report) => tracing::info!(report_id = %report.id, "[ops] 周报生成完成"),
                    Err(e) => tracing::warn!(error = %e, "[ops] 周报生成失败"),
                }
            }
            // 月报 每月 1 日（默认 00:15）
            if hhmm == monthly_time && day == 1 {
                let prev = now.date_naive() - chrono::Duration::days(1);
                let month_start = prev
                    .with_day(1)
                    .unwrap_or(prev);
                match self.generate_period(TYPE_MONTHLY, month_start, prev).await {
                    Ok(report) => tracing::info!(report_id = %report.id, "[ops] 月报生成完成"),
                    Err(e) => tracing::warn!(error = %e, "[ops] 月报生成失败"),
                }
            }
        }
    }

    /// 读取 "HH:MM" 格式的时刻配置，缺失或解析失败回退默认值
    async fn read_hhmm_config(&self, key: &str, default: &str) -> String {
        self.system_config_mapper
            .select_by_key(key)
            .await
            .ok()
            .flatten()
            .and_then(|po| po.config_value)
            .map(|v| v.trim().to_string())
            .filter(|v| is_valid_hhmm(v))
            .unwrap_or_else(|| default.to_string())
    }

    /// 当前使用等级是否为高级（报表链路仅高级运行）
    async fn usage_level_advanced(&self) -> bool {
        super::usage_level::read_usage_level(&self.system_config_mapper).await
            == crab_chatagent::UsageLevel::Advanced
    }

    /// 生成单日日报（幂等：同日重复生成覆盖）
    pub async fn generate_daily(&self, day: chrono::NaiveDate) -> crab_storage::Result<OpsReportPo> {
        self.generate_period(TYPE_DAILY, day, day).await
    }

    /// 生成指定类型与周期区间的报表
    pub async fn generate_period(
        &self,
        report_type: &str,
        start: chrono::NaiveDate,
        end: chrono::NaiveDate,
    ) -> crab_storage::Result<OpsReportPo> {
        let period_start = start.format("%Y-%m-%d").to_string();
        let period_end = end.format("%Y-%m-%d").to_string();
        // 周期边界按本地日期解释；库内 create_time 等均为 UTC，比较前须转 UTC
        let from_ts = local_hms_to_utc(start, 0, 0, 0);
        let to_ts = local_hms_to_utc(end, 23, 59, 59);

        let servers = self.ops_server_mapper.select_all().await?;
        let status_logs = self
            .ops_server_status_log_mapper
            .select_all_range(&from_ts, &to_ts)
            .await
            .unwrap_or_default();

        // 告警：通过未解析 + 已解析列表获取（按时间段）；审计获取操作数
        let mut all_alerts = Vec::new();
        for srv in &servers {
            let unresolved = self
                .ops_alert_mapper
                .select_unresolved(Some(&srv.id))
                .await
                .unwrap_or_default();
            let resolved = self
                .ops_alert_mapper
                .select_resolved(Some(&srv.id), 500)
                .await
                .unwrap_or_default();
            all_alerts.extend(unresolved);
            all_alerts.extend(resolved);
        }
        // 按时间段过滤告警（create_time 落在区间内）
        let period_alerts: Vec<_> = all_alerts
            .iter()
            .filter(|a| {
                a.create_time
                    .as_deref()
                    .map(|t| t >= from_ts.as_str() && t <= to_ts.as_str())
                    .unwrap_or(false)
            })
            .cloned()
            .collect();

        // 审计：按时间段分页取（用于操作热度 + 计数）
        let filter = OpsAuditQueryFilter {
            start_time: Some(from_ts.clone()),
            end_time: Some(to_ts.clone()),
            page: 1,
            size: 5000,
            ..Default::default()
        };
        let audit_page: OpsAuditLogPage = self.ops_audit_log_mapper.select_page(&filter).await?;

        // 数据库指标：数据源资产 + 日聚合指标 + 数据源告警（告警复用 ops_alert，
        // server_id 存 datasource_id，与服务器告警分开统计）
        let datasources = self
            .ops_datasource_mapper
            .select_all()
            .await
            .unwrap_or_default();
        let mut db_alerts = Vec::new();
        for ds in &datasources {
            let unresolved = self
                .ops_alert_mapper
                .select_unresolved(Some(&ds.id))
                .await
                .unwrap_or_default();
            let resolved = self
                .ops_alert_mapper
                .select_resolved(Some(&ds.id), 500)
                .await
                .unwrap_or_default();
            db_alerts.extend(unresolved);
            db_alerts.extend(resolved);
        }
        let period_db_alerts: Vec<OpsAlertPo> = db_alerts
            .into_iter()
            .filter(|a| {
                a.create_time
                    .as_deref()
                    .map(|t| t >= from_ts.as_str() && t <= to_ts.as_str())
                    .unwrap_or(false)
            })
            .collect();
        let database_metrics = self
            .build_database_metrics(&datasources, &period_db_alerts, &period_start, &period_end)
            .await;

        let mut data = build_report_data(
            &servers,
            &period_alerts,
            &audit_page,
            &status_logs,
            &period_start,
            &period_end,
        );
        if let Some(obj) = data.as_object_mut() {
            obj.insert("databaseMetrics".to_string(), database_metrics);
        }
        let data_json = serde_json::to_string(&data)
            .map_err(|e| crab_storage::StorageError::Other(format!("序列化报表失败: {e}")))?;

        // 幂等：同 type + period_start 已存在则覆盖（INSERT OR REPLACE）
        let po = OpsReportPo {
            id: uuid::Uuid::new_v4().to_string(),
            r#type: report_type.to_string(),
            period_start: period_start.clone(),
            period_end: period_end.clone(),
            data_json: Some(data_json),
            created_at: None,
        };
        self.ops_report_mapper.insert(&po).await?;
        Ok(po)
    }

    /// 构建「数据库指标」报表区块：数据源概览 + 每数据源周期内关键指标聚合
    ///
    /// 指标取自日聚合表 `ops_datasource_metric_daily`（明细仅保留 24h，周/月报需靠日聚合
    /// 覆盖完整周期）；某指标整周期无数据时对应字段为 null。复制类与缓冲池命中率以 -1 为
    /// 「未采集」哨兵，聚合时剔除负值。
    async fn build_database_metrics(
        &self,
        datasources: &[OpsDatasourcePo],
        db_alerts: &[OpsAlertPo],
        period_start: &str,
        period_end: &str,
    ) -> serde_json::Value {
        let online = datasources.iter().filter(|d| d.status == "online").count() as i64;
        let mut list = Vec::with_capacity(datasources.len());
        for ds in datasources {
            let alert_count = db_alerts.iter().filter(|a| a.server_id == ds.id).count() as i64;
            // 周期内各关键指标的日聚合序列（按 day 正序）
            let mut series: HashMap<&str, Vec<OpsDatasourceMetricDailyPo>> = HashMap::new();
            for metric in DB_REPORT_METRICS {
                let rows = self
                    .ops_datasource_metric_daily_mapper
                    .select_series(&ds.id, metric, period_start, period_end)
                    .await
                    .unwrap_or_default();
                series.insert(metric, rows);
            }
            let get = |m: &str| -> &[OpsDatasourceMetricDailyPo] {
                series.get(m).map(Vec::as_slice).unwrap_or(&[])
            };
            // 数据规模取周期最后一日的日均值（随时间单调增长，最新值最具代表性）
            let data_size_mb = get("data_size_mb").last().map(|r| round2(r.avg));
            list.push(serde_json::json!({
                "datasourceId": ds.id,
                "name": ds.name,
                "dbType": ds.db_type,
                "database": ds.database,
                "status": ds.status,
                "avgQps": daily_avg(get("qps")),
                "maxQps": daily_max(get("qps")),
                "avgTps": daily_avg(get("tps")),
                "maxTps": daily_max(get("tps")),
                "slowQueriesMax": daily_max(get("slow_queries")),
                "connUsedPctAvg": daily_avg(get("conn_used_pct")),
                "connUsedPctMax": daily_max(get("conn_used_pct")),
                "bufferPoolHitRatioAvg": daily_avg_non_neg(get("buffer_pool_hit_ratio")),
                "replLagSecMax": daily_max_non_neg(get("repl_lag_sec")),
                "deadlocksMax": daily_max(get("deadlocks")),
                "rollbackRateMax": daily_max(get("rollback_rate")),
                "dataSizeMb": data_size_mb,
                "alertCount": alert_count,
            }));
        }
        serde_json::json!({
            "datasourceTotal": datasources.len() as i64,
            "onlineCount": online,
            "alertTotal": db_alerts.len() as i64,
            "datasources": list,
        })
    }
}

/// 报表收录的数据源关键指标（`ops_datasource_metric_daily.metric` 列值）
const DB_REPORT_METRICS: &[&str] = &[
    "qps",
    "tps",
    "slow_queries",
    "conn_used_pct",
    "buffer_pool_hit_ratio",
    "repl_lag_sec",
    "deadlocks",
    "rollback_rate",
    "data_size_mb",
];

/// 保留两位小数，避免报表 JSON 出现长浮点尾
fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// 周期内日聚合序列的均值：各日 avg 的均值（无数据返回 None）
fn daily_avg(rows: &[OpsDatasourceMetricDailyPo]) -> Option<f64> {
    if rows.is_empty() {
        return None;
    }
    Some(round2(rows.iter().map(|r| r.avg).sum::<f64>() / rows.len() as f64))
}

/// 周期内日聚合序列的峰值：各日 max 的最大值（无数据返回 None）
fn daily_max(rows: &[OpsDatasourceMetricDailyPo]) -> Option<f64> {
    rows.iter()
        .map(|r| r.max)
        .reduce(f64::max)
        .map(round2)
}

/// 剔除「未采集」哨兵负值（复制类 / 缓冲池命中率为 -1）后的均值
fn daily_avg_non_neg(rows: &[OpsDatasourceMetricDailyPo]) -> Option<f64> {
    let vals: Vec<f64> = rows.iter().map(|r| r.avg).filter(|v| *v >= 0.0).collect();
    if vals.is_empty() {
        return None;
    }
    Some(round2(vals.iter().sum::<f64>() / vals.len() as f64))
}

/// 剔除「未采集」哨兵负值后的峰值
fn daily_max_non_neg(rows: &[OpsDatasourceMetricDailyPo]) -> Option<f64> {
    rows.iter()
        .map(|r| r.max)
        .filter(|v| *v >= 0.0)
        .reduce(f64::max)
        .map(round2)
}

/// 校验 "HH:MM" 24 小时制格式（需零填充两位，与 `format("%H:%M")` 输出对齐才能比对命中）
fn is_valid_hhmm(v: &str) -> bool {
    let (hh, mm) = match v.split_once(':') {
        Some(parts) => parts,
        None => return false,
    };
    if hh.len() != 2 || mm.len() != 2 {
        return false;
    }
    match (hh.parse::<u32>(), mm.parse::<u32>()) {
        (Ok(h), Ok(m)) => h < 24 && m < 60,
        _ => false,
    }
}

/// 本地日期的某时刻 → UTC 时间串。
/// 报表周期边界按本地日期解释，而库内 create_time 等均为 UTC，比较前须先转换
///（实现见 [`crate::config::time_format::local_naive_to_utc`]）
fn local_hms_to_utc(date: chrono::NaiveDate, h: u32, m: u32, s: u32) -> String {
    crate::config::time_format::local_naive_to_utc(date.and_hms_opt(h, m, s).unwrap_or_default())
}

/// 构建报表数据结构
fn build_report_data(
    servers: &[OpsServerPo],
    alerts: &[crab_storage::OpsAlertPo],
    audit: &OpsAuditLogPage,
    status_logs: &[crab_storage::OpsServerStatusLogPo],
    period_start: &str,
    period_end: &str,
) -> serde_json::Value {
    let total = servers.len() as i64;
    let online = servers.iter().filter(|s| s.status == "online").count() as i64;
    let online_rate = if total > 0 {
        online as f64 / total as f64 * 100.0
    } else {
        0.0
    };
    let alert_total = alerts.len() as i64;
    let op_total = audit.total;

    // 告警趋势：按本地日期分组计数（库内 create_time 为 UTC，直接取前 10 位会偏一天）
    let mut alert_trend: HashMap<String, i64> = HashMap::new();
    for a in alerts {
        if let Some(t) = &a.create_time {
            let local = crate::config::time_format::local_time(Some(t));
            let day = local.get(..10).unwrap_or(&local).to_string();
            *alert_trend.entry(day).or_insert(0) += 1;
        }
    }

    // SLA：每服务器可用率 + MTTR（基于状态日志在线时长 + 告警恢复时长）
    let mut sla_list = Vec::new();
    for srv in servers {
        let logs: Vec<_> = status_logs
            .iter()
            .filter(|l| l.server_id == srv.id)
            .collect();
        let availability = compute_availability(&logs, period_start, period_end);
        // MTTR：该服务器告警 resolved_at - create_time 的均值
        let srv_alerts: Vec<_> = alerts.iter().filter(|a| a.server_id == srv.id).collect();
        let mttr_min = compute_mttr(&srv_alerts);
        sla_list.push(serde_json::json!({
            "serverId": srv.id,
            "serverName": srv.name,
            "availability": availability,
            "alertCount": srv_alerts.len(),
            "mttrMin": mttr_min,
        }));
    }

    // 操作热度：TOP 10 命令 + TOP 10 告警最多服务器
    let mut cmd_count: HashMap<String, i64> = HashMap::new();
    for r in &audit.records {
        if !r.command.is_empty() {
            *cmd_count.entry(r.command.clone()).or_insert(0) += 1;
        }
    }
    let mut top_commands: Vec<(String, i64)> = cmd_count.into_iter().collect();
    top_commands.sort_by(|a, b| b.1.cmp(&a.1));
    let top_commands: Vec<_> = top_commands
        .into_iter()
        .take(10)
        .map(|(cmd, n)| serde_json::json!({ "command": cmd, "count": n }))
        .collect();

    let mut alert_count_by_server: HashMap<String, i64> = HashMap::new();
    for a in alerts {
        *alert_count_by_server.entry(a.server_id.clone()).or_insert(0) += 1;
    }
    let mut top_alert_servers: Vec<(String, i64)> = alert_count_by_server.into_iter().collect();
    top_alert_servers.sort_by(|a, b| b.1.cmp(&a.1));
    let top_alert_servers: Vec<_> = top_alert_servers
        .into_iter()
        .take(10)
        .map(|(sid, n)| {
            let name = servers
                .iter()
                .find(|s| s.id == sid)
                .map(|s| s.name.as_str())
                .unwrap_or("");
            serde_json::json!({ "serverId": sid, "serverName": name, "alertCount": n })
        })
        .collect();

    // 服务器健康度排名：综合告警数与状态（告警越少越健康）
    let mut health: Vec<_> = sla_list
        .iter()
        .map(|s| {
            let score = s["availability"].as_f64().unwrap_or(0.0) - s["alertCount"].as_f64().unwrap_or(0.0) * 2.0;
            serde_json::json!({
                "serverId": s["serverId"],
                "serverName": s["serverName"],
                "healthScore": score.max(0.0),
                "alertCount": s["alertCount"],
            })
        })
        .collect();
    health.sort_by(|a, b| {
        b["healthScore"]
            .as_f64()
            .unwrap_or(0.0)
            .partial_cmp(&a["healthScore"].as_f64().unwrap_or(0.0))
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    serde_json::json!({
        "periodStart": period_start,
        "periodEnd": period_end,
        "overview": {
            "serverTotal": total,
            "onlineCount": online,
            "onlineRate": online_rate,
            "alertTotal": alert_total,
            "operationTotal": op_total,
        },
        "alertTrend": alert_trend,
        "sla": sla_list,
        "operationHeat": {
            "topCommands": top_commands,
            "topAlertServers": top_alert_servers,
        },
        "healthRanking": health,
    })
}

/// 计算单服务器可用率（基于状态日志：离线时长 / 总时长）
fn compute_availability(
    logs: &[&crab_storage::OpsServerStatusLogPo],
    _period_start: &str,
    _period_end: &str,
) -> f64 {
    if logs.is_empty() {
        return 100.0; // 无状态变更视为全程在线
    }
    let total_minutes = 1440.0; // 简化：单日 1440 分钟；多日报表按近似处理
    let offline_minutes: f64 = logs
        .iter()
        .filter(|l| l.to_status == "offline")
        .count() as f64
        * 30.0; // 估算每次离线 30 分钟（精确计算需区间累加，此处近似）
    ((total_minutes - offline_minutes) / total_minutes * 100.0).max(0.0).min(100.0)
}

/// 计算单服务器 MTTR（分钟）：已恢复告警的 resolved_at - create_time 均值
fn compute_mttr(alerts: &[&crab_storage::OpsAlertPo]) -> Option<f64> {
    let durations: Vec<f64> = alerts
        .iter()
        .filter_map(|a| {
            let created = a.create_time.as_deref()?;
            let resolved = a.resolved_at.as_deref()?;
            let c = chrono::NaiveDateTime::parse_from_str(created, "%Y-%m-%d %H:%M:%S").ok()?;
            let r = chrono::NaiveDateTime::parse_from_str(resolved, "%Y-%m-%d %H:%M:%S").ok()?;
            Some((r - c).num_minutes() as f64)
        })
        .filter(|m| *m >= 0.0)
        .collect();
    if durations.is_empty() {
        None
    } else {
        Some(durations.iter().sum::<f64>() / durations.len() as f64)
    }
}
