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
    async fn select_by_agent_id(&self, agent_id: &str, limit: i64) -> Result<Vec<RawMemoryPo>>;
    async fn select_by_ids(&self, agent_id: &str, ids: &[String]) -> Result<Vec<RawMemoryPo>>;
    async fn select_latest_by_conversation(&self, conversation_id: &str) -> Result<Option<RawMemoryPo>>;
    async fn select_by_conversation_id(&self, conversation_id: &str, agent_type: &str) -> Result<Vec<RawMemoryPo>>;
    async fn delete_by_agent_id(&self, agent_id: &str) -> Result<u64>;
    async fn select_not_summary(&self, agent_id: &str, agent_type: &str, limit: i64) -> Result<Vec<RawMemoryPo>>;
    async fn update_summary_status(&self, id: &str, is_summary: i64) -> Result<()>;
    /// 查询某 quest 下 create_time >= since 的记录 id 列表
    async fn select_ids_since(&self, agent_id: &str, quest_id: &str, since: &str) -> Result<Vec<String>>;
    /// 删除某 quest 下 create_time >= since 的记录，返回删除行数
    async fn delete_since(&self, agent_id: &str, quest_id: &str, since: &str) -> Result<u64>;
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
                    "INSERT INTO raw_memory (id, agent_id, upload_file_content, role, content, \
                     agent_type, conversation_id, input_token, cached_input_token, output_token, \
                     is_summary, sequence_no, workspace_id, quest_id, create_time) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                    rusqlite::params![
                        po.id,
                        po.agent_id,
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
                        po.workspace_id,
                        po.quest_id,
                        po.create_time,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn select_by_agent_id(&self, agent_id: &str, limit: i64) -> Result<Vec<RawMemoryPo>> {
        let agent_id = agent_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, agent_id, upload_file_content, role, content, agent_type, \
                     conversation_id, input_token, cached_input_token, output_token, is_summary, \
                     sequence_no, workspace_id, quest_id, create_time \
                     FROM raw_memory WHERE agent_id = ? ORDER BY sequence_no DESC LIMIT ?",
                )?;
                let rows = stmt.query_map(rusqlite::params![agent_id, limit], |row| {
                    Ok(RawMemoryPo {
                        id: row.get(0)?,
                        agent_id: row.get(1)?,
                        upload_file_content: row.get(2)?,
                        role: row.get(3)?,
                        content: row.get(4)?,
                        agent_type: row.get(5)?,
                        conversation_id: row.get(6)?,
                        input_token: row.get(7)?,
                        cached_input_token: row.get(8)?,
                        output_token: row.get(9)?,
                        is_summary: row.get(10)?,
                        sequence_no: row.get(11)?,
                        workspace_id: row.get(12)?,
                        quest_id: row.get(13)?,
                        create_time: row.get(14)?,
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
                    "SELECT id, agent_id, upload_file_content, role, content, agent_type, \
                     conversation_id, input_token, cached_input_token, output_token, is_summary, \
                     sequence_no, workspace_id, quest_id, create_time \
                     FROM raw_memory WHERE conversation_id = ? ORDER BY sequence_no DESC LIMIT 1",
                )?;
                let mut rows = stmt.query_map(rusqlite::params![conversation_id], |row| {
                    Ok(RawMemoryPo {
                        id: row.get(0)?,
                        agent_id: row.get(1)?,
                        upload_file_content: row.get(2)?,
                        role: row.get(3)?,
                        content: row.get(4)?,
                        agent_type: row.get(5)?,
                        conversation_id: row.get(6)?,
                        input_token: row.get(7)?,
                        cached_input_token: row.get(8)?,
                        output_token: row.get(9)?,
                        is_summary: row.get(10)?,
                        sequence_no: row.get(11)?,
                        workspace_id: row.get(12)?,
                        quest_id: row.get(13)?,
                        create_time: row.get(14)?,
                    })
                })?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn select_by_ids(&self, agent_id: &str, ids: &[String]) -> Result<Vec<RawMemoryPo>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let agent_id = agent_id.to_string();
        let ids = ids.to_vec();
        self.db
            .query(move |conn| {
                let placeholders = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
                let sql = format!(
                    "SELECT id, agent_id, upload_file_content, role, content, agent_type, \
                     conversation_id, input_token, cached_input_token, output_token, is_summary, \
                     sequence_no, workspace_id, quest_id, create_time \
                     FROM raw_memory WHERE agent_id = ? AND id IN ({}) ORDER BY sequence_no ASC",
                    placeholders
                );
                let mut stmt = conn.prepare(&sql)?;
                let mut params: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
                params.push(Box::new(agent_id.clone()));
                for id in &ids {
                    params.push(Box::new(id.clone()));
                }
                let param_refs: Vec<&dyn rusqlite::ToSql> = params.iter().map(|p| &**p).collect();
                let rows = stmt.query_map(param_refs.as_slice(), |row| {
                    Ok(RawMemoryPo {
                        id: row.get(0)?,
                        agent_id: row.get(1)?,
                        upload_file_content: row.get(2)?,
                        role: row.get(3)?,
                        content: row.get(4)?,
                        agent_type: row.get(5)?,
                        conversation_id: row.get(6)?,
                        input_token: row.get(7)?,
                        cached_input_token: row.get(8)?,
                        output_token: row.get(9)?,
                        is_summary: row.get(10)?,
                        sequence_no: row.get(11)?,
                        workspace_id: row.get(12)?,
                        quest_id: row.get(13)?,
                        create_time: row.get(14)?,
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
                let mut stmt = conn.prepare(
                    "SELECT id, agent_id, upload_file_content, role, content, agent_type, \
                     conversation_id, input_token, cached_input_token, output_token, is_summary, \
                     sequence_no, workspace_id, quest_id, create_time \
                     FROM raw_memory WHERE conversation_id = ? AND agent_type = ? ORDER BY sequence_no ASC",
                )?;
                let rows = stmt.query_map(rusqlite::params![conversation_id, agent_type], |row| {
                    Ok(RawMemoryPo {
                        id: row.get(0)?,
                        agent_id: row.get(1)?,
                        upload_file_content: row.get(2)?,
                        role: row.get(3)?,
                        content: row.get(4)?,
                        agent_type: row.get(5)?,
                        conversation_id: row.get(6)?,
                        input_token: row.get(7)?,
                        cached_input_token: row.get(8)?,
                        output_token: row.get(9)?,
                        is_summary: row.get(10)?,
                        sequence_no: row.get(11)?,
                        workspace_id: row.get(12)?,
                        quest_id: row.get(13)?,
                        create_time: row.get(14)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn delete_by_agent_id(&self, agent_id: &str) -> Result<u64> {
        let agent_id = agent_id.to_string();
        self.db
            .query(move |conn| {
                let rows = conn.execute(
                    "DELETE FROM raw_memory WHERE agent_id = ?",
                    rusqlite::params![agent_id],
                )?;
                Ok(rows as u64)
            })
            .await
    }

    async fn select_not_summary(&self, agent_id: &str, agent_type: &str, limit: i64) -> Result<Vec<RawMemoryPo>> {
        let agent_id = agent_id.to_string();
        let agent_type = agent_type.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, agent_id, upload_file_content, role, content, agent_type, \
                     conversation_id, input_token, cached_input_token, output_token, is_summary, \
                     sequence_no, workspace_id, quest_id, create_time \
                     FROM raw_memory WHERE agent_id = ? AND agent_type = ? AND is_summary = 0 \
                     ORDER BY sequence_no ASC LIMIT ?",
                )?;
                let rows = stmt.query_map(rusqlite::params![agent_id, agent_type, limit], |row| {
                    Ok(RawMemoryPo {
                        id: row.get(0)?,
                        agent_id: row.get(1)?,
                        upload_file_content: row.get(2)?,
                        role: row.get(3)?,
                        content: row.get(4)?,
                        agent_type: row.get(5)?,
                        conversation_id: row.get(6)?,
                        input_token: row.get(7)?,
                        cached_input_token: row.get(8)?,
                        output_token: row.get(9)?,
                        is_summary: row.get(10)?,
                        sequence_no: row.get(11)?,
                        workspace_id: row.get(12)?,
                        quest_id: row.get(13)?,
                        create_time: row.get(14)?,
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

    async fn select_ids_since(&self, agent_id: &str, quest_id: &str, since: &str) -> Result<Vec<String>> {
        let agent_id = agent_id.to_string();
        let quest_id = quest_id.to_string();
        let since = since.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id FROM raw_memory \
                     WHERE agent_id = ? AND quest_id = ? AND create_time >= ?",
                )?;
                let rows = stmt.query_map(rusqlite::params![agent_id, quest_id, since], |row| {
                    row.get::<_, String>(0)
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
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
                    "DELETE FROM raw_memory \
                     WHERE agent_id = ? AND quest_id = ? AND create_time >= ?",
                    rusqlite::params![agent_id, quest_id, since],
                )?;
                Ok(rows as u64)
            })
            .await
    }
}
