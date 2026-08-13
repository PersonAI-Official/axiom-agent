//! 多通道 Mapper

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::ChannelPo;
use crate::error::{Result, StorageError};

/// 多通道 Mapper trait
#[async_trait]
pub trait ChannelMapper: Send + Sync {
    async fn select_all(&self) -> Result<Vec<ChannelPo>>;
    async fn select_by_type(&self, type_: &str) -> Result<Option<ChannelPo>>;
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
    async fn select_all(&self) -> Result<Vec<ChannelPo>> {
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, name, type, description, config, enabled, create_time, \
                     update_time FROM channel ORDER BY create_time DESC",
                )?;
                let rows = stmt.query_map(rusqlite::params![], |row| {
                    Ok(ChannelPo {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        r#type: row.get(2)?,
                        description: row.get(3)?,
                        config: row.get(4)?,
                        enabled: row.get(5)?,
                        create_time: row.get(6)?,
                        update_time: row.get(7)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_by_type(&self, type_: &str) -> Result<Option<ChannelPo>> {
        let type_ = type_.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, name, type, description, config, enabled, create_time, \
                     update_time FROM channel WHERE type = ? LIMIT 1",
                )?;
                let mut rows = stmt.query_map(rusqlite::params![type_], |row| {
                    Ok(ChannelPo {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        r#type: row.get(2)?,
                        description: row.get(3)?,
                        config: row.get(4)?,
                        enabled: row.get(5)?,
                        create_time: row.get(6)?,
                        update_time: row.get(7)?,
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
                    "INSERT INTO channel (id, name, type, description, config, enabled, \
                     create_time, update_time) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
                    rusqlite::params![
                        po.id,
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
                    "UPDATE channel SET name = ?, type = ?, description = ?, \
                     config = ?, enabled = ?, update_time = ? WHERE id = ?",
                    rusqlite::params![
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
