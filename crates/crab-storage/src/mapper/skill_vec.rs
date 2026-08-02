//! 技能向量 Mapper (vec0 虚拟表)

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::VectorSearchResult;
use crate::error::{Result, StorageError};

/// 技能向量 Mapper trait
#[async_trait]
pub trait SkillVecMapper: Send + Sync {
    async fn insert(&self, id: &str, embedding: &[f32]) -> Result<()>;
    async fn delete(&self, id: &str) -> Result<()>;
    async fn knn_search(&self, query_vec: &[f32], k: i64) -> Result<Vec<VectorSearchResult>>;
}

/// 技能向量 Mapper 实现
pub struct SkillVecMapperImpl {
    db: Arc<DbPool>,
}

impl SkillVecMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl SkillVecMapper for SkillVecMapperImpl {
    async fn insert(&self, id: &str, embedding: &[f32]) -> Result<()> {
        let id = id.to_string();
        let embedding_str = serde_json::to_string(embedding)?;
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO skill_vec (id, embedding) VALUES (?, vec_f32(?))",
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
                conn.execute("DELETE FROM skill_vec WHERE id = ?", rusqlite::params![id])?;
                Ok(())
            })
            .await
    }

    async fn knn_search(&self, query_vec: &[f32], k: i64) -> Result<Vec<VectorSearchResult>> {
        let embedding_str = serde_json::to_string(query_vec)?;
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, distance FROM skill_vec \
                     WHERE embedding MATCH ? AND k = ? \
                     ORDER BY distance",
                )?;
                let rows = stmt.query_map(rusqlite::params![embedding_str, k], |row| {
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
