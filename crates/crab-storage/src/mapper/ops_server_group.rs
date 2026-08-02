//! 服务器分组 Mapper（Sprint 2）

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::OpsServerGroupPo;
use crate::error::{Result, StorageError};

/// 服务器分组 Mapper trait
#[async_trait]
pub trait OpsServerGroupMapper: Send + Sync {
    async fn select_all(&self) -> Result<Vec<OpsServerGroupPo>>;
    async fn get_by_id(&self, id: &str) -> Result<Option<OpsServerGroupPo>>;
    async fn select_children(&self, parent_id: &str) -> Result<Vec<OpsServerGroupPo>>;
    async fn insert(&self, po: &OpsServerGroupPo) -> Result<()>;
    async fn update(&self, po: &OpsServerGroupPo) -> Result<()>;
    async fn delete(&self, id: &str) -> Result<()>;
    /// 统计子分组数量（判断是否可删除）
    async fn count_children(&self, parent_id: &str) -> Result<i64>;
}

/// 服务器分组 Mapper 实现
pub struct OpsServerGroupMapperImpl {
    db: Arc<DbPool>,
}

impl OpsServerGroupMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

const SELECT_COLUMNS: &str = "id, name, parent_id, env, sort, create_time, update_time";

fn map_row(row: &rusqlite::Row) -> rusqlite::Result<OpsServerGroupPo> {
    Ok(OpsServerGroupPo {
        id: row.get(0)?,
        name: row.get(1)?,
        parent_id: row.get::<_, Option<String>>(2)?.unwrap_or_default(),
        env: row.get::<_, Option<String>>(3)?.unwrap_or_else(|| "unknown".to_string()),
        sort: row.get(4)?,
        create_time: row.get(5)?,
        update_time: row.get(6)?,
    })
}

#[async_trait]
impl OpsServerGroupMapper for OpsServerGroupMapperImpl {
    async fn select_all(&self) -> Result<Vec<OpsServerGroupPo>> {
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_server_group ORDER BY sort ASC, create_time ASC"
                ))?;
                let rows = stmt.query_map([], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn get_by_id(&self, id: &str) -> Result<Option<OpsServerGroupPo>> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_server_group WHERE id = ?"
                ))?;
                let mut rows = stmt.query_map(rusqlite::params![id], map_row)?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn select_children(&self, parent_id: &str) -> Result<Vec<OpsServerGroupPo>> {
        let parent_id = parent_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_server_group WHERE parent_id = ? \
                     ORDER BY sort ASC, create_time ASC"
                ))?;
                let rows = stmt.query_map(rusqlite::params![parent_id], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn insert(&self, po: &OpsServerGroupPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO ops_server_group (id, name, parent_id, env, sort, create_time, update_time) \
                     VALUES (?, ?, ?, ?, ?, \
                     COALESCE(?, CURRENT_TIMESTAMP), COALESCE(?, CURRENT_TIMESTAMP))",
                    rusqlite::params![
                        po.id,
                        po.name,
                        po.parent_id,
                        po.env,
                        po.sort,
                        po.create_time,
                        po.update_time,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn update(&self, po: &OpsServerGroupPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE ops_server_group SET name = ?, parent_id = ?, env = ?, sort = ?, \
                     update_time = CURRENT_TIMESTAMP WHERE id = ?",
                    rusqlite::params![po.name, po.parent_id, po.env, po.sort, po.id],
                )?;
                Ok(())
            })
            .await
    }

    async fn delete(&self, id: &str) -> Result<()> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "DELETE FROM ops_server_group WHERE id = ?",
                    rusqlite::params![id],
                )?;
                Ok(())
            })
            .await
    }

    async fn count_children(&self, parent_id: &str) -> Result<i64> {
        let parent_id = parent_id.to_string();
        self.db
            .query(move |conn| {
                let count: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM ops_server_group WHERE parent_id = ?",
                    rusqlite::params![parent_id],
                    |row| row.get(0),
                )?;
                Ok(count)
            })
            .await
    }
}
