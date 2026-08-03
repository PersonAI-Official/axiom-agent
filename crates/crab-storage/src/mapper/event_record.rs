//! 事件记录 Mapper

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::EventRecordPo;
use crate::error::{Result, StorageError};

/// 事件记录 Mapper trait
#[async_trait]
pub trait EventRecordMapper: Send + Sync {
    async fn insert(&self, po: &EventRecordPo) -> Result<()>;
    async fn select_by_workspace(
        &self,
        agent_id: &str,
        workspace_id: &str,
        quest_id: &str,
        limit: i64,
    ) -> Result<Vec<EventRecordPo>>;
    async fn select_by_conversation_id(
        &self,
        agent_id: &str,
        conversation_id: &str,
    ) -> Result<Vec<EventRecordPo>>;

    /// 按 quest_id 查询事件记录（移动端中继历史消息加载）
    ///
    /// 过滤 memory / ontology / skill 类事件，按 create_time DESC + sequence_no DESC 排序。
    /// 调用方需反转为正序后重放 AGUI 事件。
    async fn select_by_quest_id(
        &self,
        quest_id: &str,
        limit: i64,
    ) -> Result<Vec<EventRecordPo>>;

    /// 按 quest_id 游标查询事件记录（移动端中继历史消息加载）
    ///
    /// 只返回 sequence_no 小于 before_seq 的事件（更旧的历史），
    /// 按 sequence_no DESC 排序，规避 offset 分页在新事件写入时的漂移。
    async fn select_by_quest_id_before(
        &self,
        quest_id: &str,
        before_seq: i64,
        limit: i64,
    ) -> Result<Vec<EventRecordPo>>;

    /// 按 quest_id 查询主智能体事件（排除子智能体事件）
    ///
    /// 过滤 memory / ontology / skill 类事件，并按 payload 是否携带 subAgent 字段
    /// 排除子智能体事件（子智能体执行记录经 ops_sub_agent_history 分页加载，
    /// 避免一次性加载过多事件拖慢主智能体历史回放）。
    /// 按 create_time DESC + sequence_no DESC 排序，调用方需反转为正序后重放 AGUI 事件。
    async fn select_main_by_quest_id(&self, quest_id: &str, limit: i64) -> Result<Vec<EventRecordPo>>;

    /// 按 quest_id 游标查询子智能体事件（分页加载子智能体执行记录）
    ///
    /// 只返回 payload 携带 subAgent 字段的事件，sequence_no < before_seq 的更旧事件，
    /// 按 sequence_no DESC 排序（调用方反转为正序后按 invocationId 聚合成执行卡片）。
    /// 排除后置维护链（long_memory/ontology/skill_refiner，会话结束后台任务，
    /// 不展示到对话页面）。调用方可传 limit+1 判断是否有更多页（返回行数 > limit 即 has_more）。
    async fn select_sub_agent_by_quest_id_before(
        &self,
        quest_id: &str,
        before_seq: i64,
        limit: i64,
    ) -> Result<Vec<EventRecordPo>>;

    /// 查询存在 RUN_SUSPENDED 事件的会话（agent_id, conversation_id）去重列表
    ///
    /// 重启恢复扫描的候选定位：RUN_SUSPENDED 的 Custom 事件 payload 含 `"name":"RUN_SUSPENDED"`。
    async fn select_distinct_suspended_conversations(&self) -> Result<Vec<(String, String)>>;

    /// 查询指定会话最早的 create_time（删除对话的边界时间定位）
    async fn select_min_create_time_by_conversation(
        &self,
        agent_id: &str,
        conversation_id: &str,
    ) -> Result<Option<String>>;

    /// 查询某 quest 下 create_time >= since 的去重 conversation_id 列表
    async fn select_distinct_conversation_ids_since(
        &self,
        agent_id: &str,
        quest_id: &str,
        since: &str,
    ) -> Result<Vec<String>>;

    /// 删除某 quest 下 create_time >= since 的事件记录，返回删除行数
    async fn delete_since(&self, agent_id: &str, quest_id: &str, since: &str) -> Result<u64>;
}

/// 事件记录 Mapper 实现
pub struct EventRecordMapperImpl {
    db: Arc<DbPool>,
}

