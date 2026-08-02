//! 服务器状态变更日志 Mapper（Sprint 3 SLA 依赖）

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::OpsServerStatusLogPo;
use crate::error::{Result, StorageError};

/// 服务器状态变更日志 Mapper trait
#[async_trait]
pub trait OpsServerStatusLogMapper: Send + Sync {
    async fn insert(&self, po: &OpsServerStatusLogPo) -> Result<()>;
    /// 查询指定服务器时间范围内的状态变更记录（正序）
    async fn select_range(
        &self,
        server_id: &str,
        from: &str,
        to: &str,
    ) -> Result<Vec<OpsServerStatusLogPo>>;
    /// 查询全部服务器时间范围内的状态变更记录（报表 SLA 用）
    async fn select_all_range(&self, from: &str, to: &str) -> Result<Vec<OpsServerStatusLogPo>>;
}

pub struct OpsServerStatusLogMapperImpl {
    db: Arc<DbPool>,
}

impl OpsServerStatusLogMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

const SELECT_COLUMNS: &str = "id, server_id, from_status, to_status, change_time";

fn map_row(row: &rusqlite::Row) -> rusqlite::Result<OpsServerStatusLogPo> {
    Ok(OpsServerStatusLogPo {
        id: row.get(0)?,
        server_id: row.get(1)?,
        from_status: row.get::<_, Option<String>>(2)?.unwrap_or_default(),
        to_status: row.get(3)?,
        change_time: row.get(4)?,
    })
}

#[async_trait]
impl OpsServerStatusLogMapper for OpsServerStatusLogMapperImpl {
    async fn insert(&self, po: &OpsServerStatusLogPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO ops_server_status_log (id, server_id, from_status, to_status, change_time) \
                     VALUES (?, ?, ?, ?, COALESCE(?, CURRENT_TIMESTAMP))",
                    rusqlite::params![
                        po.id,
                        po.server_id,
                        po.from_status,
                        po.to_status,
                        po.change_time,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn select_range(
        &self,
        server_id: &str,
        from: &str,
        to: &str,
    ) -> Result<Vec<OpsServerStatusLogPo>> {
        let server_id = server_id.to_string();
        let from = from.to_string();
        let to = to.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_server_status_log \
                     WHERE server_id = ? AND change_time BETWEEN ? AND ? ORDER BY change_time ASC"
                ))?;
                let rows = stmt.query_map(rusqlite::params![server_id, from, to], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_all_range(&self, from: &str, to: &str) -> Result<Vec<OpsServerStatusLogPo>> {
        let from = from.to_string();
        let to = to.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_server_status_log \
                     WHERE change_time BETWEEN ? AND ? ORDER BY change_time ASC"
                ))?;
                let rows = stmt.query_map(rusqlite::params![from, to], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }
}
