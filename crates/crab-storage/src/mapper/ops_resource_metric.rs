//! 运维资源指标 Mapper（通用键值模型：resource_id + metric_key）
//!
//! 与既有的 `ops_server_metric` / `ops_datasource_metric` 固定列模型不同，这里不再有
//! "每加一种中间件就加一列"的约束：指标语义由类型 profile（Rust 内置注册表）解释，
//! 指标数据本身统一为 `(resource_id, metric_key, value)` 行。
//!
//! 明细保留 24h、小时聚合 30 天、日聚合 1 年（与服务器 / 数据源指标同一保留口径）。

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::{OpsResourceMetricDailyPo, OpsResourceMetricHourlyPo, OpsResourceMetricPo};
use crate::error::{Result, StorageError};

/// 单点指标序列
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceMetricPoint {
    pub ts: String,
    pub value: f64,
}

/// 资源指标 Mapper trait
#[async_trait]
pub trait OpsResourceMetricMapper: Send + Sync {
    /// 批量写入明细（单轮采集一次写入，同一把连接锁内完成）
    async fn insert_batch(&self, rows: &[OpsResourceMetricPo]) -> Result<()>;
    /// 单资源各指标最新值（列表/详情首屏用；SQLite `MAX(create_time)` 裸列语义取同行的值）
    async fn latest_by_resource(&self, resource_id: &str) -> Result<Vec<OpsResourceMetricPo>>;
    /// 多资源各指标最新值（列表页 TopN；`ids` 为空返回空）
    async fn latest_by_resources(&self, ids: &[String]) -> Result<Vec<OpsResourceMetricPo>>;
    /// 明细序列（保留窗口内）
    async fn select_detail(
        &self,
        resource_id: &str,
        metric_key: &str,
        from: &str,
    ) -> Result<Vec<ResourceMetricPoint>>;
    /// 小时聚合序列
    async fn select_hourly(
        &self,
        resource_id: &str,
        metric_key: &str,
        from: &str,
    ) -> Result<Vec<ResourceMetricPoint>>;
    /// 日聚合序列
    async fn select_daily(
        &self,
        resource_id: &str,
        metric_key: &str,
        from: &str,
    ) -> Result<Vec<ResourceMetricPoint>>;
    /// 清理过期明细（按小时数），返回删除行数
    async fn cleanup_detail(&self, retention_hours: i64) -> Result<u64>;
    /// 清理过期采集日志（按天数），返回删除行数
    async fn cleanup_collect_logs(&self, retention_days: i64) -> Result<u64>;
    /// 把指定小时的明细聚合为小时表（p95 与服务器指标同算法：排序后取 (count*p) 下标）
    async fn aggregate_hour(&self, hour_start: &str) -> Result<u64>;
    /// 把指定日的小时表聚合为日表
    async fn aggregate_day(&self, day: &str) -> Result<u64>;
    /// 清理过期小时/日聚合（小时表保留 30 天、日表保留 1 年）
    async fn cleanup_aggregates(&self, hourly_keep_days: i64, daily_keep_days: i64) -> Result<u64>;
    /// 单资源指标键清单（页面判断"有哪些指标"）
    async fn select_metric_keys(&self, resource_id: &str) -> Result<Vec<String>>;
}

/// 资源指标 Mapper 实现
pub struct OpsResourceMetricMapperImpl {
    db: Arc<DbPool>,
}

impl OpsResourceMetricMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

const DETAIL_COLUMNS: &str = "id, resource_id, metric_key, value_num, value_text, create_time";

fn map_detail_row(row: &rusqlite::Row) -> rusqlite::Result<OpsResourceMetricPo> {
    Ok(OpsResourceMetricPo {
        id: row.get(0)?,
        resource_id: row.get(1)?,
        metric_key: row.get(2)?,
        value_num: row.get(3)?,
        value_text: row.get(4)?,
        create_time: row.get(5)?,
    })
}

