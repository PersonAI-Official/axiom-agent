//! 运维服务器指标采样 Mapper

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::OpsServerMetricPo;
use crate::error::{Result, StorageError};

/// 运维服务器指标采样 Mapper trait
#[async_trait]
pub trait OpsServerMetricMapper: Send + Sync {
    async fn insert(&self, po: &OpsServerMetricPo) -> Result<()>;
    async fn select_by_server_time_range(
        &self,
        server_id: &str,
        start_time: &str,
        end_time: &str,
    ) -> Result<Vec<OpsServerMetricPo>>;
    async fn select_latest_all(&self) -> Result<Vec<OpsServerMetricPo>>;
    /// 删除超过 retention_hours 小时的旧指标记录
    async fn delete_expired(&self, retention_hours: i64) -> Result<u64>;
    async fn delete_by_server(&self, server_id: &str) -> Result<u64>;
    /// 查询全部服务器指定时间范围内的指标采样（聚合用，按 create_time 正序）
    async fn select_all_time_range(&self, from: &str, to: &str) -> Result<Vec<OpsServerMetricPo>>;
    /// 按时间桶统计有采样的 distinct server_id 数量（仪表盘趋势用）
    async fn count_distinct_servers_bucketed(
        &self,
        from: &str,
        to: &str,
        bucket_secs: i64,
    ) -> Result<Vec<(String, i64)>>;
}

/// 运维服务器指标采样 Mapper 实现
pub struct OpsServerMetricMapperImpl {
    db: Arc<DbPool>,
}

