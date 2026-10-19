//! 运维服务器资产 Mapper

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::OpsServerPo;
use crate::error::{Result, StorageError};

/// 运维服务器资产 Mapper trait
#[async_trait]
pub trait OpsServerMapper: Send + Sync {
    async fn select_all(&self) -> Result<Vec<OpsServerPo>>;
    async fn select_by_keyword(&self, keyword: &str) -> Result<Vec<OpsServerPo>>;
    async fn get_by_id(&self, id: &str) -> Result<Option<OpsServerPo>>;
    /// 批量按 ID 查询服务器名称（一次 IN 查询，返回 (id, name)，仅含存在的记录；
    /// 供会话导出等场景批量取名，避免逐台 get_by_id 的 N+1 查询）
    async fn select_names_by_ids(&self, ids: &[String]) -> Result<Vec<(String, String)>>;
    async fn insert(&self, po: &OpsServerPo) -> Result<()>;
    async fn update(&self, po: &OpsServerPo) -> Result<()>;
    async fn update_status(
        &self,
        id: &str,
        status: &str,
        last_connected_at: Option<String>,
    ) -> Result<()>;
    async fn delete(&self, id: &str) -> Result<()>;
    async fn count_group_by_status(&self) -> Result<Vec<(String, i64)>>;
    /// 更新服务器通知渠道配置（channel_ids_json 为 JSON 数组字符串，空串表示继承全局）
    async fn update_notify_channels(&self, id: &str, channel_ids_json: &str) -> Result<()>;
    /// 批量移动服务器到指定分组，返回受影响行数
    async fn batch_update_group(&self, server_ids: &[String], group_id: &str) -> Result<u64>;
    /// 更新单个服务器所属分组
    async fn update_group(&self, server_id: &str, group_id: &str) -> Result<()>;
}

/// 运维服务器资产 Mapper 实现
pub struct OpsServerMapperImpl {
    db: Arc<DbPool>,
}

impl OpsServerMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

const SELECT_COLUMNS: &str =
    "id, name, host, port, username, auth_type, credential, distro, tags, location, \
     status, last_connected_at, create_time, update_time, group_id, notify_channel_ids, metric_source, metric_instance";

fn map_row(row: &rusqlite::Row) -> rusqlite::Result<OpsServerPo> {
    Ok(OpsServerPo {
        id: row.get(0)?,
        name: row.get(1)?,
        host: row.get(2)?,
        port: row.get(3)?,
        username: row.get(4)?,
        auth_type: row.get(5)?,
        credential: row.get(6)?,
        distro: row.get(7)?,
        tags: row.get(8)?,
        location: row.get(9)?,
        status: row.get(10)?,
        last_connected_at: row.get(11)?,
        create_time: row.get(12)?,
        update_time: row.get(13)?,
        group_id: row.get::<_, Option<String>>(14)?.unwrap_or_default(),
        notify_channel_ids: row.get::<_, Option<String>>(15)?.unwrap_or_default(),
        metric_source: row.get::<_, Option<String>>(16)?.unwrap_or("ssh".to_string()),
        metric_instance: row.get::<_, Option<String>>(17)?.unwrap_or_default(),
    })
}

