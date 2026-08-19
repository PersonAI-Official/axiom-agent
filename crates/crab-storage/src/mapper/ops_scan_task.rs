//! 自动扫描任务 Mapper（§3.2）

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::OpsScanTaskPo;
use crate::error::{Result, StorageError};

/// 自动扫描任务 Mapper trait
#[async_trait]
pub trait OpsScanTaskMapper: Send + Sync {
    async fn insert(&self, po: &OpsScanTaskPo) -> Result<()>;
    async fn update(&self, po: &OpsScanTaskPo) -> Result<()>;
    async fn get_by_id(&self, id: &str) -> Result<Option<OpsScanTaskPo>>;
    async fn select_list(&self) -> Result<Vec<OpsScanTaskPo>>;
    async fn select_enabled(&self) -> Result<Vec<OpsScanTaskPo>>;
    /// 执行结束回写：last_run_at = 当前时间，last_status = ok / partial
    async fn update_last_run(&self, id: &str, status: &str) -> Result<()>;
    /// 仅回写 last_status（不动 last_run_at，避免影响到期调度）：扫描开始标记 running
    async fn update_status(&self, id: &str, status: &str) -> Result<()>;
    async fn delete(&self, id: &str) -> Result<u64>;
}

/// 自动扫描任务 Mapper 实现
pub struct OpsScanTaskMapperImpl {
    db: Arc<DbPool>,
}

impl OpsScanTaskMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

const SELECT_COLUMNS: &str =
    "id, name, server_scope, scope_type, rule_ids, interval_secs, daily_time, \
     enabled, last_run_at, last_status, create_time, update_time";

fn map_row(row: &rusqlite::Row) -> rusqlite::Result<OpsScanTaskPo> {
    Ok(OpsScanTaskPo {
        id: row.get(0)?,
        name: row.get(1)?,
        server_scope: row.get(2)?,
        scope_type: row.get(3)?,
        rule_ids: row.get(4)?,
        interval_secs: row.get(5)?,
        daily_time: row.get(6)?,
        enabled: row.get(7)?,
        last_run_at: row.get(8)?,
        last_status: row.get(9)?,
        create_time: row.get(10)?,
        update_time: row.get(11)?,
    })
}

