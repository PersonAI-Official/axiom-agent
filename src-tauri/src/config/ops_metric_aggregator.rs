//! 指标聚合引擎（Sprint 2 任务 2.2 数据基建）
//!
//! - 每小时从 `ops_server_metric` 聚合到 `ops_metric_hourly`（avg/min/max/p95）
//! - 每天从 `ops_metric_hourly` 聚合到 `ops_metric_daily`
//! - 保留策略：明细 24h（采集器维护）、hourly 30 天、daily 1 年
//!
//! 聚合按 (server_id, metric, hour/day) 维度计算，p95 采用线性插值近似。

use std::sync::Arc;

use chrono::{Local, Timelike};

use crab_storage::{
    OpsMetricDailyMapper, OpsMetricDailyPo, OpsMetricHourlyMapper, OpsMetricHourlyPo,
    OpsServerMetricMapper, OpsServerMetricPo, SystemConfigMapper,
};

use crate::config::time_format::local_naive_to_utc;

/// 聚合的指标维度
const METRICS: &[&str] = &[
    "cpu",
    "memory",
    "disk",
    "net_in",
    "net_out",
    "disk_read",
    "disk_write",
    "net_latency",
    "net_loss",
];

/// 调度循环固定 tick（秒）：每轮醒来重读周期配置判断是否到期
const TICK_SECS: u64 = 60;
/// 默认小时聚合周期（秒）
const DEFAULT_HOURLY_INTERVAL_SECS: u64 = 3600;
/// 默认日聚合周期（秒）
const DEFAULT_DAILY_INTERVAL_SECS: u64 = 86400;

/// 指标聚合引擎
pub struct OpsMetricAggregator {
    ops_server_metric_mapper: Arc<dyn OpsServerMetricMapper>,
    ops_metric_hourly_mapper: Arc<dyn OpsMetricHourlyMapper>,
    ops_metric_daily_mapper: Arc<dyn OpsMetricDailyMapper>,
    system_config_mapper: Arc<dyn SystemConfigMapper>,
}

impl OpsMetricAggregator {
    pub fn new(
        ops_server_metric_mapper: Arc<dyn OpsServerMetricMapper>,
        ops_metric_hourly_mapper: Arc<dyn OpsMetricHourlyMapper>,
        ops_metric_daily_mapper: Arc<dyn OpsMetricDailyMapper>,
        system_config_mapper: Arc<dyn SystemConfigMapper>,
    ) -> Self {
        Self {
            ops_server_metric_mapper,
            ops_metric_hourly_mapper,
            ops_metric_daily_mapper,
            system_config_mapper,
        }
    }