impl OpsServerMetricMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl OpsServerMetricMapper for OpsServerMetricMapperImpl {
    async fn insert(&self, po: &OpsServerMetricPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO ops_server_metric (id, server_id, cpu, memory, disk, \
                     net_in, net_out, disk_read, disk_write, net_latency, net_loss, \
                     load_avg, uptime_seconds, cpu_cores, memory_total_mb, disk_total_mb, connections, \
                     tcp_time_wait, max_conns, thread_count, max_threads, max_bandwidth, source, create_time, physical_memory_mb, disks_json) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, \
                     COALESCE(?, CURRENT_TIMESTAMP), ?, ?)",
                    rusqlite::params![
                        po.id,
                        po.server_id,
                        po.cpu,
                        po.memory,
                        po.disk,
                        po.net_in,
                        po.net_out,
                        po.disk_read,
                        po.disk_write,
                        po.net_latency,
                        po.net_loss,
                        po.load_avg,
                        po.uptime_seconds,
                        po.cpu_cores,
                        po.memory_total_mb,
                        po.disk_total_mb,
                        po.connections,
                        po.tcp_time_wait,
                        po.max_conns,
                        po.thread_count,
                        po.max_threads,
                        po.max_bandwidth,
                        po.source,
                        po.create_time,
                        po.physical_memory_mb,
                        po.disks_json,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn select_by_server_time_range(
        &self,
        server_id: &str,
        start_time: &str,
        end_time: &str,
    ) -> Result<Vec<OpsServerMetricPo>> {
        let server_id = server_id.to_string();
        let start_time = start_time.to_string();
        let end_time = end_time.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, server_id, cpu, memory, disk, net_in, net_out, \
                     disk_read, disk_write, net_latency, net_loss, load_avg, \
                     uptime_seconds, cpu_cores, memory_total_mb, disk_total_mb, connections, tcp_time_wait, \
                     max_conns, thread_count, max_threads, max_bandwidth, source, create_time, physical_memory_mb, disks_json \
                     FROM ops_server_metric \
                     WHERE server_id = ? AND create_time >= ? AND create_time <= ? \
                     ORDER BY create_time ASC",
                )?;
                let rows = stmt.query_map(
                    rusqlite::params![server_id, start_time, end_time],
                    |row| {
                        Ok(OpsServerMetricPo {
                            id: row.get(0)?,
                            server_id: row.get(1)?,
                            cpu: row.get(2)?,
                            memory: row.get(3)?,
                            disk: row.get(4)?,
                            net_in: row.get(5)?,
                            net_out: row.get(6)?,
                            disk_read: row.get(7)?,
                            disk_write: row.get(8)?,
                            net_latency: row.get(9)?,
                            net_loss: row.get(10)?,
                            load_avg: row.get(11)?,
                            uptime_seconds: row.get(12)?,
                            cpu_cores: row.get(13)?,
                            memory_total_mb: row.get(14)?,
                            disk_total_mb: row.get(15)?,
                            connections: row.get(16)?,
                            tcp_time_wait: row.get(17)?,
                            max_conns: row.get(18)?,
                            thread_count: row.get(19)?,
                            max_threads: row.get(20)?,
                            max_bandwidth: row.get(21)?,
                            source: row.get(22)?,
                            create_time: row.get(23)?,
                            physical_memory_mb: row.get(24)?,
                            disks_json: row.get(25)?,
                        })
                    },
                )?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_latest_all(&self) -> Result<Vec<OpsServerMetricPo>> {
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT m.id, m.server_id, m.cpu, m.memory, m.disk, \
                     m.net_in, m.net_out, m.disk_read, m.disk_write, m.net_latency, m.net_loss, \
                     m.load_avg, m.uptime_seconds, m.cpu_cores, m.memory_total_mb, m.disk_total_mb, \
                     m.connections, m.tcp_time_wait, m.max_conns, m.thread_count, m.max_threads, m.max_bandwidth, m.source, m.create_time, m.physical_memory_mb, m.disks_json \
                     FROM ops_server_metric m \
                     INNER JOIN ( \
                         SELECT server_id, MAX(create_time) AS max_time \
                         FROM ops_server_metric GROUP BY server_id \
                     ) latest ON m.server_id = latest.server_id \
                     AND m.create_time = latest.max_time",
                )?;
                let rows = stmt.query_map([], |row| {
                    Ok(OpsServerMetricPo {
                        id: row.get(0)?,
                        server_id: row.get(1)?,
                        cpu: row.get(2)?,
                        memory: row.get(3)?,
                        disk: row.get(4)?,
                        net_in: row.get(5)?,
                        net_out: row.get(6)?,
                        disk_read: row.get(7)?,
                        disk_write: row.get(8)?,
                        net_latency: row.get(9)?,
                        net_loss: row.get(10)?,
                        load_avg: row.get(11)?,
                        uptime_seconds: row.get(12)?,
                        cpu_cores: row.get(13)?,
                        memory_total_mb: row.get(14)?,
                        disk_total_mb: row.get(15)?,
                        connections: row.get(16)?,
                        tcp_time_wait: row.get(17)?,
                        max_conns: row.get(18)?,
                        thread_count: row.get(19)?,
                        max_threads: row.get(20)?,
                        max_bandwidth: row.get(21)?,
                        source: row.get(22)?,
                        create_time: row.get(23)?,
                            physical_memory_mb: row.get(24)?,
                            disks_json: row.get(25)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn delete_expired(&self, retention_hours: i64) -> Result<u64> {
        let retention_hours = retention_hours.max(1);
        self.db
            .query(move |conn| {
                let deleted = conn.execute(
                    "DELETE FROM ops_server_metric WHERE create_time < datetime('now', ?)",
                    [format!("-{} hours", retention_hours)],
                )?;
                Ok(deleted as u64)
            })
            .await
    }

    async fn delete_by_server(&self, server_id: &str) -> Result<u64> {
        let server_id = server_id.to_string();
        self.db
            .query(move |conn| {
                let deleted = conn.execute(
                    "DELETE FROM ops_server_metric WHERE server_id = ?",
                    rusqlite::params![server_id],
                )?;
                Ok(deleted as u64)
            })
            .await
    }

    async fn select_all_time_range(&self, from: &str, to: &str) -> Result<Vec<OpsServerMetricPo>> {
        let from = from.to_string();
        let to = to.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, server_id, cpu, memory, disk, net_in, net_out, \
                     disk_read, disk_write, net_latency, net_loss, load_avg, \
                     uptime_seconds, cpu_cores, memory_total_mb, disk_total_mb, connections, tcp_time_wait, \
                     max_conns, thread_count, max_threads, max_bandwidth, source, create_time, physical_memory_mb, disks_json \
                     FROM ops_server_metric \
                     WHERE create_time >= ? AND create_time <= ? ORDER BY create_time ASC",
                )?;
                let rows = stmt.query_map(rusqlite::params![from, to], |row| {
                    Ok(OpsServerMetricPo {
                        id: row.get(0)?,
                        server_id: row.get(1)?,
                        cpu: row.get(2)?,
                        memory: row.get(3)?,
                        disk: row.get(4)?,
                        net_in: row.get(5)?,
                        net_out: row.get(6)?,
                        disk_read: row.get(7)?,
                        disk_write: row.get(8)?,
                        net_latency: row.get(9)?,
                        net_loss: row.get(10)?,
                        load_avg: row.get(11)?,
                        uptime_seconds: row.get(12)?,
                        cpu_cores: row.get(13)?,
                        memory_total_mb: row.get(14)?,
                        disk_total_mb: row.get(15)?,
                        connections: row.get(16)?,
                        tcp_time_wait: row.get(17)?,
                        max_conns: row.get(18)?,
                        thread_count: row.get(19)?,
                        max_threads: row.get(20)?,
                        max_bandwidth: row.get(21)?,
                        source: row.get(22)?,
                        create_time: row.get(23)?,
                            physical_memory_mb: row.get(24)?,
                            disks_json: row.get(25)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn count_distinct_servers_bucketed(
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
                           COUNT(DISTINCT server_id) AS cnt \
                           FROM ops_server_metric \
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

#[cfg(test)]
mod tests {
    use super::*;

    const OPS_SERVER_METRIC_TABLE_DDL: &str = r#"
        CREATE TABLE IF NOT EXISTS `ops_server_metric` (
            `id` VARCHAR(60) PRIMARY KEY,
            `server_id` VARCHAR(60) NOT NULL,
            `cpu` REAL NOT NULL DEFAULT 0,
            `memory` REAL NOT NULL DEFAULT 0,
            `disk` REAL NOT NULL DEFAULT 0,
            `net_in` REAL NOT NULL DEFAULT 0,
            `net_out` REAL NOT NULL DEFAULT 0,
            `disk_read` REAL NOT NULL DEFAULT 0,
            `disk_write` REAL NOT NULL DEFAULT 0,
            `net_latency` REAL NOT NULL DEFAULT 0,
            `net_loss` REAL NOT NULL DEFAULT 0,
            `load_avg` VARCHAR(50) NOT NULL DEFAULT '',
            `uptime_seconds` INTEGER NOT NULL DEFAULT 0,
            `cpu_cores` INTEGER NOT NULL DEFAULT 0,
            `memory_total_mb` REAL NOT NULL DEFAULT 0,
            `disk_total_mb` REAL NOT NULL DEFAULT 0,
            `physical_memory_mb` REAL NOT NULL DEFAULT 0,
            `disks_json` TEXT NOT NULL DEFAULT '[]',
            `connections` INTEGER NOT NULL DEFAULT 0,
            `tcp_time_wait` INTEGER NOT NULL DEFAULT 0,
            `max_conns` INTEGER NOT NULL DEFAULT 0,
            `thread_count` INTEGER NOT NULL DEFAULT 0,
            `max_threads` INTEGER NOT NULL DEFAULT 0,
            `max_bandwidth` REAL NOT NULL DEFAULT 0,
            `source` VARCHAR(20) NOT NULL DEFAULT 'ssh',
            `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP
        );
    "#;

    fn metric_po(id: &str, server_id: &str, cpu: f64, create_time: Option<&str>) -> OpsServerMetricPo {
        OpsServerMetricPo {
            id: id.to_string(),
            server_id: server_id.to_string(),
            cpu,
            memory: 50.0,
            disk: 60.0,
            net_in: 100.0,
            net_out: 200.0,
            disk_read: 300.0,
            disk_write: 400.0,
            net_latency: 1.5,
            net_loss: 0.0,
            load_avg: "0.42, 0.58, 0.71".to_string(),
            uptime_seconds: 86400,
            cpu_cores: 4,
            memory_total_mb: 8192.0,
            disk_total_mb: 307200.0,
            physical_memory_mb: 8192.0,
            disks_json: "[]".into(),
            connections: 50,
            tcp_time_wait: 5,
            max_conns: 65535,
            thread_count: 4123,
            max_threads: 254936,
            max_bandwidth: 125_000.0,
            source: "ssh".to_string(),
            create_time: create_time.map(|t| t.to_string()),
        }
    }

    async fn test_db() -> Arc<DbPool> {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            conn.execute_batch(OPS_SERVER_METRIC_TABLE_DDL)?;
            Ok(())
        })
        .await
        .unwrap();
        db
    }

    #[tokio::test]
    async fn test_insert_and_time_range_query_ascending() {
        let db = test_db().await;
        let mapper = OpsServerMetricMapperImpl::new(db);
        mapper
            .insert(&metric_po("m1", "srv-1", 10.0, Some("2026-07-29 10:00:00")))
            .await
            .unwrap();
        mapper
            .insert(&metric_po("m2", "srv-1", 20.0, Some("2026-07-29 10:05:00")))
            .await
            .unwrap();
        mapper
            .insert(&metric_po("m3", "srv-1", 30.0, Some("2026-07-29 10:10:00")))
            .await
            .unwrap();
        mapper
            .insert(&metric_po("m4", "srv-2", 99.0, Some("2026-07-29 10:05:00")))
            .await
            .unwrap();

        let rows = mapper
            .select_by_server_time_range("srv-1", "2026-07-29 09:00:00", "2026-07-29 11:00:00")
            .await
            .unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].id, "m1");
        assert_eq!(rows[1].id, "m2");
        assert_eq!(rows[2].id, "m3");

        let rows = mapper
            .select_by_server_time_range("srv-1", "2026-07-29 10:01:00", "2026-07-29 11:00:00")
            .await
            .unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].id, "m2");
    }

    #[tokio::test]
    async fn test_insert_defaults_create_time() {
        let db = test_db().await;
        let mapper = OpsServerMetricMapperImpl::new(db);
        mapper.insert(&metric_po("m1", "srv-1", 42.5, None)).await.unwrap();

        let rows = mapper
            .select_by_server_time_range("srv-1", "2000-01-01 00:00:00", "2100-01-01 00:00:00")
            .await
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].cpu, 42.5);
        assert!(rows[0].create_time.is_some());
    }

    #[tokio::test]
    async fn test_select_latest_all() {
        let db = test_db().await;
        let mapper = OpsServerMetricMapperImpl::new(db);
        mapper
            .insert(&metric_po("m1", "srv-1", 10.0, Some("2026-07-29 10:00:00")))
            .await
            .unwrap();
        mapper
            .insert(&metric_po("m2", "srv-1", 20.0, Some("2026-07-29 10:05:00")))
            .await
            .unwrap();
        mapper
            .insert(&metric_po("m3", "srv-2", 30.0, Some("2026-07-29 10:01:00")))
            .await
            .unwrap();

        let latest = mapper.select_latest_all().await.unwrap();
        assert_eq!(latest.len(), 2);
        let by_server: std::collections::HashMap<_, _> =
            latest.iter().map(|m| (m.server_id.as_str(), m)).collect();
        assert_eq!(by_server["srv-1"].id, "m2");
        assert_eq!(by_server["srv-2"].id, "m3");
    }

    #[tokio::test]
    async fn test_delete_expired() {
        let db = test_db().await;
        let mapper = OpsServerMetricMapperImpl::new(db);
        mapper
            .insert(&metric_po("old", "srv-1", 1.0, Some("2020-01-01 00:00:00")))
            .await
            .unwrap();
        mapper.insert(&metric_po("new", "srv-1", 2.0, None)).await.unwrap();

        let deleted = mapper.delete_expired(24).await.unwrap();
        assert_eq!(deleted, 1);

        let rows = mapper
            .select_by_server_time_range("srv-1", "2000-01-01 00:00:00", "2100-01-01 00:00:00")
            .await
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "new");
    }
}
