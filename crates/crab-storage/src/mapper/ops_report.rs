//! 报表 Mapper（Sprint 3 报表与运营统计）

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::OpsReportPo;
use crate::error::{Result, StorageError};

/// 报表 Mapper trait
#[async_trait]
pub trait OpsReportMapper: Send + Sync {
    async fn insert(&self, po: &OpsReportPo) -> Result<()>;
    /// 按类型查询报表列表（按 period_start 倒序）
    async fn select_by_type(&self, report_type: &str, limit: i64) -> Result<Vec<OpsReportPo>>;
    /// 按 id 取报表
    async fn get_by_id(&self, id: &str) -> Result<Option<OpsReportPo>>;
    /// 按类型与周期起始查询（幂等判断）
    async fn get_by_type_period(
        &self,
        report_type: &str,
        period_start: &str,
    ) -> Result<Option<OpsReportPo>>;
}

pub struct OpsReportMapperImpl {
    db: Arc<DbPool>,
}

impl OpsReportMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

const SELECT_COLUMNS: &str = "id, type, period_start, period_end, data_json, created_at";

fn map_row(row: &rusqlite::Row) -> rusqlite::Result<OpsReportPo> {
    Ok(OpsReportPo {
        id: row.get(0)?,
        r#type: row.get(1)?,
        period_start: row.get(2)?,
        period_end: row.get(3)?,
        data_json: row.get(4)?,
        created_at: row.get(5)?,
    })
}

#[async_trait]
impl OpsReportMapper for OpsReportMapperImpl {
    async fn insert(&self, po: &OpsReportPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT OR REPLACE INTO ops_report (id, type, period_start, period_end, data_json, created_at) \
                     VALUES (?, ?, ?, ?, ?, COALESCE(?, CURRENT_TIMESTAMP))",
                    rusqlite::params![
                        po.id,
                        po.r#type,
                        po.period_start,
                        po.period_end,
                        po.data_json,
                        po.created_at,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn select_by_type(&self, report_type: &str, limit: i64) -> Result<Vec<OpsReportPo>> {
        let report_type = report_type.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_report WHERE type = ? \
                     ORDER BY period_start DESC LIMIT ?"
                ))?;
                let rows = stmt.query_map(rusqlite::params![report_type, limit], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn get_by_id(&self, id: &str) -> Result<Option<OpsReportPo>> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_report WHERE id = ?"
                ))?;
                let mut rows = stmt.query_map(rusqlite::params![id], map_row)?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn get_by_type_period(
        &self,
        report_type: &str,
        period_start: &str,
    ) -> Result<Option<OpsReportPo>> {
        let report_type = report_type.to_string();
        let period_start = period_start.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_report WHERE type = ? AND period_start = ?"
                ))?;
                let mut rows = stmt.query_map(
                    rusqlite::params![report_type, period_start],
                    map_row,
                )?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }
}
