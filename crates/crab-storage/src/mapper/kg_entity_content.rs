//! 知识图谱实体内容 Mapper

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::KgEntityContentPo;
use crate::error::Result;
use crate::StorageError;

/// 知识图谱实体内容 Mapper trait
#[async_trait]
pub trait KgEntityContentMapper: Send + Sync {
    async fn get_by_id(&self, id: &str) -> Result<Option<KgEntityContentPo>>;
    async fn select_all(&self) -> Result<Vec<KgEntityContentPo>>;
    async fn insert(&self, po: &KgEntityContentPo) -> Result<()>;
    async fn update(&self, po: &KgEntityContentPo) -> Result<()>;
    async fn delete(&self, id: &str) -> Result<()>;}

/// 知识图谱实体内容 Mapper 实现
pub struct KgEntityContentMapperImpl {
    db: Arc<DbPool>,
}

impl KgEntityContentMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl KgEntityContentMapper for KgEntityContentMapperImpl {
    async fn get_by_id(&self, id: &str) -> Result<Option<KgEntityContentPo>> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, content, create_time, update_time \
                     FROM kg_entity_content WHERE id = ?",
                )?;
                let mut rows = stmt.query_map(rusqlite::params![id], |row| {
                    Ok(KgEntityContentPo {
                        id: row.get(0)?,
                        content: row.get(1)?,
                        create_time: row.get(2)?,
                        update_time: row.get(3)?,
                    })
                })?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn select_all(&self) -> Result<Vec<KgEntityContentPo>> {
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, content, create_time, update_time \
                     FROM kg_entity_content ORDER BY create_time ASC",
                )?;
                let rows = stmt.query_map(rusqlite::params![], |row| {
                    Ok(KgEntityContentPo {
                        id: row.get(0)?,
                        content: row.get(1)?,
                        create_time: row.get(2)?,
                        update_time: row.get(3)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn insert(&self, po: &KgEntityContentPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO kg_entity_content (id, content, create_time, update_time) \
                     VALUES (?, ?, ?, ?)",
                    rusqlite::params![
                        po.id,
                        po.content,
                        po.create_time,
                        po.update_time,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn update(&self, po: &KgEntityContentPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                // upsert：历史节点可能缺失内容行，纯 UPDATE 会静默落空
                conn.execute(
                    "INSERT INTO kg_entity_content (id, content, update_time) \
                     VALUES (?, ?, ?) \
                     ON CONFLICT(id) DO UPDATE SET \
                         content = excluded.content, update_time = excluded.update_time",
                    rusqlite::params![
                        po.id,
                        po.content,
                        po.update_time,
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
                conn.execute(
                    "DELETE FROM kg_entity_content WHERE id = ?",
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
    use crate::mapper::kg_entities::{KgEntitiesMapper, KgEntitiesMapperImpl};
    use crate::KgEntityPo;

    // 与 V1_1_9 迁移后的最终表结构一致（id 单列主键，无外键外的其它维度）
    const TEST_DDL: &str = r#"
        PRAGMA foreign_keys = ON;
        CREATE TABLE kg_entities (
            id VARCHAR(60) PRIMARY KEY,
            label VARCHAR(300) NOT NULL,
            description VARCHAR(1000),
            type VARCHAR(100),
            attributes TEXT,
            fts_content TEXT,
            embedding TEXT,
            create_time DATETIME DEFAULT CURRENT_TIMESTAMP,
            update_time DATETIME DEFAULT CURRENT_TIMESTAMP,
            source_ref TEXT,
            server_ids TEXT,
            quest_ids TEXT,
            valid_from TEXT,
            valid_to TEXT,
            deleted_at TEXT,
            strength REAL DEFAULT 1.0,
            access_count INTEGER DEFAULT 0,
            last_accessed_at TEXT
        );
        CREATE TABLE kg_entity_content (
            id VARCHAR(60) PRIMARY KEY,
            content TEXT,
            create_time DATETIME DEFAULT CURRENT_TIMESTAMP,
            update_time DATETIME DEFAULT CURRENT_TIMESTAMP,
            FOREIGN KEY (id) REFERENCES kg_entities(id) ON DELETE CASCADE
        );
    "#;

    async fn test_db() -> Arc<DbPool> {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            conn.execute_batch(TEST_DDL)?;
            Ok(())
        })
        .await
        .unwrap();
        db
    }

    fn entity_po(id: &str) -> KgEntityPo {
        KgEntityPo {
            id: id.to_string(),
            label: "节点".to_string(),
            description: Some("描述".to_string()),
            r#type: Some("DialogueSummary".to_string()),
            attributes: None,
            fts_content: Some("节点".to_string()),
            embedding: None,
            source_ref: None,
            server_ids: None,
            quest_ids: None,
            valid_from: None,
            valid_to: None,
            deleted_at: None,
            strength: None,
            access_count: None,
            last_accessed_at: None,
            create_time: None,
            update_time: None,
        }
    }

    fn content_po(id: &str) -> KgEntityContentPo {
        KgEntityContentPo {
            id: id.to_string(),
            content: Some("正文".to_string()),
            create_time: None,
            update_time: None,
        }
    }

    #[tokio::test]
    async fn insert_content_before_entity_violates_foreign_key() {
        // kg_entity_content(id) 外键指向 kg_entities，且 rusqlite 默认启用外键：
        // 内容行必须先于实体行存在父记录，调用方（add_node）必须保证先写实体
        let db = test_db().await;
        let content_mapper = KgEntityContentMapperImpl::new(db.clone());
        let entity_mapper = KgEntitiesMapperImpl::new(db.clone());

        let result = content_mapper.insert(&content_po("n1")).await;
        assert!(result.is_err(), "父实体缺失时内容插入应触发外键约束");

        entity_mapper.insert(&entity_po("n1")).await.unwrap();
        content_mapper.insert(&content_po("n1")).await.unwrap();
        let got = content_mapper.get_by_id("n1").await.unwrap();
        assert_eq!(got.as_ref().and_then(|p| p.content.as_deref()), Some("正文"));
    }

    #[tokio::test]
    async fn update_upserts_missing_content_row() {
        let db = test_db().await;
        let content_mapper = KgEntityContentMapperImpl::new(db.clone());
        let entity_mapper = KgEntitiesMapperImpl::new(db.clone());

        entity_mapper.insert(&entity_po("n2")).await.unwrap();
        // 无内容行时 update 应插入（兼容历史缺失数据），有内容行时应覆盖
        content_mapper.update(&content_po("n2")).await.unwrap();
        let got = content_mapper.get_by_id("n2").await.unwrap();
        assert_eq!(got.as_ref().and_then(|p| p.content.as_deref()), Some("正文"));

        let mut newer = content_po("n2");
        newer.content = Some("正文-更新".to_string());
        content_mapper.update(&newer).await.unwrap();
        let got = content_mapper.get_by_id("n2").await.unwrap();
        assert_eq!(got.as_ref().and_then(|p| p.content.as_deref()), Some("正文-更新"));
    }
}
