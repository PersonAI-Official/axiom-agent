//! 工作空间信息 Mapper

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::WorkspaceInfoPo;
use crate::error::{Result, StorageError};

/// 工作空间信息 Mapper trait
#[async_trait]
pub trait WorkspaceInfoMapper: Send + Sync {
    async fn select_all(&self) -> Result<Vec<WorkspaceInfoPo>>;
    async fn select_by_agent_id(&self, agent_id: &str) -> Result<Vec<WorkspaceInfoPo>>;
    async fn get_by_id(&self, id: &str) -> Result<Option<WorkspaceInfoPo>>;
    async fn insert(&self, po: &WorkspaceInfoPo) -> Result<()>;
    async fn update(&self, id: &str, name: Option<&str>, absolute_path: Option<&str>) -> Result<()>;
    async fn delete(&self, id: &str) -> Result<()>;
}

/// 工作空间信息 Mapper 实现
pub struct WorkspaceInfoMapperImpl {
    db: Arc<DbPool>,
}

impl WorkspaceInfoMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl WorkspaceInfoMapper for WorkspaceInfoMapperImpl {
    async fn select_all(&self) -> Result<Vec<WorkspaceInfoPo>> {
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, agent_id, name, absolute_path, create_time \
                     FROM workspace_info ORDER BY create_time DESC",
                )?;
                let rows = stmt.query_map([], |row| {
                    Ok(WorkspaceInfoPo {
                        id: row.get(0)?,
                        agent_id: row.get(1)?,
                        name: row.get(2)?,
                        absolute_path: row.get(3)?,
                        create_time: row.get(4)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_by_agent_id(&self, agent_id: &str) -> Result<Vec<WorkspaceInfoPo>> {
        let agent_id = agent_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, agent_id, name, absolute_path, create_time \
                     FROM workspace_info WHERE agent_id = ? ORDER BY create_time DESC",
                )?;
                let rows = stmt.query_map(rusqlite::params![agent_id], |row| {
                    Ok(WorkspaceInfoPo {
                        id: row.get(0)?,
                        agent_id: row.get(1)?,
                        name: row.get(2)?,
                        absolute_path: row.get(3)?,
                        create_time: row.get(4)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn get_by_id(&self, id: &str) -> Result<Option<WorkspaceInfoPo>> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, agent_id, name, absolute_path, create_time \
                     FROM workspace_info WHERE id = ?",
                )?;
                let mut rows = stmt.query_map(rusqlite::params![id], |row| {
                    Ok(WorkspaceInfoPo {
                        id: row.get(0)?,
                        agent_id: row.get(1)?,
                        name: row.get(2)?,
                        absolute_path: row.get(3)?,
                        create_time: row.get(4)?,
                    })
                })?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn insert(&self, po: &WorkspaceInfoPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO workspace_info (id, agent_id, name, absolute_path, create_time) \
                     VALUES (?, ?, ?, ?, ?)",
                    rusqlite::params![
                        po.id,
                        po.agent_id,
                        po.name,
                        po.absolute_path,
                        po.create_time,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn update(&self, id: &str, name: Option<&str>, absolute_path: Option<&str>) -> Result<()> {
        let id = id.to_string();
        let name = name.map(|s| s.to_string());
        let absolute_path = absolute_path.map(|s| s.to_string());
        self.db
            .query(move |conn| {
                let mut sets = Vec::new();
                let mut params: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();
                if let Some(ref n) = name {
                    sets.push("name = ?");
                    params.push(Box::new(n.clone()));
                }
                if let Some(ref p) = absolute_path {
                    sets.push("absolute_path = ?");
                    params.push(Box::new(p.clone()));
                }
                if sets.is_empty() {
                    return Ok(());
                }
                let sql = format!("UPDATE workspace_info SET {} WHERE id = ?", sets.join(", "));
                params.push(Box::new(id.clone()));
                let param_refs: Vec<&dyn rusqlite::types::ToSql> = params.iter().map(|p| p.as_ref()).collect();
                let affected = conn.execute(&sql, param_refs.as_slice())?;
                if affected == 0 {
                    return Err(StorageError::Other(format!("工作空间不存在: {}", id)));
                }
                Ok(())
            })
            .await
    }

    async fn delete(&self, id: &str) -> Result<()> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "DELETE FROM workspace_info WHERE id = ?",
                    rusqlite::params![id],
                )?;
                Ok(())
            })
            .await
    }
}
