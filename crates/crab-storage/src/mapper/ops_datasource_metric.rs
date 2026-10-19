//! 数据源指标采样与聚合 Mapper（02-数据库设计 §3.4.20 / §3.4.21）
//!
//! - 明细表 `ops_datasource_metric`：七大类指标固定列，仅保留近 N 小时
//! - 聚合表 `ops_datasource_metric_hourly` / `ops_datasource_metric_daily`：
//!   结构 datasource_id + metric + hour/day + avg/min/max/p95/sample_count，
//!   由 DbMetricAggregator 按 [`DATASOURCE_METRIC_COLUMNS`] 列清单批量滚算
//!   （照 ops_metric_aggregation.rs 的两级聚合写法）

use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::db::DbPool;
use crate::entity::OpsDatasourceMetricPo;
use crate::error::{Result, StorageError};

/// 参与聚合滚算的指标列清单：§3.3 中除
/// id / datasource_id / connected / latency_ms / extra_json / create_time 外的全部列
pub const DATASOURCE_METRIC_COLUMNS: &[&str] = &[
    // ① 连接与会话
    "active_conns",
    "max_conns",
    "conn_used_pct",
    "max_used_conns",
    "threads_running",
    "threads_connected",
    "threads_created",
    "sleep_conns",
    "aborted_conns",
    "long_running_queries",
    "long_running_txs",
    // ② 吞吐量与性能
    "qps",
    "qps_select",
    "qps_insert",
    "qps_update",
    "qps_delete",
    "qps_commit",
    "tps",
    "slow_queries",
    "slow_query_rate",
    "select_scan",
    "full_join_scan",
    "tmp_disk_tables",
    "sort_merge_passes",
    // ③ 锁与并发
    "row_lock_waits",
    "row_lock_wait_us",
    "table_lock_waits",
    "deadlocks",
    "blocking_sessions",
    // ④ 缓存效率
    "buffer_pool_hit_ratio",
    "buffer_pool_used_pct",
    "dirty_page_pct",
    // ⑤ 复制状态
    "repl_io_running",
    "repl_sql_running",
    "repl_lag_sec",
    "relay_log_pending",
    // ⑥ 空间与容量
    "data_size_mb",
    "index_size_mb",
    "data_free_mb",
    "log_size_mb",
    // ⑦ 错误与异常
    "connection_errors",
    "rollback_rate",
    "open_tables",
];

/// 从采样记录按列名取指标值（聚合滚算用，未知列名返回 0）
pub fn datasource_metric_value(s: &OpsDatasourceMetricPo, metric: &str) -> f64 {
    match metric {
        "active_conns" => s.active_conns as f64,
        "max_conns" => s.max_conns as f64,
        "conn_used_pct" => s.conn_used_pct,
        "max_used_conns" => s.max_used_conns as f64,
        "threads_running" => s.threads_running as f64,
        "threads_connected" => s.threads_connected as f64,
        "threads_created" => s.threads_created as f64,
        "sleep_conns" => s.sleep_conns as f64,
        "aborted_conns" => s.aborted_conns as f64,
        "long_running_queries" => s.long_running_queries as f64,
        "long_running_txs" => s.long_running_txs as f64,
        "qps" => s.qps,
        "qps_select" => s.qps_select,
        "qps_insert" => s.qps_insert,
        "qps_update" => s.qps_update,
        "qps_delete" => s.qps_delete,
        "qps_commit" => s.qps_commit,
        "tps" => s.tps,
        "slow_queries" => s.slow_queries as f64,
        "slow_query_rate" => s.slow_query_rate,
        "select_scan" => s.select_scan as f64,
        "full_join_scan" => s.full_join_scan as f64,
        "tmp_disk_tables" => s.tmp_disk_tables as f64,
        "sort_merge_passes" => s.sort_merge_passes as f64,
        "row_lock_waits" => s.row_lock_waits as f64,
        "row_lock_wait_us" => s.row_lock_wait_us,
        "table_lock_waits" => s.table_lock_waits as f64,
        "deadlocks" => s.deadlocks as f64,
        "blocking_sessions" => s.blocking_sessions as f64,
        "buffer_pool_hit_ratio" => s.buffer_pool_hit_ratio,
        "buffer_pool_used_pct" => s.buffer_pool_used_pct,
        "dirty_page_pct" => s.dirty_page_pct,
        "repl_io_running" => s.repl_io_running as f64,
        "repl_sql_running" => s.repl_sql_running as f64,
        "repl_lag_sec" => s.repl_lag_sec as f64,
        "relay_log_pending" => s.relay_log_pending as f64,
        "data_size_mb" => s.data_size_mb,
        "index_size_mb" => s.index_size_mb,
        "data_free_mb" => s.data_free_mb,
        "log_size_mb" => s.log_size_mb,
        "connection_errors" => s.connection_errors as f64,
        "rollback_rate" => s.rollback_rate,
        "open_tables" => s.open_tables as f64,
        _ => 0.0,
    }
}

// ─── 聚合表 PO ───────────────────────────────────────────────

