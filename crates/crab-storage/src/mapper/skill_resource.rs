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
    async fn update(&self, po: &SkillResourcePo) -> Result<()>;
    async fn delete_by_skill_id(&self, skill_id: &str) -> Result<()>;
    async fn delete_by_skill_id_and_name(&self, skill_id: &str, name: &str) -> Result<usize>;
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

    async fn update(&self, po: &SkillResourcePo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE skill_resource SET content = ?, update_time = CURRENT_TIMESTAMP \
                     WHERE id = ?",
                    rusqlite::params![po.content, po.id],
                )?;
                Ok(())
            })
            .await
    }

    async fn delete_by_skill_id_and_name(&self, skill_id: &str, name: &str) -> Result<usize> {
        let skill_id = skill_id.to_string();
        let name = name.to_string();
        self.db
            .query(move |conn| {
                let affected = conn.execute(
                    "DELETE FROM skill_resource WHERE skill_id = ? AND name = ?",
                    rusqlite::params![skill_id, name],
                )?;
                Ok(affected)
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SKILL_RESOURCE_DDL: &str = r#"
        CREATE TABLE IF NOT EXISTS `skill_resource` (
            `id` VARCHAR(60) PRIMARY KEY,
            `skill_id` VARCHAR(60) NOT NULL,
            `name` VARCHAR(300) NOT NULL,
            `type` INTEGER DEFAULT 0,
            `content` TEXT,
            `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
            `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
        );
    "#;

    async fn test_mapper() -> SkillResourceMapperImpl {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            conn.execute_batch(SKILL_RESOURCE_DDL)?;
            Ok(())
        })
        .await
        .unwrap();
        SkillResourceMapperImpl::new(db)
    }

    fn po(id: &str, skill_id: &str, name: &str, content: &str) -> SkillResourcePo {
        SkillResourcePo {
            id: id.to_string(),
            skill_id: skill_id.to_string(),
            name: name.to_string(),
            r#type: 1,
            content: Some(content.to_string()),
            create_time: None,
            update_time: None,
        }
    }

    #[tokio::test]
    async fn test_update_overwrites_content() {
        let mapper = test_mapper().await;
        mapper.insert(&po("r1", "s1", "a.py", "v1")).await.unwrap();
        mapper.update(&po("r1", "s1", "a.py", "v2")).await.unwrap();
        let rows = mapper.select_by_skill_id("s1").await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].content.as_deref(), Some("v2"));
    }

    #[tokio::test]
    async fn test_delete_by_skill_id_and_name() {
        let mapper = test_mapper().await;
        mapper.insert(&po("r1", "s1", "a.py", "v1")).await.unwrap();
        mapper.insert(&po("r2", "s1", "b.py", "v1")).await.unwrap();
        let affected = mapper.delete_by_skill_id_and_name("s1", "a.py").await.unwrap();
        assert_eq!(affected, 1);
        assert_eq!(mapper.delete_by_skill_id_and_name("s1", "a.py").await.unwrap(), 0);
        let rows = mapper.select_by_skill_id("s1").await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "b.py");
    }
}
