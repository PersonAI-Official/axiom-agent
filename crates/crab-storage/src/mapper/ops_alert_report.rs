//! 告警分析报告与来源告警关联 Mapper
//!
//! 一份告警分析报告（ops_report type='alert'）汇总多条已排查告警，
//! 通过 `ops_alert_report`（report_id ↔ alert_id）记录关联，便于从报告反查来源告警。

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::error::Result;

/// 告警分析报告与来源告警关联 Mapper trait
#[async_trait]
pub trait OpsAlertReportMapper: Send + Sync {
    /// 重建某份报告的告警关联：删除该报告既有关联后整体写入（报告按日幂等覆盖，需整批重建）
    async fn replace_for_report(&self, report_id: &str, alert_ids: &[String]) -> Result<()>;
    /// 查询某份报告关联的来源告警 id 列表（按写入顺序）
    async fn select_alert_ids_by_report(&self, report_id: &str) -> Result<Vec<String>>;
    /// 查询某条告警被收录进的报告 id 列表（时间倒序）
    async fn select_report_ids_by_alert(&self, alert_id: &str) -> Result<Vec<String>>;
}

pub struct OpsAlertReportMapperImpl {
    db: Arc<DbPool>,
}

impl OpsAlertReportMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl OpsAlertReportMapper for OpsAlertReportMapperImpl {
    async fn replace_for_report(&self, report_id: &str, alert_ids: &[String]) -> Result<()> {
        let report_id = report_id.to_string();
        let alert_ids = alert_ids.to_vec();
        self.db
            .query(move |conn| {
                conn.execute_batch("BEGIN IMMEDIATE")?;
                let result = (|| -> Result<()> {
                    conn.execute(
                        "DELETE FROM ops_alert_report WHERE report_id = ?",
                        rusqlite::params![report_id],
                    )?;
                    for alert_id in &alert_ids {
                        conn.execute(
                            "INSERT INTO ops_alert_report (report_id, alert_id) VALUES (?, ?)",
                            rusqlite::params![report_id, alert_id],
                        )?;
                    }
                    Ok(())
                })();
                match result {
                    Ok(()) => {
                        conn.execute_batch("COMMIT")?;
                        Ok(())
                    }
                    Err(e) => {
                        let _ = conn.execute_batch("ROLLBACK");
                        Err(e)
                    }
                }
            })
            .await
    }

    async fn select_alert_ids_by_report(&self, report_id: &str) -> Result<Vec<String>> {
        let report_id = report_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT alert_id FROM ops_alert_report WHERE report_id = ? \
                     ORDER BY create_time, rowid",
                )?;
                let rows = stmt.query_map(rusqlite::params![report_id], |row| row.get(0))?;
                rows.collect::<rusqlite::Result<Vec<String>>>()
                    .map_err(crate::error::StorageError::from)
            })
            .await
    }

    async fn select_report_ids_by_alert(&self, alert_id: &str) -> Result<Vec<String>> {
        let alert_id = alert_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT report_id FROM ops_alert_report WHERE alert_id = ? \
                     ORDER BY create_time DESC, rowid DESC",
                )?;
                let rows = stmt.query_map(rusqlite::params![alert_id], |row| row.get(0))?;
                rows.collect::<rusqlite::Result<Vec<String>>>()
                    .map_err(crate::error::StorageError::from)
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn db() -> Arc<DbPool> {
        let pool = Arc::new(DbPool::open_in_memory().unwrap());
        pool.query(|conn| {
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS `ops_alert_report` (
                    `report_id` VARCHAR(60) NOT NULL,
                    `alert_id` VARCHAR(60) NOT NULL,
                    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
                    PRIMARY KEY (`report_id`, `alert_id`)
                );",
            )?;
            Ok(())
        })
        .await
        .unwrap();
        pool
    }

    #[tokio::test]
    async fn test_replace_for_report() {
        let mapper = OpsAlertReportMapperImpl::new(db().await);
        let report_id = "r1";
        // 空列表：删除既有关联，不写入
        mapper.replace_for_report(report_id, &[]).await.unwrap();
        assert_eq!(
            mapper.select_alert_ids_by_report(report_id).await.unwrap(),
            Vec::<String>::new()
        );

        mapper
            .replace_for_report(report_id, &["a1".into(), "a2".into(), "a3".into()])
            .await
            .unwrap();
        assert_eq!(
            mapper.select_alert_ids_by_report(report_id).await.unwrap(),
            vec!["a1".to_string(), "a2".to_string(), "a3".to_string()]
        );
        // 反查：a2 属于 r1
        assert_eq!(
            mapper.select_report_ids_by_alert("a2").await.unwrap(),
            vec!["r1".to_string()]
        );

        // 重建（当日累计增量后整批覆盖）：只保留新集合
        mapper
            .replace_for_report(report_id, &["a3".into(), "a4".into()])
            .await
            .unwrap();
        assert_eq!(
            mapper.select_alert_ids_by_report(report_id).await.unwrap(),
            vec!["a3".to_string(), "a4".to_string()]
        );
        assert!(mapper.select_report_ids_by_alert("a1").await.unwrap().is_empty());
    }
}
