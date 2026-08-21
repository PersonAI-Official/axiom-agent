//! 运维服务器运行软件/服务状态基线 Mapper
//!
//! 覆盖直接安装（systemd）服务与容器（docker / podman），以 `install_type` 区分。

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::OpsServerServicePo;
use crate::error::{Result, StorageError};

/// 运维服务器服务状态基线 Mapper trait
#[async_trait]
pub trait OpsServerServiceMapper: Send + Sync {
    async fn insert(&self, po: &OpsServerServicePo) -> Result<()>;
    async fn select_by_server(&self, server_id: &str) -> Result<Vec<OpsServerServicePo>>;
    /// 更新服务状态（同时刷新 status_text / last_change_at / last_seen_at / update_time）
    async fn update_status(&self, id: &str, status: &str, status_text: &str) -> Result<()>;
    /// 绑定/解绑 URL 探测地址（None = 解绑，同时刷新 update_time）
    async fn update_probe_url(&self, id: &str, probe_url: Option<&str>) -> Result<()>;
    /// 状态未变时仅刷新 status_text / last_seen_at / update_time
    async fn touch_seen(&self, id: &str, status_text: &str) -> Result<()>;
    async fn delete_by_server(&self, server_id: &str) -> Result<u64>;
}

/// 运维服务器服务状态基线 Mapper 实现
pub struct OpsServerServiceMapperImpl {
    db: Arc<DbPool>,
}

impl OpsServerServiceMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

const SELECT_COLUMNS: &str =
    "id, server_id, name, install_type, status, status_text, probe_url, first_seen_at, last_seen_at, \
     last_change_at, create_time, update_time";

fn map_row(row: &rusqlite::Row) -> rusqlite::Result<OpsServerServicePo> {
    Ok(OpsServerServicePo {
        id: row.get(0)?,
        server_id: row.get(1)?,
        name: row.get(2)?,
        install_type: row.get(3)?,
        status: row.get(4)?,
        status_text: row.get(5)?,
        probe_url: row.get(6)?,
        first_seen_at: row.get(7)?,
        last_seen_at: row.get(8)?,
        last_change_at: row.get(9)?,
        create_time: row.get(10)?,
        update_time: row.get(11)?,
    })
}

