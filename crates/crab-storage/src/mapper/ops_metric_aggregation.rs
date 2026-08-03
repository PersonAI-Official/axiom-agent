//! 指标聚合 Mapper（Sprint 2）：小时级 / 日级聚合
//!
//! 小时聚合保留 30 天，日聚合保留 1 年；由定时任务从 `ops_server_metric` 聚合。

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::{OpsMetricDailyPo, OpsMetricHourlyPo};
use crate::error::{Result, StorageError};

/// 月级/年级聚合结果行（从 daily 表动态聚合）
#[derive(Debug, Clone)]
pub struct MetricAggRow {
    pub label: String,
    pub avg: f64,
    pub min: f64,
    pub max: f64,
    pub p95: f64,
    pub sample_count: i64,
}

/// 小时级聚合 Mapper trait
#[async_trait]
pub trait OpsMetricHourlyMapper: Send + Sync {
    async fn insert(&self, po: &OpsMetricHourlyPo) -> Result<()>;
    /// 按 (server_id, metric) 查询指定时间范围内的聚合记录（按 hour 正序）
    async fn select_series(
        &self,
        server_id: &str,
        metric: &str,
        from_hour: &str,
        to_hour: &str,
    ) -> Result<Vec<OpsMetricHourlyPo>>;
    /// 删除早于指定时间的小时聚合（保留策略）
    async fn delete_before(&self, hour: &str) -> Result<u64>;
    /// 查询指定小时范围（含）内全部服务器的聚合记录（日聚合用，按 server_id, metric, hour 正序）
    async fn select_all_by_hour_range(
        &self,
        from_hour: &str,
        to_hour: &str,
    ) -> Result<Vec<OpsMetricHourlyPo>>;
}

/// 日级聚合 Mapper trait
#[async_trait]
pub trait OpsMetricDailyMapper: Send + Sync {
    async fn insert(&self, po: &OpsMetricDailyPo) -> Result<()>;
    async fn select_series(
        &self,
        server_id: &str,
        metric: &str,
        from_day: &str,
        to_day: &str,
    ) -> Result<Vec<OpsMetricDailyPo>>;
    async fn delete_before(&self, day: &str) -> Result<u64>;
    /// 查询全部服务器指定指标近 N 天的日聚合（预测引擎用，按 day 正序）
    async fn select_recent_by_metric(
        &self,
        metric: &str,
        days: i64,
    ) -> Result<Vec<OpsMetricDailyPo>>;
    /// 月级聚合：从 daily 表按月 GROUP BY 聚合
    async fn select_monthly_series(
        &self,
        server_id: &str,
        metric: &str,
        from_day: &str,
        to_day: &str,
    ) -> Result<Vec<MetricAggRow>>;
    /// 年级聚合：从 daily 表按年 GROUP BY 聚合
    async fn select_yearly_series(
        &self,
        server_id: &str,
        metric: &str,
        from_day: &str,
        to_day: &str,
    ) -> Result<Vec<MetricAggRow>>;
}

// ─── 小时级聚合实现 ──────────────────────────────────────────

pub struct OpsMetricHourlyMapperImpl {
    db: Arc<DbPool>,
}

impl OpsMetricHourlyMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

const HOURLY_COLUMNS: &str = "id, server_id, metric, hour, avg, min, max, p95, sample_count, create_time";

fn map_hourly(row: &rusqlite::Row) -> rusqlite::Result<OpsMetricHourlyPo> {
    Ok(OpsMetricHourlyPo {
        id: row.get(0)?,
        server_id: row.get(1)?,
        metric: row.get(2)?,
        hour: row.get(3)?,
        avg: row.get(4)?,
        min: row.get(5)?,
        max: row.get(6)?,
        p95: row.get(7)?,
        sample_count: row.get(8)?,
        create_time: row.get(9)?,
    })
}

#[async_trait]
impl OpsMetricHourlyMapper for OpsMetricHourlyMapperImpl {
    async fn insert(&self, po: &OpsMetricHourlyPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "DELETE FROM ops_metric_hourly WHERE server_id = ? AND metric = ? AND hour = ?",
                    rusqlite::params![po.server_id, po.metric, po.hour],
                )?;
                conn.execute(
                    "INSERT INTO ops_metric_hourly \
                     (id, server_id, metric, hour, avg, min, max, p95, sample_count, create_time) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, COALESCE(?, CURRENT_TIMESTAMP))",
                    rusqlite::params![
                        po.id,
                        po.server_id,
                        po.metric,
                        po.hour,
                        po.avg,
                        po.min,
                        po.max,
                        po.p95,
                        po.sample_count,
                        po.create_time,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn select_series(
        &self,
        server_id: &str,
        metric: &str,
        from_hour: &str,
        to_hour: &str,
    ) -> Result<Vec<OpsMetricHourlyPo>> {
        let server_id = server_id.to_string();
        let metric = metric.to_string();
        let from = from_hour.to_string();
        let to = to_hour.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {HOURLY_COLUMNS} FROM ops_metric_hourly \
                     WHERE server_id = ? AND metric = ? AND hour BETWEEN ? AND ? ORDER BY hour ASC"
                ))?;
                let rows = stmt.query_map(
                    rusqlite::params![server_id, metric, from, to],
                    map_hourly,
                )?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn delete_before(&self, hour: &str) -> Result<u64> {
        let hour = hour.to_string();
        self.db
            .query(move |conn| {
                let rows = conn.execute(
                    "DELETE FROM ops_metric_hourly WHERE hour < ?",
                    rusqlite::params![hour],
                )?;
                Ok(rows as u64)
            })
            .await
    }

    async fn select_all_by_hour_range(
        &self,
        from_hour: &str,
        to_hour: &str,
    ) -> Result<Vec<OpsMetricHourlyPo>> {
        let from = from_hour.to_string();
        let to = to_hour.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {HOURLY_COLUMNS} FROM ops_metric_hourly \
                     WHERE hour BETWEEN ? AND ? ORDER BY server_id ASC, metric ASC, hour ASC"
                ))?;
                let rows = stmt.query_map(rusqlite::params![from, to], map_hourly)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }
}

