//! 多通道 Mapper

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::ChannelPo;
use crate::error::{Result, StorageError};

/// 多通道 Mapper trait
#[async_trait]
pub trait ChannelMapper: Send + Sync {
    async fn select_by_agent_id(&self, agent_id: &str) -> Result<Vec<ChannelPo>>;
    async fn select_by_agent_id_and_type(&self, agent_id: &str, type_: &str) -> Result<Option<ChannelPo>>;
    async fn insert(&self, po: &ChannelPo) -> Result<()>;
    async fn update(&self, po: &ChannelPo) -> Result<()>;
    async fn delete(&self, id: &str) -> Result<()>;
}

/// 多通道 Mapper 实现
pub struct ChannelMapperImpl {
    db: Arc<DbPool>,
}

impl ChannelMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl ChannelMapper for ChannelMapperImpl {
    async fn select_by_agent_id(&self, agent_id: &str) -> Result<Vec<ChannelPo>> {
        let agent_id = agent_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, agent_id, name, type, description, config, enabled, create_time, \
                     update_time FROM channel WHERE agent_id = ? ORDER BY create_time DESC",
                )?;
                let rows = stmt.query_map(rusqlite::params![agent_id], |row| {
                    Ok(ChannelPo {
                        id: row.get(0)?,
                        agent_id: row.get(1)?,
                        name: row.get(2)?,
                        r#type: row.get(3)?,
                        description: row.get(4)?,
                        config: row.get(5)?,
                        enabled: row.get(6)?,
                        create_time: row.get(7)?,
                        update_time: row.get(8)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_by_agent_id_and_type(&self, agent_id: &str, type_: &str) -> Result<Option<ChannelPo>> {
        let agent_id = agent_id.to_string();
        let type_ = type_.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, agent_id, name, type, description, config, enabled, create_time, \
                     update_time FROM channel WHERE agent_id = ? AND type = ? LIMIT 1",
                )?;
                let mut rows = stmt.query_map(rusqlite::params![agent_id, type_], |row| {
                    Ok(ChannelPo {
                        id: row.get(0)?,
                        agent_id: row.get(1)?,
                        name: row.get(2)?,
                        r#type: row.get(3)?,
                        description: row.get(4)?,
                        config: row.get(5)?,
                        enabled: row.get(6)?,
                        create_time: row.get(7)?,
                        update_time: row.get(8)?,
                    })
                })?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn insert(&self, po: &ChannelPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO channel (id, agent_id, name, type, description, config, enabled, \
                     create_time, update_time) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
                    rusqlite::params![
                        po.id,
                        po.agent_id,
                        po.name,
                        po.r#type,
                        po.description,
                        po.config,
                        po.enabled,
                        po.create_time,
                        po.update_time,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn update(&self, po: &ChannelPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE channel SET agent_id = ?, name = ?, type = ?, description = ?, \
                     config = ?, enabled = ?, update_time = ? WHERE id = ?",
                    rusqlite::params![
                        po.agent_id,
                        po.name,
                        po.r#type,
                        po.description,
                        po.config,
                        po.enabled,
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
                conn.execute("DELETE FROM channel WHERE id = ?", rusqlite::params![id])?;
                Ok(())
            })
            .await
    }
}
