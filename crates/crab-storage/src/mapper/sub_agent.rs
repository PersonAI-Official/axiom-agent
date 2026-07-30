//! 子智能体 Mapper

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::SubAgentPo;
use crate::error::{Result, StorageError};

/// 子智能体 Mapper trait
#[async_trait]
pub trait SubAgentMapper: Send + Sync {
    async fn select_by_agent_id(&self, agent_id: &str) -> Result<Vec<SubAgentPo>>;
    async fn get_by_id(&self, id: &str) -> Result<Option<SubAgentPo>>;
    async fn insert(&self, po: &SubAgentPo) -> Result<()>;
    async fn update(&self, po: &SubAgentPo) -> Result<()>;
    async fn delete(&self, id: &str) -> Result<()>;
}

/// 子智能体 Mapper 实现
pub struct SubAgentMapperImpl {
    db: Arc<DbPool>,
}

impl SubAgentMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl SubAgentMapper for SubAgentMapperImpl {
    async fn select_by_agent_id(&self, agent_id: &str) -> Result<Vec<SubAgentPo>> {
        let agent_id = agent_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, type, agent_id, sub_agent_name, sub_agent_role, \
                     sub_agent_description, chat_url, agent_card_url, friend_impression, \
                     skills_content, tool_categories, create_time, update_time \
                     FROM sub_agent WHERE agent_id = ? ORDER BY create_time DESC",
                )?;
                let rows = stmt.query_map(rusqlite::params![agent_id], |row| {
                    Ok(SubAgentPo {
                        id: row.get(0)?,
                        r#type: row.get(1)?,
                        agent_id: row.get(2)?,
                        sub_agent_name: row.get(3)?,
                        sub_agent_role: row.get(4)?,
                        sub_agent_description: row.get(5)?,
                        chat_url: row.get(6)?,
                        agent_card_url: row.get(7)?,
                        friend_impression: row.get(8)?,
                        skills_content: row.get(9)?,
                        tool_categories: row.get(10)?,
                        create_time: row.get(11)?,
                        update_time: row.get(12)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn get_by_id(&self, id: &str) -> Result<Option<SubAgentPo>> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, type, agent_id, sub_agent_name, sub_agent_role, \
                     sub_agent_description, chat_url, agent_card_url, friend_impression, \
                     skills_content, tool_categories, create_time, update_time \
                     FROM sub_agent WHERE id = ?",
                )?;
                let mut rows = stmt.query_map(rusqlite::params![id], |row| {
                    Ok(SubAgentPo {
                        id: row.get(0)?,
                        r#type: row.get(1)?,
                        agent_id: row.get(2)?,
                        sub_agent_name: row.get(3)?,
                        sub_agent_role: row.get(4)?,
                        sub_agent_description: row.get(5)?,
                        chat_url: row.get(6)?,
                        agent_card_url: row.get(7)?,
                        friend_impression: row.get(8)?,
                        skills_content: row.get(9)?,
                        tool_categories: row.get(10)?,
                        create_time: row.get(11)?,
                        update_time: row.get(12)?,
                    })
                })?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn insert(&self, po: &SubAgentPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO sub_agent (id, type, agent_id, sub_agent_name, sub_agent_role, \
                     sub_agent_description, chat_url, agent_card_url, friend_impression, \
                     skills_content, tool_categories, create_time, update_time) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                    rusqlite::params![
                        po.id,
                        po.r#type,
                        po.agent_id,
                        po.sub_agent_name,
                        po.sub_agent_role,
                        po.sub_agent_description,
                        po.chat_url,
                        po.agent_card_url,
                        po.friend_impression,
                        po.skills_content,
                        po.tool_categories,
                        po.create_time,
                        po.update_time,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn update(&self, po: &SubAgentPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE sub_agent SET type = ?, agent_id = ?, sub_agent_name = ?, \
                     sub_agent_role = ?, sub_agent_description = ?, chat_url = ?, \
                     agent_card_url = ?, friend_impression = ?, skills_content = ?, \
                     tool_categories = ?, update_time = ? WHERE id = ?",
                    rusqlite::params![
                        po.r#type,
                        po.agent_id,
                        po.sub_agent_name,
                        po.sub_agent_role,
                        po.sub_agent_description,
                        po.chat_url,
                        po.agent_card_url,
                        po.friend_impression,
                        po.skills_content,
                        po.tool_categories,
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
                conn.execute("DELETE FROM sub_agent WHERE id = ?", rusqlite::params![id])?;
                Ok(())
            })
            .await
    }
}
