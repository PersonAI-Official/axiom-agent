//! 短期记忆 Mapper

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::ShortTermMemoryPo;
use crate::error::{Result, StorageError};

const SELECT_COLUMNS: &str = "id, upload_file_content, role, content, agent_type, \
     conversation_id, parent_conversation_id, input_token, cached_input_token, output_token, \
     answer_score, sequence_no, quest_id, create_time";

fn row_to_po(row: &rusqlite::Row) -> rusqlite::Result<ShortTermMemoryPo> {
    Ok(ShortTermMemoryPo {
        id: row.get(0)?,
        upload_file_content: row.get(1)?,
        role: row.get(2)?,
        content: row.get(3)?,
        agent_type: row.get(4)?,
        conversation_id: row.get(5)?,
        parent_conversation_id: row.get(6)?,
        input_token: row.get(7)?,
        cached_input_token: row.get(8)?,
        output_token: row.get(9)?,
        answer_score: row.get(10)?,
        sequence_no: row.get(11)?,
        quest_id: row.get(12)?,
        create_time: row.get(13)?,
    })
}

/// 短期记忆 Mapper trait
#[async_trait]
pub trait ShortTermMemoryMapper: Send + Sync {
    async fn insert(&self, po: &ShortTermMemoryPo) -> Result<()>;
    async fn select_recent(&self, limit: i64) -> Result<Vec<ShortTermMemoryPo>>;
    async fn select_by_quest_id(
        &self,
        quest_id: &str,
        limit: i64,
    ) -> Result<Vec<ShortTermMemoryPo>>;
    async fn select_by_conversation_id(
        &self,
        conversation_id: &str,
    ) -> Result<Vec<ShortTermMemoryPo>>;
    async fn select_by_parent_conversation_id(
        &self,
        parent_conversation_id: &str,
    ) -> Result<Vec<ShortTermMemoryPo>>;
    async fn delete_all(&self) -> Result<u64>;
    async fn delete_by_quest_id(&self, quest_id: &str) -> Result<u64>;
    async fn delete_by_conversation_id(&self, conversation_id: &str) -> Result<u64>;
    async fn delete_sub_agent_memory(&self, agent_type: &str) -> Result<u64>;
    async fn delete_by_agent_type_and_quest_id(
        &self,
        agent_type: &str,
        quest_id: &str,
    ) -> Result<u64>;
    /// 删除某 quest 下 create_time >= since 的记录，返回删除行数
    async fn delete_since(&self, quest_id: &str, since: &str) -> Result<u64>;
}

/// 短期记忆 Mapper 实现
pub struct ShortTermMemoryMapperImpl {
    db: Arc<DbPool>,
}

