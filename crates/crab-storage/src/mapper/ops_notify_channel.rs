//! 通知渠道 Mapper

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::OpsNotifyChannelPo;
use crate::error::{Result, StorageError};

/// 通知渠道 Mapper trait
#[async_trait]
pub trait OpsNotifyChannelMapper: Send + Sync {
    async fn select_all(&self) -> Result<Vec<OpsNotifyChannelPo>>;
    async fn select_enabled(&self) -> Result<Vec<OpsNotifyChannelPo>>;
    async fn get_by_id(&self, id: &str) -> Result<Option<OpsNotifyChannelPo>>;
    async fn insert(&self, po: &OpsNotifyChannelPo) -> Result<()>;
    async fn update(&self, po: &OpsNotifyChannelPo) -> Result<()>;
    async fn set_enabled(&self, id: &str, enabled: bool) -> Result<()>;
    async fn delete(&self, id: &str) -> Result<()>;
    /// 统计指定渠道近 N 分钟内已发送通知数（限流判定用）
    async fn count_recent_sent(&self, channel_id: &str, minutes: i64) -> Result<i64>;
}

/// 通知渠道 Mapper 实现
pub struct OpsNotifyChannelMapperImpl {
    db: Arc<DbPool>,
}

impl OpsNotifyChannelMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

const SELECT_COLUMNS: &str = "id, name, channel_type, config, enabled, rate_limit_per_min, \
     silent_periods, create_time, update_time";

fn map_row(row: &rusqlite::Row) -> rusqlite::Result<OpsNotifyChannelPo> {
    Ok(OpsNotifyChannelPo {
        id: row.get(0)?,
        name: row.get(1)?,
        channel_type: row.get(2)?,
        config: row.get(3)?,
        enabled: row.get(4)?,
        rate_limit_per_min: row.get(5)?,
        silent_periods: row.get(6)?,
        create_time: row.get(7)?,
        update_time: row.get(8)?,
    })
}

