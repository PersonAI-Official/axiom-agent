//! 预测结果 Mapper（Sprint 2）

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::OpsPredictionResultPo;
use crate::error::{Result, StorageError};

/// 预测结果 Mapper trait
#[async_trait]
pub trait OpsPredictionResultMapper: Send + Sync {
    async fn insert(&self, po: &OpsPredictionResultPo) -> Result<()>;
    /// 查询各服务器某指标最近一次预测结果
    async fn select_latest_by_metric(&self, metric: &str) -> Result<Vec<OpsPredictionResultPo>>;
    /// 查询某服务器某指标最近一次预测
    async fn select_latest(&self, server_id: &str, metric: &str) -> Result<Option<OpsPredictionResultPo>>;
    /// 删除早于指定时间的预测结果
    async fn delete_before(&self, datetime: &str) -> Result<u64>;
}

pub struct OpsPredictionResultMapperImpl {
    db: Arc<DbPool>,
}

impl OpsPredictionResultMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

const SELECT_COLUMNS: &str =
    "id, server_id, metric, predicted_at, trend, forecast_days, confidence, detail, create_time";

fn map_row(row: &rusqlite::Row) -> rusqlite::Result<OpsPredictionResultPo> {
    Ok(OpsPredictionResultPo {
        id: row.get(0)?,
        server_id: row.get(1)?,
        metric: row.get(2)?,
        predicted_at: row.get(3)?,
        trend: row.get(4)?,
        forecast_days: row.get(5)?,
        confidence: row.get(6)?,
        detail: row.get(7)?,
        create_time: row.get(8)?,
    })
}

#[async_trait]
impl OpsPredictionResultMapper for OpsPredictionResultMapperImpl {
    async fn insert(&self, po: &OpsPredictionResultPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO ops_prediction_result \
                     (id, server_id, metric, predicted_at, trend, forecast_days, confidence, detail, create_time) \
                     VALUES (?, ?, ?, COALESCE(?, CURRENT_TIMESTAMP), ?, ?, ?, ?, \
                     COALESCE(?, CURRENT_TIMESTAMP))",
                    rusqlite::params![
                        po.id,
                        po.server_id,
                        po.metric,
                        po.predicted_at,
                        po.trend,
                        po.forecast_days,
                        po.confidence,
                        po.detail,
                        po.create_time,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn select_latest_by_metric(&self, metric: &str) -> Result<Vec<OpsPredictionResultPo>> {
        let metric = metric.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_prediction_result p \
                     INNER JOIN (SELECT server_id, MAX(create_time) AS max_t \
                                 FROM ops_prediction_result WHERE metric = ? GROUP BY server_id) m \
                     ON p.server_id = m.server_id AND p.create_time = m.max_t \
                     WHERE p.metric = ?"
                ))?;
                let rows = stmt.query_map(rusqlite::params![metric, metric], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_latest(
        &self,
        server_id: &str,
        metric: &str,
    ) -> Result<Option<OpsPredictionResultPo>> {
        let server_id = server_id.to_string();
        let metric = metric.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_prediction_result \
                     WHERE server_id = ? AND metric = ? ORDER BY create_time DESC LIMIT 1"
                ))?;
                let mut rows = stmt.query_map(rusqlite::params![server_id, metric], map_row)?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn delete_before(&self, datetime: &str) -> Result<u64> {
        let datetime = datetime.to_string();
        self.db
            .query(move |conn| {
                let rows = conn.execute(
                    "DELETE FROM ops_prediction_result WHERE create_time < ?",
                    rusqlite::params![datetime],
                )?;
                Ok(rows as u64)
            })
            .await
    }
}
