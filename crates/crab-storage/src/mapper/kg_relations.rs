//! 知识图谱关系 Mapper

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::KgRelationPo;
use crate::error::{Result, StorageError};

/// 图谱展示用的轻量关系行（仅渲染必要字段，不含 path）
#[derive(Debug, Clone)]
pub struct KgRelationSlimPo {
    pub id: String,
    pub source_id: String,
    pub target_id: String,
    pub relation_label: Option<String>,
}

/// 知识图谱关系 Mapper trait
#[async_trait]
pub trait KgRelationsMapper: Send + Sync {
    async fn insert(&self, po: &KgRelationPo) -> Result<()>;
    async fn delete(&self, id: &str) -> Result<()>;
    async fn delete_all(&self) -> Result<()>;
    async fn select_all(&self) -> Result<Vec<KgRelationPo>>;
    async fn select_slim(&self) -> Result<Vec<KgRelationSlimPo>>;
    async fn select_child_nodes(
        &self,
        node_id: &str,
        page_size: i64,
        offset: i64,
    ) -> Result<Vec<KgRelationPo>>;
    async fn select_parent_relation(&self, target_id: &str) -> Result<Option<KgRelationPo>>;
    async fn count_child_nodes(&self, node_id: &str) -> Result<i64>;
    /// 查询与指定节点关联的全部边（source_id 或 target_id 命中），按创建时间升序
    async fn select_by_node_id(&self, node_id: &str) -> Result<Vec<KgRelationPo>>;
    /// 按关系标签检索边，按创建时间升序
    async fn select_by_relation_label(
        &self,
        relation_label: &str,
        limit: i64,
    ) -> Result<Vec<KgRelationPo>>;
    /// 删除与给定节点集合关联的边（source_id 或 target_id 命中即删），返回删除行数
    async fn delete_by_node_ids(&self, ids: &[String]) -> Result<u64>;
}

/// 知识图谱关系 Mapper 实现
pub struct KgRelationsMapperImpl {
    db: Arc<DbPool>,
}

