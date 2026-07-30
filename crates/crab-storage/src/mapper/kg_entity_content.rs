//! 知识图谱实体内容 Mapper

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::KgEntityContentPo;
use crate::error::Result;
use crate::StorageError;

/// 知识图谱实体内容 Mapper trait
#[async_trait]
pub trait KgEntityContentMapper: Send + Sync {
    async fn get_by_id(&self, agent_id: &str, id: &str) -> Result<Option<KgEntityContentPo>>;
    async fn select_by_agent_id(&self, agent_id: &str) -> Result<Vec<KgEntityContentPo>>;
    async fn insert(&self, po: &KgEntityContentPo) -> Result<()>;
    async fn update(&self, po: &KgEntityContentPo) -> Result<()>;
    async fn delete(&self, agent_id: &str, id: &str) -> Result<()>;
}

/// 知识图谱实体内容 Mapper 实现
pub struct KgEntityContentMapperImpl {
    db: Arc<DbPool>,
}

impl KgEntityContentMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl KgEntityContentMapper for KgEntityContentMapperImpl {
    async fn get_by_id(&self, agent_id: &str, id: &str) -> Result<Option<KgEntityContentPo>> {
        let agent_id = agent_id.to_string();
        let id = id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, agent_id, content, create_time, update_time \
                     FROM kg_entity_content WHERE agent_id = ? AND id = ?",
                )?;
                let mut rows = stmt.query_map(rusqlite::params![agent_id, id], |row| {
                    Ok(KgEntityContentPo {
                        id: row.get(0)?,
                        agent_id: row.get(1)?,
                        content: row.get(2)?,
                        create_time: row.get(3)?,
                        update_time: row.get(4)?,
                    })
                })?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn select_by_agent_id(&self, agent_id: &str) -> Result<Vec<KgEntityContentPo>> {
        let agent_id = agent_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, agent_id, content, create_time, update_time \
                     FROM kg_entity_content WHERE agent_id = ? ORDER BY create_time ASC",
                )?;
                let rows = stmt.query_map(rusqlite::params![agent_id], |row| {
                    Ok(KgEntityContentPo {
                        id: row.get(0)?,
                        agent_id: row.get(1)?,
                        content: row.get(2)?,
                        create_time: row.get(3)?,
                        update_time: row.get(4)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn insert(&self, po: &KgEntityContentPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO kg_entity_content (id, agent_id, content, create_time, update_time) \
                     VALUES (?, ?, ?, ?, ?)",
                    rusqlite::params![
                        po.id,
                        po.agent_id,
                        po.content,
                        po.create_time,
                        po.update_time,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn update(&self, po: &KgEntityContentPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE kg_entity_content SET content = ?, update_time = ? \
                     WHERE agent_id = ? AND id = ?",
                    rusqlite::params![
                        po.content,
                        po.update_time,
                        po.agent_id,
                        po.id,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn delete(&self, agent_id: &str, id: &str) -> Result<()> {
        let agent_id = agent_id.to_string();
        let id = id.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "DELETE FROM kg_entity_content WHERE agent_id = ? AND id = ?",
                    rusqlite::params![agent_id, id],
                )?;
                Ok(())
            })
            .await
    }
}