#[async_trait]
impl OpsNotifyChannelMapper for OpsNotifyChannelMapperImpl {
    async fn select_all(&self) -> Result<Vec<OpsNotifyChannelPo>> {
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_notify_channel ORDER BY create_time DESC"
                ))?;
                let rows = stmt.query_map([], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_enabled(&self) -> Result<Vec<OpsNotifyChannelPo>> {
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_notify_channel WHERE enabled = 1 \
                     ORDER BY create_time DESC"
                ))?;
                let rows = stmt.query_map([], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn get_by_id(&self, id: &str) -> Result<Option<OpsNotifyChannelPo>> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_notify_channel WHERE id = ?"
                ))?;
                let mut rows = stmt.query_map(rusqlite::params![id], map_row)?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn insert(&self, po: &OpsNotifyChannelPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO ops_notify_channel (id, name, channel_type, config, enabled, \
                     rate_limit_per_min, silent_periods, create_time, update_time) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, \
                     COALESCE(?, CURRENT_TIMESTAMP), COALESCE(?, CURRENT_TIMESTAMP))",
                    rusqlite::params![
                        po.id,
                        po.name,
                        po.channel_type,
                        po.config,
                        po.enabled,
                        po.rate_limit_per_min,
                        po.silent_periods,
                        po.create_time,
                        po.update_time,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn update(&self, po: &OpsNotifyChannelPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE ops_notify_channel SET name = ?, channel_type = ?, config = ?, \
                     enabled = ?, rate_limit_per_min = ?, silent_periods = ?, \
                     update_time = CURRENT_TIMESTAMP WHERE id = ?",
                    rusqlite::params![
                        po.name,
                        po.channel_type,
                        po.config,
                        po.enabled,
                        po.rate_limit_per_min,
                        po.silent_periods,
                        po.id,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn set_enabled(&self, id: &str, enabled: bool) -> Result<()> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE ops_notify_channel SET enabled = ?, update_time = CURRENT_TIMESTAMP \
                     WHERE id = ?",
                    rusqlite::params![enabled, id],
                )?;
                Ok(())
            })
            .await
    }

    async fn delete(&self, id: &str) -> Result<()> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "DELETE FROM ops_notify_channel WHERE id = ?",
                    rusqlite::params![id],
                )?;
                Ok(())
            })
            .await
    }

    async fn count_recent_sent(&self, channel_id: &str, minutes: i64) -> Result<i64> {
        let channel_id = channel_id.to_string();
        let since = format!("-{} minutes", minutes);
        self.db
            .query(move |conn| {
                let count: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM ops_notify_log \
                     WHERE channel_id = ? AND status = 'success' \
                     AND send_time >= datetime('now', ?)",
                    rusqlite::params![channel_id, since],
                    |row| row.get(0),
                )?;
                Ok(count)
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DDL: &str = r#"
        CREATE TABLE IF NOT EXISTS `ops_notify_channel` (
            `id` VARCHAR(60) PRIMARY KEY,
            `name` VARCHAR(300) NOT NULL,
            `channel_type` VARCHAR(30) NOT NULL,
            `config` TEXT,
            `enabled` INTEGER NOT NULL DEFAULT 1,
            `rate_limit_per_min` INTEGER NOT NULL DEFAULT 10,
            `silent_periods` TEXT,
            `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
            `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
        );
        CREATE TABLE IF NOT EXISTS `ops_notify_log` (
            `id` VARCHAR(60) PRIMARY KEY,
            `alert_id` VARCHAR(60),
            `channel_id` VARCHAR(60) NOT NULL,
            `channel_type` VARCHAR(30) NOT NULL,
            `level` VARCHAR(20) NOT NULL,
            `status` VARCHAR(20) NOT NULL,
            `error` TEXT,
            `send_time` DATETIME DEFAULT CURRENT_TIMESTAMP
        );
    "#;

    fn channel_po(id: &str, name: &str, channel_type: &str) -> OpsNotifyChannelPo {
        OpsNotifyChannelPo {
            id: id.to_string(),
            name: name.to_string(),
            channel_type: channel_type.to_string(),
            config: Some(r#"{"url":"https://example.com/hook"}"#.to_string()),
            enabled: true,
            rate_limit_per_min: 10,
            silent_periods: None,
            create_time: None,
            update_time: None,
        }
    }

    async fn test_db() -> Arc<DbPool> {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            conn.execute_batch(DDL)?;
            Ok(())
        })
        .await
        .unwrap();
        db
    }

    #[tokio::test]
    async fn test_insert_get_and_list() {
        let db = test_db().await;
        let mapper = OpsNotifyChannelMapperImpl::new(db);
        mapper.insert(&channel_po("c1", "默认 Webhook", "webhook")).await.unwrap();
        mapper.insert(&channel_po("c2", "邮件告警", "email")).await.unwrap();

        let found = mapper.get_by_id("c1").await.unwrap().unwrap();
        assert_eq!(found.name, "默认 Webhook");
        assert_eq!(found.channel_type, "webhook");
        assert!(found.enabled);

        assert_eq!(mapper.select_all().await.unwrap().len(), 2);
        assert_eq!(mapper.select_enabled().await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn test_update_and_set_enabled() {
        let db = test_db().await;
        let mapper = OpsNotifyChannelMapperImpl::new(db);
        mapper.insert(&channel_po("c1", "默认 Webhook", "webhook")).await.unwrap();

        mapper.set_enabled("c1", false).await.unwrap();
        assert!(!mapper.get_by_id("c1").await.unwrap().unwrap().enabled);
        assert_eq!(mapper.select_enabled().await.unwrap().len(), 0);

        let mut po = channel_po("c1", "改名 Webhook", "webhook");
        po.rate_limit_per_min = 20;
        mapper.update(&po).await.unwrap();
        let found = mapper.get_by_id("c1").await.unwrap().unwrap();
        assert_eq!(found.name, "改名 Webhook");
        assert_eq!(found.rate_limit_per_min, 20);
    }

    #[tokio::test]
    async fn test_count_recent_sent() {
        let db = test_db().await;
        let mapper = OpsNotifyChannelMapperImpl::new(db.clone());
        mapper.insert(&channel_po("c1", "默认 Webhook", "webhook")).await.unwrap();
        // 模拟已发送通知记录
        db.query(|conn| {
            for i in 0..3 {
                conn.execute(
                    "INSERT INTO ops_notify_log (id, channel_id, channel_type, level, status, send_time) \
                     VALUES (?, 'c1', 'webhook', 'critical', 'success', datetime('now'))",
                    rusqlite::params![format!("log-{}", i)],
                )?;
            }
            // 一条 failed 不计入
            conn.execute(
                "INSERT INTO ops_notify_log (id, channel_id, channel_type, level, status, send_time) \
                 VALUES ('log-fail', 'c1', 'webhook', 'critical', 'failed', datetime('now'))",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();

        let count = mapper.count_recent_sent("c1", 5).await.unwrap();
        assert_eq!(count, 3);
    }
}