    /// 后台周期运行：固定 60s tick，每轮重读 `opsAggregateHourlyIntervalSec` /
    /// `opsAggregateDailyIntervalSec`（修改即时生效），距上次执行到期则跑对应聚合；
    /// 日聚合同时执行保留清理
    pub async fn run(self: &Arc<Self>) {
        tracing::info!("[ops] 指标聚合引擎已启动");
        // 启动时先跑一次，避免等待整个周期（使用等级守卫：聚合链路仅高级运行）
        if self.usage_level_advanced().await {
            if let Err(e) = self.aggregate_hourly().await {
                tracing::warn!(error = %e, "[ops] 启动小时聚合失败");
            }
            if let Err(e) = self.aggregate_daily().await {
                tracing::warn!(error = %e, "[ops] 启动日聚合失败");
            }
            if let Err(e) = self.cleanup_retention().await {
                tracing::warn!(error = %e, "[ops] 启动保留清理失败");
            }
        }

        let mut last_hourly = std::time::Instant::now();
        let mut last_daily = std::time::Instant::now();
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(TICK_SECS)).await;
            // 使用等级守卫：非高级跳过本轮（等级切换后下一轮生效，无需重启）
            if !self.usage_level_advanced().await {
                continue;
            }
            let now = std::time::Instant::now();
            let hourly_secs = self
                .read_u64_config(
                    "opsAggregateHourlyIntervalSec",
                    300,
                    86400,
                    DEFAULT_HOURLY_INTERVAL_SECS,
                )
                .await;
            let daily_secs = self
                .read_u64_config(
                    "opsAggregateDailyIntervalSec",
                    3600,
                    604800,
                    DEFAULT_DAILY_INTERVAL_SECS,
                )
                .await;
            if now.duration_since(last_hourly).as_secs() >= hourly_secs {
                last_hourly = now;
                match self.aggregate_hourly().await {
                    Ok(()) => tracing::info!("[ops] 周期小时聚合完成"),
                    Err(e) => tracing::warn!(error = %e, "[ops] 周期小时聚合失败"),
                }
            }
            if now.duration_since(last_daily).as_secs() >= daily_secs {
                last_daily = now;
                match self.aggregate_daily().await {
                    Ok(()) => tracing::info!("[ops] 周期日聚合完成"),
                    Err(e) => tracing::warn!(error = %e, "[ops] 周期日聚合失败"),
                }
                match self.cleanup_retention().await {
                    Ok(()) => tracing::info!("[ops] 保留清理完成"),
                    Err(e) => tracing::warn!(error = %e, "[ops] 保留清理失败"),
                }
            }
        }
    }

    async fn read_u64_config(&self, key: &str, min: u64, max: u64, default: u64) -> u64 {
        self.system_config_mapper
            .select_by_key(key)
            .await
            .ok()
            .flatten()
            .and_then(|po| po.config_value)
            .and_then(|v| v.trim().parse::<u64>().ok())
            .filter(|&v| (min..=max).contains(&v))
            .unwrap_or(default)
    }

    /// 当前使用等级是否为高级（聚合链路仅高级运行）
    async fn usage_level_advanced(&self) -> bool {
        super::usage_level::read_usage_level(&self.system_config_mapper).await
            == crab_chatagent::UsageLevel::Advanced
    }

    /// 聚合小时数据：上一完整小时 + 当前小时（部分），确保手动触发后能立即看到趋势。
    ///
    /// 分桶标签（hourly.hour）用本地墙钟时间，与前端趋势图/报表的本地日期口径一致；
    /// 回查采样（create_time 为 UTC）时在 aggregate_hour_window 内把窗口边界转 UTC。
    pub async fn aggregate_hourly(&self) -> crab_storage::Result<()> {
        let now = Local::now().naive_local();
        let current_hour = now.date().and_hms_opt(now.hour(), 0, 0).unwrap();
        // 上一完整小时
        self.aggregate_hour_window(current_hour - chrono::Duration::hours(1))
            .await?;
        // 当前小时（部分，到当前时刻）
        self.aggregate_hour_window(current_hour).await?;
        Ok(())
    }

    /// 聚合指定小时窗口 [hour_start, hour_start+1h) 的采样数据；
    /// hour_start 为本地墙钟时间，采样 create_time 为 UTC，查询边界须转 UTC
    async fn aggregate_hour_window(
        &self,
        hour_start: chrono::NaiveDateTime,
    ) -> crab_storage::Result<()> {
        let hour_end = hour_start + chrono::Duration::hours(1);
        let hour_label = hour_start.format("%Y-%m-%d %H:00:00").to_string();
        let from = local_naive_to_utc(hour_start);
        let to = local_naive_to_utc(hour_end);

        let samples = self
            .ops_server_metric_mapper
            .select_all_time_range(&from, &to)
            .await?;
        if samples.is_empty() {
            return Ok(());
        }

        // 按 server_id 分组
        let mut by_server: std::collections::HashMap<String, Vec<OpsServerMetricPo>> =
            std::collections::HashMap::new();
        for s in samples {
            by_server.entry(s.server_id.clone()).or_default().push(s);
        }

        for (server_id, srv_samples) in by_server {
            for metric in METRICS {
                let values: Vec<f64> = srv_samples
                    .iter()
                    .map(|s| metric_value(s, metric))
                    .collect();
                if values.is_empty() {
                    continue;
                }
                let po = OpsMetricHourlyPo {
                    id: uuid::Uuid::new_v4().to_string(),
                    server_id: server_id.clone(),
                    metric: metric.to_string(),
                    hour: hour_label.clone(),
                    avg: mean(&values),
                    min: values.iter().cloned().fold(f64::INFINITY, f64::min),
                    max: values.iter().cloned().fold(f64::NEG_INFINITY, f64::max),
                    p95: percentile(&values, 95.0),
                    sample_count: values.len() as i64,
                    create_time: None,
                };
                if let Err(e) = self.ops_metric_hourly_mapper.insert(&po).await {
                    tracing::warn!(error = %e, server_id = %server_id, metric, "[ops] 小时聚合写入失败");
                }
            }
        }
        Ok(())
    }

    /// 聚合日级数据：上一完整日 + 当前日（部分），确保手动触发后能立即看到当日趋势。
    ///
    /// 分桶标签（daily.day）用本地日期，与 hourly.hour（本地墙钟）及前端/报表口径一致。
    /// 原实现只聚合昨天，当天采样永远进不了 daily 表，导致趋势图表在新部署当天恒为空。
    pub async fn aggregate_daily(&self) -> crab_storage::Result<()> {
        let now = Local::now().naive_local();
        // 上一完整日
        self.aggregate_day_window(now.date() - chrono::Duration::days(1))
            .await?;
        // 当前日（部分，到当前时刻）
        self.aggregate_day_window(now.date()).await?;
        Ok(())
    }

    /// 聚合指定日窗口的 hourly 数据为一条 daily 记录
    async fn aggregate_day_window(
        &self,
        day: chrono::NaiveDate,
    ) -> crab_storage::Result<()> {
        let day_label = day.format("%Y-%m-%d").to_string();
        // hourly.hour 格式 'YYYY-MM-DD HH:00:00'，按日 BETWEEN 查询
        let from_hour = format!("{} 00:00:00", day_label);
        let to_hour = format!("{} 23:59:59", day_label);

        let hourly_records = self
            .ops_metric_hourly_mapper
            .select_all_by_hour_range(&from_hour, &to_hour)
            .await?;
        if hourly_records.is_empty() {
            return Ok(());
        }

        // 按 (server_id, metric) 分组后聚合为一条日记录
        let mut groups: std::collections::HashMap<(String, String), Vec<OpsMetricHourlyPo>> =
            std::collections::HashMap::new();
        for h in hourly_records {
            groups
                .entry((h.server_id.clone(), h.metric.clone()))
                .or_default()
                .push(h);
        }

        for ((server_id, metric), hourly) in groups {
            let po = aggregate_hourly_to_daily(&server_id, &metric, &day_label, &hourly);
            if let Err(e) = self.ops_metric_daily_mapper.insert(&po).await {
                tracing::warn!(
                    error = %e,
                    server_id = %server_id,
                    metric = %metric,
                    "[ops] 日聚合写入失败"
                );
            }
        }
        Ok(())
    }

    /// 保留策略清理：hourly 保留 30 天，daily 保留 365 天。
    ///
    /// 时间基准用本地墙钟，与 hourly.hour / daily.day（本地分桶标签）一致。
    pub async fn cleanup_retention(&self) -> crab_storage::Result<()> {
        let now = Local::now().naive_local();
        // hourly 30 天
        let hourly_cutoff = (now - chrono::Duration::days(30))
            .format("%Y-%m-%d %H:00:00")
            .to_string();
        self.ops_metric_hourly_mapper.delete_before(&hourly_cutoff).await?;
        // daily 365 天
        let daily_cutoff = (now - chrono::Duration::days(365))
            .format("%Y-%m-%d")
            .to_string();
        self.ops_metric_daily_mapper.delete_before(&daily_cutoff).await?;
        Ok(())
    }
}

