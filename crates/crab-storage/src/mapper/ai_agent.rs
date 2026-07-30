//! 智能体基础信息 Mapper

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::AiAgentPo;
use crate::error::{Result, StorageError};

/// 智能体基础信息 Mapper trait
#[async_trait]
pub trait AiAgentMapper: Send + Sync {
    async fn get_by_id(&self, id: &str) -> Result<Option<AiAgentPo>>;
    async fn select_all(&self) -> Result<Vec<AiAgentPo>>;
    async fn select_by_keyword(&self, keyword: &str) -> Result<Vec<AiAgentPo>>;
    async fn count_all(&self) -> Result<i64>;
    async fn select_by_ids(&self, ids: &[String]) -> Result<Vec<AiAgentPo>>;
    async fn insert(&self, po: &AiAgentPo) -> Result<()>;
    async fn update(&self, po: &AiAgentPo) -> Result<()>;
    async fn delete_cascade(&self, agent_id: &str) -> Result<()>;
}

/// 智能体基础信息 Mapper 实现
pub struct AiAgentMapperImpl {
    db: Arc<DbPool>,
}

impl AiAgentMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl AiAgentMapper for AiAgentMapperImpl {
    async fn get_by_id(&self, id: &str) -> Result<Option<AiAgentPo>> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, name, role_name, description, create_time, update_time \
                     FROM ai_agent WHERE id = ?",
                )?;
                let mut rows = stmt.query_map(rusqlite::params![id], |row| {
                    Ok(AiAgentPo {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        role_name: row.get(2)?,
                        description: row.get(3)?,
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

    async fn select_all(&self) -> Result<Vec<AiAgentPo>> {
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, name, role_name, description, create_time, update_time \
                     FROM ai_agent ORDER BY update_time DESC",
                )?;
                let rows = stmt.query_map([], |row| {
                    Ok(AiAgentPo {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        role_name: row.get(2)?,
                        description: row.get(3)?,
                        create_time: row.get(4)?,
                        update_time: row.get(5)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_by_keyword(&self, keyword: &str) -> Result<Vec<AiAgentPo>> {
        let kw = format!("%{}%", keyword);
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, name, role_name, description, create_time, update_time \
                     FROM ai_agent \
                     WHERE name LIKE ?1 OR role_name LIKE ?1 OR description LIKE ?1 \
                     ORDER BY update_time DESC",
                )?;
                let rows = stmt.query_map(rusqlite::params![kw], |row| {
                    Ok(AiAgentPo {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        role_name: row.get(2)?,
                        description: row.get(3)?,
                        create_time: row.get(4)?,
                        update_time: row.get(5)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn count_all(&self) -> Result<i64> {
        self.db
            .query(move |conn| {
                let count: i64 = conn.query_row("SELECT COUNT(*) FROM ai_agent", [], |row| row.get(0))?;
                Ok(count)
            })
            .await
    }

    async fn select_by_ids(&self, ids: &[String]) -> Result<Vec<AiAgentPo>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let ids = ids.to_vec();
        self.db
            .query(move |conn| {
                let placeholders = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
                let sql = format!(
                    "SELECT id, name, role_name, description, create_time, update_time \
                     FROM ai_agent WHERE id IN ({})",
                    placeholders
                );
                let mut stmt = conn.prepare(&sql)?;
                let params: Vec<&dyn rusqlite::ToSql> = ids.iter().map(|id| id as &dyn rusqlite::ToSql).collect();
                let rows = stmt.query_map(params.as_slice(), |row| {
                    Ok(AiAgentPo {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        role_name: row.get(2)?,
                        description: row.get(3)?,
                        create_time: row.get(4)?,
                        update_time: row.get(5)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn insert(&self, po: &AiAgentPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO ai_agent (id, name, role_name, description, create_time, \
                     update_time) VALUES (?, ?, ?, ?, ?, ?)",
                    rusqlite::params![
                        po.id,
                        po.name,
                        po.role_name,
                        po.description,
                        po.create_time,
                        po.update_time,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn update(&self, po: &AiAgentPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE ai_agent SET name = ?, role_name = ?, description = ?, update_time = ? \
                     WHERE id = ?",
                    rusqlite::params![
                        po.name,
                        po.role_name,
                        po.description,
                        po.update_time,
                        po.id,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn delete_cascade(&self, agent_id: &str) -> Result<()> {
        let agent_id = agent_id.to_string();
        self.db
            .query(move |conn| {
                // 级联删除智能体相关数据
                conn.execute(
                    "DELETE FROM ai_agent_config WHERE agent_id = ?",
                    rusqlite::params![agent_id],
                )?;
                conn.execute(
                    "DELETE FROM sub_agent WHERE agent_id = ?",
                    rusqlite::params![agent_id],
                )?;
                conn.execute(
                    "DELETE FROM raw_memory WHERE agent_id = ?",
                    rusqlite::params![agent_id],
                )?;
                conn.execute(
                    "DELETE FROM short_term_memory WHERE agent_id = ?",
                    rusqlite::params![agent_id],
                )?;
                conn.execute(
                    "DELETE FROM kg_entities WHERE agent_id = ?",
                    rusqlite::params![agent_id],
                )?;
                conn.execute(
                    "DELETE FROM kg_relations WHERE agent_id = ?",
                    rusqlite::params![agent_id],
                )?;
                conn.execute(
                    "DELETE FROM skill WHERE agent_id = ?",
                    rusqlite::params![agent_id],
                )?;
                conn.execute(
                    "DELETE FROM todo_item WHERE agent_id = ?",
                    rusqlite::params![agent_id],
                )?;
                conn.execute(
                    "DELETE FROM schedule_task WHERE agent_id = ?",
                    rusqlite::params![agent_id],
                )?;
                conn.execute(
                    "DELETE FROM channel WHERE agent_id = ?",
                    rusqlite::params![agent_id],
                )?;
                conn.execute(
                    "DELETE FROM event_record WHERE agent_id = ?",
                    rusqlite::params![agent_id],
                )?;
                conn.execute(
                    "DELETE FROM mutil_work_secret_key WHERE agent_id = ?",
                    rusqlite::params![agent_id],
                )?;
                conn.execute(
                    "DELETE FROM workspace_info WHERE agent_id = ?",
                    rusqlite::params![agent_id],
                )?;
                conn.execute(
                    "DELETE FROM ai_agent WHERE id = ?",
                    rusqlite::params![agent_id],
                )?;
                Ok(())
            })
            .await
    }
}
