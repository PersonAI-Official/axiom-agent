//! 实体向量 Mapper (vec0 虚拟表)

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::VectorSearchResult;
use crate::error::{Result, StorageError};

/// 实体向量 Mapper trait
#[async_trait]
pub trait EntitiesVecMapper: Send + Sync {
    async fn insert(&self, id: &str, embedding: &[f32]) -> Result<()>;
    async fn delete(&self, id: &str) -> Result<()>;
    async fn knn_search(
        &self,
        agent_id: &str,
        query_vec: &[f32],
        k: i64,
    ) -> Result<Vec<VectorSearchResult>>;
    async fn knn_search_in_scope(
        &self,
        agent_id: &str,
        query_vec: &[f32],
        vector_ids: &[String],
        k: i64,
    ) -> Result<Vec<VectorSearchResult>>;
}

/// 实体向量 Mapper 实现
pub struct EntitiesVecMapperImpl {
    db: Arc<DbPool>,
}

impl EntitiesVecMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl EntitiesVecMapper for EntitiesVecMapperImpl {
    async fn insert(&self, id: &str, embedding: &[f32]) -> Result<()> {
        let id = id.to_string();
        let embedding_str = serde_json::to_string(embedding)?;
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO entities_vec (id, embedding) VALUES (?, vec_f32(?))",
                    rusqlite::params![id, embedding_str],
                )?;
                Ok(())
            })
            .await
    }

    async fn delete(&self, id: &str) -> Result<()> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                conn.execute("DELETE FROM entities_vec WHERE id = ?", rusqlite::params![id])?;
                Ok(())
            })
            .await
    }

    async fn knn_search(
        &self,
        agent_id: &str,
        query_vec: &[f32],
        k: i64,
    ) -> Result<Vec<VectorSearchResult>> {
        let agent_id = agent_id.to_string();
        let embedding_str = serde_json::to_string(query_vec)?;
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, distance FROM entities_vec \
                     WHERE id LIKE ? || ':%' AND embedding MATCH ? AND k = ? \
                     ORDER BY distance",
                )?;
                let rows = stmt.query_map(
                    rusqlite::params![agent_id, embedding_str, k],
                    |row| {
                        Ok(VectorSearchResult {
                            id: row.get(0)?,
                            distance: row.get(1)?,
                        })
                    },
                )?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn knn_search_in_scope(
        &self,
        agent_id: &str,
        query_vec: &[f32],
        vector_ids: &[String],
        k: i64,
    ) -> Result<Vec<VectorSearchResult>> {
        if vector_ids.is_empty() {
            return Ok(Vec::new());
        }
        let agent_id = agent_id.to_string();
        let embedding_str = serde_json::to_string(query_vec)?;
        let vector_ids = vector_ids.to_vec();
        self.db
            .query(move |conn| {
                let placeholders = vector_ids
                    .iter()
                    .map(|_| "?")
                    .collect::<Vec<_>>()
                    .join(",");
                let sql = format!(
                    "SELECT id, distance FROM entities_vec \
                     WHERE id LIKE ? || ':%' AND id IN ({}) \
                     AND embedding MATCH ? AND k = ? \
                     ORDER BY distance",
                    placeholders
                );
                let mut stmt = conn.prepare(&sql)?;
                let mut params: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
                params.push(Box::new(agent_id.clone()));
                for vid in &vector_ids {
                    params.push(Box::new(vid.clone()));
                }
                params.push(Box::new(embedding_str.clone()));
                params.push(Box::new(k));
                let param_refs: Vec<&dyn rusqlite::ToSql> =
                    params.iter().map(|p| &**p).collect();
                let rows = stmt.query_map(param_refs.as_slice(), |row| {
                    Ok(VectorSearchResult {
                        id: row.get(0)?,
                        distance: row.get(1)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }
}
