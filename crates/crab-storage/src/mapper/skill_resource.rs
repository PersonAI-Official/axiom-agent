//! 技能资源 Mapper

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::SkillResourcePo;
use crate::error::{Result, StorageError};

/// 技能资源 Mapper trait
#[async_trait]
pub trait SkillResourceMapper: Send + Sync {
    async fn select_by_skill_id(&self, skill_id: &str) -> Result<Vec<SkillResourcePo>>;
    async fn select_by_skill_id_and_type(&self, skill_id: &str, type_: i32) -> Result<Vec<SkillResourcePo>>;
    async fn insert(&self, po: &SkillResourcePo) -> Result<()>;
    async fn delete_by_skill_id(&self, skill_id: &str) -> Result<()>;
}

/// 技能资源 Mapper 实现
pub struct SkillResourceMapperImpl {
    db: Arc<DbPool>,
}

impl SkillResourceMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl SkillResourceMapper for SkillResourceMapperImpl {
    async fn select_by_skill_id(&self, skill_id: &str) -> Result<Vec<SkillResourcePo>> {
        let skill_id = skill_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, skill_id, name, type, content, create_time, update_time \
                     FROM skill_resource WHERE skill_id = ? ORDER BY type ASC, name ASC",
                )?;
                let rows = stmt.query_map(rusqlite::params![skill_id], |row| {
                    Ok(SkillResourcePo {
                        id: row.get(0)?,
                        skill_id: row.get(1)?,
                        name: row.get(2)?,
                        r#type: row.get(3)?,
                        content: row.get(4)?,
                        create_time: row.get(5)?,
                        update_time: row.get(6)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_by_skill_id_and_type(&self, skill_id: &str, type_: i32) -> Result<Vec<SkillResourcePo>> {
        let skill_id = skill_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, skill_id, name, type, content, create_time, update_time \
                     FROM skill_resource WHERE skill_id = ? AND type = ? ORDER BY name ASC",
                )?;
                let rows = stmt.query_map(rusqlite::params![skill_id, type_], |row| {
                    Ok(SkillResourcePo {
                        id: row.get(0)?,
                        skill_id: row.get(1)?,
                        name: row.get(2)?,
                        r#type: row.get(3)?,
                        content: row.get(4)?,
                        create_time: row.get(5)?,
                        update_time: row.get(6)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn insert(&self, po: &SkillResourcePo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO skill_resource (id, skill_id, name, type, content, create_time, \
                     update_time) VALUES (?, ?, ?, ?, ?, ?, ?)",
                    rusqlite::params![
                        po.id,
                        po.skill_id,
                        po.name,
                        po.r#type,
                        po.content,
                        po.create_time,
                        po.update_time,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn delete_by_skill_id(&self, skill_id: &str) -> Result<()> {
        let skill_id = skill_id.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "DELETE FROM skill_resource WHERE skill_id = ?",
                    rusqlite::params![skill_id],
                )?;
                Ok(())
            })
            .await
    }
}