#[async_trait]
impl OpsScanTaskMapper for OpsScanTaskMapperImpl {
    async fn insert(&self, po: &OpsScanTaskPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO ops_scan_task (id, name, server_scope, scope_type, rule_ids, interval_secs, \
                     daily_time, enabled, last_run_at, last_status, create_time, update_time) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, \
                     COALESCE(?, CURRENT_TIMESTAMP), COALESCE(?, CURRENT_TIMESTAMP))",
                    rusqlite::params![
                        po.id,
                        po.name,
                        po.server_scope,
                        po.scope_type,
                        po.rule_ids,
                        po.interval_secs,
                        po.daily_time,
                        po.enabled,
                        po.last_run_at,
                        po.last_status,
                        po.create_time,
                        po.update_time,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn update(&self, po: &OpsScanTaskPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE ops_scan_task SET name = ?, server_scope = ?, scope_type = ?, rule_ids = ?, \
                     interval_secs = ?, daily_time = ?, enabled = ?, update_time = CURRENT_TIMESTAMP \
                     WHERE id = ?",
                    rusqlite::params![
                        po.name,
                        po.server_scope,
                        po.scope_type,
                        po.rule_ids,
                        po.interval_secs,
                        po.daily_time,
                        po.enabled,
                        po.id,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn get_by_id(&self, id: &str) -> Result<Option<OpsScanTaskPo>> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_scan_task WHERE id = ?"
                ))?;
                let mut rows = stmt.query_map(rusqlite::params![id], map_row)?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn select_list(&self) -> Result<Vec<OpsScanTaskPo>> {
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_scan_task ORDER BY create_time DESC"
                ))?;
                let rows = stmt.query_map([], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(StorageError::from)
            })
            .await
    }

    async fn select_enabled(&self) -> Result<Vec<OpsScanTaskPo>> {
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_scan_task WHERE enabled = 1 \
                     ORDER BY create_time ASC"
                ))?;
                let rows = stmt.query_map([], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(StorageError::from)
            })
            .await
    }

    async fn update_last_run(&self, id: &str, status: &str) -> Result<()> {
        let id = id.to_string();
        let status = status.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE ops_scan_task SET last_run_at = CURRENT_TIMESTAMP, last_status = ?, \
                     update_time = CURRENT_TIMESTAMP WHERE id = ?",
                    rusqlite::params![status, id],
                )?;
                Ok(())
            })
            .await
    }

    async fn update_status(&self, id: &str, status: &str) -> Result<()> {
        let id = id.to_string();
        let status = status.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE ops_scan_task SET last_status = ?, update_time = CURRENT_TIMESTAMP \
                     WHERE id = ?",
                    rusqlite::params![status, id],
                )?;
                Ok(())
            })
            .await
    }

    async fn delete(&self, id: &str) -> Result<u64> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                let deleted = conn.execute(
                    "DELETE FROM ops_scan_task WHERE id = ?",
                    rusqlite::params![id],
                )?;
                Ok(deleted as u64)
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPS_SCAN_TASK_TABLE_DDL: &str = r#"
        CREATE TABLE IF NOT EXISTS `ops_scan_task` (
            `id` VARCHAR(60) PRIMARY KEY,
            `name` VARCHAR(200) NOT NULL,
            `server_scope` TEXT NOT NULL DEFAULT 'all',
            `scope_type` VARCHAR(20) NOT NULL DEFAULT 'server',
            `rule_ids` TEXT NOT NULL DEFAULT '',
            `interval_secs` INTEGER NOT NULL DEFAULT 300,
            `daily_time` VARCHAR(5),
            `enabled` INTEGER NOT NULL DEFAULT 1,
            `last_run_at` DATETIME,
            `last_status` VARCHAR(20),
            `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
            `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
        );
    "#;

    fn task_po(id: &str, name: &str, enabled: i64) -> OpsScanTaskPo {
        OpsScanTaskPo {
            id: id.to_string(),
            name: name.to_string(),
            server_scope: "all".to_string(),
            scope_type: "server".to_string(),
            rule_ids: String::new(),
            interval_secs: 300,
            daily_time: None,
            enabled,
            last_run_at: None,
            last_status: None,
            create_time: None,
            update_time: None,
        }
    }

    async fn test_db() -> Arc<DbPool> {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            conn.execute_batch(OPS_SCAN_TASK_TABLE_DDL)?;
            Ok(())
        })
        .await
        .unwrap();
        db
    }

    #[tokio::test]
    async fn test_insert_get_and_list() {
        let db = test_db().await;
        let mapper = OpsScanTaskMapperImpl::new(db);
        mapper
            .insert(&task_po("t1", "每日安全基线", 1))
            .await
            .unwrap();
        mapper.insert(&task_po("t2", "故障扫描", 0)).await.unwrap();

        let found = mapper.get_by_id("t1").await.unwrap().unwrap();
        assert_eq!(found.name, "每日安全基线");
        assert_eq!(found.server_scope, "all");
        assert_eq!(found.interval_secs, 300);
        assert!(found.last_run_at.is_none());
        assert!(found.create_time.is_some());

        assert_eq!(mapper.select_list().await.unwrap().len(), 2);
        let enabled = mapper.select_enabled().await.unwrap();
        assert_eq!(enabled.len(), 1);
        assert_eq!(enabled[0].id, "t1");
    }

    #[tokio::test]
    async fn test_update_and_last_run() {
        let db = test_db().await;
        let mapper = OpsScanTaskMapperImpl::new(db);
        mapper.insert(&task_po("t1", "原名", 1)).await.unwrap();

        let mut po = task_po("t1", "新名", 0);
        po.server_scope = "srv-1,srv-2".to_string();
        po.scope_type = "datasource".to_string();
        po.rule_ids = "sec_uid0,sec_ssh_root_login".to_string();
        po.interval_secs = 600;
        po.daily_time = Some("02:00".to_string());
        mapper.update(&po).await.unwrap();

        let found = mapper.get_by_id("t1").await.unwrap().unwrap();
        assert_eq!(found.name, "新名");
        assert_eq!(found.server_scope, "srv-1,srv-2");
        assert_eq!(found.scope_type, "datasource");
        assert_eq!(found.rule_ids, "sec_uid0,sec_ssh_root_login");
        assert_eq!(found.interval_secs, 600);
        assert_eq!(found.daily_time.as_deref(), Some("02:00"));
        assert_eq!(found.enabled, 0);
        assert!(mapper.select_enabled().await.unwrap().is_empty());

        mapper.update_last_run("t1", "ok").await.unwrap();
        let found = mapper.get_by_id("t1").await.unwrap().unwrap();
        assert!(found.last_run_at.is_some());
        assert_eq!(found.last_status.as_deref(), Some("ok"));

        // update_status：只改 last_status，不动 last_run_at
        let last_run_at = found.last_run_at;
        mapper.update_status("t1", "running").await.unwrap();
        let found = mapper.get_by_id("t1").await.unwrap().unwrap();
        assert_eq!(found.last_status.as_deref(), Some("running"));
        assert_eq!(found.last_run_at, last_run_at);
    }

    #[tokio::test]
    async fn test_delete() {
        let db = test_db().await;
        let mapper = OpsScanTaskMapperImpl::new(db);
        mapper.insert(&task_po("t1", "任务", 1)).await.unwrap();

        assert_eq!(mapper.delete("t1").await.unwrap(), 1);
        assert!(mapper.get_by_id("t1").await.unwrap().is_none());
        assert_eq!(mapper.delete("t1").await.unwrap(), 0);
    }
}
