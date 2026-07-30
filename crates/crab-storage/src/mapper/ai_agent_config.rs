//! 智能体配置 Mapper

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::AiAgentConfigPo;
use crate::error::{Result, StorageError};

/// 智能体配置 Mapper trait
#[async_trait]
pub trait AiAgentConfigMapper: Send + Sync {
    async fn select_by_agent_id(&self, agent_id: &str) -> Result<Vec<AiAgentConfigPo>>;
    async fn get_by_key(&self, agent_id: &str, key: &str) -> Result<Option<AiAgentConfigPo>>;
    async fn insert(&self, po: &AiAgentConfigPo) -> Result<()>;
    async fn update(&self, po: &AiAgentConfigPo) -> Result<()>;
}

/// 智能体配置 Mapper 实现
pub struct AiAgentConfigMapperImpl {
    db: Arc<DbPool>,
}

impl AiAgentConfigMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl AiAgentConfigMapper for AiAgentConfigMapperImpl {
    async fn select_by_agent_id(&self, agent_id: &str) -> Result<Vec<AiAgentConfigPo>> {
        let agent_id = agent_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, agent_id, config_key, config_value, config_desc, create_time, \
                     update_time FROM ai_agent_config WHERE agent_id = ? ORDER BY config_key ASC",
                )?;
                let rows = stmt.query_map(rusqlite::params![agent_id], |row| {
                    Ok(AiAgentConfigPo {
                        id: row.get(0)?,
                        agent_id: row.get(1)?,
                        config_key: row.get(2)?,
                        config_value: row.get(3)?,
                        config_desc: row.get(4)?,
                        create_time: row.get(5)?,
                        update_time: row.get(6)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn get_by_key(&self, agent_id: &str, key: &str) -> Result<Option<AiAgentConfigPo>> {
        let agent_id = agent_id.to_string();
        let key = key.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, agent_id, config_key, config_value, config_desc, create_time, \
                     update_time FROM ai_agent_config WHERE agent_id = ? AND config_key = ? LIMIT 1",
                )?;
                let mut rows = stmt.query_map(rusqlite::params![agent_id, key], |row| {
                    Ok(AiAgentConfigPo {
                        id: row.get(0)?,
                        agent_id: row.get(1)?,
                        config_key: row.get(2)?,
                        config_value: row.get(3)?,
                        config_desc: row.get(4)?,
                        create_time: row.get(5)?,
                        update_time: row.get(6)?,
                    })
                })?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn insert(&self, po: &AiAgentConfigPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO ai_agent_config (id, agent_id, config_key, config_value, \
                     config_desc, create_time, update_time) VALUES (?, ?, ?, ?, ?, ?, ?)",
                    rusqlite::params![
                        po.id,
                        po.agent_id,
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

    async fn update(&self, po: &AiAgentConfigPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE ai_agent_config SET agent_id = ?, config_key = ?, config_value = ?, \
                     config_desc = ?, update_time = ? WHERE id = ?",
                    rusqlite::params![
                        po.agent_id,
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
}
