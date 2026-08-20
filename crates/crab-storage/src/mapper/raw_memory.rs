//! 原始记忆 Mapper

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::RawMemoryPo;
use crate::error::{Result, StorageError};

/// 原始记忆 Mapper trait
#[async_trait]
pub trait RawMemoryMapper: Send + Sync {
    async fn insert(&self, po: &RawMemoryPo) -> Result<()>;
    async fn select_latest(&self, limit: i64) -> Result<Vec<RawMemoryPo>>;
    async fn select_by_ids(&self, ids: &[String]) -> Result<Vec<RawMemoryPo>>;
    async fn select_latest_by_conversation(&self, conversation_id: &str) -> Result<Option<RawMemoryPo>>;
    async fn select_by_conversation_id(&self, conversation_id: &str, agent_type: &str) -> Result<Vec<RawMemoryPo>>;
    async fn delete_all(&self) -> Result<u64>;
    async fn select_not_summary(&self, agent_type: &str, limit: i64) -> Result<Vec<RawMemoryPo>>;
    async fn update_summary_status(&self, id: &str, is_summary: i64) -> Result<()>;
    /// 查询某 quest 下 create_time >= since 的记录 id 列表
    async fn select_ids_since(&self, quest_id: &str, since: &str) -> Result<Vec<String>>;
    /// 删除某 quest 下 create_time >= since 的记录，返回删除行数
    async fn delete_since(&self, quest_id: &str, since: &str) -> Result<u64>;
}

/// 原始记忆 Mapper 实现
pub struct RawMemoryMapperImpl {
    db: Arc<DbPool>,
}

