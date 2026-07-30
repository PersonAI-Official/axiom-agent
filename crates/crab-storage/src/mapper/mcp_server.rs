//! MCP Server Mapper

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::McpServerPo;
use crate::error::{Result, StorageError};

const COLUMNS: &str = "id, name, description, transport_type, command, args_json, env_json, \
                       url, headers_json, enabled, oauth_enabled, timeout_secs, create_time, \
                       update_time";

/// MCP Server Mapper trait
#[async_trait]
pub trait McpServerMapper: Send + Sync {
    async fn list(&self) -> Result<Vec<McpServerPo>>;
    async fn list_enabled(&self) -> Result<Vec<McpServerPo>>;
    async fn get_by_id(&self, id: &str) -> Result<Option<McpServerPo>>;
    async fn insert(&self, po: &McpServerPo) -> Result<()>;
    async fn update(&self, po: &McpServerPo) -> Result<()>;
    async fn delete(&self, id: &str) -> Result<()>;
}

/// MCP Server Mapper 实现
pub struct McpServerMapperImpl {
    db: Arc<DbPool>,
}

impl McpServerMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

fn map_row(row: &rusqlite::Row) -> rusqlite::Result<McpServerPo> {
    Ok(McpServerPo {
        id: row.get(0)?,
        name: row.get(1)?,
        description: row.get(2)?,
        transport_type: row.get(3)?,
        command: row.get(4)?,
        args_json: row.get(5)?,
        env_json: row.get(6)?,
        url: row.get(7)?,
        headers_json: row.get(8)?,
        enabled: row.get(9)?,
        oauth_enabled: row.get(10)?,
        timeout_secs: row.get(11)?,
        create_time: row.get(12)?,
        update_time: row.get(13)?,
    })
}

#[async_trait]
impl McpServerMapper for McpServerMapperImpl {
    async fn list(&self) -> Result<Vec<McpServerPo>> {
        self.db
            .query(move |conn| {
                let mut stmt =
                    conn.prepare(&format!("SELECT {COLUMNS} FROM mcp_server ORDER BY create_time"))?;
                let rows = stmt.query_map([], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn list_enabled(&self) -> Result<Vec<McpServerPo>> {
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {COLUMNS} FROM mcp_server WHERE enabled = 1 ORDER BY create_time"
                ))?;
                let rows = stmt.query_map([], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn get_by_id(&self, id: &str) -> Result<Option<McpServerPo>> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt =
                    conn.prepare(&format!("SELECT {COLUMNS} FROM mcp_server WHERE id = ?"))?;
                let mut rows = stmt.query_map(rusqlite::params![id], map_row)?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn insert(&self, po: &McpServerPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO mcp_server (id, name, description, transport_type, command, \
                     args_json, env_json, url, headers_json, enabled, oauth_enabled, \
                     timeout_secs, create_time, update_time) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                    rusqlite::params![
                        po.id,
                        po.name,
                        po.description,
                        po.transport_type,
                        po.command,
                        po.args_json,
                        po.env_json,
                        po.url,
                        po.headers_json,
                        po.enabled,
                        po.oauth_enabled,
                        po.timeout_secs,
                        po.create_time,
                        po.update_time,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn update(&self, po: &McpServerPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE mcp_server SET name = ?, description = ?, transport_type = ?, \
                     command = ?, args_json = ?, env_json = ?, url = ?, headers_json = ?, \
                     enabled = ?, oauth_enabled = ?, timeout_secs = ?, update_time = ? \
                     WHERE id = ?",
                    rusqlite::params![
                        po.name,
                        po.description,
                        po.transport_type,
                        po.command,
                        po.args_json,
                        po.env_json,
                        po.url,
                        po.headers_json,
                        po.enabled,
                        po.oauth_enabled,
                        po.timeout_secs,
                        po.update_time,
                        po.id,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn delete(&self, id: &str) -> Result<()> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                conn.execute("DELETE FROM mcp_server WHERE id = ?", rusqlite::params![id])?;
                Ok(())
            })
            .await
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    async fn test_mapper() -> McpServerMapperImpl {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            conn.execute_batch(
                "CREATE TABLE mcp_server (
                    id VARCHAR(60) PRIMARY KEY,
                    name VARCHAR(300) NOT NULL,
                    description VARCHAR(1000),
                    transport_type VARCHAR(20) NOT NULL DEFAULT 'stdio',
                    command VARCHAR(1000),
                    args_json TEXT,
                    env_json TEXT,
                    url VARCHAR(1000),
                    headers_json TEXT,
                    enabled INTEGER DEFAULT 1,
                    oauth_enabled INTEGER NOT NULL DEFAULT 0,
                    timeout_secs INTEGER DEFAULT 60,
                    create_time DATETIME DEFAULT CURRENT_TIMESTAMP,
                    update_time DATETIME DEFAULT CURRENT_TIMESTAMP
                )",
            )?;
            Ok(())
        })
        .await
        .unwrap();
        McpServerMapperImpl::new(db)
    }

    fn sample_po(id: &str, enabled: i32) -> McpServerPo {
        McpServerPo {
            id: id.to_string(),
            name: "filesystem".to_string(),
            description: Some("文件系统服务".to_string()),
            transport_type: "stdio".to_string(),
            command: Some("npx".to_string()),
            args_json: Some("[\"-y\",\"@modelcontextprotocol/server-filesystem\"]".to_string()),
            env_json: Some("{}".to_string()),
            url: None,
            headers_json: None,
            enabled,
            oauth_enabled: 0,
            timeout_secs: 60,
            create_time: None,
            update_time: None,
        }
    }

    #[tokio::test]
    async fn test_crud() {
        let mapper = test_mapper().await;

        mapper.insert(&sample_po("s1", 1)).await.unwrap();
        mapper.insert(&sample_po("s2", 0)).await.unwrap();

        let all = mapper.list().await.unwrap();
        assert_eq!(all.len(), 2);

        let enabled = mapper.list_enabled().await.unwrap();
        assert_eq!(enabled.len(), 1);
        assert_eq!(enabled[0].id, "s1");

        let one = mapper.get_by_id("s1").await.unwrap().unwrap();
        assert_eq!(one.name, "filesystem");
        assert_eq!(one.transport_type, "stdio");

        let mut updated = sample_po("s1", 0);
        updated.name = "renamed".to_string();
        updated.transport_type = "http".to_string();
        updated.url = Some("http://localhost:8000/mcp".to_string());
        mapper.update(&updated).await.unwrap();
        let one = mapper.get_by_id("s1").await.unwrap().unwrap();
        assert_eq!(one.name, "renamed");
        assert_eq!(one.url.as_deref(), Some("http://localhost:8000/mcp"));

        mapper.delete("s1").await.unwrap();
        assert!(mapper.get_by_id("s1").await.unwrap().is_none());
        assert_eq!(mapper.list().await.unwrap().len(), 1);
    }
}