#[async_trait]
impl OpsServerMapper for OpsServerMapperImpl {
    async fn select_all(&self) -> Result<Vec<OpsServerPo>> {
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_server ORDER BY create_time DESC"
                ))?;
                let rows = stmt.query_map([], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_by_keyword(&self, keyword: &str) -> Result<Vec<OpsServerPo>> {
        let keyword = format!("%{}%", keyword);
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_server \
                     WHERE name LIKE ? OR host LIKE ? \
                     ORDER BY create_time DESC"
                ))?;
                let rows = stmt.query_map(
                    rusqlite::params![keyword, keyword],
                    map_row,
                )?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn get_by_id(&self, id: &str) -> Result<Option<OpsServerPo>> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_server WHERE id = ?"
                ))?;
                let mut rows = stmt.query_map(rusqlite::params![id], map_row)?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn select_names_by_ids(&self, ids: &[String]) -> Result<Vec<(String, String)>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let ids = ids.to_vec();
        self.db
            .query(move |conn| {
                let placeholders = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
                let sql = format!(
                    "SELECT id, name FROM ops_server WHERE id IN ({})",
                    placeholders
                );
                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt.query_map(rusqlite::params_from_iter(ids.iter()), |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn insert(&self, po: &OpsServerPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO ops_server (id, name, host, port, username, auth_type, \
                     credential, distro, tags, location, status, last_connected_at, \
                     create_time, update_time, group_id, notify_channel_ids, \
                     metric_source, metric_instance) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, \
                     COALESCE(?, CURRENT_TIMESTAMP), COALESCE(?, CURRENT_TIMESTAMP), ?, ?, ?, ?)",
                    rusqlite::params![
                        po.id,
                        po.name,
                        po.host,
                        po.port,
                        po.username,
                        po.auth_type,
                        po.credential,
                        po.distro,
                        po.tags,
                        po.location,
                        po.status,
                        po.last_connected_at,
                        po.create_time,
                        po.update_time,
                        po.group_id,
                        po.notify_channel_ids,
                        po.metric_source,
                        po.metric_instance,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn update(&self, po: &OpsServerPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE ops_server SET name = ?, host = ?, port = ?, username = ?, \
                     auth_type = ?, credential = ?, distro = ?, tags = ?, location = ?, \
                     status = ?, last_connected_at = ?, group_id = ?, \
                     notify_channel_ids = ?, metric_source = ?, metric_instance = ?, \
                     update_time = CURRENT_TIMESTAMP \
                     WHERE id = ?",
                    rusqlite::params![
                        po.name,
                        po.host,
                        po.port,
                        po.username,
                        po.auth_type,
                        po.credential,
                        po.distro,
                        po.tags,
                        po.location,
                        po.status,
                        po.last_connected_at,
                        po.group_id,
                        po.notify_channel_ids,
                        po.metric_source,
                        po.metric_instance,
                        po.id,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn update_status(
        &self,
        id: &str,
        status: &str,
        last_connected_at: Option<String>,
    ) -> Result<()> {
        let id = id.to_string();
        let status = status.to_string();
        self.db
            .query(move |conn| {
                match last_connected_at {
                    Some(connected_at) => conn.execute(
                        "UPDATE ops_server SET status = ?, last_connected_at = ?, \
                         update_time = CURRENT_TIMESTAMP WHERE id = ?",
                        rusqlite::params![status, connected_at, id],
                    )?,
                    None => conn.execute(
                        "UPDATE ops_server SET status = ?, update_time = CURRENT_TIMESTAMP \
                         WHERE id = ?",
                        rusqlite::params![status, id],
                    )?,
                };
                Ok(())
            })
            .await
    }

    async fn delete(&self, id: &str) -> Result<()> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                conn.execute("DELETE FROM ops_server WHERE id = ?", rusqlite::params![id])?;
                Ok(())
            })
            .await
    }

    async fn count_group_by_status(&self) -> Result<Vec<(String, i64)>> {
        self.db
            .query(move |conn| {
                let mut stmt =
                    conn.prepare("SELECT status, COUNT(*) FROM ops_server GROUP BY status")?;
                let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn update_notify_channels(&self, id: &str, channel_ids_json: &str) -> Result<()> {
        let id = id.to_string();
        let json = channel_ids_json.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE ops_server SET notify_channel_ids = ?, update_time = CURRENT_TIMESTAMP \
                     WHERE id = ?",
                    rusqlite::params![json, id],
                )?;
                Ok(())
            })
            .await
    }

    async fn batch_update_group(&self, server_ids: &[String], group_id: &str) -> Result<u64> {
        let group_id = group_id.to_string();
        let ids = server_ids.to_vec();
        self.db
            .query(move |conn| {
                let mut total = 0u64;
                for id in &ids {
                    total += conn.execute(
                        "UPDATE ops_server SET group_id = ?, update_time = CURRENT_TIMESTAMP \
                         WHERE id = ?",
                        rusqlite::params![group_id, id],
                    )? as u64;
                }
                Ok(total)
            })
            .await
    }

    async fn update_group(&self, server_id: &str, group_id: &str) -> Result<()> {
        let id = server_id.to_string();
        let group_id = group_id.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE ops_server SET group_id = ?, update_time = CURRENT_TIMESTAMP \
                     WHERE id = ?",
                    rusqlite::params![group_id, id],
                )?;
                Ok(())
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPS_SERVER_TABLE_DDL: &str = r#"
        CREATE TABLE IF NOT EXISTS `ops_server` (
            `id` VARCHAR(60) PRIMARY KEY,
            `name` VARCHAR(300) NOT NULL,
            `host` VARCHAR(300) NOT NULL,
            `port` INTEGER NOT NULL DEFAULT 22,
            `username` VARCHAR(100) NOT NULL,
            `auth_type` VARCHAR(20) NOT NULL DEFAULT 'password',
            `credential` TEXT,
            `distro` VARCHAR(200) NOT NULL DEFAULT '',
            `tags` VARCHAR(500) NOT NULL DEFAULT '',
            `location` VARCHAR(200) NOT NULL DEFAULT '',
            `status` VARCHAR(20) NOT NULL DEFAULT 'offline',
            `last_connected_at` DATETIME,
            `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
            `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
            `group_id` VARCHAR(60) NOT NULL DEFAULT '',
            `notify_channel_ids` TEXT NOT NULL DEFAULT '',
            `metric_source` VARCHAR(20) NOT NULL DEFAULT 'ssh',
            `metric_instance` VARCHAR(500) NOT NULL DEFAULT ''
        );
    "#;

    fn server_po(id: &str, name: &str, status: &str) -> OpsServerPo {
        OpsServerPo {
            id: id.to_string(),
            name: name.to_string(),
            host: "192.168.1.10".to_string(),
            port: 22,
            username: "root".to_string(),
            auth_type: "password".to_string(),
            credential: None,
            distro: "Ubuntu 22.04".to_string(),
            tags: "prod,web".to_string(),
            location: "机房A".to_string(),
            status: status.to_string(),
            last_connected_at: None,
            create_time: None,
            update_time: None,
            notify_channel_ids: String::new(),
            group_id: String::new(),
            metric_source: "ssh".to_string(),
            metric_instance: String::new(),
        }
    }

    async fn test_db() -> Arc<DbPool> {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            conn.execute_batch(OPS_SERVER_TABLE_DDL)?;
            Ok(())
        })
        .await
        .unwrap();
        db
    }

    #[tokio::test]
    async fn test_insert_and_get_by_id() {
        let db = test_db().await;
        let mapper = OpsServerMapperImpl::new(db);
        mapper.insert(&server_po("srv-1", "prod-web-01", "online")).await.unwrap();

        let found = mapper.get_by_id("srv-1").await.unwrap().unwrap();
        assert_eq!(found.name, "prod-web-01");
        assert_eq!(found.port, 22);
        assert_eq!(found.status, "online");
        assert!(found.create_time.is_some());

        assert!(mapper.get_by_id("missing").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn test_update_and_keyword_search() {
        let db = test_db().await;
        let mapper = OpsServerMapperImpl::new(db);
        mapper.insert(&server_po("srv-1", "prod-web-01", "online")).await.unwrap();
        mapper.insert(&server_po("srv-2", "prod-db-01", "offline")).await.unwrap();

        let mut po = server_po("srv-1", "prod-web-02", "warning");
        po.tags = "prod,nginx".to_string();
        mapper.update(&po).await.unwrap();
        let found = mapper.get_by_id("srv-1").await.unwrap().unwrap();
        assert_eq!(found.name, "prod-web-02");
        assert_eq!(found.status, "warning");

        // 关键词仅匹配 name/host（tag 过滤由 list_servers 的 tag 参数承担，不再走关键词）
        let hits = mapper.select_by_keyword("web-02").await.unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "srv-1");
        assert!(mapper.select_by_keyword("nginx").await.unwrap().is_empty());
        assert_eq!(mapper.select_all().await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn test_select_names_by_ids() {
        let db = test_db().await;
        let mapper = OpsServerMapperImpl::new(db);
        mapper.insert(&server_po("srv-1", "prod-web-01", "online")).await.unwrap();
        mapper.insert(&server_po("srv-2", "prod-db-01", "offline")).await.unwrap();

        let mut pairs = mapper
            .select_names_by_ids(&[
                "srv-2".to_string(),
                "srv-1".to_string(),
                "missing".to_string(),
            ])
            .await
            .unwrap();
        pairs.sort();
        assert_eq!(
            pairs,
            vec![
                ("srv-1".to_string(), "prod-web-01".to_string()),
                ("srv-2".to_string(), "prod-db-01".to_string()),
            ],
            "仅返回存在的服务器，缺失 ID 被忽略"
        );

        assert!(
            mapper.select_names_by_ids(&[]).await.unwrap().is_empty(),
            "空入参不触发查询，返回空集"
        );
    }

    #[tokio::test]
    async fn test_update_status_and_delete() {
        let db = test_db().await;
        let mapper = OpsServerMapperImpl::new(db);
        mapper.insert(&server_po("srv-1", "prod-web-01", "offline")).await.unwrap();

        mapper
            .update_status("srv-1", "online", Some("2026-07-29 10:00:00".to_string()))
            .await
            .unwrap();
        let found = mapper.get_by_id("srv-1").await.unwrap().unwrap();
        assert_eq!(found.status, "online");
        assert_eq!(found.last_connected_at.as_deref(), Some("2026-07-29 10:00:00"));

        mapper.update_status("srv-1", "warning", None).await.unwrap();
        let found = mapper.get_by_id("srv-1").await.unwrap().unwrap();
        assert_eq!(found.status, "warning");
        assert_eq!(found.last_connected_at.as_deref(), Some("2026-07-29 10:00:00"));

        mapper.delete("srv-1").await.unwrap();
        assert!(mapper.get_by_id("srv-1").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn test_count_group_by_status() {
        let db = test_db().await;
        let mapper = OpsServerMapperImpl::new(db);
        mapper.insert(&server_po("srv-1", "a", "online")).await.unwrap();
        mapper.insert(&server_po("srv-2", "b", "online")).await.unwrap();
        mapper.insert(&server_po("srv-3", "c", "warning")).await.unwrap();
        mapper.insert(&server_po("srv-4", "d", "offline")).await.unwrap();

        let counts = mapper.count_group_by_status().await.unwrap();
        let get = |status: &str| {
            counts.iter().find(|(s, _)| s == status).map(|(_, c)| *c).unwrap_or(0)
        };
        assert_eq!(get("online"), 2);
        assert_eq!(get("warning"), 1);
        assert_eq!(get("offline"), 1);
    }

    #[tokio::test]
    async fn test_update_group_and_notify_channels() {
        let db = test_db().await;
        let mapper = OpsServerMapperImpl::new(db);
        mapper.insert(&server_po("srv-1", "web", "online")).await.unwrap();
        mapper.insert(&server_po("srv-2", "db", "online")).await.unwrap();

        let n = mapper
            .batch_update_group(&["srv-1".to_string(), "srv-2".to_string()], "g1")
            .await
            .unwrap();
        assert_eq!(n, 2);
        assert_eq!(mapper.get_by_id("srv-1").await.unwrap().unwrap().group_id, "g1");

        mapper.update_notify_channels("srv-1", r#"["c1"]"#).await.unwrap();
        assert_eq!(
            mapper.get_by_id("srv-1").await.unwrap().unwrap().notify_channel_ids,
            r#"["c1"]"#
        );
    }
}