#[async_trait]
impl OpsServerServiceMapper for OpsServerServiceMapperImpl {
    async fn insert(&self, po: &OpsServerServicePo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO ops_server_service (id, server_id, name, install_type, status, \
                     status_text, probe_url, first_seen_at, last_seen_at, last_change_at, create_time, update_time) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, \
                     COALESCE(?, CURRENT_TIMESTAMP), COALESCE(?, CURRENT_TIMESTAMP), \
                     COALESCE(?, CURRENT_TIMESTAMP), \
                     COALESCE(?, CURRENT_TIMESTAMP), COALESCE(?, CURRENT_TIMESTAMP))",
                    rusqlite::params![
                        po.id,
                        po.server_id,
                        po.name,
                        po.install_type,
                        po.status,
                        po.status_text,
                        po.probe_url,
                        po.first_seen_at,
                        po.last_seen_at,
                        po.last_change_at,
                        po.create_time,
                        po.update_time,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn select_by_server(&self, server_id: &str) -> Result<Vec<OpsServerServicePo>> {
        let server_id = server_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_server_service \
                     WHERE server_id = ? ORDER BY install_type ASC, name ASC"
                ))?;
                let rows = stmt.query_map(rusqlite::params![server_id], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn update_status(&self, id: &str, status: &str, status_text: &str) -> Result<()> {
        let id = id.to_string();
        let status = status.to_string();
        let status_text = status_text.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE ops_server_service SET status = ?, status_text = ?, \
                     last_change_at = CURRENT_TIMESTAMP, last_seen_at = CURRENT_TIMESTAMP, \
                     update_time = CURRENT_TIMESTAMP WHERE id = ?",
                    rusqlite::params![status, status_text, id],
                )?;
                Ok(())
            })
            .await
    }

    async fn touch_seen(&self, id: &str, status_text: &str) -> Result<()> {
        let id = id.to_string();
        let status_text = status_text.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE ops_server_service SET status_text = ?, \
                     last_seen_at = CURRENT_TIMESTAMP, \
                     update_time = CURRENT_TIMESTAMP WHERE id = ?",
                    rusqlite::params![status_text, id],
                )?;
                Ok(())
            })
            .await
    }

    async fn update_probe_url(&self, id: &str, probe_url: Option<&str>) -> Result<()> {
        let id = id.to_string();
        let probe_url = probe_url.map(|s| s.to_string());
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE ops_server_service SET probe_url = ?, \
                     update_time = CURRENT_TIMESTAMP WHERE id = ?",
                    rusqlite::params![probe_url, id],
                )?;
                Ok(())
            })
            .await
    }

    async fn delete_by_server(&self, server_id: &str) -> Result<u64> {
        let server_id = server_id.to_string();
        self.db
            .query(move |conn| {
                let deleted = conn.execute(
                    "DELETE FROM ops_server_service WHERE server_id = ?",
                    rusqlite::params![server_id],
                )?;
                Ok(deleted as u64)
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPS_SERVER_SERVICE_TABLE_DDL: &str = r#"
        CREATE TABLE IF NOT EXISTS `ops_server_service` (
            `id` VARCHAR(60) PRIMARY KEY,
            `server_id` VARCHAR(60) NOT NULL,
            `name` VARCHAR(300) NOT NULL,
            `install_type` VARCHAR(20) NOT NULL DEFAULT 'direct',
            `status` VARCHAR(20) NOT NULL,
            `status_text` VARCHAR(200) NOT NULL DEFAULT '',
            `probe_url` TEXT,
            `first_seen_at` DATETIME,
            `last_seen_at` DATETIME,
            `last_change_at` DATETIME,
            `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
            `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
            UNIQUE (`server_id`, `name`, `install_type`)
        );
    "#;

    fn service_po(id: &str, server_id: &str, name: &str, install_type: &str, status: &str) -> OpsServerServicePo {
        OpsServerServicePo {
            id: id.to_string(),
            server_id: server_id.to_string(),
            name: name.to_string(),
            install_type: install_type.to_string(),
            status: status.to_string(),
            status_text: String::new(),
            probe_url: None,
            first_seen_at: None,
            last_seen_at: None,
            last_change_at: None,
            create_time: None,
            update_time: None,
        }
    }

    async fn test_db() -> Arc<DbPool> {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            conn.execute_batch(OPS_SERVER_SERVICE_TABLE_DDL)?;
            Ok(())
        })
        .await
        .unwrap();
        db
    }

    #[tokio::test]
    async fn test_insert_and_select_by_server() {
        let db = test_db().await;
        let mapper = OpsServerServiceMapperImpl::new(db);
        mapper.insert(&service_po("s1", "srv-1", "nginx.service", "direct", "running")).await.unwrap();
        mapper.insert(&service_po("s2", "srv-1", "redis.service", "direct", "running")).await.unwrap();
        mapper.insert(&service_po("s3", "srv-1", "my-app", "docker", "running")).await.unwrap();
        mapper.insert(&service_po("s4", "srv-2", "mysql.service", "direct", "failed")).await.unwrap();

        let rows = mapper.select_by_server("srv-1").await.unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].name, "nginx.service");
        assert_eq!(rows[0].install_type, "direct");
        assert_eq!(rows[1].name, "redis.service");
        assert_eq!(rows[2].name, "my-app");
        assert_eq!(rows[2].install_type, "docker");
        assert!(rows[0].first_seen_at.is_some());
        assert!(rows[0].last_seen_at.is_some());

        let rows = mapper.select_by_server("srv-2").await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].status, "failed");
    }

    #[tokio::test]
    async fn test_update_status_and_touch_seen() {
        let db = test_db().await;
        let mapper = OpsServerServiceMapperImpl::new(db);
        mapper.insert(&service_po("s1", "srv-1", "nginx.service", "direct", "running")).await.unwrap();

        mapper.update_status("s1", "stopped", "inactive dead").await.unwrap();
        let row = mapper.select_by_server("srv-1").await.unwrap().remove(0);
        assert_eq!(row.status, "stopped");
        assert_eq!(row.status_text, "inactive dead");
        assert!(row.last_change_at.is_some());

        mapper.touch_seen("s1", "inactive dead").await.unwrap();
        let row = mapper.select_by_server("srv-1").await.unwrap().remove(0);
        assert_eq!(row.status, "stopped");
    }

    #[tokio::test]
    async fn test_update_probe_url() {
        let db = test_db().await;
        let mapper = OpsServerServiceMapperImpl::new(db);
        mapper.insert(&service_po("s1", "srv-1", "nginx.service", "direct", "running")).await.unwrap();

        mapper.update_probe_url("s1", Some("http://127.0.0.1:8080/health")).await.unwrap();
        let row = mapper.select_by_server("srv-1").await.unwrap().remove(0);
        assert_eq!(row.probe_url.as_deref(), Some("http://127.0.0.1:8080/health"));

        // 解绑：置回 NULL
        mapper.update_probe_url("s1", None).await.unwrap();
        let row = mapper.select_by_server("srv-1").await.unwrap().remove(0);
        assert!(row.probe_url.is_none());
    }

    #[tokio::test]
    async fn test_delete_by_server() {
        let db = test_db().await;
        let mapper = OpsServerServiceMapperImpl::new(db);
        mapper.insert(&service_po("s1", "srv-1", "nginx.service", "direct", "running")).await.unwrap();
        mapper.insert(&service_po("s2", "srv-2", "mysql.service", "direct", "running")).await.unwrap();

        let deleted = mapper.delete_by_server("srv-1").await.unwrap();
        assert_eq!(deleted, 1);
        assert!(mapper.select_by_server("srv-1").await.unwrap().is_empty());
        assert_eq!(mapper.select_by_server("srv-2").await.unwrap().len(), 1);
    }
}
