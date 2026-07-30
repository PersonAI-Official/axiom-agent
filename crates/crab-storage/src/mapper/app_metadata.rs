//! 应用元数据 Mapper

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::error::Result;

/// 应用元数据 Mapper trait
#[async_trait]
pub trait AppMetadataMapper: Send + Sync {
    async fn get_value(&self, key: &str) -> Result<Option<String>>;
    async fn set_value(&self, key: &str, value: &str) -> Result<()>;
}

/// 应用元数据 Mapper 实现
pub struct AppMetadataMapperImpl {
    db: Arc<DbPool>,
}

impl AppMetadataMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl AppMetadataMapper for AppMetadataMapperImpl {
    async fn get_value(&self, key: &str) -> Result<Option<String>> {
        let key = key.to_string();
        self.db
            .query(move |conn| {
                let mut stmt =
                    conn.prepare("SELECT value FROM app_metadata WHERE key = ? LIMIT 1")?;
                let mut rows = stmt.query_map(rusqlite::params![key], |row| row.get(0))?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn set_value(&self, key: &str, value: &str) -> Result<()> {
        let key = key.to_string();
        let value = value.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO app_metadata (key, value) VALUES (?, ?) \
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    rusqlite::params![key, value],
                )?;
                Ok(())
            })
            .await
    }
}
