//! 运维会话绑定 Mapper

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::OpsChatSessionPo;
use crate::error::{Result, StorageError};

/// 运维会话绑定 Mapper trait
#[async_trait]
pub trait OpsChatSessionMapper: Send + Sync {
    async fn select_all(&self) -> Result<Vec<OpsChatSessionPo>>;
    async fn get_by_id(&self, id: &str) -> Result<Option<OpsChatSessionPo>>;
    async fn insert(&self, po: &OpsChatSessionPo) -> Result<()>;
    async fn update(&self, po: &OpsChatSessionPo) -> Result<()>;
    async fn set_archived(&self, id: &str, archived: bool) -> Result<()>;
    /// 仅刷新 update_time（会话有新活动时调用，供列表按最近活动排序/显示）
    async fn touch_update_time(&self, id: &str) -> Result<()>;
    /// 按关键词搜索会话（标题模糊匹配）
    async fn search(&self, keyword: &str) -> Result<Vec<OpsChatSessionPo>>;
    async fn delete(&self, id: &str) -> Result<()>;
}

/// 运维会话绑定 Mapper 实现
pub struct OpsChatSessionMapperImpl {
    db: Arc<DbPool>,
}

impl OpsChatSessionMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl OpsChatSessionMapper for OpsChatSessionMapperImpl {
    async fn select_all(&self) -> Result<Vec<OpsChatSessionPo>> {
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, title, server_ids, datasource_ids, archived, create_time, update_time \
                     FROM ops_chat_session ORDER BY create_time DESC",
                )?;
                let rows = stmt.query_map([], |row| {
                    Ok(OpsChatSessionPo {
                        id: row.get(0)?,
                        title: row.get(1)?,
                        server_ids: row.get(2)?,
                        datasource_ids: row.get(3)?,
                        archived: row.get(4)?,
                        create_time: row.get(5)?,
                        update_time: row.get(6)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn get_by_id(&self, id: &str) -> Result<Option<OpsChatSessionPo>> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, title, server_ids, datasource_ids, archived, create_time, update_time \
                     FROM ops_chat_session WHERE id = ?",
                )?;
                let mut rows = stmt.query_map(rusqlite::params![id], |row| {
                    Ok(OpsChatSessionPo {
                        id: row.get(0)?,
                        title: row.get(1)?,
                        server_ids: row.get(2)?,
                        datasource_ids: row.get(3)?,
                        archived: row.get(4)?,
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

    async fn insert(&self, po: &OpsChatSessionPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO ops_chat_session (id, title, server_ids, datasource_ids, archived, create_time, update_time) \
                     VALUES (?, ?, ?, ?, ?, \
                     COALESCE(?, CURRENT_TIMESTAMP), COALESCE(?, CURRENT_TIMESTAMP))",
                    rusqlite::params![
                        po.id,
                        po.title,
                        po.server_ids,
                        po.datasource_ids,
                        po.archived,
                        po.create_time,
                        po.update_time,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn update(&self, po: &OpsChatSessionPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE ops_chat_session SET title = ?, server_ids = ?, datasource_ids = ?, archived = ?, \
                     update_time = CURRENT_TIMESTAMP WHERE id = ?",
                    rusqlite::params![po.title, po.server_ids, po.datasource_ids, po.archived, po.id],
                )?;
                Ok(())
            })
            .await
    }

    async fn set_archived(&self, id: &str, archived: bool) -> Result<()> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE ops_chat_session SET archived = ?, update_time = CURRENT_TIMESTAMP WHERE id = ?",
                    rusqlite::params![archived, id],
                )?;
                Ok(())
            })
            .await
    }

    async fn touch_update_time(&self, id: &str) -> Result<()> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE ops_chat_session SET update_time = CURRENT_TIMESTAMP WHERE id = ?",
                    rusqlite::params![id],
                )?;
                Ok(())
            })
            .await
    }

    async fn search(&self, keyword: &str) -> Result<Vec<OpsChatSessionPo>> {
        let pattern = format!("%{}%", keyword);
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, title, server_ids, datasource_ids, archived, create_time, update_time \
                     FROM ops_chat_session WHERE title LIKE ? \
                     ORDER BY update_time DESC",
                )?;
                let rows = stmt.query_map(rusqlite::params![pattern], |row| {
                    Ok(OpsChatSessionPo {
                        id: row.get(0)?,
                        title: row.get(1)?,
                        server_ids: row.get(2)?,
                        datasource_ids: row.get(3)?,
                        archived: row.get(4)?,
                        create_time: row.get(5)?,
                        update_time: row.get(6)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn delete(&self, id: &str) -> Result<()> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "DELETE FROM ops_chat_session WHERE id = ?",
                    rusqlite::params![id],
                )?;
                Ok(())
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPS_CHAT_SESSION_TABLE_DDL: &str = r#"
        CREATE TABLE IF NOT EXISTS `ops_chat_session` (
            `id` VARCHAR(60) PRIMARY KEY,
            `title` VARCHAR(300) NOT NULL DEFAULT '新会话',
            `server_ids` VARCHAR(2000) NOT NULL DEFAULT '',
            `datasource_ids` VARCHAR(2000) NOT NULL DEFAULT '',
            `archived` INTEGER NOT NULL DEFAULT 0,
            `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
            `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
        );
    "#;

    fn session_po(id: &str, title: &str, server_ids: &str) -> OpsChatSessionPo {
        OpsChatSessionPo {
            id: id.to_string(),
            title: title.to_string(),
            server_ids: server_ids.to_string(),
            datasource_ids: String::new(),
            archived: false,
            create_time: None,
            update_time: None,
        }
    }

    async fn test_db() -> Arc<DbPool> {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            conn.execute_batch(OPS_CHAT_SESSION_TABLE_DDL)?;
            Ok(())
        })
        .await
        .unwrap();
        db
    }

    #[tokio::test]
    async fn test_insert_and_get_by_id() {
        let db = test_db().await;
        let mapper = OpsChatSessionMapperImpl::new(db);
        mapper
            .insert(&session_po(
                "q1",
                "[自动排查] prod-web-01 CPU超阈值",
                "srv-1,srv-2",
            ))
            .await
            .unwrap();

        let found = mapper.get_by_id("q1").await.unwrap().unwrap();
        assert_eq!(found.title, "[自动排查] prod-web-01 CPU超阈值");
        assert_eq!(found.server_ids, "srv-1,srv-2");
        assert!(found.create_time.is_some());
        assert!(mapper.get_by_id("missing").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn test_update_and_select_all() {
        let db = test_db().await;
        let mapper = OpsChatSessionMapperImpl::new(db);
        mapper
            .insert(&session_po("q1", "会话一", "srv-1"))
            .await
            .unwrap();
        mapper
            .insert(&session_po("q2", "会话二", "srv-2"))
            .await
            .unwrap();

        let mut updated = session_po("q1", "会话一(改名)", "srv-1,srv-3");
        updated.datasource_ids = "ds-1,ds-2".to_string();
        mapper.update(&updated).await.unwrap();
        let found = mapper.get_by_id("q1").await.unwrap().unwrap();
        assert_eq!(found.title, "会话一(改名)");
        assert_eq!(found.server_ids, "srv-1,srv-3");
        assert_eq!(found.datasource_ids, "ds-1,ds-2");

        // 未设置 datasource_ids 的会话回读为空串
        let found2 = mapper.get_by_id("q2").await.unwrap().unwrap();
        assert_eq!(found2.datasource_ids, "");

        assert_eq!(mapper.select_all().await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn test_set_archived() {
        let db = test_db().await;
        let mapper = OpsChatSessionMapperImpl::new(db);
        mapper
            .insert(&session_po("q1", "会话一", "srv-1"))
            .await
            .unwrap();
        assert!(!mapper.get_by_id("q1").await.unwrap().unwrap().archived);

        mapper.set_archived("q1", true).await.unwrap();
        assert!(mapper.get_by_id("q1").await.unwrap().unwrap().archived);

        mapper.set_archived("q1", false).await.unwrap();
        assert!(!mapper.get_by_id("q1").await.unwrap().unwrap().archived);
    }

    #[tokio::test]
    async fn test_search() {
        let db = test_db().await;
        let mapper = OpsChatSessionMapperImpl::new(db);
        mapper
            .insert(&session_po("q1", "CPU排查", "srv-1"))
            .await
            .unwrap();
        mapper
            .insert(&session_po("q2", "磁盘清理", "srv-2"))
            .await
            .unwrap();

        // 关键词匹配
        let cpu = mapper.search("CPU").await.unwrap();
        assert_eq!(cpu.len(), 1);
        assert_eq!(cpu[0].title, "CPU排查");

        let all = mapper.search("排查").await.unwrap();
        assert_eq!(all.len(), 1);

        let both = mapper.search("会话").await.unwrap();
        // "CPU排查" 和 "磁盘清理" 都不含 "会话"，应为 0
        assert!(both.is_empty());

        let disk = mapper.search("磁盘").await.unwrap();
        assert_eq!(disk.len(), 1);
        assert_eq!(disk[0].title, "磁盘清理");
    }

    #[tokio::test]
    async fn test_touch_update_time() {
        let db = test_db().await;
        let mapper = OpsChatSessionMapperImpl::new(db);
        mapper
            .insert(&session_po("q1", "会话一", "srv-1"))
            .await
            .unwrap();
        let before = mapper.get_by_id("q1").await.unwrap().unwrap();
        mapper.touch_update_time("q1").await.unwrap();
        let after = mapper.get_by_id("q1").await.unwrap().unwrap();
        assert!(after.update_time.is_some());
        // 标题等字段不受影响
        assert_eq!(after.title, before.title);
        assert_eq!(after.server_ids, before.server_ids);
    }

    #[tokio::test]
    async fn test_delete() {
        let db = test_db().await;
        let mapper = OpsChatSessionMapperImpl::new(db);
        mapper
            .insert(&session_po("q1", "会话一", "srv-1"))
            .await
            .unwrap();
        mapper.delete("q1").await.unwrap();
        assert!(mapper.get_by_id("q1").await.unwrap().is_none());
        assert!(mapper.select_all().await.unwrap().is_empty());
    }
}
