//! 短期记忆 Mapper

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::ShortTermMemoryPo;
use crate::error::{Result, StorageError};

const SELECT_COLUMNS: &str = "id, agent_id, role, content, agent_type, \
     conversation_id, parent_conversation_id, input_token, cached_input_token, output_token, \
     sequence_no, workspace_id, quest_id, create_time";

fn row_to_po(row: &rusqlite::Row) -> rusqlite::Result<ShortTermMemoryPo> {
    Ok(ShortTermMemoryPo {
        id: row.get(0)?,
        agent_id: row.get(1)?,
        role: row.get(2)?,
        content: row.get(3)?,
        agent_type: row.get(4)?,
        conversation_id: row.get(5)?,
        parent_conversation_id: row.get(6)?,
        input_token: row.get(7)?,
        cached_input_token: row.get(8)?,
        output_token: row.get(9)?,
        sequence_no: row.get(10)?,
        workspace_id: row.get(11)?,
        quest_id: row.get(12)?,
        create_time: row.get(13)?,
    })
}

/// 短期记忆 Mapper trait
#[async_trait]
pub trait ShortTermMemoryMapper: Send + Sync {
    async fn insert(&self, po: &ShortTermMemoryPo) -> Result<()>;
    async fn select_by_agent_id(&self, agent_id: &str, limit: i64) -> Result<Vec<ShortTermMemoryPo>>;
    async fn select_by_agent_id_and_quest_id(
        &self,
        agent_id: &str,
        quest_id: &str,
        limit: i64,
    ) -> Result<Vec<ShortTermMemoryPo>>;
    async fn select_by_conversation_id(
        &self,
        agent_id: &str,
        conversation_id: &str,
    ) -> Result<Vec<ShortTermMemoryPo>>;
    async fn select_by_parent_conversation_id(
        &self,
        agent_id: &str,
        parent_conversation_id: &str,
    ) -> Result<Vec<ShortTermMemoryPo>>;
    async fn delete_by_agent_id(&self, agent_id: &str) -> Result<u64>;
    async fn delete_by_quest_id(&self, quest_id: &str) -> Result<u64>;
    async fn delete_by_conversation_id(&self, agent_id: &str, conversation_id: &str) -> Result<u64>;
    async fn delete_sub_agent_memory(&self, agent_id: &str, agent_type: &str) -> Result<u64>;
    async fn delete_by_agent_type_and_quest_id(
        &self,
        agent_id: &str,
        agent_type: &str,
        quest_id: &str,
    ) -> Result<u64>;
    /// 删除某 quest 下 create_time >= since 的记录，返回删除行数
    async fn delete_since(&self, agent_id: &str, quest_id: &str, since: &str) -> Result<u64>;
    /// 在事务中删除指定智能体类型的短期记忆并批量写入新记录
    async fn replace_by_agent_type(
        &self,
        agent_id: &str,
        quest_id: Option<&str>,
        agent_type: &str,
        pos: &[ShortTermMemoryPo],
    ) -> Result<()>;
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
                    "INSERT INTO short_term_memory (id, agent_id, role, \
                     content, agent_type, conversation_id, parent_conversation_id, input_token, \
                     cached_input_token, output_token, sequence_no, workspace_id, \
                     quest_id, create_time) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                    rusqlite::params![
                        po.id,
                        po.agent_id,
                        po.role,
                        po.content,
                        po.agent_type,
                        po.conversation_id,
                        po.parent_conversation_id,
                        po.input_token,
                        po.cached_input_token,
                        po.output_token,
                        po.sequence_no,
                        po.workspace_id,
                        po.quest_id,
                        po.create_time,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn select_by_agent_id(&self, agent_id: &str, limit: i64) -> Result<Vec<ShortTermMemoryPo>> {
        let agent_id = agent_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} \
                     FROM short_term_memory WHERE agent_id = ? ORDER BY create_time DESC, rowid DESC LIMIT ?"
                ))?;
                let rows = stmt.query_map(rusqlite::params![agent_id, limit], row_to_po)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_by_agent_id_and_quest_id(
        &self,
        agent_id: &str,
        quest_id: &str,
        limit: i64,
    ) -> Result<Vec<ShortTermMemoryPo>> {
        let agent_id = agent_id.to_string();
        let quest_id = quest_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} \
                     FROM short_term_memory WHERE agent_id = ? AND quest_id = ? \
                     ORDER BY create_time DESC, rowid DESC LIMIT ?"
                ))?;
                let rows = stmt.query_map(rusqlite::params![agent_id, quest_id, limit], row_to_po)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_by_conversation_id(
        &self,
        agent_id: &str,
        conversation_id: &str,
    ) -> Result<Vec<ShortTermMemoryPo>> {
        let agent_id = agent_id.to_string();
        let conversation_id = conversation_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} \
                     FROM short_term_memory \
                     WHERE agent_id = ? AND conversation_id = ? \
                     ORDER BY sequence_no ASC"
                ))?;
                let rows = stmt.query_map(rusqlite::params![agent_id, conversation_id], row_to_po)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_by_parent_conversation_id(
        &self,
        agent_id: &str,
        parent_conversation_id: &str,
    ) -> Result<Vec<ShortTermMemoryPo>> {
        let agent_id = agent_id.to_string();
        let parent_conversation_id = parent_conversation_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} \
                     FROM short_term_memory \
                     WHERE agent_id = ? AND parent_conversation_id = ? \
                     ORDER BY sequence_no ASC"
                ))?;
                let rows = stmt.query_map(
                    rusqlite::params![agent_id, parent_conversation_id],
                    row_to_po,
                )?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn delete_by_agent_id(&self, agent_id: &str) -> Result<u64> {
        let agent_id = agent_id.to_string();
        self.db
            .query(move |conn| {
                let rows = conn.execute(
                    "DELETE FROM short_term_memory WHERE agent_id = ?",
                    rusqlite::params![agent_id],
                )?;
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

    async fn delete_by_conversation_id(&self, agent_id: &str, conversation_id: &str) -> Result<u64> {
        let agent_id = agent_id.to_string();
        let conversation_id = conversation_id.to_string();
        self.db
            .query(move |conn| {
                let rows = conn.execute(
                    "DELETE FROM short_term_memory WHERE agent_id = ? AND conversation_id = ?",
                    rusqlite::params![agent_id, conversation_id],
                )?;
                Ok(rows as u64)
            })
            .await
    }

    async fn delete_sub_agent_memory(&self, agent_id: &str, agent_type: &str) -> Result<u64> {
        let agent_id = agent_id.to_string();
        let agent_type = agent_type.to_string();
        self.db
            .query(move |conn| {
                let rows = conn.execute(
                    "DELETE FROM short_term_memory WHERE agent_id = ? AND agent_type = ?",
                    rusqlite::params![agent_id, agent_type],
                )?;
                Ok(rows as u64)
            })
            .await
    }

    async fn delete_by_agent_type_and_quest_id(
        &self,
        agent_id: &str,
        agent_type: &str,
        quest_id: &str,
    ) -> Result<u64> {
        let agent_id = agent_id.to_string();
        let agent_type = agent_type.to_string();
        let quest_id = quest_id.to_string();
        self.db
            .query(move |conn| {
                let rows = conn.execute(
                    "DELETE FROM short_term_memory WHERE agent_id = ? AND agent_type = ? AND quest_id = ?",
                    rusqlite::params![agent_id, agent_type, quest_id],
                )?;
                Ok(rows as u64)
            })
            .await
    }

    async fn delete_since(&self, agent_id: &str, quest_id: &str, since: &str) -> Result<u64> {
        let agent_id = agent_id.to_string();
        let quest_id = quest_id.to_string();
        let since = since.to_string();
        self.db
            .query(move |conn| {
                let rows = conn.execute(
                    "DELETE FROM short_term_memory \
                     WHERE agent_id = ? AND quest_id = ? AND create_time >= ?",
                    rusqlite::params![agent_id, quest_id, since],
                )?;
                Ok(rows as u64)
            })
            .await
    }

    async fn replace_by_agent_type(
        &self,
        agent_id: &str,
        quest_id: Option<&str>,
        agent_type: &str,
        pos: &[ShortTermMemoryPo],
    ) -> Result<()> {
        let agent_id = agent_id.to_string();
        let quest_id = quest_id.map(|s| s.to_string());
        let agent_type = agent_type.to_string();
        let pos: Vec<ShortTermMemoryPo> = pos.to_vec();
        self.db
            .query(move |conn| {
                conn.execute_batch("BEGIN IMMEDIATE;")?;

                let rows = if let Some(ref qid) = quest_id {
                    conn.execute(
                        "DELETE FROM short_term_memory WHERE agent_id = ? AND agent_type = ? AND quest_id = ?",
                        rusqlite::params![agent_id, agent_type, qid],
                    )?
                } else {
                    conn.execute(
                        "DELETE FROM short_term_memory WHERE agent_id = ? AND agent_type = ?",
                        rusqlite::params![agent_id, agent_type],
                    )?
                };

                let mut stmt = conn.prepare(
                    "INSERT INTO short_term_memory (id, agent_id, role, \
                     content, agent_type, conversation_id, parent_conversation_id, input_token, \
                     cached_input_token, output_token, sequence_no, workspace_id, \
                     quest_id, create_time) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                )?;
                for po in &pos {
                    stmt.execute(rusqlite::params![
                        po.id,
                        po.agent_id,
                        po.role,
                        po.content,
                        po.agent_type,
                        po.conversation_id,
                        po.parent_conversation_id,
                        po.input_token,
                        po.cached_input_token,
                        po.output_token,
                        po.sequence_no,
                        po.workspace_id,
                        po.quest_id,
                        po.create_time,
                    ])?;
                }
                drop(stmt);

                conn.execute_batch("COMMIT;")?;
                tracing::info!(
                    "短期记忆替换完成: agent_id={}, agent_type={}, deleted={}, inserted={}",
                    agent_id,
                    agent_type,
                    rows,
                    pos.len()
                );
                Ok(())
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
                    agent_id VARCHAR(60) NOT NULL DEFAULT 'default',
                    role VARCHAR(30) NOT NULL DEFAULT 'ai',
                    content TEXT,
                    agent_type VARCHAR(30) NOT NULL DEFAULT 'main',
                    conversation_id VARCHAR(60),
                    parent_conversation_id VARCHAR(60),
                    input_token INTEGER DEFAULT 0,
                    cached_input_token INTEGER DEFAULT 0,
                    output_token INTEGER DEFAULT 0,
                    sequence_no INTEGER DEFAULT 0,
                    workspace_id VARCHAR(60),
                    quest_id VARCHAR(60),
                    create_time DATETIME DEFAULT CURRENT_TIMESTAMP
                )",
            )?;
            Ok(())
        })
        .await
        .unwrap();
        ShortTermMemoryMapperImpl::new(db)
    }

    fn sample_po(id: &str, agent_id: &str, quest_id: Option<&str>, agent_type: &str, seq: i32, create_time: &str) -> ShortTermMemoryPo {
        ShortTermMemoryPo {
            id: id.to_string(),
            agent_id: agent_id.to_string(),
            role: "user".to_string(),
            content: Some(format!("content-{id}")),
            agent_type: agent_type.to_string(),
            conversation_id: Some(format!("conv-{id}")),
            parent_conversation_id: None,
            input_token: 0,
            cached_input_token: 0,
            output_token: 0,
            sequence_no: seq,
            workspace_id: Some("ws1".to_string()),
            quest_id: quest_id.map(|s| s.to_string()),
            create_time: Some(create_time.to_string()),
        }
    }

    #[tokio::test]
    async fn test_select_by_agent_id_and_quest_id_isolates_quests() {
        let mapper = test_mapper().await;

        mapper.insert(&sample_po("r1", "a1", Some("q1"), "main", 1, "2026-07-20T10:00:00+00:00")).await.unwrap();
        mapper.insert(&sample_po("r2", "a1", Some("q1"), "main", 1, "2026-07-20T11:00:00+00:00")).await.unwrap();
        mapper.insert(&sample_po("r3", "a1", Some("q2"), "main", 1, "2026-07-20T12:00:00+00:00")).await.unwrap();
        mapper.insert(&sample_po("r4", "a2", Some("q1"), "main", 1, "2026-07-20T13:00:00+00:00")).await.unwrap();

        let rows = mapper.select_by_agent_id_and_quest_id("a1", "q1", 100).await.unwrap();
        let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["r2", "r1"], "只应返回 a1+q1 的记录，且按 create_time 倒序");

        let rows = mapper.select_by_agent_id_and_quest_id("a1", "q2", 100).await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "r3");
    }

    #[tokio::test]
    async fn test_select_by_agent_id_orders_by_create_time_not_sequence_no() {
        let mapper = test_mapper().await;

        // sequence_no 每次提问从 1 重新计数，会与历史记录冲突；
        // 读取必须按 create_time 排序，保证时序正确
        mapper.insert(&sample_po("old", "a1", Some("q1"), "main", 1, "2026-07-20T10:00:00+00:00")).await.unwrap();
        mapper.insert(&sample_po("new", "a1", Some("q1"), "main", 1, "2026-07-20T11:00:00+00:00")).await.unwrap();

        let rows = mapper.select_by_agent_id("a1", 100).await.unwrap();
        let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["new", "old"]);
    }

    #[tokio::test]
    async fn test_delete_by_agent_type_and_quest_id_scopes_deletion() {
        let mapper = test_mapper().await;

        mapper.insert(&sample_po("r1", "a1", Some("q1"), "main", 1, "2026-07-20T10:00:00+00:00")).await.unwrap();
        mapper.insert(&sample_po("r2", "a1", Some("q1"), "search", 1, "2026-07-20T10:01:00+00:00")).await.unwrap();
        mapper.insert(&sample_po("r3", "a1", Some("q2"), "main", 1, "2026-07-20T10:02:00+00:00")).await.unwrap();

        let deleted = mapper.delete_by_agent_type_and_quest_id("a1", "main", "q1").await.unwrap();
        assert_eq!(deleted, 1);

        let remaining = mapper.select_by_agent_id("a1", 100).await.unwrap();
        let mut ids: Vec<&str> = remaining.iter().map(|r| r.id.as_str()).collect();
        ids.sort();
        assert_eq!(ids, vec!["r2", "r3"], "其他 quest 与其他 agent_type 的记录不应被删除");
    }

    #[tokio::test]
    async fn test_insert_persists_parent_conversation_id() {
        let mapper = test_mapper().await;

        let mut po = sample_po("c1", "a1", Some("q1"), "local", 1, "2026-07-20T10:00:00+00:00");
        po.parent_conversation_id = Some("conv-main".to_string());
        mapper.insert(&po).await.unwrap();

        let rows = mapper.select_by_conversation_id("a1", "conv-c1").await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].parent_conversation_id.as_deref(), Some("conv-main"));
    }

    #[tokio::test]
    async fn test_delete_by_conversation_id_scopes_deletion() {
        let mapper = test_mapper().await;

        let mut child1 = sample_po("c1", "a1", Some("q1"), "local", 1, "2026-07-20T10:00:00+00:00");
        child1.conversation_id = Some("conv-child".to_string());
        let mut child2 = sample_po("c2", "a1", Some("q1"), "local", 2, "2026-07-20T10:01:00+00:00");
        child2.conversation_id = Some("conv-child".to_string());
        let mut other = sample_po("c3", "a1", Some("q1"), "local", 3, "2026-07-20T10:02:00+00:00");
        other.conversation_id = Some("conv-other".to_string());
        let mut other_agent = sample_po("c4", "a2", Some("q1"), "local", 4, "2026-07-20T10:03:00+00:00");
        other_agent.conversation_id = Some("conv-child".to_string());

        mapper.insert(&child1).await.unwrap();
        mapper.insert(&child2).await.unwrap();
        mapper.insert(&other).await.unwrap();
        mapper.insert(&other_agent).await.unwrap();

        let deleted = mapper.delete_by_conversation_id("a1", "conv-child").await.unwrap();
        assert_eq!(deleted, 2);

        let remaining = mapper.select_by_agent_id("a1", 100).await.unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, "c3", "其他会话的记录不应被删除");

        let other_agent_rows = mapper.select_by_agent_id("a2", 100).await.unwrap();
        assert_eq!(other_agent_rows.len(), 1, "其他 agent 的同 conversation_id 记录不应被删除");
    }

    #[tokio::test]
    async fn test_select_by_parent_conversation_id_returns_children() {
        let mapper = test_mapper().await;

        let mut child1 = sample_po("c1", "a1", Some("q1"), "local", 1, "2026-07-20T10:00:00+00:00");
        child1.parent_conversation_id = Some("conv-main".to_string());
        let mut child2 = sample_po("c2", "a1", Some("q1"), "local", 2, "2026-07-20T10:01:00+00:00");
        child2.parent_conversation_id = Some("conv-main".to_string());
        let mut grandchild = sample_po("c3", "a1", Some("q1"), "local", 3, "2026-07-20T10:02:00+00:00");
        grandchild.parent_conversation_id = Some("conv-c1".to_string());
        let main = sample_po("m1", "a1", Some("q1"), "main", 4, "2026-07-20T10:03:00+00:00");

        mapper.insert(&child1).await.unwrap();
        mapper.insert(&child2).await.unwrap();
        mapper.insert(&grandchild).await.unwrap();
        mapper.insert(&main).await.unwrap();

        let rows = mapper.select_by_parent_conversation_id("a1", "conv-main").await.unwrap();
        let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["c1", "c2"], "只应返回 conv-main 的直接子会话记录");

        let rows = mapper.select_by_parent_conversation_id("a1", "conv-c1").await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "c3");

        let rows = mapper.select_by_parent_conversation_id("a2", "conv-main").await.unwrap();
        assert!(rows.is_empty(), "其他 agent 不应命中");
    }

    #[tokio::test]
    async fn test_delete_since_scopes_quest_and_time() {
        let mapper = test_mapper().await;

        mapper.insert(&sample_po("r1", "a1", Some("q1"), "main", 1, "2026-07-20T09:00:00+00:00")).await.unwrap();
        mapper.insert(&sample_po("r2", "a1", Some("q1"), "main", 1, "2026-07-20T10:00:00+00:00")).await.unwrap();
        mapper.insert(&sample_po("r3", "a1", Some("q1"), "main", 1, "2026-07-20T11:00:00+00:00")).await.unwrap();
        mapper.insert(&sample_po("r4", "a1", Some("q2"), "main", 1, "2026-07-20T12:00:00+00:00")).await.unwrap();
        mapper.insert(&sample_po("r5", "a2", Some("q1"), "main", 1, "2026-07-20T12:00:00+00:00")).await.unwrap();

        let deleted = mapper
            .delete_since("a1", "q1", "2026-07-20T10:00:00+00:00")
            .await
            .unwrap();
        assert_eq!(deleted, 2);

        let remaining = mapper.select_by_agent_id("a1", 100).await.unwrap();
        let mut ids: Vec<&str> = remaining.iter().map(|r| r.id.as_str()).collect();
        ids.sort();
        assert_eq!(ids, vec!["r1", "r4"], "边界时间之前及其他 quest 的记录不应被删除");

        let other_agent = mapper.select_by_agent_id("a2", 100).await.unwrap();
        assert_eq!(other_agent.len(), 1, "其他 agent 的记录不应被删除");
    }
}
