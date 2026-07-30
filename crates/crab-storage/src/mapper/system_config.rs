//! 系统配置 Mapper

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::SystemConfigPo;
use crate::error::{Result, StorageError};

/// 系统配置 Mapper trait
#[async_trait]
pub trait SystemConfigMapper: Send + Sync {
    async fn select_by_key(&self, key: &str) -> Result<Option<SystemConfigPo>>;
    async fn select_all(&self) -> Result<Vec<SystemConfigPo>>;
    async fn insert(&self, po: &SystemConfigPo) -> Result<()>;
    async fn update(&self, po: &SystemConfigPo) -> Result<()>;
    async fn delete_by_key(&self, key: &str) -> Result<()>;
}

/// 系统配置 Mapper 实现
pub struct SystemConfigMapperImpl {
    db: Arc<DbPool>,
}

impl SystemConfigMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl SystemConfigMapper for SystemConfigMapperImpl {
    async fn select_by_key(&self, key: &str) -> Result<Option<SystemConfigPo>> {
        let key = key.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, config_key, config_value, config_desc, create_time, update_time \
                     FROM system_config WHERE config_key = ? LIMIT 1",
                )?;
                let mut rows = stmt.query_map(rusqlite::params![key], |row| {
                    Ok(SystemConfigPo {
                        id: row.get(0)?,
                        config_key: row.get(1)?,
                        config_value: row.get(2)?,
                        config_desc: row.get(3)?,
                        create_time: row.get(4)?,
                        update_time: row.get(5)?,
                    })
                })?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn select_all(&self) -> Result<Vec<SystemConfigPo>> {
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, config_key, config_value, config_desc, create_time, update_time \
                     FROM system_config",
                )?;
                let rows = stmt.query_map([], |row| {
                    Ok(SystemConfigPo {
                        id: row.get(0)?,
                        config_key: row.get(1)?,
                        config_value: row.get(2)?,
                        config_desc: row.get(3)?,
                        create_time: row.get(4)?,
                        update_time: row.get(5)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn insert(&self, po: &SystemConfigPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO system_config (id, config_key, config_value, config_desc, \
                     create_time, update_time) VALUES (?, ?, ?, ?, ?, ?)",
                    rusqlite::params![
                        po.id,
                        po.config_key,
                        po.config_value,
                        po.config_desc,
                        po.create_time,
                        po.update_time,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn update(&self, po: &SystemConfigPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE system_config SET config_key = ?, config_value = ?, config_desc = ?, \
                     update_time = ? WHERE id = ?",
                    rusqlite::params![
                        po.config_key,
                        po.config_value,
                        po.config_desc,
                        po.update_time,
                        po.id,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn delete_by_key(&self, key: &str) -> Result<()> {
        let key = key.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "DELETE FROM system_config WHERE config_key = ?",
                    rusqlite::params![key],
                )?;
                Ok(())
            })
            .await
    }
}
