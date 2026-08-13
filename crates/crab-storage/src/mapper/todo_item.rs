//! 待办事项 Mapper

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::TodoItemPo;
use crate::error::{Result, StorageError};

/// 待办事项 Mapper trait
#[async_trait]
pub trait TodoItemMapper: Send + Sync {
    async fn select_all(&self) -> Result<Vec<TodoItemPo>>;
    async fn select_page(
        &self,
        keyword: &str,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<TodoItemPo>>;
    async fn count_by_condition(&self, keyword: &str) -> Result<i64>;
    async fn get_by_id(&self, id: &str) -> Result<Option<TodoItemPo>>;
    async fn insert(&self, po: &TodoItemPo) -> Result<()>;
    async fn update(&self, po: &TodoItemPo) -> Result<()>;
    async fn update_status(&self, id: &str, status: &str) -> Result<()>;
    async fn delete(&self, id: &str) -> Result<()>;
}

/// 待办事项 Mapper 实现
pub struct TodoItemMapperImpl {
    db: Arc<DbPool>,
}

impl TodoItemMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl TodoItemMapper for TodoItemMapperImpl {
    async fn select_all(&self) -> Result<Vec<TodoItemPo>> {
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, title, description, status, sort_order, quest_id, \
                     create_time, update_time \
                     FROM todo_item ORDER BY sort_order ASC, create_time DESC",
                )?;
                let rows = stmt.query_map(rusqlite::params![], |row| {
                    Ok(TodoItemPo {
                        id: row.get(0)?,
                        title: row.get(1)?,
                        description: row.get(2)?,
                        status: row.get(3)?,
                        sort_order: row.get(4)?,
                        quest_id: row.get(5)?,
                        create_time: row.get(6)?,
                        update_time: row.get(7)?,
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
    ) -> Result<Vec<TodoItemPo>> {
        let keyword = format!("%{}%", keyword);
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, title, description, status, sort_order, quest_id, \
                     create_time, update_time \
                     FROM todo_item WHERE (title LIKE ? OR description LIKE ?) \
                     ORDER BY sort_order ASC, create_time DESC LIMIT ? OFFSET ?",
                )?;
                let rows = stmt.query_map(
                    rusqlite::params![keyword, keyword, limit, offset],
                    |row| {
                        Ok(TodoItemPo {
                            id: row.get(0)?,
                            title: row.get(1)?,
                            description: row.get(2)?,
                            status: row.get(3)?,
                            sort_order: row.get(4)?,
                            quest_id: row.get(5)?,
                            create_time: row.get(6)?,
                            update_time: row.get(7)?,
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
                    "SELECT COUNT(*) FROM todo_item \
                     WHERE (title LIKE ? OR description LIKE ?)",
                    rusqlite::params![keyword, keyword],
                    |row| row.get(0),
                )?;
                Ok(count)
            })
            .await
    }

    async fn get_by_id(&self, id: &str) -> Result<Option<TodoItemPo>> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, title, description, status, sort_order, quest_id, \
                     create_time, update_time \
                     FROM todo_item WHERE id = ?",
                )?;
                let mut rows = stmt.query_map(rusqlite::params![id], |row| {
                    Ok(TodoItemPo {
                        id: row.get(0)?,
                        title: row.get(1)?,
                        description: row.get(2)?,
                        status: row.get(3)?,
                        sort_order: row.get(4)?,
                        quest_id: row.get(5)?,
                        create_time: row.get(6)?,
                        update_time: row.get(7)?,
                    })
                })?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn insert(&self, po: &TodoItemPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO todo_item (id, title, description, status, sort_order, \
                     quest_id, create_time, update_time) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
                    rusqlite::params![
                        po.id,
                        po.title,
                        po.description,
                        po.status,
                        po.sort_order,
                        po.quest_id,
                        po.create_time,
                        po.update_time,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn update(&self, po: &TodoItemPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE todo_item SET title = ?, description = ?, \
                     status = ?, sort_order = ?, quest_id = ?, update_time = ? WHERE id = ?",
                    rusqlite::params![
                        po.title,
                        po.description,
                        po.status,
                        po.sort_order,
                        po.quest_id,
                        po.update_time,
                        po.id,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn update_status(&self, id: &str, status: &str) -> Result<()> {
        let id = id.to_string();
        let status = status.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE todo_item SET status = ?, update_time = CURRENT_TIMESTAMP WHERE id = ?",
                    rusqlite::params![status, id],
                )?;
                Ok(())
            })
            .await
    }

    async fn delete(&self, id: &str) -> Result<()> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                conn.execute("DELETE FROM todo_item WHERE id = ?", rusqlite::params![id])?;
                Ok(())
            })
            .await
    }
}