impl EventRecordMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl EventRecordMapper for EventRecordMapperImpl {
    async fn insert(&self, po: &EventRecordPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO event_record (id, agent_id, event_type, agent_type, \
                     conversation_id, agent_phase, visibility, payload, sequence_no, \
                     workspace_id, quest_id, create_time) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                    rusqlite::params![
                        po.id,
                        po.agent_id,
                        po.event_type,
                        po.agent_type,
                        po.conversation_id,
                        po.agent_phase,
                        po.visibility,
                        po.payload,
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

    async fn select_by_workspace(
        &self,
        agent_id: &str,
        workspace_id: &str,
        quest_id: &str,
        limit: i64,
    ) -> Result<Vec<EventRecordPo>> {
        let agent_id = agent_id.to_string();
        let workspace_id = workspace_id.to_string();
        let quest_id = quest_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, agent_id, event_type, agent_type, conversation_id, agent_phase, \
                     visibility, payload, sequence_no, workspace_id, quest_id, create_time \
                     FROM event_record WHERE agent_id = ? AND workspace_id = ? AND quest_id = ? \
                     AND agent_type NOT IN ('memory', 'ontology', 'skill')
                     ORDER BY create_time DESC, sequence_no DESC LIMIT ?",
                )?;
                let rows = stmt.query_map(
                    rusqlite::params![agent_id, workspace_id, quest_id, limit],
                    |row| {
                        Ok(EventRecordPo {
                            id: row.get(0)?,
                            agent_id: row.get(1)?,
                            event_type: row.get(2)?,
                            agent_type: row.get(3)?,
                            conversation_id: row.get(4)?,
                            agent_phase: row.get(5)?,
                            visibility: row.get(6)?,
                            payload: row.get(7)?,
                            sequence_no: row.get(8)?,
                            workspace_id: row.get(9)?,
                            quest_id: row.get(10)?,
                            create_time: row.get(11)?,
                        })
                    },
                )?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_by_conversation_id(
        &self,
        agent_id: &str,
        conversation_id: &str,
    ) -> Result<Vec<EventRecordPo>> {
        let agent_id = agent_id.to_string();
        let conversation_id = conversation_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, agent_id, event_type, agent_type, conversation_id, agent_phase, \
                     visibility, payload, sequence_no, workspace_id, quest_id, create_time \
                     FROM event_record WHERE agent_id = ? AND conversation_id = ? \
                     ORDER BY sequence_no ASC",
                )?;
                let rows = stmt.query_map(rusqlite::params![agent_id, conversation_id], |row| {
                    Ok(EventRecordPo {
                        id: row.get(0)?,
                        agent_id: row.get(1)?,
                        event_type: row.get(2)?,
                        agent_type: row.get(3)?,
                        conversation_id: row.get(4)?,
                        agent_phase: row.get(5)?,
                        visibility: row.get(6)?,
                        payload: row.get(7)?,
                        sequence_no: row.get(8)?,
                        workspace_id: row.get(9)?,
                        quest_id: row.get(10)?,
                        create_time: row.get(11)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_by_quest_id(
        &self,
        quest_id: &str,
        limit: i64,
    ) -> Result<Vec<EventRecordPo>> {
        let quest_id = quest_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, agent_id, event_type, agent_type, conversation_id, agent_phase, \
                     visibility, payload, sequence_no, workspace_id, quest_id, create_time \
                     FROM event_record WHERE quest_id = ? \
                     AND agent_type NOT IN ('memory', 'ontology', 'skill') \
                     ORDER BY create_time DESC, sequence_no DESC LIMIT ?",
                )?;
                let rows = stmt.query_map(rusqlite::params![quest_id, limit], |row| {
                    Ok(EventRecordPo {
                        id: row.get(0)?,
                        agent_id: row.get(1)?,
                        event_type: row.get(2)?,
                        agent_type: row.get(3)?,
                        conversation_id: row.get(4)?,
                        agent_phase: row.get(5)?,
                        visibility: row.get(6)?,
                        payload: row.get(7)?,
                        sequence_no: row.get(8)?,
                        workspace_id: row.get(9)?,
                        quest_id: row.get(10)?,
                        create_time: row.get(11)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_by_quest_id_before(
        &self,
        quest_id: &str,
        before_seq: i64,
        limit: i64,
    ) -> Result<Vec<EventRecordPo>> {
        let quest_id = quest_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, agent_id, event_type, agent_type, conversation_id, agent_phase, \
                     visibility, payload, sequence_no, workspace_id, quest_id, create_time \
                     FROM event_record WHERE quest_id = ? AND sequence_no < ? \
                     AND agent_type NOT IN ('memory', 'ontology', 'skill') \
                     ORDER BY sequence_no DESC LIMIT ?",
                )?;
                let rows = stmt.query_map(rusqlite::params![quest_id, before_seq, limit], |row| {
                    Ok(EventRecordPo {
                        id: row.get(0)?,
                        agent_id: row.get(1)?,
                        event_type: row.get(2)?,
                        agent_type: row.get(3)?,
                        conversation_id: row.get(4)?,
                        agent_phase: row.get(5)?,
                        visibility: row.get(6)?,
                        payload: row.get(7)?,
                        sequence_no: row.get(8)?,
                        workspace_id: row.get(9)?,
                        quest_id: row.get(10)?,
                        create_time: row.get(11)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_main_by_quest_id(&self, quest_id: &str, limit: i64) -> Result<Vec<EventRecordPo>> {
        let quest_id = quest_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, agent_id, event_type, agent_type, conversation_id, agent_phase, \
                     visibility, payload, sequence_no, workspace_id, quest_id, create_time \
                     FROM event_record WHERE quest_id = ? \
                     AND agent_type NOT IN ('memory', 'ontology', 'skill') \
                     AND json_extract(payload, '$.subAgent') IS NULL \
                     ORDER BY create_time DESC, sequence_no DESC LIMIT ?",
                )?;
                let rows = stmt.query_map(rusqlite::params![quest_id, limit], |row| {
                    Ok(EventRecordPo {
                        id: row.get(0)?,
                        agent_id: row.get(1)?,
                        event_type: row.get(2)?,
                        agent_type: row.get(3)?,
                        conversation_id: row.get(4)?,
                        agent_phase: row.get(5)?,
                        visibility: row.get(6)?,
                        payload: row.get(7)?,
                        sequence_no: row.get(8)?,
                        workspace_id: row.get(9)?,
                        quest_id: row.get(10)?,
                        create_time: row.get(11)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_sub_agent_by_quest_id_before(
        &self,
        quest_id: &str,
        before_seq: i64,
        limit: i64,
    ) -> Result<Vec<EventRecordPo>> {
        let quest_id = quest_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, agent_id, event_type, agent_type, conversation_id, agent_phase, \
                     visibility, payload, sequence_no, workspace_id, quest_id, create_time \
                     FROM event_record WHERE quest_id = ? AND sequence_no < ? \
                     AND json_extract(payload, '$.subAgent') IS NOT NULL \
                     AND COALESCE(json_extract(payload, '$.subAgent.subAgentId'), '') \
                         NOT IN ('long_memory', 'ontology', 'skill_refiner') \
                     ORDER BY sequence_no DESC LIMIT ?",
                )?;
                let rows = stmt.query_map(
                    rusqlite::params![quest_id, before_seq, limit],
                    |row| {
                        Ok(EventRecordPo {
                            id: row.get(0)?,
                            agent_id: row.get(1)?,
                            event_type: row.get(2)?,
                            agent_type: row.get(3)?,
                            conversation_id: row.get(4)?,
                            agent_phase: row.get(5)?,
                            visibility: row.get(6)?,
                            payload: row.get(7)?,
                            sequence_no: row.get(8)?,
                            workspace_id: row.get(9)?,
                            quest_id: row.get(10)?,
                            create_time: row.get(11)?,
                        })
                    },
                )?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_distinct_suspended_conversations(&self) -> Result<Vec<(String, String)>> {
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT DISTINCT agent_id, conversation_id FROM event_record \
                     WHERE event_type = 'CUSTOM' AND conversation_id IS NOT NULL \
                     AND payload LIKE '%RUN_SUSPENDED%'",
                )?;
                let rows = stmt.query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_min_create_time_by_conversation(
        &self,
        agent_id: &str,
        conversation_id: &str,
    ) -> Result<Option<String>> {
        let agent_id = agent_id.to_string();
        let conversation_id = conversation_id.to_string();
        self.db
            .query(move |conn| {
                let min_time: Option<String> = conn.query_row(
                    "SELECT MIN(create_time) FROM event_record \
                     WHERE agent_id = ? AND conversation_id = ?",
                    rusqlite::params![agent_id, conversation_id],
                    |row| row.get(0),
                )?;
                Ok(min_time)
            })
            .await
    }

    async fn select_distinct_conversation_ids_since(
        &self,
        agent_id: &str,
        quest_id: &str,
        since: &str,
    ) -> Result<Vec<String>> {
        let agent_id = agent_id.to_string();
        let quest_id = quest_id.to_string();
        let since = since.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT DISTINCT conversation_id FROM event_record \
                     WHERE agent_id = ? AND quest_id = ? AND create_time >= ? \
                     AND conversation_id IS NOT NULL",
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
                    "DELETE FROM event_record \
                     WHERE agent_id = ? AND quest_id = ? AND create_time >= ?",
                    rusqlite::params![agent_id, quest_id, since],
                )?;
                Ok(rows as u64)
            })
            .await
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    async fn test_mapper() -> EventRecordMapperImpl {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            conn.execute_batch(
                "CREATE TABLE event_record (
                    id VARCHAR(60) PRIMARY KEY,
                    agent_id VARCHAR(60) NOT NULL DEFAULT 'default',
                    event_type VARCHAR(60) NOT NULL,
                    agent_type VARCHAR(30) NOT NULL DEFAULT 'main',
                    conversation_id VARCHAR(60),
                    agent_phase VARCHAR(30),
                    visibility VARCHAR(30),
                    payload TEXT,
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
        EventRecordMapperImpl::new(db)
    }

    fn sample_po(id: &str, agent_id: &str, conversation_id: &str, seq: i32) -> EventRecordPo {
        EventRecordPo {
            id: id.to_string(),
            agent_id: agent_id.to_string(),
            event_type: "CUSTOM".to_string(),
            agent_type: "main".to_string(),
            conversation_id: Some(conversation_id.to_string()),
            agent_phase: None,
            visibility: None,
            payload: Some(format!("{{\"seq\":{}}}", seq)),
            sequence_no: seq as i64,
            workspace_id: Some("ws1".to_string()),
            quest_id: Some("q1".to_string()),
            create_time: None,
        }
    }

    #[tokio::test]
    async fn test_select_by_conversation_id_scopes_and_orders() {
        let mapper = test_mapper().await;

        mapper.insert(&sample_po("e1", "a1", "conv-1", 1)).await.unwrap();
        mapper.insert(&sample_po("e2", "a1", "conv-1", 2)).await.unwrap();
        mapper.insert(&sample_po("e3", "a1", "conv-2", 3)).await.unwrap();
        mapper.insert(&sample_po("e4", "a2", "conv-1", 4)).await.unwrap();

        let rows = mapper.select_by_conversation_id("a1", "conv-1").await.unwrap();
        let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["e1", "e2"], "只应返回 a1+conv-1 的记录且按 sequence_no 升序");
    }

    #[tokio::test]
    async fn test_select_distinct_suspended_conversations() {
        let mapper = test_mapper().await;

        let mut suspended = sample_po("e1", "a1", "conv-main", 1);
        suspended.payload = Some("{\"type\":\"CUSTOM\",\"name\":\"RUN_SUSPENDED\",\"value\":{}}".to_string());
        let mut suspended_other_agent = sample_po("e2", "a2", "conv-main", 2);
        suspended_other_agent.payload = suspended.payload.clone();
        let normal = sample_po("e3", "a1", "conv-normal", 3);

        mapper.insert(&suspended).await.unwrap();
        mapper.insert(&suspended_other_agent).await.unwrap();
        mapper.insert(&normal).await.unwrap();
        // 重复插入同会话事件，校验去重
        let mut dup = sample_po("e4", "a1", "conv-main", 4);
        dup.payload = suspended.payload.clone();
        mapper.insert(&dup).await.unwrap();

        let mut pairs = mapper.select_distinct_suspended_conversations().await.unwrap();
        pairs.sort();
        assert_eq!(
            pairs,
            vec![
                ("a1".to_string(), "conv-main".to_string()),
                ("a2".to_string(), "conv-main".to_string()),
            ],
            "只应返回含 RUN_SUSPENDED 事件的会话且按 (agent_id, conversation_id) 去重"
        );
    }

    fn sample_po_at(id: &str, agent_id: &str, quest_id: &str, conversation_id: &str, create_time: &str) -> EventRecordPo {
        let mut po = sample_po(id, agent_id, conversation_id, 1);
        po.quest_id = Some(quest_id.to_string());
        po.create_time = Some(create_time.to_string());
        po
    }

    #[tokio::test]
    async fn test_select_by_quest_id_before_cursor() {
        let mapper = test_mapper().await;

        for i in 1..=5 {
            let mut po = sample_po(&format!("e{i}"), "a1", "conv-1", i);
            po.quest_id = Some("q1".to_string());
            mapper.insert(&po).await.unwrap();
        }
        // 其他 quest 的记录不应出现
        let mut other = sample_po("e9", "a1", "conv-2", 1);
        other.quest_id = Some("q2".to_string());
        mapper.insert(&other).await.unwrap();

        let rows = mapper.select_by_quest_id_before("q1", 4, 10).await.unwrap();
        let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["e3", "e2", "e1"], "只应返回 sequence_no < 4 的记录且按 seq 降序");

        let none = mapper.select_by_quest_id_before("q1", 1, 10).await.unwrap();
        assert!(none.is_empty(), "seq 边界为最小值时应返回空");
    }

    #[tokio::test]
    async fn test_select_min_create_time_by_conversation() {
        let mapper = test_mapper().await;

        mapper.insert(&sample_po_at("e1", "a1", "q1", "conv-1", "2026-07-20T10:00:00+00:00")).await.unwrap();
        mapper.insert(&sample_po_at("e2", "a1", "q1", "conv-1", "2026-07-20T09:00:00+00:00")).await.unwrap();
        mapper.insert(&sample_po_at("e3", "a1", "q1", "conv-2", "2026-07-20T08:00:00+00:00")).await.unwrap();

        let min = mapper.select_min_create_time_by_conversation("a1", "conv-1").await.unwrap();
        assert_eq!(min.as_deref(), Some("2026-07-20T09:00:00+00:00"));

        let none = mapper.select_min_create_time_by_conversation("a1", "conv-x").await.unwrap();
        assert!(none.is_none(), "不存在的会话应返回 None");
    }

    #[tokio::test]
    async fn test_select_distinct_conversation_ids_since_scopes_quest_and_time() {
        let mapper = test_mapper().await;

        mapper.insert(&sample_po_at("e1", "a1", "q1", "conv-1", "2026-07-20T10:00:00+00:00")).await.unwrap();
        mapper.insert(&sample_po_at("e2", "a1", "q1", "conv-2", "2026-07-20T11:00:00+00:00")).await.unwrap();
        mapper.insert(&sample_po_at("e3", "a1", "q1", "conv-2", "2026-07-20T11:01:00+00:00")).await.unwrap();
        mapper.insert(&sample_po_at("e4", "a1", "q1", "conv-old", "2026-07-20T09:00:00+00:00")).await.unwrap();
        mapper.insert(&sample_po_at("e5", "a1", "q2", "conv-3", "2026-07-20T12:00:00+00:00")).await.unwrap();
        mapper.insert(&sample_po_at("e6", "a2", "q1", "conv-4", "2026-07-20T12:00:00+00:00")).await.unwrap();

        let mut ids = mapper
            .select_distinct_conversation_ids_since("a1", "q1", "2026-07-20T10:00:00+00:00")
            .await
            .unwrap();
        ids.sort();
        assert_eq!(ids, vec!["conv-1", "conv-2"], "只应返回 a1+q1 边界时间后的去重会话");
    }

    #[tokio::test]
    async fn test_delete_since_scopes_quest_and_time() {
        let mapper = test_mapper().await;

        mapper.insert(&sample_po_at("e1", "a1", "q1", "conv-1", "2026-07-20T09:00:00+00:00")).await.unwrap();
        mapper.insert(&sample_po_at("e2", "a1", "q1", "conv-2", "2026-07-20T10:00:00+00:00")).await.unwrap();
        mapper.insert(&sample_po_at("e3", "a1", "q1", "conv-3", "2026-07-20T11:00:00+00:00")).await.unwrap();
        mapper.insert(&sample_po_at("e4", "a1", "q2", "conv-4", "2026-07-20T12:00:00+00:00")).await.unwrap();
        mapper.insert(&sample_po_at("e5", "a2", "q1", "conv-5", "2026-07-20T12:00:00+00:00")).await.unwrap();

        let deleted = mapper
            .delete_since("a1", "q1", "2026-07-20T10:00:00+00:00")
            .await
            .unwrap();
        assert_eq!(deleted, 2);

        let remaining = mapper.select_by_workspace("a1", "ws1", "q1", 100).await.unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, "e1", "边界时间之前的记录不应被删除");

        let other_quest = mapper.select_by_workspace("a1", "ws1", "q2", 100).await.unwrap();
        assert_eq!(other_quest.len(), 1, "其他 quest 的记录不应被删除");

        let other_agent = mapper.select_by_workspace("a2", "ws1", "q1", 100).await.unwrap();
        assert_eq!(other_agent.len(), 1, "其他 agent 的记录不应被删除");
    }
}
