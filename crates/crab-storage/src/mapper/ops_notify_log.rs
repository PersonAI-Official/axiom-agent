//! 通知记录 Mapper

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::OpsNotifyLogPo;
use crate::error::{Result, StorageError};

/// 通知记录 Mapper trait
#[async_trait]
pub trait OpsNotifyLogMapper: Send + Sync {
    async fn insert(&self, po: &OpsNotifyLogPo) -> Result<()>;
    /// 按渠道分页查询通知记录（时间倒序）
    async fn select_by_channel(
        &self,
        channel_id: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<OpsNotifyLogPo>>;
    /// 按告警 ID 查询通知记录
    async fn select_by_alert(&self, alert_id: &str) -> Result<Vec<OpsNotifyLogPo>>;
    /// 查询指定服务器同指标近 N 分钟内已发送的 critical 通知（抑制判定用）
    ///
    /// 通过 alert_id 关联 ops_alert.message LIKE keyword 匹配同指标，按 server_id 隔离
    async fn count_recent_critical_by_keyword(
        &self,
        channel_id: &str,
        server_id: &str,
        keyword: &str,
        minutes: i64,
    ) -> Result<i64>;
    /// 查询指定服务器近 N 分钟内 warning 聚合窗口已发送的通知数（按 server_id 隔离）
    async fn count_recent_warning_by_channel(
        &self,
        channel_id: &str,
        server_id: &str,
        minutes: i64,
    ) -> Result<i64>;
}

/// 通知记录 Mapper 实现
pub struct OpsNotifyLogMapperImpl {
    db: Arc<DbPool>,
}

impl OpsNotifyLogMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

const SELECT_COLUMNS: &str = "id, alert_id, channel_id, channel_type, level, status, error, send_time";

fn map_row(row: &rusqlite::Row) -> rusqlite::Result<OpsNotifyLogPo> {
    Ok(OpsNotifyLogPo {
        id: row.get(0)?,
        alert_id: row.get(1)?,
        channel_id: row.get(2)?,
        channel_type: row.get(3)?,
        level: row.get(4)?,
        status: row.get(5)?,
        error: row.get(6)?,
        send_time: row.get(7)?,
    })
}

#[async_trait]
impl OpsNotifyLogMapper for OpsNotifyLogMapperImpl {
    async fn insert(&self, po: &OpsNotifyLogPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO ops_notify_log (id, alert_id, channel_id, channel_type, level, \
                     status, error, send_time) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, COALESCE(?, CURRENT_TIMESTAMP))",
                    rusqlite::params![
                        po.id,
                        po.alert_id,
                        po.channel_id,
                        po.channel_type,
                        po.level,
                        po.status,
                        po.error,
                        po.send_time,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn select_by_channel(
        &self,
        channel_id: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<OpsNotifyLogPo>> {
        let channel_id = channel_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_notify_log \
                     WHERE channel_id = ? ORDER BY send_time DESC LIMIT ? OFFSET ?"
                ))?;
                let rows = stmt.query_map(rusqlite::params![channel_id, limit, offset], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_by_alert(&self, alert_id: &str) -> Result<Vec<OpsNotifyLogPo>> {
        let alert_id = alert_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_notify_log \
                     WHERE alert_id = ? ORDER BY send_time ASC"
                ))?;
                let rows = stmt.query_map(rusqlite::params![alert_id], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn count_recent_critical_by_keyword(
        &self,
        channel_id: &str,
        server_id: &str,
        keyword: &str,
        minutes: i64,
    ) -> Result<i64> {
        let channel_id = channel_id.to_string();
        let server_id = server_id.to_string();
        let keyword = format!("%{}%", keyword);
        let since = format!("-{} minutes", minutes);
        self.db
            .query(move |conn| {
                let count: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM ops_notify_log l \
                     LEFT JOIN ops_alert a ON l.alert_id = a.id \
                     WHERE l.channel_id = ? AND l.level = 'critical' AND l.status = 'success' \
                     AND a.server_id = ? AND a.message LIKE ? \
                     AND l.send_time >= datetime('now', ?)",
                    rusqlite::params![channel_id, server_id, keyword, since],
                    |row| row.get(0),
                )?;
                Ok(count)
            })
            .await
    }

    async fn count_recent_warning_by_channel(
        &self,
        channel_id: &str,
        server_id: &str,
        minutes: i64,
    ) -> Result<i64> {
        let channel_id = channel_id.to_string();
        let server_id = server_id.to_string();
        let since = format!("-{} minutes", minutes);
        self.db
            .query(move |conn| {
                let count: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM ops_notify_log l \
                     LEFT JOIN ops_alert a ON l.alert_id = a.id \
                     WHERE l.channel_id = ? AND l.level = 'warning' AND l.status = 'success' \
                     AND a.server_id = ? \
                     AND l.send_time >= datetime('now', ?)",
                    rusqlite::params![channel_id, server_id, since],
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
        CREATE TABLE IF NOT EXISTS `ops_alert` (
            `id` VARCHAR(60) PRIMARY KEY,
            `server_id` VARCHAR(60) NOT NULL,
            `level` VARCHAR(20) NOT NULL,
            `message` VARCHAR(1000) NOT NULL,
            `resolved` INTEGER NOT NULL DEFAULT 0,
            `analyze_status` VARCHAR(20) NOT NULL DEFAULT 'pending',
            `analysis` TEXT,
            `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
            `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
            `resolved_at` DATETIME
        );
    "#;

    fn log_po(id: &str, channel_id: &str, alert_id: &str, level: &str, status: &str) -> OpsNotifyLogPo {
        log_po_with_time(id, channel_id, alert_id, level, status, None)
    }

    fn log_po_with_time(
        id: &str,
        channel_id: &str,
        alert_id: &str,
        level: &str,
        status: &str,
        send_time: Option<&str>,
    ) -> OpsNotifyLogPo {
        OpsNotifyLogPo {
            id: id.to_string(),
            alert_id: Some(alert_id.to_string()),
            channel_id: channel_id.to_string(),
            channel_type: "webhook".to_string(),
            level: level.to_string(),
            status: status.to_string(),
            error: None,
            send_time: send_time.map(|s| s.to_string()),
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
    async fn test_insert_and_select_by_channel() {
        let db = test_db().await;
        let mapper = OpsNotifyLogMapperImpl::new(db);
        mapper.insert(&log_po_with_time("l1", "c1", "a1", "critical", "success", Some("2026-08-01 10:00:00"))).await.unwrap();
        mapper.insert(&log_po_with_time("l2", "c1", "a2", "warning", "success", Some("2026-08-01 10:01:00"))).await.unwrap();
        mapper.insert(&log_po_with_time("l3", "c2", "a1", "critical", "failed", Some("2026-08-01 10:02:00"))).await.unwrap();

        let rows = mapper.select_by_channel("c1", 10, 0).await.unwrap();
        assert_eq!(rows.len(), 2);
        // 时间倒序，最近插入在前
        assert_eq!(rows[0].id, "l2");
    }

    #[tokio::test]
    async fn test_select_by_alert() {
        let db = test_db().await;
        let mapper = OpsNotifyLogMapperImpl::new(db);
        mapper.insert(&log_po("l1", "c1", "a1", "critical", "success")).await.unwrap();
        mapper.insert(&log_po("l2", "c2", "a1", "critical", "success")).await.unwrap();
        mapper.insert(&log_po("l3", "c1", "a2", "warning", "success")).await.unwrap();

        let rows = mapper.select_by_alert("a1").await.unwrap();
        assert_eq!(rows.len(), 2);
    }

    #[tokio::test]
    async fn test_count_recent_critical_by_keyword() {
        let db = test_db().await;
        let mapper = OpsNotifyLogMapperImpl::new(db.clone());
        // 准备告警记录
        db.query(|conn| {
            conn.execute(
                "INSERT INTO ops_alert (id, server_id, level, message) VALUES ('a1', 'srv-1', 'critical', 'CPU 使用率 96% 超过阈值 90%')",
                [],
            )?;
            conn.execute(
                "INSERT INTO ops_alert (id, server_id, level, message) VALUES ('a2', 'srv-1', 'warning', '磁盘使用率 88%')",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();

        mapper.insert(&log_po("l1", "c1", "a1", "critical", "success")).await.unwrap();
        mapper.insert(&log_po("l2", "c1", "a2", "warning", "success")).await.unwrap();
        mapper.insert(&log_po("l3", "c1", "a1", "critical", "failed")).await.unwrap();

        // 关键字匹配 CPU 使用率的 critical 已发送通知
        let count = mapper.count_recent_critical_by_keyword("c1", "srv-1", "CPU 使用率", 5).await.unwrap();
        assert_eq!(count, 1);
        // 不匹配的关键字
        let count = mapper.count_recent_critical_by_keyword("c1", "srv-1", "内存使用率", 5).await.unwrap();
        assert_eq!(count, 0);
        // 不同服务器不匹配
        let count = mapper.count_recent_critical_by_keyword("c1", "srv-2", "CPU 使用率", 5).await.unwrap();
        assert_eq!(count, 0);
    }
}