impl ShortTermMemoryMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl ShortTermMemoryMapper for ShortTermMemoryMapperImpl {
    async fn insert(&self, po: &ShortTermMemoryPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO short_term_memory (id, upload_file_content, role, \
                     content, agent_type, conversation_id, parent_conversation_id, input_token, \
                     cached_input_token, output_token, answer_score, sequence_no, \
                     quest_id, create_time) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                    rusqlite::params![
                        po.id,
                        po.upload_file_content,
                        po.role,
                        po.content,
                        po.agent_type,
                        po.conversation_id,
                        po.parent_conversation_id,
                        po.input_token,
                        po.cached_input_token,
                        po.output_token,
                        po.answer_score,
                        po.sequence_no,
                        po.quest_id,
                        po.create_time,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn select_recent(&self, limit: i64) -> Result<Vec<ShortTermMemoryPo>> {
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} \
                     FROM short_term_memory ORDER BY create_time DESC, rowid DESC LIMIT ?"
                ))?;
                let rows = stmt.query_map(rusqlite::params![limit], row_to_po)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_by_quest_id(
        &self,
        quest_id: &str,
        limit: i64,
    ) -> Result<Vec<ShortTermMemoryPo>> {
        let quest_id = quest_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} \
                     FROM short_term_memory WHERE quest_id = ? \
                     ORDER BY create_time DESC, rowid DESC LIMIT ?"
                ))?;
                let rows = stmt.query_map(rusqlite::params![quest_id, limit], row_to_po)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_by_conversation_id(
        &self,
        conversation_id: &str,
    ) -> Result<Vec<ShortTermMemoryPo>> {
        let conversation_id = conversation_id.to_string();
        self.db
            .query(move |conn| {
                // 按 rowid（插入顺序）排序：sequence_no 由运行时共享计数器生成，
                // askUser/权限确认等无状态续跑会重建计数器从 1 重新开始，
                // 同一 conversation 下 sequence_no 重复导致 ORDER BY sequence_no 时序错乱
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} \
                     FROM short_term_memory \
                     WHERE conversation_id = ? \
                     ORDER BY rowid ASC"
                ))?;
                let rows = stmt.query_map(rusqlite::params![conversation_id], row_to_po)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_by_parent_conversation_id(
        &self,
        parent_conversation_id: &str,
    ) -> Result<Vec<ShortTermMemoryPo>> {
        let parent_conversation_id = parent_conversation_id.to_string();
        self.db
            .query(move |conn| {
                // 按 rowid（插入顺序）排序，原因同 select_by_conversation_id：
                // sequence_no 跨轮次续跑会重置，不能作为时序依据
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} \
                     FROM short_term_memory \
                     WHERE parent_conversation_id = ? \
                     ORDER BY rowid ASC"
                ))?;
                let rows =
                    stmt.query_map(rusqlite::params![parent_conversation_id], row_to_po)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn delete_all(&self) -> Result<u64> {
        self.db
            .query(move |conn| {
                let rows = conn.execute("DELETE FROM short_term_memory", [])?;
                Ok(rows as u64)
            })
            .await
    }

    async fn delete_by_quest_id(&self, quest_id: &str) -> Result<u64> {
        let quest_id = quest_id.to_string();
        self.db
            .query(move |conn| {
                let rows = conn.execute(
                    "DELETE FROM short_term_memory WHERE quest_id = ?",
                    rusqlite::params![quest_id],
                )?;
                Ok(rows as u64)
            })
            .await
    }

    async fn delete_by_conversation_id(&self, conversation_id: &str) -> Result<u64> {
        let conversation_id = conversation_id.to_string();
        self.db
            .query(move |conn| {
                let rows = conn.execute(
                    "DELETE FROM short_term_memory WHERE conversation_id = ?",
                    rusqlite::params![conversation_id],
                )?;
                Ok(rows as u64)
            })
            .await
    }

    async fn delete_sub_agent_memory(&self, agent_type: &str) -> Result<u64> {
        let agent_type = agent_type.to_string();
        self.db
            .query(move |conn| {
                let rows = conn.execute(
                    "DELETE FROM short_term_memory WHERE agent_type = ?",
                    rusqlite::params![agent_type],
                )?;
                Ok(rows as u64)
            })
            .await
    }

    async fn delete_by_agent_type_and_quest_id(
        &self,
        agent_type: &str,
        quest_id: &str,
    ) -> Result<u64> {
        let agent_type = agent_type.to_string();
        let quest_id = quest_id.to_string();
        self.db
            .query(move |conn| {
                let rows = conn.execute(
                    "DELETE FROM short_term_memory WHERE agent_type = ? AND quest_id = ?",
                    rusqlite::params![agent_type, quest_id],
                )?;
                Ok(rows as u64)
            })
            .await
    }

    async fn delete_since(&self, quest_id: &str, since: &str) -> Result<u64> {
        let quest_id = quest_id.to_string();
        let since = since.to_string();
        self.db
            .query(move |conn| {
                let rows = conn.execute(
                    "DELETE FROM short_term_memory \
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

    async fn test_mapper() -> ShortTermMemoryMapperImpl {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            conn.execute_batch(
                "CREATE TABLE short_term_memory (
                    id VARCHAR(60) PRIMARY KEY,
                    upload_file_content TEXT,
                    role VARCHAR(30) NOT NULL DEFAULT 'ai',
                    content TEXT,
                    agent_type VARCHAR(30) NOT NULL DEFAULT 'main',
                    conversation_id VARCHAR(60),
                    input_token INTEGER DEFAULT 0,
                    cached_input_token INTEGER DEFAULT 0,
                    output_token INTEGER DEFAULT 0,
                    answer_score DECIMAL(4, 2),
                    sequence_no INTEGER DEFAULT 0,
                    quest_id VARCHAR(60),
                    parent_conversation_id VARCHAR(60),
                    create_time DATETIME DEFAULT CURRENT_TIMESTAMP
                )",
            )?;
            Ok(())
        })
        .await
        .unwrap();
        ShortTermMemoryMapperImpl::new(db)
    }

    fn sample_po(id: &str, quest_id: Option<&str>, agent_type: &str, seq: i32, create_time: &str) -> ShortTermMemoryPo {
        ShortTermMemoryPo {
            id: id.to_string(),
            upload_file_content: None,
            role: "user".to_string(),
            content: Some(format!("content-{id}")),
            agent_type: agent_type.to_string(),
            conversation_id: Some(format!("conv-{id}")),
            parent_conversation_id: None,
            input_token: 0,
            cached_input_token: 0,
            output_token: 0,
            answer_score: None,
            sequence_no: seq,
            quest_id: quest_id.map(|s| s.to_string()),
            create_time: Some(create_time.to_string()),
        }
    }

    #[tokio::test]
    async fn test_select_by_quest_id_isolates_quests() {
        let mapper = test_mapper().await;

        mapper.insert(&sample_po("r1", Some("q1"), "main", 1, "2026-07-20T10:00:00+00:00")).await.unwrap();
        mapper.insert(&sample_po("r2", Some("q1"), "main", 1, "2026-07-20T11:00:00+00:00")).await.unwrap();
        mapper.insert(&sample_po("r3", Some("q2"), "main", 1, "2026-07-20T12:00:00+00:00")).await.unwrap();

        let rows = mapper.select_by_quest_id("q1", 100).await.unwrap();
        let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["r2", "r1"], "只应返回 q1 的记录，且按 create_time 倒序");

        let rows = mapper.select_by_quest_id("q2", 100).await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "r3");
    }

    #[tokio::test]
    async fn test_select_recent_orders_by_create_time_not_sequence_no() {
        let mapper = test_mapper().await;

        // sequence_no 每次提问从 1 重新计数，会与历史记录冲突；
        // 读取必须按 create_time 排序，保证时序正确
        mapper.insert(&sample_po("old", Some("q1"), "main", 1, "2026-07-20T10:00:00+00:00")).await.unwrap();
        mapper.insert(&sample_po("new", Some("q1"), "main", 1, "2026-07-20T11:00:00+00:00")).await.unwrap();

        let rows = mapper.select_recent(100).await.unwrap();
        let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["new", "old"]);
    }

    #[tokio::test]
    async fn test_select_by_conversation_id_orders_by_insertion_when_sequence_no_collides() {
        let mapper = test_mapper().await;

        // 模拟 askUser 无状态续跑：新一轮运行的共享计数器从 1 重新计数，
        // 与历史记录 sequence_no 冲突；读取必须按插入顺序（rowid）返回
        let mut r1 = sample_po("r1", Some("q1"), "main", 1, "2026-07-20T10:00:00+00:00");
        let mut r2 = sample_po("r2", Some("q1"), "main", 2, "2026-07-20T10:01:00+00:00");
        // 续跑产生的新记录，sequence_no 又从 1 开始
        let mut r3 = sample_po("r3", Some("q1"), "main", 1, "2026-07-20T10:02:00+00:00");
        for po in [&mut r1, &mut r2, &mut r3] {
            po.conversation_id = Some("conv-same".to_string());
        }
        mapper.insert(&r1).await.unwrap();
        mapper.insert(&r2).await.unwrap();
        mapper.insert(&r3).await.unwrap();

        let rows = mapper.select_by_conversation_id("conv-same").await.unwrap();
        let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["r1", "r2", "r3"], "sequence_no 冲突时应按插入顺序返回");
    }

    #[tokio::test]
    async fn test_delete_by_agent_type_and_quest_id_scopes_deletion() {
        let mapper = test_mapper().await;

        mapper.insert(&sample_po("r1", Some("q1"), "main", 1, "2026-07-20T10:00:00+00:00")).await.unwrap();
        mapper.insert(&sample_po("r2", Some("q1"), "search", 1, "2026-07-20T10:01:00+00:00")).await.unwrap();
        mapper.insert(&sample_po("r3", Some("q2"), "main", 1, "2026-07-20T10:02:00+00:00")).await.unwrap();

        let deleted = mapper.delete_by_agent_type_and_quest_id("main", "q1").await.unwrap();
        assert_eq!(deleted, 1);

        let remaining = mapper.select_recent(100).await.unwrap();
        let mut ids: Vec<&str> = remaining.iter().map(|r| r.id.as_str()).collect();
        ids.sort();
        assert_eq!(ids, vec!["r2", "r3"], "其他 quest 与其他 agent_type 的记录不应被删除");
    }

    #[tokio::test]
    async fn test_insert_persists_parent_conversation_id() {
        let mapper = test_mapper().await;

        let mut po = sample_po("c1", Some("q1"), "local", 1, "2026-07-20T10:00:00+00:00");
        po.parent_conversation_id = Some("conv-main".to_string());
        mapper.insert(&po).await.unwrap();

        let rows = mapper.select_by_conversation_id("conv-c1").await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].parent_conversation_id.as_deref(), Some("conv-main"));
    }

    #[tokio::test]
    async fn test_delete_by_conversation_id_scopes_deletion() {
        let mapper = test_mapper().await;

        let mut child1 = sample_po("c1", Some("q1"), "local", 1, "2026-07-20T10:00:00+00:00");
        child1.conversation_id = Some("conv-child".to_string());
        let mut child2 = sample_po("c2", Some("q1"), "local", 2, "2026-07-20T10:01:00+00:00");
        child2.conversation_id = Some("conv-child".to_string());
        let mut other = sample_po("c3", Some("q1"), "local", 3, "2026-07-20T10:02:00+00:00");
        other.conversation_id = Some("conv-other".to_string());

        mapper.insert(&child1).await.unwrap();
        mapper.insert(&child2).await.unwrap();
        mapper.insert(&other).await.unwrap();

        let deleted = mapper.delete_by_conversation_id("conv-child").await.unwrap();
        assert_eq!(deleted, 2);

        let remaining = mapper.select_recent(100).await.unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, "c3", "其他会话的记录不应被删除");
    }

    #[tokio::test]
    async fn test_select_by_parent_conversation_id_returns_children() {
        let mapper = test_mapper().await;

        let mut child1 = sample_po("c1", Some("q1"), "local", 1, "2026-07-20T10:00:00+00:00");
        child1.parent_conversation_id = Some("conv-main".to_string());
        let mut child2 = sample_po("c2", Some("q1"), "local", 2, "2026-07-20T10:01:00+00:00");
        child2.parent_conversation_id = Some("conv-main".to_string());
        let mut grandchild = sample_po("c3", Some("q1"), "local", 3, "2026-07-20T10:02:00+00:00");
        grandchild.parent_conversation_id = Some("conv-c1".to_string());
        let main = sample_po("m1", Some("q1"), "main", 4, "2026-07-20T10:03:00+00:00");

        mapper.insert(&child1).await.unwrap();
        mapper.insert(&child2).await.unwrap();
        mapper.insert(&grandchild).await.unwrap();
        mapper.insert(&main).await.unwrap();

        let rows = mapper.select_by_parent_conversation_id("conv-main").await.unwrap();
        let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["c1", "c2"], "只应返回 conv-main 的直接子会话记录");

        let rows = mapper.select_by_parent_conversation_id("conv-c1").await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "c3");

        let rows = mapper.select_by_parent_conversation_id("conv-nonexist").await.unwrap();
        assert!(rows.is_empty(), "不存在的父会话不应命中");
    }

    #[tokio::test]
    async fn test_delete_since_scopes_quest_and_time() {
        let mapper = test_mapper().await;

        mapper.insert(&sample_po("r1", Some("q1"), "main", 1, "2026-07-20T09:00:00+00:00")).await.unwrap();
        mapper.insert(&sample_po("r2", Some("q1"), "main", 1, "2026-07-20T10:00:00+00:00")).await.unwrap();
        mapper.insert(&sample_po("r3", Some("q1"), "main", 1, "2026-07-20T11:00:00+00:00")).await.unwrap();
        mapper.insert(&sample_po("r4", Some("q2"), "main", 1, "2026-07-20T12:00:00+00:00")).await.unwrap();

        let deleted = mapper
            .delete_since("q1", "2026-07-20T10:00:00+00:00")
            .await
            .unwrap();
        assert_eq!(deleted, 2);

        let remaining = mapper.select_recent(100).await.unwrap();
        let mut ids: Vec<&str> = remaining.iter().map(|r| r.id.as_str()).collect();
        ids.sort();
        assert_eq!(ids, vec!["r1", "r4"], "边界时间之前及其他 quest 的记录不应被删除");
    }
}