/// 简化 p95：升序排序后取下标 `(count * p)`（与 `ops_metric_aggregator` 同算法）
fn percentile(values: &[f64], p: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let idx = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

#[async_trait]
impl OpsResourceMetricMapper for OpsResourceMetricMapperImpl {
    async fn insert_batch(&self, rows: &[OpsResourceMetricPo]) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let rows = rows.to_vec();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "INSERT INTO ops_resource_metric \
                     (id, resource_id, metric_key, value_num, value_text, create_time) \
                     VALUES (?, ?, ?, ?, ?, COALESCE(?, CURRENT_TIMESTAMP))",
                )?;
                for row in &rows {
                    stmt.execute(rusqlite::params![
                        row.id,
                        row.resource_id,
                        row.metric_key,
                        row.value_num,
                        row.value_text,
                        row.create_time,
                    ])
                    .map_err(|e| StorageError::Other(format!("写入资源指标失败: {e}")))?;
                }
                Ok(())
            })
            .await
    }

    async fn latest_by_resource(&self, resource_id: &str) -> Result<Vec<OpsResourceMetricPo>> {
        let resource_id = resource_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT metric_key, value_num, value_text, MAX(create_time) AS mt \
                     FROM ops_resource_metric WHERE resource_id = ?1 GROUP BY metric_key",
                )?;
                let rows = stmt.query_map(rusqlite::params![resource_id], |row| {
                    Ok(OpsResourceMetricPo {
                        id: String::new(),
                        resource_id: String::new(),
                        metric_key: row.get(0)?,
                        value_num: row.get(1)?,
                        value_text: row.get(2)?,
                        create_time: row.get(3)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(StorageError::from)
            })
            .await
    }

    async fn latest_by_resources(&self, ids: &[String]) -> Result<Vec<OpsResourceMetricPo>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let ids = ids.to_vec();
        self.db
            .query(move |conn| {
                let placeholders = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
                let sql = format!(
                    "SELECT resource_id, metric_key, value_num, value_text, MAX(create_time) AS mt \
                     FROM ops_resource_metric WHERE resource_id IN ({placeholders}) \
                     GROUP BY resource_id, metric_key"
                );
                let mut stmt = conn.prepare(&sql)?;
                let params: Vec<&dyn rusqlite::ToSql> =
                    ids.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
                let rows = stmt.query_map(params.as_slice(), |row| {
                    Ok(OpsResourceMetricPo {
                        id: String::new(),
                        resource_id: row.get(0)?,
                        metric_key: row.get(1)?,
                        value_num: row.get(2)?,
                        value_text: row.get(3)?,
                        create_time: row.get(4)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(StorageError::from)
            })
            .await
    }

    async fn select_detail(
        &self,
        resource_id: &str,
        metric_key: &str,
        from: &str,
    ) -> Result<Vec<ResourceMetricPoint>> {
        let resource_id = resource_id.to_string();
        let metric_key = metric_key.to_string();
        let from = from.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT create_time, value_num FROM ops_resource_metric \
                     WHERE resource_id = ?1 AND metric_key = ?2 AND create_time >= ?3 \
                     ORDER BY create_time ASC",
                )?;
                let rows = stmt.query_map(rusqlite::params![resource_id, metric_key, from], |row| {
                    Ok(ResourceMetricPoint {
                        ts: row.get(0)?,
                        value: row.get(1)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(StorageError::from)
            })
            .await
    }

    async fn select_hourly(
        &self,
        resource_id: &str,
        metric_key: &str,
        from: &str,
    ) -> Result<Vec<ResourceMetricPoint>> {
        let resource_id = resource_id.to_string();
        let metric_key = metric_key.to_string();
        let from = from.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT hour, avg FROM ops_resource_metric_hourly \
                     WHERE resource_id = ?1 AND metric_key = ?2 AND hour >= ?3 ORDER BY hour ASC",
                )?;
                let rows = stmt.query_map(rusqlite::params![resource_id, metric_key, from], |row| {
                    Ok(ResourceMetricPoint {
                        ts: row.get(0)?,
                        value: row.get(1)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(StorageError::from)
            })
            .await
    }

    async fn select_daily(
        &self,
        resource_id: &str,
        metric_key: &str,
        from: &str,
    ) -> Result<Vec<ResourceMetricPoint>> {
        let resource_id = resource_id.to_string();
        let metric_key = metric_key.to_string();
        let from = from.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT day, avg FROM ops_resource_metric_daily \
                     WHERE resource_id = ?1 AND metric_key = ?2 AND day >= ?3 ORDER BY day ASC",
                )?;
                let rows = stmt.query_map(rusqlite::params![resource_id, metric_key, from], |row| {
                    Ok(ResourceMetricPoint {
                        ts: row.get(0)?,
                        value: row.get(1)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(StorageError::from)
            })
            .await
    }

    async fn cleanup_detail(&self, retention_hours: i64) -> Result<u64> {
        let retention_hours = retention_hours.max(1);
        self.db
            .query(move |conn| {
                let affected = conn.execute(
                    "DELETE FROM ops_resource_metric WHERE create_time < datetime('now', ?1)",
                    rusqlite::params![format!("-{retention_hours} hours")],
                )?;
                Ok(affected as u64)
            })
            .await
    }

    async fn cleanup_collect_logs(&self, retention_days: i64) -> Result<u64> {
        let retention_days = retention_days.max(1);
        self.db
            .query(move |conn| {
                let affected = conn.execute(
                    "DELETE FROM ops_resource_collect_log WHERE create_time < datetime('now', ?1)",
                    rusqlite::params![format!("-{retention_days} days")],
                )?;
                Ok(affected as u64)
            })
            .await
    }

    async fn aggregate_hour(&self, hour_start: &str) -> Result<u64> {
        let hour_start = hour_start.to_string();
        self.db
            .query(move |conn| {
                // 明细 → 内存分组（p95 需排序，SQLite 无内置分位数函数）
                let mut stmt = conn.prepare(
                    "SELECT resource_id, metric_key, value_num FROM ops_resource_metric \
                     WHERE create_time >= ?1 AND create_time < datetime(?1, '+1 hour')",
                )?;
                let rows = stmt.query_map(rusqlite::params![hour_start], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, f64>(2)?,
                    ))
                })?;
                let mut grouped: HashMap<(String, String), Vec<f64>> = HashMap::new();
                for row in rows {
                    let (rid, key, value) = row?;
                    grouped.entry((rid, key)).or_default().push(value);
                }
                if grouped.is_empty() {
                    return Ok(0);
                }
                let mut insert = conn.prepare(
                    "INSERT INTO ops_resource_metric_hourly \
                     (id, resource_id, metric_key, hour, avg, min, max, p95, sample_count, create_time) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, CURRENT_TIMESTAMP)",
                )?;
                let mut count = 0u64;
                for ((rid, key), values) in grouped {
                    let sum: f64 = values.iter().sum();
                    let avg = sum / values.len() as f64;
                    let min = values.iter().cloned().fold(f64::INFINITY, f64::min);
                    let max = values.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
                    let p95 = percentile(&values, 0.95);
                    insert.execute(rusqlite::params![
                        uuid::Uuid::new_v4().to_string(),
                        rid,
                        key,
                        hour_start,
                        avg,
                        min,
                        max,
                        p95,
                        values.len() as i64,
                    ])?;
                    count += 1;
                }
                Ok(count)
            })
            .await
    }

    async fn aggregate_day(&self, day: &str) -> Result<u64> {
        let day = day.to_string();
        self.db
            .query(move |conn| {
                let affected = conn.execute(
                    "INSERT INTO ops_resource_metric_daily \
                     (id, resource_id, metric_key, day, avg, min, max, p95, sample_count, create_time) \
                     SELECT lower(hex(randomblob(16))), resource_id, metric_key, ?1, \
                            AVG(avg), MIN(min), MAX(max), MAX(p95), SUM(sample_count), CURRENT_TIMESTAMP \
                     FROM ops_resource_metric_hourly WHERE hour >= ?1 AND hour < date(?1, '+1 day') \
                     GROUP BY resource_id, metric_key",
                    rusqlite::params![day],
                )?;
                Ok(affected as u64)
            })
            .await
    }

    async fn cleanup_aggregates(&self, hourly_keep_days: i64, daily_keep_days: i64) -> Result<u64> {
        let hourly_keep_days = hourly_keep_days.max(1);
        let daily_keep_days = daily_keep_days.max(1);
        self.db
            .query(move |conn| {
                let mut affected = conn.execute(
                    "DELETE FROM ops_resource_metric_hourly WHERE hour < datetime('now', ?1)",
                    rusqlite::params![format!("-{hourly_keep_days} days")],
                )? as u64;
                affected += conn.execute(
                    "DELETE FROM ops_resource_metric_daily WHERE day < date('now', ?1)",
                    rusqlite::params![format!("-{daily_keep_days} days")],
                )? as u64;
                Ok(affected)
            })
            .await
    }

    async fn select_metric_keys(&self, resource_id: &str) -> Result<Vec<String>> {
        let resource_id = resource_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT DISTINCT metric_key FROM ops_resource_metric \
                     WHERE resource_id = ?1 ORDER BY metric_key ASC",
                )?;
                let rows = stmt.query_map(rusqlite::params![resource_id], |row| {
                    row.get::<_, String>(0)
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(StorageError::from)
            })
            .await
    }
}

/// 小时/日聚合 PO 转换辅助（供报表/趋势读取，保持与既有聚合表同构）
pub fn hourly_po_from_row(row: &rusqlite::Row) -> rusqlite::Result<OpsResourceMetricHourlyPo> {
    Ok(OpsResourceMetricHourlyPo {
        id: row.get(0)?,
        resource_id: row.get(1)?,
        metric_key: row.get(2)?,
        hour: row.get(3)?,
        avg: row.get(4)?,
        min: row.get(5)?,
        max: row.get(6)?,
        p95: row.get(7)?,
        sample_count: row.get(8)?,
        create_time: row.get(9)?,
    })
}

/// 日聚合 PO 转换辅助
pub fn daily_po_from_row(row: &rusqlite::Row) -> rusqlite::Result<OpsResourceMetricDailyPo> {
    Ok(OpsResourceMetricDailyPo {
        id: row.get(0)?,
        resource_id: row.get(1)?,
        metric_key: row.get(2)?,
        day: row.get(3)?,
        avg: row.get(4)?,
        min: row.get(5)?,
        max: row.get(6)?,
        p95: row.get(7)?,
        sample_count: row.get(8)?,
        create_time: row.get(9)?,
    })
}

/// 明细 PO 转换辅助
pub fn detail_po_from_row(row: &rusqlite::Row) -> rusqlite::Result<OpsResourceMetricPo> {
    map_detail_row(row)
}

/// 明细列名（外部拼 SQL 用）
pub const RESOURCE_DETAIL_COLUMNS: &str = DETAIL_COLUMNS;