/// 数据源指标小时级聚合 PO（ops_datasource_metric_hourly）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsDatasourceMetricHourlyPo {
    pub id: String,
    pub datasource_id: String,
    pub metric: String,
    pub hour: String,
    pub avg: f64,
    pub min: f64,
    pub max: f64,
    pub p95: f64,
    pub sample_count: i64,
    pub create_time: Option<String>,
}

/// 数据源指标日级聚合 PO（ops_datasource_metric_daily）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsDatasourceMetricDailyPo {
    pub id: String,
    pub datasource_id: String,
    pub metric: String,
    pub day: String,
    pub avg: f64,
    pub min: f64,
    pub max: f64,
    pub p95: f64,
    pub sample_count: i64,
    pub create_time: Option<String>,
}

// ─── 明细表 Mapper ───────────────────────────────────────────

/// 数据源指标采样 Mapper trait
#[async_trait]
pub trait OpsDatasourceMetricMapper: Send + Sync {
    async fn insert(&self, po: &OpsDatasourceMetricPo) -> Result<()>;
    /// 每个数据源最新一条采样（列表页水位展示，仿 ops_server_metric 的 select_latest_all）
    async fn select_latest_all(&self) -> Result<Vec<OpsDatasourceMetricPo>>;
    /// 指定数据源时间范围内的采样序列（按 create_time 正序）
    async fn select_by_datasource_time_range(
        &self,
        datasource_id: &str,
        start_time: &str,
        end_time: &str,
    ) -> Result<Vec<OpsDatasourceMetricPo>>;
    /// 查询全部数据源指定时间范围内的采样（小时聚合滚算用，按 create_time 正序）
    async fn select_all_time_range(
        &self,
        from: &str,
        to: &str,
    ) -> Result<Vec<OpsDatasourceMetricPo>>;
    /// 删除超过 retention_hours 小时的旧明细
    async fn delete_expired(&self, retention_hours: i64) -> Result<u64>;
    /// 删除指定数据源的全部明细（数据源删除联动用）
    async fn delete_by_datasource(&self, datasource_id: &str) -> Result<u64>;
    /// 按时间桶统计有采样的 distinct datasource_id 数量（仪表盘趋势用）
    async fn count_distinct_datasources_bucketed(
        &self,
        from: &str,
        to: &str,
        bucket_secs: i64,
    ) -> Result<Vec<(String, i64)>>;
}

/// 数据源指标采样 Mapper 实现
pub struct OpsDatasourceMetricMapperImpl {
    db: Arc<DbPool>,
}

impl OpsDatasourceMetricMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

const DETAIL_COLUMNS: &str = "id, datasource_id, connected, latency_ms, \
     active_conns, max_conns, conn_used_pct, max_used_conns, threads_running, \
     threads_connected, threads_created, sleep_conns, aborted_conns, \
     long_running_queries, long_running_txs, \
     qps, qps_select, qps_insert, qps_update, qps_delete, qps_commit, tps, \
     slow_queries, slow_query_rate, select_scan, full_join_scan, tmp_disk_tables, \
     sort_merge_passes, \
     row_lock_waits, row_lock_wait_us, table_lock_waits, deadlocks, blocking_sessions, \
     buffer_pool_hit_ratio, buffer_pool_used_pct, dirty_page_pct, \
     repl_io_running, repl_sql_running, repl_lag_sec, relay_log_pending, \
     data_size_mb, index_size_mb, data_free_mb, log_size_mb, \
     connection_errors, rollback_rate, open_tables, \
     extra_json, create_time";

/// select_latest_all 联表查询用（列名带 `m.` 前缀，避免与子查询的 datasource_id 歧义）
const DETAIL_COLUMNS_PREFIXED: &str = "m.id, m.datasource_id, m.connected, m.latency_ms, \
     m.active_conns, m.max_conns, m.conn_used_pct, m.max_used_conns, m.threads_running, \
     m.threads_connected, m.threads_created, m.sleep_conns, m.aborted_conns, \
     m.long_running_queries, m.long_running_txs, \
     m.qps, m.qps_select, m.qps_insert, m.qps_update, m.qps_delete, m.qps_commit, m.tps, \
     m.slow_queries, m.slow_query_rate, m.select_scan, m.full_join_scan, m.tmp_disk_tables, \
     m.sort_merge_passes, \
     m.row_lock_waits, m.row_lock_wait_us, m.table_lock_waits, m.deadlocks, m.blocking_sessions, \
     m.buffer_pool_hit_ratio, m.buffer_pool_used_pct, m.dirty_page_pct, \
     m.repl_io_running, m.repl_sql_running, m.repl_lag_sec, m.relay_log_pending, \
     m.data_size_mb, m.index_size_mb, m.data_free_mb, m.log_size_mb, \
     m.connection_errors, m.rollback_rate, m.open_tables, \
     m.extra_json, m.create_time";