impl RawMemoryMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl RawMemoryMapper for RawMemoryMapperImpl {
    async fn insert(&self, po: &RawMemoryPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO raw_memory (id, upload_file_content, role, content, \
                     agent_type, conversation_id, input_token, cached_input_token, output_token, \
                     is_summary, sequence_no, quest_id, create_time) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                    rusqlite::params![
                        po.id,
                        po.upload_file_content,
                        po.role,
                        po.content,
                        po.agent_type,
                        po.conversation_id,
                        po.input_token,
                        po.cached_input_token,
                        po.output_token,
                        po.is_summary,
                        po.sequence_no,
                        po.quest_id,
                        po.create_time,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn select_latest(&self, limit: i64) -> Result<Vec<RawMemoryPo>> {
        self.db
            .query(move |conn| {
                // 按 rowid（插入顺序）取最新：sequence_no 跨轮次续跑会重置，不能作为时序依据
                let mut stmt = conn.prepare(
                    "SELECT id, upload_file_content, role, content, agent_type, \
                     conversation_id, input_token, cached_input_token, output_token, is_summary, \
                     sequence_no, quest_id, create_time \
                     FROM raw_memory ORDER BY rowid DESC LIMIT ?",
                )?;
                let rows = stmt.query_map(rusqlite::params![limit], |row| {
                    Ok(RawMemoryPo {
                        id: row.get(0)?,
                        upload_file_content: row.get(1)?,
                        role: row.get(2)?,
                        content: row.get(3)?,
                        agent_type: row.get(4)?,
                        conversation_id: row.get(5)?,
                        input_token: row.get(6)?,
                        cached_input_token: row.get(7)?,
                        output_token: row.get(8)?,
                        is_summary: row.get(9)?,
                        sequence_no: row.get(10)?,
                        quest_id: row.get(11)?,
                        create_time: row.get(12)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_latest_by_conversation(&self, conversation_id: &str) -> Result<Option<RawMemoryPo>> {
        let conversation_id = conversation_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, upload_file_content, role, content, agent_type, \
                     conversation_id, input_token, cached_input_token, output_token, is_summary, \
                     sequence_no, quest_id, create_time \
                     FROM raw_memory WHERE conversation_id = ? ORDER BY sequence_no DESC LIMIT 1",
                )?;
                let mut rows = stmt.query_map(rusqlite::params![conversation_id], |row| {
                    Ok(RawMemoryPo {
                        id: row.get(0)?,
                        upload_file_content: row.get(1)?,
                        role: row.get(2)?,
                        content: row.get(3)?,
                        agent_type: row.get(4)?,
                        conversation_id: row.get(5)?,
                        input_token: row.get(6)?,
                        cached_input_token: row.get(7)?,
                        output_token: row.get(8)?,
                        is_summary: row.get(9)?,
                        sequence_no: row.get(10)?,
                        quest_id: row.get(11)?,
                        create_time: row.get(12)?,
                    })
                })?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn select_by_ids(&self, ids: &[String]) -> Result<Vec<RawMemoryPo>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let ids = ids.to_vec();
        self.db
            .query(move |conn| {
                let placeholders = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
                let sql = format!(
                    "SELECT id, upload_file_content, role, content, agent_type, \
                     conversation_id, input_token, cached_input_token, output_token, is_summary, \
                     sequence_no, quest_id, create_time \
                     FROM raw_memory WHERE id IN ({}) ORDER BY sequence_no ASC",
                    placeholders
                );
                let mut stmt = conn.prepare(&sql)?;
                let mut params: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
                for id in &ids {
                    params.push(Box::new(id.clone()));
                }
                let param_refs: Vec<&dyn rusqlite::ToSql> = params.iter().map(|p| &**p).collect();
                let rows = stmt.query_map(param_refs.as_slice(), |row| {
                    Ok(RawMemoryPo {
                        id: row.get(0)?,
                        upload_file_content: row.get(1)?,
                        role: row.get(2)?,
                        content: row.get(3)?,
                        agent_type: row.get(4)?,
                        conversation_id: row.get(5)?,
                        input_token: row.get(6)?,
                        cached_input_token: row.get(7)?,
                        output_token: row.get(8)?,
                        is_summary: row.get(9)?,
                        sequence_no: row.get(10)?,
                        quest_id: row.get(11)?,
                        create_time: row.get(12)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_by_conversation_id(&self, conversation_id: &str, agent_type: &str) -> Result<Vec<RawMemoryPo>> {
        let conversation_id = conversation_id.to_string();
        let agent_type = agent_type.to_string();
        self.db
            .query(move |conn| {
                // 按 rowid（插入顺序）排序：sequence_no 由运行时共享计数器生成，
                // askUser/权限确认等无状态续跑会重建计数器从 1 重新开始，
                // 同一 conversation 下 sequence_no 重复导致 ORDER BY sequence_no 时序错乱
                let mut stmt = conn.prepare(
                    "SELECT id, upload_file_content, role, content, agent_type, \
                     conversation_id, input_token, cached_input_token, output_token, is_summary, \
                     sequence_no, quest_id, create_time \
                     FROM raw_memory WHERE conversation_id = ? AND agent_type = ? ORDER BY rowid ASC",
                )?;
                let rows = stmt.query_map(rusqlite::params![conversation_id, agent_type], |row| {
                    Ok(RawMemoryPo {
                        id: row.get(0)?,
                        upload_file_content: row.get(1)?,
                        role: row.get(2)?,
                        content: row.get(3)?,
                        agent_type: row.get(4)?,
                        conversation_id: row.get(5)?,
                        input_token: row.get(6)?,
                        cached_input_token: row.get(7)?,
                        output_token: row.get(8)?,
                        is_summary: row.get(9)?,
                        sequence_no: row.get(10)?,
                        quest_id: row.get(11)?,
                        create_time: row.get(12)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn delete_all(&self) -> Result<u64> {
        self.db
            .query(move |conn| {
                let rows = conn.execute("DELETE FROM raw_memory", rusqlite::params![])?;
                Ok(rows as u64)
            })
            .await
    }

    async fn select_not_summary(&self, agent_type: &str, limit: i64) -> Result<Vec<RawMemoryPo>> {
        let agent_type = agent_type.to_string();
        self.db
            .query(move |conn| {
                // 按 rowid（插入顺序）排序，原因同 select_by_conversation_id：
                // sequence_no 跨轮次续跑会重置，ORDER BY sequence_no 配合 LIMIT
                // 既乱序又可能截断到错误的记录子集
                let mut stmt = conn.prepare(
                    "SELECT id, upload_file_content, role, content, agent_type, \
                     conversation_id, input_token, cached_input_token, output_token, is_summary, \
                     sequence_no, quest_id, create_time \
                     FROM raw_memory WHERE agent_type = ? AND is_summary = 0 \
                     ORDER BY rowid ASC LIMIT ?",
                )?;
                let rows = stmt.query_map(rusqlite::params![agent_type, limit], |row| {
                    Ok(RawMemoryPo {
                        id: row.get(0)?,
                        upload_file_content: row.get(1)?,
                        role: row.get(2)?,
                        content: row.get(3)?,
                        agent_type: row.get(4)?,
                        conversation_id: row.get(5)?,
                        input_token: row.get(6)?,
                        cached_input_token: row.get(7)?,
                        output_token: row.get(8)?,
                        is_summary: row.get(9)?,
                        sequence_no: row.get(10)?,
                        quest_id: row.get(11)?,
                        create_time: row.get(12)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn update_summary_status(&self, id: &str, is_summary: i64) -> Result<()> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE raw_memory SET is_summary = ? WHERE id = ?",
                    rusqlite::params![is_summary, id],
                )?;
                Ok(())
            })
            .await
    }

    async fn select_ids_since(&self, quest_id: &str, since: &str) -> Result<Vec<String>> {
        let quest_id = quest_id.to_string();
        let since = since.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id FROM raw_memory \
                     WHERE quest_id = ? AND create_time >= ?",
                )?;
                let rows = stmt.query_map(rusqlite::params![quest_id, since], |row| {
                    row.get::<_, String>(0)
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn delete_since(&self, quest_id: &str, since: &str) -> Result<u64> {
        let quest_id = quest_id.to_string();
        let since = since.to_string();
        self.db
            .query(move |conn| {
                let rows = conn.execute(
                    "DELETE FROM raw_memory \
                     WHERE quest_id = ? AND create_time >= ?",
                    rusqlite::params![quest_id, since],
                )?;
                Ok(rows as u64)
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn test_mapper() -> RawMemoryMapperImpl {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            conn.execute_batch(
                "CREATE TABLE raw_memory (
                    id VARCHAR(60) PRIMARY KEY,
                    upload_file_content TEXT,
                    role VARCHAR(30) NOT NULL DEFAULT 'ai',
                    content TEXT,
                    agent_type VARCHAR(30) NOT NULL DEFAULT 'main',
                    conversation_id VARCHAR(60),
                    input_token INTEGER DEFAULT 0,
                    cached_input_token INTEGER DEFAULT 0,
                    output_token INTEGER DEFAULT 0,
                    is_summary INTEGER DEFAULT 0,
                    sequence_no INTEGER DEFAULT 0,
                    quest_id VARCHAR(60),
                    create_time DATETIME DEFAULT CURRENT_TIMESTAMP
                )",
            )?;
            Ok(())
        })
        .await
        .unwrap();
        RawMemoryMapperImpl::new(db)
    }

    fn sample_po(id: &str, conversation_id: &str, seq: i64) -> RawMemoryPo {
        RawMemoryPo {
            id: id.to_string(),
            upload_file_content: None,
            role: "user".to_string(),
            content: Some(format!("content-{id}")),
            agent_type: "main".to_string(),
            conversation_id: Some(conversation_id.to_string()),
            input_token: 0,
            cached_input_token: 0,
            output_token: 0,
            is_summary: 0,
            sequence_no: seq,
            quest_id: Some("q1".to_string()),
            create_time: None,
        }
    }

    /// 模拟无状态续跑：新一轮运行的共享计数器从 1 重新计数，sequence_no 与历史冲突；
    /// 读取必须按插入顺序（rowid）返回
    #[tokio::test]
    async fn test_select_by_conversation_id_orders_by_insertion_when_sequence_no_collides() {
        let mapper = test_mapper().await;

        mapper.insert(&sample_po("r1", "conv-1", 1)).await.unwrap();
        mapper.insert(&sample_po("r2", "conv-1", 2)).await.unwrap();
        // 续跑产生的新记录，sequence_no 又从 1 开始
        mapper.insert(&sample_po("r3", "conv-1", 1)).await.unwrap();
        mapper.insert(&sample_po("r4", "conv-2", 1)).await.unwrap();

        let rows = mapper.select_by_conversation_id("conv-1", "main").await.unwrap();
        let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["r1", "r2", "r3"], "sequence_no 冲突时应按插入顺序返回");
    }

    #[tokio::test]
    async fn test_select_not_summary_orders_by_insertion_when_sequence_no_collides() {
        let mapper = test_mapper().await;

        mapper.insert(&sample_po("r1", "conv-1", 1)).await.unwrap();
        mapper.insert(&sample_po("r2", "conv-1", 2)).await.unwrap();
        mapper.insert(&sample_po("r3", "conv-1", 1)).await.unwrap();

        let rows = mapper.select_not_summary("main", 100).await.unwrap();
        let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["r1", "r2", "r3"], "未摘要记录应按插入顺序返回");
    }

    #[tokio::test]
    async fn test_select_latest_returns_latest_inserted_when_sequence_no_collides() {
        let mapper = test_mapper().await;

        mapper.insert(&sample_po("r1", "conv-1", 5)).await.unwrap();
        // 续跑产生的新记录 sequence_no 更小，但插入更晚、才是最新
        mapper.insert(&sample_po("r2", "conv-1", 1)).await.unwrap();

        let rows = mapper.select_latest(1).await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "r2", "最新记录应按插入顺序（rowid）判定");
    }
}
