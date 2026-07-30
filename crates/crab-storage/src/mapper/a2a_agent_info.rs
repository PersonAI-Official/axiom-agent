//! A2A 智能体信息 Mapper

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::A2aAgentInfoPo;
use crate::error::{Result, StorageError};

/// A2A 智能体信息 Mapper trait
#[async_trait]
pub trait A2aAgentInfoMapper: Send + Sync {
    async fn select_all(&self) -> Result<Vec<A2aAgentInfoPo>>;
    async fn get_by_id(&self, id: &str) -> Result<Option<A2aAgentInfoPo>>;
    async fn insert(&self, po: &A2aAgentInfoPo) -> Result<()>;
    async fn update(&self, po: &A2aAgentInfoPo) -> Result<()>;
    async fn delete(&self, id: &str) -> Result<()>;
}

/// A2A 智能体信息 Mapper 实现
pub struct A2aAgentInfoMapperImpl {
    db: Arc<DbPool>,
}

impl A2aAgentInfoMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl A2aAgentInfoMapper for A2aAgentInfoMapperImpl {
    async fn select_all(&self) -> Result<Vec<A2aAgentInfoPo>> {
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, name, description, skills, source_type, agent_card_url, chat_url, \
                     api_key, create_time, update_time \
                     FROM a2a_agent_info ORDER BY create_time DESC",
                )?;
                let rows = stmt.query_map([], |row| {
                    Ok(A2aAgentInfoPo {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        description: row.get(2)?,
                        skills: row.get(3)?,
                        source_type: row.get(4)?,
                        agent_card_url: row.get(5)?,
                        chat_url: row.get(6)?,
                        api_key: row.get(7)?,
                        create_time: row.get(8)?,
                        update_time: row.get(9)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn get_by_id(&self, id: &str) -> Result<Option<A2aAgentInfoPo>> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, name, description, skills, source_type, agent_card_url, chat_url, \
                     api_key, create_time, update_time \
                     FROM a2a_agent_info WHERE id = ?",
                )?;
                let mut rows = stmt.query_map(rusqlite::params![id], |row| {
                    Ok(A2aAgentInfoPo {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        description: row.get(2)?,
                        skills: row.get(3)?,
                        source_type: row.get(4)?,
                        agent_card_url: row.get(5)?,
                        chat_url: row.get(6)?,
                        api_key: row.get(7)?,
                        create_time: row.get(8)?,
                        update_time: row.get(9)?,
                    })
                })?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn insert(&self, po: &A2aAgentInfoPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO a2a_agent_info (id, name, description, skills, source_type, \
                     agent_card_url, chat_url, api_key, create_time, update_time) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                    rusqlite::params![
                        po.id,
                        po.name,
                        po.description,
                        po.skills,
                        po.source_type,
                        po.agent_card_url,
                        po.chat_url,
                        po.api_key,
                        po.create_time,
                        po.update_time,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn update(&self, po: &A2aAgentInfoPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE a2a_agent_info SET name = ?, description = ?, skills = ?, \
                     source_type = ?, agent_card_url = ?, chat_url = ?, api_key = ?, \
                     update_time = ? WHERE id = ?",
                    rusqlite::params![
                        po.name,
                        po.description,
                        po.skills,
                        po.source_type,
                        po.agent_card_url,
                        po.chat_url,
                        po.api_key,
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
                conn.execute("DELETE FROM a2a_agent_info WHERE id = ?", rusqlite::params![id])?;
                Ok(())
            })
            .await
    }
}