fn map_detail(row: &rusqlite::Row) -> rusqlite::Result<OpsDatasourceMetricPo> {
    Ok(OpsDatasourceMetricPo {
        id: row.get(0)?,
        datasource_id: row.get(1)?,
        connected: row.get(2)?,
        latency_ms: row.get(3)?,
        active_conns: row.get(4)?,
        max_conns: row.get(5)?,
        conn_used_pct: row.get(6)?,
        max_used_conns: row.get(7)?,
        threads_running: row.get(8)?,
        threads_connected: row.get(9)?,
        threads_created: row.get(10)?,
        sleep_conns: row.get(11)?,
        aborted_conns: row.get(12)?,
        long_running_queries: row.get(13)?,
        long_running_txs: row.get(14)?,
        qps: row.get(15)?,
        qps_select: row.get(16)?,
        qps_insert: row.get(17)?,
        qps_update: row.get(18)?,
        qps_delete: row.get(19)?,
        qps_commit: row.get(20)?,
        tps: row.get(21)?,
        slow_queries: row.get(22)?,
        slow_query_rate: row.get(23)?,
        select_scan: row.get(24)?,
        full_join_scan: row.get(25)?,
        tmp_disk_tables: row.get(26)?,
        sort_merge_passes: row.get(27)?,
        row_lock_waits: row.get(28)?,
        row_lock_wait_us: row.get(29)?,
        table_lock_waits: row.get(30)?,
        deadlocks: row.get(31)?,
        blocking_sessions: row.get(32)?,
        buffer_pool_hit_ratio: row.get(33)?,
        buffer_pool_used_pct: row.get(34)?,
        dirty_page_pct: row.get(35)?,
        repl_io_running: row.get(36)?,
        repl_sql_running: row.get(37)?,
        repl_lag_sec: row.get(38)?,
        relay_log_pending: row.get(39)?,
        data_size_mb: row.get(40)?,
        index_size_mb: row.get(41)?,
        data_free_mb: row.get(42)?,
        log_size_mb: row.get(43)?,
        connection_errors: row.get(44)?,
        rollback_rate: row.get(45)?,
        open_tables: row.get(46)?,
        extra_json: row.get(47)?,
        create_time: row.get(48)?,
    })
}