impl KgRelationsMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl KgRelationsMapper for KgRelationsMapperImpl {
    async fn insert(&self, po: &KgRelationPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO kg_relations (id, source_id, target_id, \
                     relation_label, path, create_time) \
                     VALUES (?, ?, ?, ?, ?, ?)",
                    rusqlite::params![
                        po.id,
                        po.source_id,
                        po.target_id,
                        po.relation_label,
                        po.path,
                        po.create_time,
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
                conn.execute("DELETE FROM kg_relations WHERE id = ?", rusqlite::params![id])?;
                Ok(())
            })
            .await
    }

    async fn delete_all(&self) -> Result<()> {
        self.db
            .query(move |conn| {
                conn.execute("DELETE FROM kg_relations", [])?;
                Ok(())
            })
            .await
    }

    async fn select_all(&self) -> Result<Vec<KgRelationPo>> {
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, source_id, target_id, relation_label, path, create_time \
                     FROM kg_relations \
                     ORDER BY create_time ASC",
                )?;
                let rows = stmt.query_map([], |row| {
                    Ok(KgRelationPo {
                        id: row.get(0)?,
                        source_id: row.get(1)?,
                        target_id: row.get(2)?,
                        relation_label: row.get(3)?,
                        path: row.get(4)?,
                        create_time: row.get(5)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_slim(&self) -> Result<Vec<KgRelationSlimPo>> {
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, source_id, target_id, relation_label \
                     FROM kg_relations \
                     ORDER BY create_time ASC",
                )?;
                let rows = stmt.query_map([], |row| {
                    Ok(KgRelationSlimPo {
                        id: row.get(0)?,
                        source_id: row.get(1)?,
                        target_id: row.get(2)?,
                        relation_label: row.get(3)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_child_nodes(
        &self,
        node_id: &str,
        page_size: i64,
        offset: i64,
    ) -> Result<Vec<KgRelationPo>> {
        let node_id = node_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, source_id, target_id, relation_label, path, create_time \
                     FROM kg_relations \
                     WHERE source_id = ? \
                     ORDER BY create_time DESC LIMIT ? OFFSET ?",
                )?;
                let rows = stmt.query_map(
                    rusqlite::params![node_id, page_size, offset],
                    |row| {
                        Ok(KgRelationPo {
                            id: row.get(0)?,
                            source_id: row.get(1)?,
                            target_id: row.get(2)?,
                            relation_label: row.get(3)?,
                            path: row.get(4)?,
                            create_time: row.get(5)?,
                        })
                    },
                )?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_parent_relation(&self, target_id: &str) -> Result<Option<KgRelationPo>> {
        let target_id = target_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, source_id, target_id, relation_label, path, create_time \
                     FROM kg_relations \
                     WHERE target_id = ? \
                     ORDER BY create_time ASC LIMIT 1",
                )?;
                let mut rows = stmt.query_map(rusqlite::params![target_id], |row| {
                    Ok(KgRelationPo {
                        id: row.get(0)?,
                        source_id: row.get(1)?,
                        target_id: row.get(2)?,
                        relation_label: row.get(3)?,
                        path: row.get(4)?,
                        create_time: row.get(5)?,
                    })
                })?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn count_child_nodes(&self, node_id: &str) -> Result<i64> {
        let node_id = node_id.to_string();
        self.db
            .query(move |conn| {
                let count: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM kg_relations WHERE source_id = ?",
                    rusqlite::params![node_id],
                    |row| row.get(0),
                )?;
                Ok(count)
            })
            .await
    }

    async fn delete_by_node_ids(&self, ids: &[String]) -> Result<u64> {
        if ids.is_empty() {
            return Ok(0);
        }
        let ids = ids.to_vec();
        self.db
            .query(move |conn| {
                let placeholders = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
                let sql = format!(
                    "DELETE FROM kg_relations \
                     WHERE source_id IN ({0}) OR target_id IN ({0})",
                    placeholders
                );
                let mut params: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
                for id in &ids {
                    params.push(Box::new(id.clone()));
                }
                for id in &ids {
                    params.push(Box::new(id.clone()));
                }
                let param_refs: Vec<&dyn rusqlite::ToSql> = params.iter().map(|p| &**p).collect();
                let rows = conn.execute(&sql, param_refs.as_slice())?;
                Ok(rows as u64)
            })
            .await
    }

    async fn select_by_node_id(&self, node_id: &str) -> Result<Vec<KgRelationPo>> {
        let node_id = node_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, source_id, target_id, relation_label, path, create_time \
                     FROM kg_relations \
                     WHERE source_id = ? OR target_id = ? \
                     ORDER BY create_time ASC",
                )?;
                let rows = stmt.query_map(rusqlite::params![node_id, node_id], |row| {
                    Ok(KgRelationPo {
                        id: row.get(0)?,
                        source_id: row.get(1)?,
                        target_id: row.get(2)?,
                        relation_label: row.get(3)?,
                        path: row.get(4)?,
                        create_time: row.get(5)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_by_relation_label(
        &self,
        relation_label: &str,
        limit: i64,
    ) -> Result<Vec<KgRelationPo>> {
        let relation_label = relation_label.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, source_id, target_id, relation_label, path, create_time \
                     FROM kg_relations \
                     WHERE relation_label = ? \
                     ORDER BY create_time ASC LIMIT ?",
                )?;
                let rows = stmt.query_map(
                    rusqlite::params![relation_label, limit],
                    |row| {
                        Ok(KgRelationPo {
                            id: row.get(0)?,
                            source_id: row.get(1)?,
                            target_id: row.get(2)?,
                            relation_label: row.get(3)?,
                            path: row.get(4)?,
                            create_time: row.get(5)?,
                        })
                    },
                )?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 与迁移后 kg_relations 最终 schema 对齐的测试建表语句
    const INIT_DDL: &str = "CREATE TABLE kg_relations (\
        id VARCHAR(60) PRIMARY KEY, \
        source_id VARCHAR(60) NOT NULL, \
        target_id VARCHAR(60) NOT NULL, \
        relation_label VARCHAR(300) NOT NULL, \
        path VARCHAR(1000), \
        create_time DATETIME DEFAULT CURRENT_TIMESTAMP);";

    async fn test_db() -> Arc<DbPool> {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            conn.execute_batch(INIT_DDL)?;
            Ok(())
        })
        .await
        .unwrap();
        db
    }

    fn relation_po(id: &str, source_id: &str, target_id: &str, label: &str) -> KgRelationPo {
        KgRelationPo {
            id: id.to_string(),
            source_id: source_id.to_string(),
            target_id: target_id.to_string(),
            relation_label: label.to_string(),
            path: None,
            create_time: None,
        }
    }

    #[tokio::test]
    async fn select_by_node_id_returns_both_directions() {
        let db = test_db().await;
        let mapper = KgRelationsMapperImpl::new(db);
        mapper.insert(&relation_po("e1", "n1", "n2", "包含")).await.unwrap();
        mapper.insert(&relation_po("e2", "n3", "n1", "替代")).await.unwrap();
        mapper.insert(&relation_po("e3", "n4", "n5", "包含")).await.unwrap();

        let edges = mapper.select_by_node_id("n1").await.unwrap();
        let ids: Vec<&str> = edges.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["e1", "e2"]);

        assert!(mapper.select_by_node_id("nobody").await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn select_by_relation_label_filters_and_limits() {
        let db = test_db().await;
        let mapper = KgRelationsMapperImpl::new(db);
        mapper.insert(&relation_po("e1", "n1", "n2", "依赖于")).await.unwrap();
        mapper.insert(&relation_po("e2", "n3", "n4", "包含")).await.unwrap();
        mapper.insert(&relation_po("e3", "n5", "n6", "依赖于")).await.unwrap();

        let edges = mapper.select_by_relation_label("依赖于", 10).await.unwrap();
        assert_eq!(edges.len(), 2);
        let limited = mapper.select_by_relation_label("依赖于", 1).await.unwrap();
        assert_eq!(limited.len(), 1);
        assert!(mapper.select_by_relation_label("不存在", 10).await.unwrap().is_empty());
    }
}
