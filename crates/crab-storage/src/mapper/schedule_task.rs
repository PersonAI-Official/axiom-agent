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
    async fn select_page(
        &self,
        keyword: &str,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<ScheduleTaskPo>>;
    async fn count_by_condition(&self, keyword: &str) -> Result<i64>;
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
                    "SELECT id, name, description, cron_expression, task_content, \
                     quest_id, target_type, target_ids, task_type, script_content, match_value, \
                     create_time, update_time \
                     FROM schedule_task ORDER BY create_time DESC",
                )?;
                let rows = stmt.query_map([], |row| {
                    Ok(ScheduleTaskPo {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        description: row.get(2)?,
                        cron_expression: row.get(3)?,
                        task_content: row.get(4)?,
                        quest_id: row.get(5)?,
                        target_type: row.get(6)?,
                        target_ids: row.get(7)?,
                        task_type: row.get(8)?,
                        script_content: row.get(9)?,
                        match_value: row.get(10)?,
                        create_time: row.get(11)?,
                        update_time: row.get(12)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_page(
        &self,
        keyword: &str,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<ScheduleTaskPo>> {
        let keyword = format!("%{}%", keyword);
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, name, description, cron_expression, task_content, \
                     quest_id, target_type, target_ids, task_type, script_content, match_value, \
                     create_time, update_time \
                     FROM schedule_task WHERE name LIKE ? OR description LIKE ? \
                     ORDER BY create_time DESC LIMIT ? OFFSET ?",
                )?;
                let rows = stmt.query_map(
                    rusqlite::params![keyword, keyword, limit, offset],
                    |row| {
                        Ok(ScheduleTaskPo {
                            id: row.get(0)?,
                            name: row.get(1)?,
                            description: row.get(2)?,
                            cron_expression: row.get(3)?,
                            task_content: row.get(4)?,
                            quest_id: row.get(5)?,
                            target_type: row.get(6)?,
                            target_ids: row.get(7)?,
                            task_type: row.get(8)?,
                            script_content: row.get(9)?,
                            match_value: row.get(10)?,
                            create_time: row.get(11)?,
                            update_time: row.get(12)?,
                        })
                    },
                )?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn count_by_condition(&self, keyword: &str) -> Result<i64> {
        let keyword = format!("%{}%", keyword);
        self.db
            .query(move |conn| {
                let count: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM schedule_task WHERE name LIKE ? OR description LIKE ?",
                    rusqlite::params![keyword, keyword],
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
                    "SELECT id, name, description, cron_expression, task_content, \
                     quest_id, target_type, target_ids, task_type, script_content, match_value, \
                     create_time, update_time \
                     FROM schedule_task WHERE id = ?",
                )?;
                let mut rows = stmt.query_map(rusqlite::params![id], |row| {
                    Ok(ScheduleTaskPo {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        description: row.get(2)?,
                        cron_expression: row.get(3)?,
                        task_content: row.get(4)?,
                        quest_id: row.get(5)?,
                        target_type: row.get(6)?,
                        target_ids: row.get(7)?,
                        task_type: row.get(8)?,
                        script_content: row.get(9)?,
                        match_value: row.get(10)?,
                        create_time: row.get(11)?,
                        update_time: row.get(12)?,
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
                    "INSERT INTO schedule_task (id, name, description, cron_expression, \
                     task_content, quest_id, target_type, target_ids, task_type, \
                     script_content, match_value, create_time, update_time) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                    rusqlite::params![
                        po.id,
                        po.name,
                        po.description,
                        po.cron_expression,
                        po.task_content,
                        po.quest_id,
                        po.target_type,
                        po.target_ids,
                        po.task_type,
                        po.script_content,
                        po.match_value,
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
                    "UPDATE schedule_task SET name = ?, description = ?, \
                     cron_expression = ?, task_content = ?, quest_id = ?, \
                     target_type = ?, target_ids = ?, task_type = ?, \
                     script_content = ?, match_value = ?, \
                     update_time = ? WHERE id = ?",
                    rusqlite::params![
                        po.name,
                        po.description,
                        po.cron_expression,
                        po.task_content,
                        po.quest_id,
                        po.target_type,
                        po.target_ids,
                        po.task_type,
                        po.script_content,
                        po.match_value,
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