#[async_trait]
impl OpsDatasourceMetricMapper for OpsDatasourceMetricMapperImpl {
    async fn insert(&self, po: &OpsDatasourceMetricPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO ops_datasource_metric (id, datasource_id, connected, latency_ms, \
                     active_conns, max_conns, conn_used_pct, max_used_conns, threads_running, \
                     threads_connected, threads_created, sleep_conns, aborted_conns, \
                     long_running_queries, long_running_txs, \
                     qps, qps_select, qps_insert, qps_update, qps_delete, qps_commit, tps, \
                     slow_queries, slow_query_rate, select_scan, full_join_scan, \
                     tmp_disk_tables, sort_merge_passes, \
                     row_lock_waits, row_lock_wait_us, table_lock_waits, deadlocks, \
                     blocking_sessions, \
                     buffer_pool_hit_ratio, buffer_pool_used_pct, dirty_page_pct, \
                     repl_io_running, repl_sql_running, repl_lag_sec, relay_log_pending, \
                     data_size_mb, index_size_mb, data_free_mb, log_size_mb, \
                     connection_errors, rollback_rate, open_tables, extra_json, create_time) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, \
                     ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, \
                     ?, ?, ?, COALESCE(?, CURRENT_TIMESTAMP))",
                    rusqlite::params![
                        po.id,
                        po.datasource_id,
                        po.connected,
                        po.latency_ms,
                        po.active_conns,
                        po.max_conns,
                        po.conn_used_pct,
                        po.max_used_conns,
                        po.threads_running,
                        po.threads_connected,
                        po.threads_created,
                        po.sleep_conns,
                        po.aborted_conns,
                        po.long_running_queries,
                        po.long_running_txs,
                        po.qps,
                        po.qps_select,
                        po.qps_insert,
                        po.qps_update,
                        po.qps_delete,
                        po.qps_commit,
                        po.tps,
                        po.slow_queries,
                        po.slow_query_rate,
                        po.select_scan,
                        po.full_join_scan,
                        po.tmp_disk_tables,
                        po.sort_merge_passes,
                        po.row_lock_waits,
                        po.row_lock_wait_us,
                        po.table_lock_waits,
                        po.deadlocks,
                        po.blocking_sessions,
                        po.buffer_pool_hit_ratio,
                        po.buffer_pool_used_pct,
                        po.dirty_page_pct,
                        po.repl_io_running,
                        po.repl_sql_running,
                        po.repl_lag_sec,
                        po.relay_log_pending,
                        po.data_size_mb,
                        po.index_size_mb,
                        po.data_free_mb,
                        po.log_size_mb,
                        po.connection_errors,
                        po.rollback_rate,
                        po.open_tables,
                        po.extra_json,
                        po.create_time,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn select_latest_all(&self) -> Result<Vec<OpsDatasourceMetricPo>> {
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {DETAIL_COLUMNS_PREFIXED} FROM ops_datasource_metric m \
                     INNER JOIN ( \
                         SELECT datasource_id, MAX(create_time) AS max_time \
                         FROM ops_datasource_metric GROUP BY datasource_id \
                     ) latest ON m.datasource_id = latest.datasource_id \
                     AND m.create_time = latest.max_time"
                ))?;
                let rows = stmt.query_map([], map_detail)?;
                rows.collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(StorageError::from)
            })
            .await
    }

    async fn select_by_datasource_time_range(
        &self,
        datasource_id: &str,
        start_time: &str,
        end_time: &str,
    ) -> Result<Vec<OpsDatasourceMetricPo>> {
        let datasource_id = datasource_id.to_string();
        let start_time = start_time.to_string();
        let end_time = end_time.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {DETAIL_COLUMNS} FROM ops_datasource_metric \
                     WHERE datasource_id = ? AND create_time >= ? AND create_time <= ? \
                     ORDER BY create_time ASC"
                ))?;
                let rows = stmt.query_map(
                    rusqlite::params![datasource_id, start_time, end_time],
                    map_detail,
                )?;
                rows.collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(StorageError::from)
            })
            .await
    }

    async fn select_all_time_range(
        &self,
        from: &str,
        to: &str,
    ) -> Result<Vec<OpsDatasourceMetricPo>> {
        let from = from.to_string();
        let to = to.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {DETAIL_COLUMNS} FROM ops_datasource_metric \
                     WHERE create_time >= ? AND create_time <= ? ORDER BY create_time ASC"
                ))?;
                let rows = stmt.query_map(rusqlite::params![from, to], map_detail)?;
                rows.collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(StorageError::from)
            })
            .await
    }

    async fn delete_expired(&self, retention_hours: i64) -> Result<u64> {
        let retention_hours = retention_hours.max(1);
        self.db
            .query(move |conn| {
                let deleted = conn.execute(
                    "DELETE FROM ops_datasource_metric WHERE create_time < datetime('now', ?)",
                    [format!("-{} hours", retention_hours)],
                )?;
                Ok(deleted as u64)
            })
            .await
    }

    async fn delete_by_datasource(&self, datasource_id: &str) -> Result<u64> {
        let datasource_id = datasource_id.to_string();
        self.db
            .query(move |conn| {
                let deleted = conn.execute(
                    "DELETE FROM ops_datasource_metric WHERE datasource_id = ?",
                    rusqlite::params![datasource_id],
                )?;
                Ok(deleted as u64)
            })
            .await
    }

    async fn count_distinct_datasources_bucketed(
        &self,
        from: &str,
        to: &str,
        bucket_secs: i64,
    ) -> Result<Vec<(String, i64)>> {
        let from = from.to_string();
        let to = to.to_string();
        let bucket_secs = bucket_secs.max(1);
        self.db
            .query(move |conn| {
                let sql = "SELECT CAST(strftime('%s', create_time) / ? AS INTEGER) AS bucket, \
                           COUNT(DISTINCT datasource_id) AS cnt \
                           FROM ops_datasource_metric \
                           WHERE create_time >= ? AND create_time <= ? \
                           GROUP BY bucket ORDER BY bucket";
                let mut stmt = conn.prepare(sql)?;
                let rows = stmt.query_map(rusqlite::params![bucket_secs, from, to], |row| {
                    Ok((row.get::<_, i64>(0)?.to_string(), row.get::<_, i64>(1)?))
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }
}

// ─── 小时级聚合 ──────────────────────────────────────────────

/// 数据源指标小时级聚合 Mapper trait
#[async_trait]
pub trait OpsDatasourceMetricHourlyMapper: Send + Sync {
    /// 写入一条小时聚合（同 datasource_id + metric + hour 先删后插，幂等重算）
    async fn insert(&self, po: &OpsDatasourceMetricHourlyPo) -> Result<()>;
    /// 按 (datasource_id, metric) 查询指定小时范围内的聚合记录（按 hour 正序）
    async fn select_series(
        &self,
        datasource_id: &str,
        metric: &str,
        from_hour: &str,
        to_hour: &str,
    ) -> Result<Vec<OpsDatasourceMetricHourlyPo>>;
    /// 删除早于指定时间的小时聚合（保留策略：30 天）
    async fn delete_before(&self, hour: &str) -> Result<u64>;
    /// 查询指定小时范围（含）内全部数据源的聚合记录（日聚合用，按 datasource_id, metric, hour 正序）
    async fn select_all_by_hour_range(
        &self,
        from_hour: &str,
        to_hour: &str,
    ) -> Result<Vec<OpsDatasourceMetricHourlyPo>>;
}

/// 数据源指标小时级聚合 Mapper 实现
pub struct OpsDatasourceMetricHourlyMapperImpl {
    db: Arc<DbPool>,
}

impl OpsDatasourceMetricHourlyMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

const HOURLY_COLUMNS: &str =
    "id, datasource_id, metric, hour, avg, min, max, p95, sample_count, create_time";

fn map_hourly(row: &rusqlite::Row) -> rusqlite::Result<OpsDatasourceMetricHourlyPo> {
    Ok(OpsDatasourceMetricHourlyPo {
        id: row.get(0)?,
        datasource_id: row.get(1)?,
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
impl OpsDatasourceMetricHourlyMapper for OpsDatasourceMetricHourlyMapperImpl {
    async fn insert(&self, po: &OpsDatasourceMetricHourlyPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "DELETE FROM ops_datasource_metric_hourly \
                     WHERE datasource_id = ? AND metric = ? AND hour = ?",
                    rusqlite::params![po.datasource_id, po.metric, po.hour],
                )?;
                conn.execute(
                    "INSERT INTO ops_datasource_metric_hourly \
                     (id, datasource_id, metric, hour, avg, min, max, p95, sample_count, create_time) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, COALESCE(?, CURRENT_TIMESTAMP))",
                    rusqlite::params![
                        po.id,
                        po.datasource_id,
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
        datasource_id: &str,
        metric: &str,
        from_hour: &str,
        to_hour: &str,
    ) -> Result<Vec<OpsDatasourceMetricHourlyPo>> {
        let datasource_id = datasource_id.to_string();
        let metric = metric.to_string();
        let from = from_hour.to_string();
        let to = to_hour.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {HOURLY_COLUMNS} FROM ops_datasource_metric_hourly \
                     WHERE datasource_id = ? AND metric = ? AND hour BETWEEN ? AND ? \
                     ORDER BY hour ASC"
                ))?;
                let rows = stmt.query_map(
                    rusqlite::params![datasource_id, metric, from, to],
                    map_hourly,
                )?;
                rows.collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(StorageError::from)
            })
            .await
    }

    async fn delete_before(&self, hour: &str) -> Result<u64> {
        let hour = hour.to_string();
        self.db
            .query(move |conn| {
                let rows = conn.execute(
                    "DELETE FROM ops_datasource_metric_hourly WHERE hour < ?",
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
    ) -> Result<Vec<OpsDatasourceMetricHourlyPo>> {
        let from = from_hour.to_string();
        let to = to_hour.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {HOURLY_COLUMNS} FROM ops_datasource_metric_hourly \
                     WHERE hour BETWEEN ? AND ? \
                     ORDER BY datasource_id ASC, metric ASC, hour ASC"
                ))?;
                let rows = stmt.query_map(rusqlite::params![from, to], map_hourly)?;
                rows.collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(StorageError::from)
            })
            .await
    }
}

// ─── 日级聚合 ────────────────────────────────────────────────

/// 数据源指标日级聚合 Mapper trait
#[async_trait]
pub trait OpsDatasourceMetricDailyMapper: Send + Sync {
    /// 写入一条日聚合（同 datasource_id + metric + day 先删后插，幂等重算）
    async fn insert(&self, po: &OpsDatasourceMetricDailyPo) -> Result<()>;
    /// 按 (datasource_id, metric) 查询指定日范围内的聚合记录（按 day 正序）
    async fn select_series(
        &self,
        datasource_id: &str,
        metric: &str,
        from_day: &str,
        to_day: &str,
    ) -> Result<Vec<OpsDatasourceMetricDailyPo>>;
    /// 删除早于指定日期的日聚合（保留策略：1 年）
    async fn delete_before(&self, day: &str) -> Result<u64>;
}

/// 数据源指标日级聚合 Mapper 实现
pub struct OpsDatasourceMetricDailyMapperImpl {
    db: Arc<DbPool>,
}

impl OpsDatasourceMetricDailyMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

const DAILY_COLUMNS: &str =
    "id, datasource_id, metric, day, avg, min, max, p95, sample_count, create_time";

fn map_daily(row: &rusqlite::Row) -> rusqlite::Result<OpsDatasourceMetricDailyPo> {
    Ok(OpsDatasourceMetricDailyPo {
        id: row.get(0)?,
        datasource_id: row.get(1)?,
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
impl OpsDatasourceMetricDailyMapper for OpsDatasourceMetricDailyMapperImpl {
    async fn insert(&self, po: &OpsDatasourceMetricDailyPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "DELETE FROM ops_datasource_metric_daily \
                     WHERE datasource_id = ? AND metric = ? AND day = ?",
                    rusqlite::params![po.datasource_id, po.metric, po.day],
                )?;
                conn.execute(
                    "INSERT INTO ops_datasource_metric_daily \
                     (id, datasource_id, metric, day, avg, min, max, p95, sample_count, create_time) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, COALESCE(?, CURRENT_TIMESTAMP))",
                    rusqlite::params![
                        po.id,
                        po.datasource_id,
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
        datasource_id: &str,
        metric: &str,
        from_day: &str,
        to_day: &str,
    ) -> Result<Vec<OpsDatasourceMetricDailyPo>> {
        let datasource_id = datasource_id.to_string();
        let metric = metric.to_string();
        let from = from_day.to_string();
        let to = to_day.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {DAILY_COLUMNS} FROM ops_datasource_metric_daily \
                     WHERE datasource_id = ? AND metric = ? AND day BETWEEN ? AND ? \
                     ORDER BY day ASC"
                ))?;
                let rows = stmt.query_map(
                    rusqlite::params![datasource_id, metric, from, to],
                    map_daily,
                )?;
                rows.collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(StorageError::from)
            })
            .await
    }

    async fn delete_before(&self, day: &str) -> Result<u64> {
        let day = day.to_string();
        self.db
            .query(move |conn| {
                let rows = conn.execute(
                    "DELETE FROM ops_datasource_metric_daily WHERE day < ?",
                    rusqlite::params![day],
                )?;
                Ok(rows as u64)
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPS_DATASOURCE_METRIC_TABLE_DDL: &str = r#"
        CREATE TABLE IF NOT EXISTS `ops_datasource_metric` (
            `id` VARCHAR(60) PRIMARY KEY,
            `datasource_id` VARCHAR(60) NOT NULL,
            `connected` INTEGER NOT NULL DEFAULT 0,
            `latency_ms` REAL NOT NULL DEFAULT 0,
            `active_conns` INTEGER NOT NULL DEFAULT 0,
            `max_conns` INTEGER NOT NULL DEFAULT 0,
            `conn_used_pct` REAL NOT NULL DEFAULT 0,
            `max_used_conns` INTEGER NOT NULL DEFAULT 0,
            `threads_running` INTEGER NOT NULL DEFAULT 0,
            `threads_connected` INTEGER NOT NULL DEFAULT 0,
            `threads_created` INTEGER NOT NULL DEFAULT 0,
            `sleep_conns` INTEGER NOT NULL DEFAULT 0,
            `aborted_conns` INTEGER NOT NULL DEFAULT 0,
            `long_running_queries` INTEGER NOT NULL DEFAULT 0,
            `long_running_txs` INTEGER NOT NULL DEFAULT 0,
            `qps` REAL NOT NULL DEFAULT 0,
            `qps_select` REAL NOT NULL DEFAULT 0,
            `qps_insert` REAL NOT NULL DEFAULT 0,
            `qps_update` REAL NOT NULL DEFAULT 0,
            `qps_delete` REAL NOT NULL DEFAULT 0,
            `qps_commit` REAL NOT NULL DEFAULT 0,
            `tps` REAL NOT NULL DEFAULT 0,
            `slow_queries` INTEGER NOT NULL DEFAULT 0,
            `slow_query_rate` REAL NOT NULL DEFAULT 0,
            `select_scan` INTEGER NOT NULL DEFAULT 0,
            `full_join_scan` INTEGER NOT NULL DEFAULT 0,
            `tmp_disk_tables` INTEGER NOT NULL DEFAULT 0,
            `sort_merge_passes` INTEGER NOT NULL DEFAULT 0,
            `row_lock_waits` INTEGER NOT NULL DEFAULT 0,
            `row_lock_wait_us` REAL NOT NULL DEFAULT 0,
            `table_lock_waits` INTEGER NOT NULL DEFAULT 0,
            `deadlocks` INTEGER NOT NULL DEFAULT 0,
            `blocking_sessions` INTEGER NOT NULL DEFAULT 0,
            `buffer_pool_hit_ratio` REAL NOT NULL DEFAULT 0,
            `buffer_pool_used_pct` REAL NOT NULL DEFAULT 0,
            `dirty_page_pct` REAL NOT NULL DEFAULT 0,
            `repl_io_running` INTEGER NOT NULL DEFAULT -1,
            `repl_sql_running` INTEGER NOT NULL DEFAULT -1,
            `repl_lag_sec` INTEGER NOT NULL DEFAULT -1,
            `relay_log_pending` INTEGER NOT NULL DEFAULT 0,
            `data_size_mb` REAL NOT NULL DEFAULT 0,
            `index_size_mb` REAL NOT NULL DEFAULT 0,
            `data_free_mb` REAL NOT NULL DEFAULT 0,
            `log_size_mb` REAL NOT NULL DEFAULT 0,
            `connection_errors` INTEGER NOT NULL DEFAULT 0,
            `rollback_rate` REAL NOT NULL DEFAULT 0,
            `open_tables` INTEGER NOT NULL DEFAULT 0,
            `extra_json` TEXT,
            `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP
        );
    "#;

    const AGG_TABLES_DDL: &str = r#"
        CREATE TABLE IF NOT EXISTS `ops_datasource_metric_hourly` (
            `id` VARCHAR(60) PRIMARY KEY,
            `datasource_id` VARCHAR(60) NOT NULL,
            `metric` VARCHAR(60) NOT NULL,
            `hour` VARCHAR(20) NOT NULL,
            `avg` REAL NOT NULL DEFAULT 0,
            `min` REAL NOT NULL DEFAULT 0,
            `max` REAL NOT NULL DEFAULT 0,
            `p95` REAL NOT NULL DEFAULT 0,
            `sample_count` INTEGER NOT NULL DEFAULT 0,
            `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP
        );
        CREATE TABLE IF NOT EXISTS `ops_datasource_metric_daily` (
            `id` VARCHAR(60) PRIMARY KEY,
            `datasource_id` VARCHAR(60) NOT NULL,
            `metric` VARCHAR(60) NOT NULL,
            `day` VARCHAR(10) NOT NULL,
            `avg` REAL NOT NULL DEFAULT 0,
            `min` REAL NOT NULL DEFAULT 0,
            `max` REAL NOT NULL DEFAULT 0,
            `p95` REAL NOT NULL DEFAULT 0,
            `sample_count` INTEGER NOT NULL DEFAULT 0,
            `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP
        );
    "#;

    fn metric_po(
        id: &str,
        datasource_id: &str,
        qps: f64,
        create_time: Option<&str>,
    ) -> OpsDatasourceMetricPo {
        OpsDatasourceMetricPo {
            id: id.to_string(),
            datasource_id: datasource_id.to_string(),
            connected: 1,
            latency_ms: 1.5,
            active_conns: 10,
            max_conns: 200,
            conn_used_pct: 5.0,
            max_used_conns: 50,
            threads_running: 2,
            threads_connected: 10,
            threads_created: 100,
            sleep_conns: 8,
            aborted_conns: 0,
            long_running_queries: 0,
            long_running_txs: 0,
            qps,
            qps_select: qps * 0.8,
            qps_insert: qps * 0.1,
            qps_update: qps * 0.05,
            qps_delete: qps * 0.05,
            qps_commit: 1.0,
            tps: 2.0,
            slow_queries: 0,
            slow_query_rate: 0.0,
            select_scan: 3,
            full_join_scan: 0,
            tmp_disk_tables: 1,
            sort_merge_passes: 0,
            row_lock_waits: 0,
            row_lock_wait_us: 0.0,
            table_lock_waits: 0,
            deadlocks: 0,
            blocking_sessions: 0,
            buffer_pool_hit_ratio: 99.5,
            buffer_pool_used_pct: 60.0,
            dirty_page_pct: 1.0,
            repl_io_running: -1,
            repl_sql_running: -1,
            repl_lag_sec: -1,
            relay_log_pending: 0,
            data_size_mb: 1024.0,
            index_size_mb: 256.0,
            data_free_mb: 10.0,
            log_size_mb: 128.0,
            connection_errors: 0,
            rollback_rate: 0.5,
            open_tables: 64,
            extra_json: None,
            create_time: create_time.map(|t| t.to_string()),
        }
    }

    async fn test_db() -> Arc<DbPool> {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            conn.execute_batch(OPS_DATASOURCE_METRIC_TABLE_DDL)?;
            conn.execute_batch(AGG_TABLES_DDL)?;
            Ok(())
        })
        .await
        .unwrap();
        db
    }

    #[tokio::test]
    async fn test_insert_and_time_range_query_ascending() {
        let db = test_db().await;
        let mapper = OpsDatasourceMetricMapperImpl::new(db);
        mapper
            .insert(&metric_po("m1", "ds-1", 10.0, Some("2026-08-19 10:00:00")))
            .await
            .unwrap();
        mapper
            .insert(&metric_po("m2", "ds-1", 20.0, Some("2026-08-19 10:05:00")))
            .await
            .unwrap();
        mapper
            .insert(&metric_po("m3", "ds-2", 99.0, Some("2026-08-19 10:05:00")))
            .await
            .unwrap();

        let rows = mapper
            .select_by_datasource_time_range("ds-1", "2026-08-19 09:00:00", "2026-08-19 11:00:00")
            .await
            .unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].id, "m1");
        assert_eq!(rows[1].id, "m2");
        assert_eq!(rows[0].connected, 1);
        assert_eq!(rows[0].repl_lag_sec, -1);
        assert!((rows[0].buffer_pool_hit_ratio - 99.5).abs() < 1e-9);

        let all = mapper
            .select_all_time_range("2026-08-19 09:00:00", "2026-08-19 11:00:00")
            .await
            .unwrap();
        assert_eq!(all.len(), 3);
    }

    #[tokio::test]
    async fn test_select_latest_all() {
        let db = test_db().await;
        let mapper = OpsDatasourceMetricMapperImpl::new(db);
        mapper
            .insert(&metric_po("m1", "ds-1", 10.0, Some("2026-08-19 10:00:00")))
            .await
            .unwrap();
        mapper
            .insert(&metric_po("m2", "ds-1", 20.0, Some("2026-08-19 10:05:00")))
            .await
            .unwrap();
        mapper
            .insert(&metric_po("m3", "ds-2", 30.0, Some("2026-08-19 10:01:00")))
            .await
            .unwrap();

        let latest = mapper.select_latest_all().await.unwrap();
        assert_eq!(latest.len(), 2);
        let by_ds: std::collections::HashMap<_, _> = latest
            .iter()
            .map(|m| (m.datasource_id.as_str(), m))
            .collect();
        assert_eq!(by_ds["ds-1"].id, "m2");
        assert_eq!(by_ds["ds-2"].id, "m3");
    }

    #[tokio::test]
    async fn test_delete_expired_and_by_datasource() {
        let db = test_db().await;
        let mapper = OpsDatasourceMetricMapperImpl::new(db);
        mapper
            .insert(&metric_po("old", "ds-1", 1.0, Some("2020-01-01 00:00:00")))
            .await
            .unwrap();
        mapper
            .insert(&metric_po("new", "ds-1", 2.0, None))
            .await
            .unwrap();
        mapper
            .insert(&metric_po("other", "ds-2", 3.0, None))
            .await
            .unwrap();

        let deleted = mapper.delete_expired(24).await.unwrap();
        assert_eq!(deleted, 1);

        let deleted = mapper.delete_by_datasource("ds-1").await.unwrap();
        assert_eq!(deleted, 1);

        let rows = mapper
            .select_all_time_range("2000-01-01 00:00:00", "2100-01-01 00:00:00")
            .await
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "other");
    }

    #[tokio::test]
    async fn test_hourly_upsert_series_and_range() {
        let db = test_db().await;
        let mapper = OpsDatasourceMetricHourlyMapperImpl::new(db);

        let hourly_po = |id: &str, ds: &str, hour: &str, avg: f64| OpsDatasourceMetricHourlyPo {
            id: id.to_string(),
            datasource_id: ds.to_string(),
            metric: "qps".to_string(),
            hour: hour.to_string(),
            avg,
            min: avg - 1.0,
            max: avg + 1.0,
            p95: avg + 0.5,
            sample_count: 60,
            create_time: None,
        };

        mapper
            .insert(&hourly_po("h1", "ds-1", "2026-08-19 10:00:00", 10.0))
            .await
            .unwrap();
        mapper
            .insert(&hourly_po("h2", "ds-1", "2026-08-19 11:00:00", 20.0))
            .await
            .unwrap();
        // 同维度重算：先删后插，幂等
        mapper
            .insert(&hourly_po("h3", "ds-1", "2026-08-19 11:00:00", 25.0))
            .await
            .unwrap();
        mapper
            .insert(&hourly_po("h4", "ds-2", "2026-08-19 10:00:00", 99.0))
            .await
            .unwrap();

        let series = mapper
            .select_series("ds-1", "qps", "2026-08-19 00:00:00", "2026-08-19 23:00:00")
            .await
            .unwrap();
        assert_eq!(series.len(), 2);
        assert_eq!(series[1].avg, 25.0);

        let all = mapper
            .select_all_by_hour_range("2026-08-19 00:00:00", "2026-08-19 23:00:00")
            .await
            .unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].datasource_id, "ds-1");

        let deleted = mapper.delete_before("2026-08-19 10:30:00").await.unwrap();
        assert_eq!(deleted, 2);
        let all = mapper
            .select_all_by_hour_range("2026-08-19 00:00:00", "2026-08-19 23:00:00")
            .await
            .unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].id, "h3");
    }

    #[tokio::test]
    async fn test_daily_upsert_series_and_delete() {
        let db = test_db().await;
        let mapper = OpsDatasourceMetricDailyMapperImpl::new(db);

        let daily_po = |id: &str, day: &str, avg: f64| OpsDatasourceMetricDailyPo {
            id: id.to_string(),
            datasource_id: "ds-1".to_string(),
            metric: "qps".to_string(),
            day: day.to_string(),
            avg,
            min: avg - 1.0,
            max: avg + 1.0,
            p95: avg + 0.5,
            sample_count: 1440,
            create_time: None,
        };

        mapper
            .insert(&daily_po("d1", "2026-08-18", 10.0))
            .await
            .unwrap();
        mapper
            .insert(&daily_po("d2", "2026-08-19", 20.0))
            .await
            .unwrap();
        mapper
            .insert(&daily_po("d3", "2026-08-19", 25.0))
            .await
            .unwrap();

        let series = mapper
            .select_series("ds-1", "qps", "2026-08-01", "2026-08-31")
            .await
            .unwrap();
        assert_eq!(series.len(), 2);
        assert_eq!(series[1].avg, 25.0);

        let deleted = mapper.delete_before("2026-08-19").await.unwrap();
        assert_eq!(deleted, 1);
        let series = mapper
            .select_series("ds-1", "qps", "2026-08-01", "2026-08-31")
            .await
            .unwrap();
        assert_eq!(series.len(), 1);
    }

    #[test]
    fn test_metric_columns_cover_value_fn() {
        // 列清单与取值函数一一对应（未知列返回 0）
        let sample = metric_po("m", "ds-1", 42.0, None);
        for col in DATASOURCE_METRIC_COLUMNS {
            let _ = datasource_metric_value(&sample, col);
        }
        assert_eq!(datasource_metric_value(&sample, "qps"), 42.0);
        assert_eq!(datasource_metric_value(&sample, "open_tables"), 64.0);
        assert_eq!(datasource_metric_value(&sample, "unknown_col"), 0.0);
        assert_eq!(DATASOURCE_METRIC_COLUMNS.len(), 43);
    }
}
