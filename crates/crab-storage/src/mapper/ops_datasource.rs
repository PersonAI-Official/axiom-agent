//! 数据源资产 Mapper（13-数据库安全管理设计 §3.1）

use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::db::DbPool;
use crate::entity::OpsDatasourcePo;
use crate::error::{Result, StorageError};

/// 数据源列表查询条件（keyword 匹配 name/host/database/tags/db_type）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsDatasourceFilter {
    pub keyword: Option<String>,
    /// 按单个标签过滤（tags 逗号分隔串的子串匹配）
    pub tag: Option<String>,
    pub status: Option<String>,
}

/// 数据源资产 Mapper trait
#[async_trait]
pub trait OpsDatasourceMapper: Send + Sync {
    async fn select_all(&self) -> Result<Vec<OpsDatasourcePo>>;
    /// 列表查询：可按 keyword / tag / status 过滤（均为可选，全部为空等同 select_all）
    async fn select_list(&self, filter: &OpsDatasourceFilter) -> Result<Vec<OpsDatasourcePo>>;
    async fn get_by_id(&self, id: &str) -> Result<Option<OpsDatasourcePo>>;
    async fn insert(&self, po: &OpsDatasourcePo) -> Result<()>;
    async fn update(&self, po: &OpsDatasourcePo) -> Result<()>;
    /// 更新连接状态；last_connected_at 为 None 时只更新 status（照 ops_server 写法）
    async fn update_status(
        &self,
        id: &str,
        status: &str,
        last_connected_at: Option<String>,
    ) -> Result<()>;
    async fn delete(&self, id: &str) -> Result<()>;
    async fn count_group_by_status(&self) -> Result<Vec<(String, i64)>>;
}

/// 数据源资产 Mapper 实现
pub struct OpsDatasourceMapperImpl {
    db: Arc<DbPool>,
}

impl OpsDatasourceMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

const SELECT_COLUMNS: &str =
    "id, name, db_type, host, port, database, username, auth_type, credential_encrypted, \
     ssl_mode, driver_params, tags, location, status, last_connected_at, group_id, env, \
     create_time, update_time";

fn map_row(row: &rusqlite::Row) -> rusqlite::Result<OpsDatasourcePo> {
    Ok(OpsDatasourcePo {
        id: row.get(0)?,
        name: row.get(1)?,
        db_type: row.get(2)?,
        host: row.get(3)?,
        port: row.get(4)?,
        database: row.get(5)?,
        username: row.get(6)?,
        auth_type: row.get(7)?,
        credential_encrypted: row.get(8)?,
        ssl_mode: row.get(9)?,
        driver_params: row.get(10)?,
        tags: row.get(11)?,
        location: row.get(12)?,
        status: row.get(13)?,
        last_connected_at: row.get(14)?,
        group_id: row.get(15)?,
        env: row.get(16)?,
        create_time: row.get(17)?,
        update_time: row.get(18)?,
    })
}

fn build_where(filter: &OpsDatasourceFilter) -> (String, Vec<String>) {
    let mut conds = vec!["1 = 1".to_string()];
    let mut values: Vec<String> = Vec::new();
    if let Some(keyword) = &filter.keyword {
        if !keyword.is_empty() {
            conds.push(
                "(name LIKE ? OR host LIKE ? OR database LIKE ? OR tags LIKE ? OR db_type LIKE ?)"
                    .to_string(),
            );
            let like = format!("%{}%", keyword);
            for _ in 0..5 {
                values.push(like.clone());
            }
        }
    }
    if let Some(tag) = &filter.tag {
        if !tag.is_empty() {
            conds.push("tags LIKE ?".to_string());
            values.push(format!("%{}%", tag));
        }
    }
    if let Some(status) = &filter.status {
        if !status.is_empty() {
            conds.push("status = ?".to_string());
            values.push(status.clone());
        }
    }
    (conds.join(" AND "), values)
}

