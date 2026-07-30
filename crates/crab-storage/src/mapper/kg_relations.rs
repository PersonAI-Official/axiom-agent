//! 知识图谱关系 Mapper

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::KgRelationPo;
use crate::error::{Result, StorageError};

/// 知识图谱关系 Mapper trait
#[async_trait]
pub trait KgRelationsMapper: Send + Sync {
    async fn insert(&self, po: &KgRelationPo) -> Result<()>;
    async fn delete(&self, id: &str) -> Result<()>;
    async fn delete_by_agent_id(&self, agent_id: &str) -> Result<()>;
    async fn select_by_agent_id(&self, agent_id: &str) -> Result<Vec<KgRelationPo>>;
    async fn select_child_nodes(
        &self,
        agent_id: &str,
        node_id: &str,
        page_size: i64,
        offset: i64,
    ) -> Result<Vec<KgRelationPo>>;
    async fn select_parent_relation(
        &self,
        agent_id: &str,
        target_id: &str,
    ) -> Result<Option<KgRelationPo>>;
    async fn count_child_nodes(&self, agent_id: &str, node_id: &str) -> Result<i64>;
    /// 删除与给定节点集合关联的边（source_id 或 target_id 命中即删），返回删除行数
    async fn delete_by_node_ids(&self, agent_id: &str, ids: &[String]) -> Result<u64>;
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
                    "INSERT INTO kg_relations (id, agent_id, source_id, target_id, \
                     relation_label, path, create_time) \
                     VALUES (?, ?, ?, ?, ?, ?, ?)",
                    rusqlite::params![
                        po.id,
                        po.agent_id,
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

    async fn delete_by_agent_id(&self, agent_id: &str) -> Result<()> {
        let agent_id = agent_id.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "DELETE FROM kg_relations WHERE agent_id = ?",
                    rusqlite::params![agent_id],
                )?;
                Ok(())
            })
            .await
    }

    async fn select_by_agent_id(&self, agent_id: &str) -> Result<Vec<KgRelationPo>> {
        let agent_id = agent_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, agent_id, source_id, target_id, relation_label, path, create_time \
                     FROM kg_relations \
                     WHERE agent_id = ? \
                     ORDER BY create_time ASC",
                )?;
                let rows = stmt.query_map(rusqlite::params![agent_id], |row| {
                    Ok(KgRelationPo {
                        id: row.get(0)?,
                        agent_id: row.get(1)?,
                        source_id: row.get(2)?,
                        target_id: row.get(3)?,
                        relation_label: row.get(4)?,
                        path: row.get(5)?,
                        create_time: row.get(6)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_child_nodes(
        &self,
        agent_id: &str,
        node_id: &str,
        page_size: i64,
        offset: i64,
    ) -> Result<Vec<KgRelationPo>> {
        let agent_id = agent_id.to_string();
        let node_id = node_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, agent_id, source_id, target_id, relation_label, path, create_time \
                     FROM kg_relations \
                     WHERE agent_id = ? AND source_id = ? \
                     ORDER BY create_time DESC LIMIT ? OFFSET ?",
                )?;
                let rows = stmt.query_map(
                    rusqlite::params![agent_id, node_id, page_size, offset],
                    |row| {
                        Ok(KgRelationPo {
                            id: row.get(0)?,
                            agent_id: row.get(1)?,
                            source_id: row.get(2)?,
                            target_id: row.get(3)?,
                            relation_label: row.get(4)?,
                            path: row.get(5)?,
                            create_time: row.get(6)?,
                        })
                    },
                )?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_parent_relation(
        &self,
        agent_id: &str,
        target_id: &str,
    ) -> Result<Option<KgRelationPo>> {
        let agent_id = agent_id.to_string();
        let target_id = target_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, agent_id, source_id, target_id, relation_label, path, create_time \
                     FROM kg_relations \
                     WHERE agent_id = ? AND target_id = ? \
                     ORDER BY create_time ASC LIMIT 1",
                )?;
                let mut rows = stmt.query_map(rusqlite::params![agent_id, target_id], |row| {
                    Ok(KgRelationPo {
                        id: row.get(0)?,
                        agent_id: row.get(1)?,
                        source_id: row.get(2)?,
                        target_id: row.get(3)?,
                        relation_label: row.get(4)?,
                        path: row.get(5)?,
                        create_time: row.get(6)?,
                    })
                })?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn count_child_nodes(&self, agent_id: &str, node_id: &str) -> Result<i64> {
        let agent_id = agent_id.to_string();
        let node_id = node_id.to_string();
        self.db
            .query(move |conn| {
                let count: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM kg_relations WHERE agent_id = ? AND source_id = ?",
                    rusqlite::params![agent_id, node_id],
                    |row| row.get(0),
                )?;
                Ok(count)
            })
            .await
    }

    async fn delete_by_node_ids(&self, agent_id: &str, ids: &[String]) -> Result<u64> {
        if ids.is_empty() {
            return Ok(0);
        }
        let agent_id = agent_id.to_string();
        let ids = ids.to_vec();
        self.db
            .query(move |conn| {
                let placeholders = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
                let sql = format!(
                    "DELETE FROM kg_relations WHERE agent_id = ? \
                     AND (source_id IN ({0}) OR target_id IN ({0}))",
                    placeholders
                );
                let mut params: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
                params.push(Box::new(agent_id.clone()));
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
}