// ─── 日级聚合实现 ────────────────────────────────────────────

pub struct OpsMetricDailyMapperImpl {
    db: Arc<DbPool>,
}

impl OpsMetricDailyMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

const DAILY_COLUMNS: &str = "id, server_id, metric, day, avg, min, max, p95, sample_count, create_time";

fn map_daily(row: &rusqlite::Row) -> rusqlite::Result<OpsMetricDailyPo> {
    Ok(OpsMetricDailyPo {
        id: row.get(0)?,
        server_id: row.get(1)?,
        metric: row.get(2)?,
        day: row.get(3)?,
        avg: row.get(4)?,
        min: row.get(5)?,
        max: row.get(6)?,
        p95: row.get(7)?,
        sample_count: row.get(8)?,
        create_time: row.get(9)?,
    })
}

#[async_trait]
impl OpsMetricDailyMapper for OpsMetricDailyMapperImpl {
    async fn insert(&self, po: &OpsMetricDailyPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "DELETE FROM ops_metric_daily WHERE server_id = ? AND metric = ? AND day = ?",
                    rusqlite::params![po.server_id, po.metric, po.day],
                )?;
                conn.execute(
                    "INSERT INTO ops_metric_daily \
                     (id, server_id, metric, day, avg, min, max, p95, sample_count, create_time) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, COALESCE(?, CURRENT_TIMESTAMP))",
                    rusqlite::params![
                        po.id,
                        po.server_id,
                        po.metric,
                        po.day,
                        po.avg,
                        po.min,
                        po.max,
                        po.p95,
                        po.sample_count,
                        po.create_time,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn select_series(
        &self,
        server_id: &str,
        metric: &str,
        from_day: &str,
        to_day: &str,
    ) -> Result<Vec<OpsMetricDailyPo>> {
        let server_id = server_id.to_string();
        let metric = metric.to_string();
        let from = from_day.to_string();
        let to = to_day.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {DAILY_COLUMNS} FROM ops_metric_daily \
                     WHERE server_id = ? AND metric = ? AND day BETWEEN ? AND ? ORDER BY day ASC"
                ))?;
                let rows = stmt.query_map(
                    rusqlite::params![server_id, metric, from, to],
                    map_daily,
                )?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn delete_before(&self, day: &str) -> Result<u64> {
        let day = day.to_string();
        self.db
            .query(move |conn| {
                let rows = conn.execute(
                    "DELETE FROM ops_metric_daily WHERE day < ?",
                    rusqlite::params![day],
                )?;
                Ok(rows as u64)
            })
            .await
    }

    async fn select_recent_by_metric(
        &self,
        metric: &str,
        days: i64,
    ) -> Result<Vec<OpsMetricDailyPo>> {
        let metric = metric.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {DAILY_COLUMNS} FROM ops_metric_daily \
                     WHERE metric = ? AND day >= date('now', '-{} days') ORDER BY day ASC",
                    days
                ))?;
                let rows = stmt.query_map(rusqlite::params![metric], map_daily)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_monthly_series(
        &self,
        server_id: &str,
        metric: &str,
        from_day: &str,
        to_day: &str,
    ) -> Result<Vec<MetricAggRow>> {
        let server_id = server_id.to_string();
        let metric = metric.to_string();
        let from = from_day.to_string();
        let to = to_day.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT strftime('%Y-%m', day) AS label, \
                     AVG(avg), MIN(min), MAX(max), AVG(p95), SUM(sample_count) \
                     FROM ops_metric_daily \
                     WHERE server_id = ? AND metric = ? AND day BETWEEN ? AND ? \
                     GROUP BY label ORDER BY label ASC",
                )?;
                let rows = stmt.query_map(
                    rusqlite::params![server_id, metric, from, to],
                    |row| Ok(MetricAggRow {
                        label: row.get(0)?,
                        avg: row.get(1)?,
                        min: row.get(2)?,
                        max: row.get(3)?,
                        p95: row.get(4)?,
                        sample_count: row.get(5)?,
                    }),
                )?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_yearly_series(
        &self,
        server_id: &str,
        metric: &str,
        from_day: &str,
        to_day: &str,
    ) -> Result<Vec<MetricAggRow>> {
        let server_id = server_id.to_string();
        let metric = metric.to_string();
        let from = from_day.to_string();
        let to = to_day.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT strftime('%Y', day) AS label, \
                     AVG(avg), MIN(min), MAX(max), AVG(p95), SUM(sample_count) \
                     FROM ops_metric_daily \
                     WHERE server_id = ? AND metric = ? AND day BETWEEN ? AND ? \
                     GROUP BY label ORDER BY label ASC",
                )?;
                let rows = stmt.query_map(
                    rusqlite::params![server_id, metric, from, to],
                    |row| Ok(MetricAggRow {
                        label: row.get(0)?,
                        avg: row.get(1)?,
                        min: row.get(2)?,
                        max: row.get(3)?,
                        p95: row.get(4)?,
                        sample_count: row.get(5)?,
                    }),
                )?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }
}