#[async_trait]
impl OpsDatasourceMapper for OpsDatasourceMapperImpl {
    async fn select_all(&self) -> Result<Vec<OpsDatasourcePo>> {
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_datasource ORDER BY create_time DESC"
                ))?;
                let rows = stmt.query_map([], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(StorageError::from)
            })
            .await
    }

    async fn select_list(&self, filter: &OpsDatasourceFilter) -> Result<Vec<OpsDatasourcePo>> {
        let (where_sql, values) = build_where(filter);
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_datasource WHERE {where_sql} \
                     ORDER BY create_time DESC"
                ))?;
                let rows = stmt.query_map(rusqlite::params_from_iter(values.iter()), map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(StorageError::from)
            })
            .await
    }

    async fn get_by_id(&self, id: &str) -> Result<Option<OpsDatasourcePo>> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_datasource WHERE id = ?"
                ))?;
                let mut rows = stmt.query_map(rusqlite::params![id], map_row)?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn insert(&self, po: &OpsDatasourcePo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO ops_datasource (id, name, db_type, host, port, database, \
                     username, auth_type, credential_encrypted, ssl_mode, driver_params, \
                     tags, location, status, last_connected_at, group_id, env, \
                     create_time, update_time) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, \
                     COALESCE(?, CURRENT_TIMESTAMP), COALESCE(?, CURRENT_TIMESTAMP))",
                    rusqlite::params![
                        po.id,
                        po.name,
                        po.db_type,
                        po.host,
                        po.port,
                        po.database,
                        po.username,
                        po.auth_type,
                        po.credential_encrypted,
                        po.ssl_mode,
                        po.driver_params,
                        po.tags,
                        po.location,
                        po.status,
                        po.last_connected_at,
                        po.group_id,
                        po.env,
                        po.create_time,
                        po.update_time,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn update(&self, po: &OpsDatasourcePo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE ops_datasource SET name = ?, db_type = ?, host = ?, port = ?, \
                     database = ?, username = ?, auth_type = ?, credential_encrypted = ?, \
                     ssl_mode = ?, driver_params = ?, tags = ?, location = ?, status = ?, \
                     last_connected_at = ?, group_id = ?, env = ?, update_time = CURRENT_TIMESTAMP \
                     WHERE id = ?",
                    rusqlite::params![
                        po.name,
                        po.db_type,
                        po.host,
                        po.port,
                        po.database,
                        po.username,
                        po.auth_type,
                        po.credential_encrypted,
                        po.ssl_mode,
                        po.driver_params,
                        po.tags,
                        po.location,
                        po.status,
                        po.last_connected_at,
                        po.group_id,
                        po.env,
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
                        "UPDATE ops_datasource SET status = ?, last_connected_at = ?, \
                         update_time = CURRENT_TIMESTAMP WHERE id = ?",
                        rusqlite::params![status, connected_at, id],
                    )?,
                    None => conn.execute(
                        "UPDATE ops_datasource SET status = ?, update_time = CURRENT_TIMESTAMP \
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
                conn.execute(
                    "DELETE FROM ops_datasource WHERE id = ?",
                    rusqlite::params![id],
                )?;
                Ok(())
            })
            .await
    }

    async fn count_group_by_status(&self) -> Result<Vec<(String, i64)>> {
        self.db
            .query(move |conn| {
                let mut stmt =
                    conn.prepare("SELECT status, COUNT(*) FROM ops_datasource GROUP BY status")?;
                let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
                rows.collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(StorageError::from)
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPS_DATASOURCE_TABLE_DDL: &str = r#"
        CREATE TABLE IF NOT EXISTS `ops_datasource` (
            `id` VARCHAR(60) PRIMARY KEY,
            `name` VARCHAR(300) NOT NULL,
            `db_type` VARCHAR(30) NOT NULL,
            `host` VARCHAR(300) NOT NULL,
            `port` INTEGER NOT NULL DEFAULT 0,
            `database` VARCHAR(300) NOT NULL DEFAULT '',
            `username` VARCHAR(100) NOT NULL DEFAULT '',
            `auth_type` VARCHAR(20) NOT NULL DEFAULT 'password',
            `credential_encrypted` TEXT,
            `ssl_mode` VARCHAR(20) NOT NULL DEFAULT 'disabled',
            `driver_params` TEXT NOT NULL DEFAULT '',
            `tags` VARCHAR(500) NOT NULL DEFAULT '',
            `location` VARCHAR(200) NOT NULL DEFAULT '',
            `status` VARCHAR(20) NOT NULL DEFAULT 'offline',
            `last_connected_at` DATETIME,
            `group_id` VARCHAR(60) NOT NULL DEFAULT '',
            `env` VARCHAR(20) NOT NULL DEFAULT 'unknown',
            `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
            `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
        );
    "#;

    fn datasource_po(id: &str, name: &str, db_type: &str, status: &str) -> OpsDatasourcePo {
        OpsDatasourcePo {
            id: id.to_string(),
            name: name.to_string(),
            db_type: db_type.to_string(),
            host: "192.168.1.20".to_string(),
            port: 3306,
            database: "appdb".to_string(),
            username: "root".to_string(),
            auth_type: "password".to_string(),
            credential_encrypted: Some("enc:xxx".to_string()),
            ssl_mode: "disabled".to_string(),
            driver_params: "{}".to_string(),
            tags: "prod,db".to_string(),
            location: "机房A".to_string(),
            status: status.to_string(),
            last_connected_at: None,
            group_id: String::new(),
            env: "prod".to_string(),
            create_time: None,
            update_time: None,
        }
    }

    async fn test_db() -> Arc<DbPool> {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            conn.execute_batch(OPS_DATASOURCE_TABLE_DDL)?;
            Ok(())
        })
        .await
        .unwrap();
        db
    }

    #[tokio::test]
    async fn test_insert_and_get_by_id() {
        let db = test_db().await;
        let mapper = OpsDatasourceMapperImpl::new(db);
        mapper
            .insert(&datasource_po("ds-1", "prod-mysql-01", "mysql", "online"))
            .await
            .unwrap();

        let found = mapper.get_by_id("ds-1").await.unwrap().unwrap();
        assert_eq!(found.name, "prod-mysql-01");
        assert_eq!(found.db_type, "mysql");
        assert_eq!(found.port, 3306);
        assert_eq!(found.database, "appdb");
        assert_eq!(found.credential_encrypted.as_deref(), Some("enc:xxx"));
        assert!(found.create_time.is_some());

        assert!(mapper.get_by_id("missing").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn test_update_and_list_filters() {
        let db = test_db().await;
        let mapper = OpsDatasourceMapperImpl::new(db);
        mapper
            .insert(&datasource_po("ds-1", "prod-mysql-01", "mysql", "online"))
            .await
            .unwrap();
        mapper
            .insert(&datasource_po(
                "ds-2",
                "prod-pg-01",
                "postgresql",
                "offline",
            ))
            .await
            .unwrap();

        let mut po = datasource_po("ds-1", "prod-mysql-02", "mysql", "warning");
        po.tags = "prod,innodb".to_string();
        po.env = "staging".to_string();
        mapper.update(&po).await.unwrap();
        let found = mapper.get_by_id("ds-1").await.unwrap().unwrap();
        assert_eq!(found.name, "prod-mysql-02");
        assert_eq!(found.status, "warning");
        assert_eq!(found.env, "staging");

        // keyword 过滤（tags / db_type）
        let hits = mapper
            .select_list(&OpsDatasourceFilter {
                keyword: Some("innodb".to_string()),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "ds-1");

        let hits = mapper
            .select_list(&OpsDatasourceFilter {
                keyword: Some("postgresql".to_string()),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "ds-2");

        // tag + status 组合过滤
        let hits = mapper
            .select_list(&OpsDatasourceFilter {
                tag: Some("prod".to_string()),
                status: Some("offline".to_string()),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "ds-2");

        assert_eq!(mapper.select_all().await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn test_update_status_and_delete() {
        let db = test_db().await;
        let mapper = OpsDatasourceMapperImpl::new(db);
        mapper
            .insert(&datasource_po("ds-1", "prod-mysql-01", "mysql", "offline"))
            .await
            .unwrap();

        mapper
            .update_status("ds-1", "online", Some("2026-08-19 10:00:00".to_string()))
            .await
            .unwrap();
        let found = mapper.get_by_id("ds-1").await.unwrap().unwrap();
        assert_eq!(found.status, "online");
        assert_eq!(
            found.last_connected_at.as_deref(),
            Some("2026-08-19 10:00:00")
        );

        mapper.update_status("ds-1", "warning", None).await.unwrap();
        let found = mapper.get_by_id("ds-1").await.unwrap().unwrap();
        assert_eq!(found.status, "warning");
        assert_eq!(
            found.last_connected_at.as_deref(),
            Some("2026-08-19 10:00:00")
        );

        mapper.delete("ds-1").await.unwrap();
        assert!(mapper.get_by_id("ds-1").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn test_count_group_by_status() {
        let db = test_db().await;
        let mapper = OpsDatasourceMapperImpl::new(db);
        mapper
            .insert(&datasource_po("ds-1", "a", "mysql", "online"))
            .await
            .unwrap();
        mapper
            .insert(&datasource_po("ds-2", "b", "mysql", "online"))
            .await
            .unwrap();
        mapper
            .insert(&datasource_po("ds-3", "c", "redis", "warning"))
            .await
            .unwrap();
        mapper
            .insert(&datasource_po("ds-4", "d", "sqlite", "offline"))
            .await
            .unwrap();

        let counts = mapper.count_group_by_status().await.unwrap();
        let get = |status: &str| {
            counts
                .iter()
                .find(|(s, _)| s == status)
                .map(|(_, c)| *c)
                .unwrap_or(0)
        };
        assert_eq!(get("online"), 2);
        assert_eq!(get("warning"), 1);
        assert_eq!(get("offline"), 1);
    }
}
