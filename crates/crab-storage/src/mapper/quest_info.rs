//! 任务信息 Mapper

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::QuestInfoPo;
use crate::error::{Result, StorageError};

/// 任务信息 Mapper trait
#[async_trait]
pub trait QuestInfoMapper: Send + Sync {
    async fn select_all(&self) -> Result<Vec<QuestInfoPo>>;
    async fn select_by_workspace_id(&self, workspace_id: &str) -> Result<Vec<QuestInfoPo>>;
    async fn get_by_id(&self, id: &str) -> Result<Option<QuestInfoPo>>;
    async fn insert(&self, po: &QuestInfoPo) -> Result<()>;
    async fn update_name(&self, id: &str, name: &str) -> Result<()>;
    async fn delete(&self, id: &str) -> Result<()>;
}

/// 任务信息 Mapper 实现
pub struct QuestInfoMapperImpl {
    db: Arc<DbPool>,
}

impl QuestInfoMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl QuestInfoMapper for QuestInfoMapperImpl {
    async fn select_all(&self) -> Result<Vec<QuestInfoPo>> {
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, workspace_id, name, create_time \
                     FROM quest_info ORDER BY create_time DESC",
                )?;
                let rows = stmt.query_map([], |row| {
                    Ok(QuestInfoPo {
                        id: row.get(0)?,
                        workspace_id: row.get(1)?,
                        name: row.get(2)?,
                        create_time: row.get(3)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_by_workspace_id(&self, workspace_id: &str) -> Result<Vec<QuestInfoPo>> {
        let workspace_id = workspace_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, workspace_id, name, create_time \
                     FROM quest_info WHERE workspace_id = ? ORDER BY create_time DESC",
                )?;
                let rows = stmt.query_map(rusqlite::params![workspace_id], |row| {
                    Ok(QuestInfoPo {
                        id: row.get(0)?,
                        workspace_id: row.get(1)?,
                        name: row.get(2)?,
                        create_time: row.get(3)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn get_by_id(&self, id: &str) -> Result<Option<QuestInfoPo>> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, workspace_id, name, create_time FROM quest_info WHERE id = ?",
                )?;
                let mut rows = stmt.query_map(rusqlite::params![id], |row| {
                    Ok(QuestInfoPo {
                        id: row.get(0)?,
                        workspace_id: row.get(1)?,
                        name: row.get(2)?,
                        create_time: row.get(3)?,
                    })
                })?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn insert(&self, po: &QuestInfoPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO quest_info (id, workspace_id, name, create_time) \
                     VALUES (?, ?, ?, ?)",
                    rusqlite::params![po.id, po.workspace_id, po.name, po.create_time,],
                )?;
                Ok(())
            })
            .await
    }

    async fn update_name(&self, id: &str, name: &str) -> Result<()> {
        let id = id.to_string();
        let name = name.to_string();
        self.db
            .query(move |conn| {
                let affected = conn.execute(
                    "UPDATE quest_info SET name = ? WHERE id = ?",
                    rusqlite::params![name, id],
                )?;
                if affected == 0 {
                    return Err(StorageError::Other(format!("任务不存在: {}", id)));
                }
                Ok(())
            })
            .await
    }

    async fn delete(&self, id: &str) -> Result<()> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                conn.execute("DELETE FROM quest_info WHERE id = ?", rusqlite::params![id])?;
                Ok(())
            })
            .await
    }
}
