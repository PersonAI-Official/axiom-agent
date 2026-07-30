//! 定时任务 Mapper

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::ScheduleTaskPo;
use crate::error::{Result, StorageError};

/// 定时任务 Mapper trait
#[async_trait]
pub trait ScheduleTaskMapper: Send + Sync {
    async fn select_all(&self) -> Result<Vec<ScheduleTaskPo>>;
    async fn select_by_agent_id(&self, agent_id: &str) -> Result<Vec<ScheduleTaskPo>>;
    async fn select_page(
        &self,
        agent_id: &str,
        keyword: &str,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<ScheduleTaskPo>>;
    async fn count_by_condition(&self, agent_id: &str, keyword: &str) -> Result<i64>;
    async fn get_by_id(&self, id: &str) -> Result<Option<ScheduleTaskPo>>;
    async fn insert(&self, po: &ScheduleTaskPo) -> Result<()>;
    async fn update(&self, po: &ScheduleTaskPo) -> Result<()>;
    async fn delete(&self, id: &str) -> Result<()>;
}

/// 定时任务 Mapper 实现
pub struct ScheduleTaskMapperImpl {
    db: Arc<DbPool>,
}

impl ScheduleTaskMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl ScheduleTaskMapper for ScheduleTaskMapperImpl {
    async fn select_all(&self) -> Result<Vec<ScheduleTaskPo>> {
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, agent_id, name, description, cron_expression, task_content, \
                     workspace_id, quest_id, create_time, update_time \
                     FROM schedule_task ORDER BY create_time DESC",
                )?;
                let rows = stmt.query_map([], |row| {
                    Ok(ScheduleTaskPo {
                        id: row.get(0)?,
                        agent_id: row.get(1)?,
                        name: row.get(2)?,
                        description: row.get(3)?,
                        cron_expression: row.get(4)?,
                        task_content: row.get(5)?,
                        workspace_id: row.get(6)?,
                        quest_id: row.get(7)?,
                        create_time: row.get(8)?,
                        update_time: row.get(9)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_by_agent_id(&self, agent_id: &str) -> Result<Vec<ScheduleTaskPo>> {
        let agent_id = agent_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, agent_id, name, description, cron_expression, task_content, \
                     workspace_id, quest_id, create_time, update_time \
                     FROM schedule_task WHERE agent_id = ? ORDER BY create_time DESC",
                )?;
                let rows = stmt.query_map(rusqlite::params![agent_id], |row| {
                    Ok(ScheduleTaskPo {
                        id: row.get(0)?,
                        agent_id: row.get(1)?,
                        name: row.get(2)?,
                        description: row.get(3)?,
                        cron_expression: row.get(4)?,
                        task_content: row.get(5)?,
                        workspace_id: row.get(6)?,
                        quest_id: row.get(7)?,
                        create_time: row.get(8)?,
                        update_time: row.get(9)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_page(
        &self,
        agent_id: &str,
        keyword: &str,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<ScheduleTaskPo>> {
        let agent_id = agent_id.to_string();
        let keyword = format!("%{}%", keyword);
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, agent_id, name, description, cron_expression, task_content, \
                     workspace_id, quest_id, create_time, update_time \
                     FROM schedule_task WHERE agent_id = ? \
                     AND (name LIKE ? OR description LIKE ?) \
                     ORDER BY create_time DESC LIMIT ? OFFSET ?",
                )?;
                let rows = stmt.query_map(
                    rusqlite::params![agent_id, keyword, keyword, limit, offset],
                    |row| {
                        Ok(ScheduleTaskPo {
                            id: row.get(0)?,
                            agent_id: row.get(1)?,
                            name: row.get(2)?,
                            description: row.get(3)?,
                            cron_expression: row.get(4)?,
                            task_content: row.get(5)?,
                            workspace_id: row.get(6)?,
                            quest_id: row.get(7)?,
                            create_time: row.get(8)?,
                            update_time: row.get(9)?,
                        })
                    },
                )?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn count_by_condition(&self, agent_id: &str, keyword: &str) -> Result<i64> {
        let agent_id = agent_id.to_string();
        let keyword = format!("%{}%", keyword);
        self.db
            .query(move |conn| {
                let count: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM schedule_task WHERE agent_id = ? \
                     AND (name LIKE ? OR description LIKE ?)",
                    rusqlite::params![agent_id, keyword, keyword],
                    |row| row.get(0),
                )?;
                Ok(count)
            })
            .await
    }

    async fn get_by_id(&self, id: &str) -> Result<Option<ScheduleTaskPo>> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, agent_id, name, description, cron_expression, task_content, \
                     workspace_id, quest_id, create_time, update_time \
                     FROM schedule_task WHERE id = ?",
                )?;
                let mut rows = stmt.query_map(rusqlite::params![id], |row| {
                    Ok(ScheduleTaskPo {
                        id: row.get(0)?,
                        agent_id: row.get(1)?,
                        name: row.get(2)?,
                        description: row.get(3)?,
                        cron_expression: row.get(4)?,
                        task_content: row.get(5)?,
                        workspace_id: row.get(6)?,
                        quest_id: row.get(7)?,
                        create_time: row.get(8)?,
                        update_time: row.get(9)?,
                    })
                })?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn insert(&self, po: &ScheduleTaskPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO schedule_task (id, agent_id, name, description, cron_expression, \
                     task_content, workspace_id, quest_id, create_time, update_time) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                    rusqlite::params![
                        po.id,
                        po.agent_id,
                        po.name,
                        po.description,
                        po.cron_expression,
                        po.task_content,
                        po.workspace_id,
                        po.quest_id,
                        po.create_time,
                        po.update_time,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn update(&self, po: &ScheduleTaskPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE schedule_task SET agent_id = ?, name = ?, description = ?, \
                     cron_expression = ?, task_content = ?, workspace_id = ?, quest_id = ?, \
                     update_time = ? WHERE id = ?",
                    rusqlite::params![
                        po.agent_id,
                        po.name,
                        po.description,
                        po.cron_expression,
                        po.task_content,
                        po.workspace_id,
                        po.quest_id,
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
                conn.execute("DELETE FROM schedule_task WHERE id = ?", rusqlite::params![id])?;
                Ok(())
            })
            .await
    }
}
