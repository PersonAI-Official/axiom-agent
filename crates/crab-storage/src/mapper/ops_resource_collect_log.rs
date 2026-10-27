//! 运维资源采集日志 Mapper
//!
//! 每轮采集/探测写一条：执行了什么（脱敏后）、耗时、产出指标数、失败原因。
//! 页面「采集日志」分区与故障自证都依赖这张表；保留 7 天（由聚合器周期清理）。

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::OpsResourceCollectLogPo;
use crate::error::{Result, StorageError};

/// 资源采集日志 Mapper trait
#[async_trait]
pub trait OpsResourceCollectLogMapper: Send + Sync {
    async fn insert(&self, po: &OpsResourceCollectLogPo) -> Result<()>;
    /// 某资源的最近采集日志（按时间倒序）
    async fn select_by_resource(
        &self,
        resource_id: &str,
        limit: i64,
    ) -> Result<Vec<OpsResourceCollectLogPo>>;
    /// 全量最近日志（采集日志页面用）
    async fn select_recent(&self, limit: i64) -> Result<Vec<OpsResourceCollectLogPo>>;
    async fn delete_by_resource(&self, resource_id: &str) -> Result<u64>;
}

/// 资源采集日志 Mapper 实现
pub struct OpsResourceCollectLogMapperImpl {
    db: Arc<DbPool>,
}

impl OpsResourceCollectLogMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

const COLUMNS: &str = "id, resource_id, data_plane, command, status, duration_ms, metrics_count, \
                       error, create_time";

fn map_row(row: &rusqlite::Row) -> rusqlite::Result<OpsResourceCollectLogPo> {
    Ok(OpsResourceCollectLogPo {
        id: row.get(0)?,
        resource_id: row.get(1)?,
        data_plane: row.get(2)?,
        command: row.get(3)?,
        status: row.get(4)?,
        duration_ms: row.get(5)?,
        metrics_count: row.get(6)?,
        error: row.get(7)?,
        create_time: row.get(8)?,
    })
}

#[async_trait]
impl OpsResourceCollectLogMapper for OpsResourceCollectLogMapperImpl {
    async fn insert(&self, po: &OpsResourceCollectLogPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO ops_resource_collect_log \
                     (id, resource_id, data_plane, command, status, duration_ms, metrics_count, \
                      error, create_time) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, COALESCE(?, CURRENT_TIMESTAMP))",
                    rusqlite::params![
                        po.id,
                        po.resource_id,
                        po.data_plane,
                        po.command,
                        po.status,
                        po.duration_ms,
                        po.metrics_count,
                        po.error,
                        po.create_time,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn select_by_resource(
        &self,
        resource_id: &str,
        limit: i64,
    ) -> Result<Vec<OpsResourceCollectLogPo>> {
        let resource_id = resource_id.to_string();
        let limit = limit.clamp(1, 500);
        self.db
            .query(move |conn| {
                let sql = format!(
                    "SELECT {COLUMNS} FROM ops_resource_collect_log WHERE resource_id = ?1 \
                     ORDER BY create_time DESC LIMIT ?2"
                );
                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt.query_map(rusqlite::params![resource_id, limit], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(StorageError::from)
            })
            .await
    }

    async fn select_recent(&self, limit: i64) -> Result<Vec<OpsResourceCollectLogPo>> {
        let limit = limit.clamp(1, 500);
        self.db
            .query(move |conn| {
                let sql = format!(
                    "SELECT {COLUMNS} FROM ops_resource_collect_log ORDER BY create_time DESC LIMIT ?1"
                );
                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt.query_map(rusqlite::params![limit], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(StorageError::from)
            })
            .await
    }

    async fn delete_by_resource(&self, resource_id: &str) -> Result<u64> {
        let resource_id = resource_id.to_string();
        self.db
            .query(move |conn| {
                let affected = conn.execute(
                    "DELETE FROM ops_resource_collect_log WHERE resource_id = ?1",
                    rusqlite::params![resource_id],
                )?;
                Ok(affected as u64)
            })
            .await
    }
}