/// 从采样记录取指标值
fn metric_value(s: &OpsServerMetricPo, metric: &str) -> f64 {
    match metric {
        "cpu" => s.cpu,
        "memory" => s.memory,
        "disk" => s.disk,
        "net_in" => s.net_in,
        "net_out" => s.net_out,
        "disk_read" => s.disk_read,
        "disk_write" => s.disk_write,
        "net_latency" => s.net_latency,
        "net_loss" => s.net_loss,
        _ => 0.0,
    }
}

fn mean(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.iter().sum::<f64>() / values.len() as f64
}

/// 简化 p95：排序后取下标 (count * 0.95)
fn percentile(values: &[f64], p: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted: Vec<f64> = values.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let idx = ((p / 100.0) * (sorted.len() as f64 - 1.0)).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

/// 日聚合辅助：将一组 hourly 聚合为 daily（供 prediction/report 复用）
pub fn aggregate_hourly_to_daily(
    server_id: &str,
    metric: &str,
    day: &str,
    hourly: &[OpsMetricHourlyPo],
) -> OpsMetricDailyPo {
    let values: Vec<f64> = hourly.iter().map(|h| h.avg).collect();
    OpsMetricDailyPo {
        id: uuid::Uuid::new_v4().to_string(),
        server_id: server_id.to_string(),
        metric: metric.to_string(),
        day: day.to_string(),
        avg: mean(&values),
        min: hourly.iter().map(|h| h.min).fold(f64::INFINITY, f64::min),
        max: hourly.iter().map(|h| h.max).fold(f64::NEG_INFINITY, f64::max),
        p95: percentile(&values, 95.0),
        sample_count: hourly.iter().map(|h| h.sample_count).sum(),
        create_time: None,
    }
}
