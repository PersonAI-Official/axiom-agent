//! 多工作密钥 Mapper

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::SecretKeyPo;
use crate::error::{Result, StorageError};

/// 多工作密钥 Mapper trait
#[async_trait]
pub trait SecretKeyMapper: Send + Sync {
    async fn get_content_by_name(&self, agent_id: &str, name: &str) -> Result<Option<String>>;
    async fn get_content_by_id(&self, id: &str) -> Result<Option<String>>;
    async fn list(&self, agent_id: &str, limit: i64) -> Result<Vec<SecretKeyPo>>;
    async fn insert(&self, po: &SecretKeyPo) -> Result<()>;
    async fn update(&self, po: &SecretKeyPo) -> Result<()>;
    async fn delete(&self, id: &str) -> Result<()>;
    async fn delete_by_name(&self, agent_id: &str, name: &str) -> Result<()>;
}

/// 多工作密钥 Mapper 实现
pub struct SecretKeyMapperImpl {
    db: Arc<DbPool>,
}

impl SecretKeyMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl SecretKeyMapper for SecretKeyMapperImpl {
    async fn get_content_by_name(&self, agent_id: &str, name: &str) -> Result<Option<String>> {
        let agent_id = agent_id.to_string();
        let name = name.to_string();
        self.db
            .query(move |conn| {
                let result: Option<String> = conn.query_row(
                    "SELECT content FROM mutil_work_secret_key WHERE agent_id = ? AND name = ?",
                    rusqlite::params![agent_id, name],
                    |row| row.get(0),
                )
                .map(Some)
                .or_else(|e| match e {
                    rusqlite::Error::QueryReturnedNoRows => Ok(None),
                    other => Err(other),
                })?;
                Ok(result)
            })
            .await
    }

    async fn get_content_by_id(&self, id: &str) -> Result<Option<String>> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                let result: Option<String> = conn.query_row(
                    "SELECT content FROM mutil_work_secret_key WHERE id = ?",
                    rusqlite::params![id],
                    |row| row.get(0),
                )
                .map(Some)
                .or_else(|e| match e {
                    rusqlite::Error::QueryReturnedNoRows => Ok(None),
                    other => Err(other),
                })?;
                Ok(result)
            })
            .await
    }

    async fn list(&self, agent_id: &str, limit: i64) -> Result<Vec<SecretKeyPo>> {
        let agent_id = agent_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, agent_id, name, content, description, create_time, update_time \
                     FROM mutil_work_secret_key WHERE agent_id = ? ORDER BY create_time DESC LIMIT ?",
                )?;
                let rows = stmt.query_map(rusqlite::params![agent_id, limit], |row| {
                    Ok(SecretKeyPo {
                        id: row.get(0)?,
                        agent_id: row.get(1)?,
                        name: row.get(2)?,
                        content: row.get(3)?,
                        description: row.get(4)?,
                        create_time: row.get(5)?,
                        update_time: row.get(6)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn insert(&self, po: &SecretKeyPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO mutil_work_secret_key (id, agent_id, name, content, description, \
                     create_time, update_time) VALUES (?, ?, ?, ?, ?, ?, ?)",
                    rusqlite::params![
                        po.id,
                        po.agent_id,
                        po.name,
                        po.content,
                        po.description,
                        po.create_time,
                        po.update_time,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn update(&self, po: &SecretKeyPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE mutil_work_secret_key SET agent_id = ?, name = ?, content = ?, \
                     description = ?, update_time = ? WHERE id = ?",
                    rusqlite::params![
                        po.agent_id,
                        po.name,
                        po.content,
                        po.description,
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
                conn.execute(
                    "DELETE FROM mutil_work_secret_key WHERE id = ?",
                    rusqlite::params![id],
                )?;
                Ok(())
            })
            .await
    }

    async fn delete_by_name(&self, agent_id: &str, name: &str) -> Result<()> {
        let agent_id = agent_id.to_string();
        let name = name.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "DELETE FROM mutil_work_secret_key WHERE agent_id = ? AND name = ?",
                    rusqlite::params![agent_id, name],
                )?;
                Ok(())
            })
            .await
    }
}
