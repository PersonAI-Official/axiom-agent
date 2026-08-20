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
    async fn select_by_quest(
        &self,
        quest_id: &str,
        limit: i64,
    ) -> Result<Vec<EventRecordPo>>;

    /// 按 quest 游标分页查询事件记录（主会话历史加载）
    ///
    /// before_create_time 和 before_seq 构成游标，只返回排序在游标之前的记录。
    /// 两者都为空时取最新一页。按 create_time DESC, sequence_no DESC 排序。
    async fn select_by_quest_before(
        &self,
        quest_id: &str,
        before_create_time: Option<String>,
        before_seq: Option<i64>,
        limit: i64,
    ) -> Result<Vec<EventRecordPo>>;
    async fn select_by_conversation_id(
        &self,
        conversation_id: &str,
    ) -> Result<Vec<EventRecordPo>>;

    /// 按 conversation_id 游标分页查询事件记录（子智能体执行记录分页加载）
    ///
    /// before_seq 为空时取最新一页，否则只返回 sequence_no 更小的历史，
    /// 按 sequence_no DESC 排序，调用方需反转为正序后重放 AGUI 事件。
    async fn select_by_conversation_id_before(
        &self,
        conversation_id: &str,
        before_seq: Option<i64>,
        limit: i64,
    ) -> Result<Vec<EventRecordPo>>;

    /// 按 quest_id 查询事件记录（移动端中继历史消息加载）
    ///
    /// 过滤 memory / ontology / skill 类事件，按 rowid DESC（插入倒序）排序。
    /// 返回记录的 sequence_no 字段携带 rowid，作为游标分页的游标值：
    /// 真实 sequence_no 由运行时的共享计数器生成，同一 quest 多轮续跑时会从 1 重置，
    /// 在同一 quest_id 下重复，不能作为分页游标。
    /// 调用方需反转为正序后重放 AGUI 事件。
    async fn select_by_quest_id(
        &self,
        quest_id: &str,
        limit: i64,
    ) -> Result<Vec<EventRecordPo>>;

    /// 按 quest_id 游标查询事件记录（移动端中继历史消息加载）
    ///
    /// 只返回 rowid 小于 before_seq 的事件（更旧的历史），按 rowid DESC 排序，
    /// 规避 offset 分页在新事件写入时的漂移。
    /// 返回记录的 sequence_no 字段携带 rowid（见 select_by_quest_id 说明）。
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
    /// 返回记录的 sequence_no 字段携带 rowid（见 select_by_quest_id 说明），
    /// 按 rowid DESC 排序，调用方需反转为正序后重放 AGUI 事件。
    async fn select_main_by_quest_id(
        &self,
        quest_id: &str,
        limit: i64,
    ) -> Result<Vec<EventRecordPo>>;

    /// 按 quest_id 游标查询子智能体事件（分页加载子智能体执行记录）
    ///
    /// 只返回 payload 携带 subAgent 字段、rowid < before_seq 的更旧事件，
    /// 按 rowid DESC 排序（调用方反转为正序后按 invocationId 聚合成执行卡片）。
    /// 排除后置维护链（long_memory/ontology/skill_refiner，会话结束后台任务，
    /// 不展示到对话页面）。返回记录的 sequence_no 字段携带 rowid 作为游标；
    /// 调用方可传 limit+1 判断是否有更多页（返回行数 > limit 即 has_more）。
    async fn select_sub_agent_by_quest_id_before(
        &self,
        quest_id: &str,
        before_seq: i64,
        limit: i64,
    ) -> Result<Vec<EventRecordPo>>;

    /// 查询存在 RUN_SUSPENDED 事件的 conversation_id 去重列表
    ///
    /// 重启恢复扫描的候选定位：RUN_SUSPENDED 的 Custom 事件 payload 含 `"name":"RUN_SUSPENDED"`。
    async fn select_distinct_suspended_conversations(&self) -> Result<Vec<String>>;

    /// 查询指定会话最早的 create_time（删除对话的边界时间定位）
    async fn select_min_create_time_by_conversation(
        &self,
        conversation_id: &str,
    ) -> Result<Option<String>>;

    /// 查询某 quest 下 create_time >= since 的去重 conversation_id 列表
    async fn select_distinct_conversation_ids_since(
        &self,
        quest_id: &str,
        since: &str,
    ) -> Result<Vec<String>>;

    /// 删除某 quest 下 create_time >= since 的事件记录，返回删除行数
    async fn delete_since(&self, quest_id: &str, since: &str) -> Result<u64>;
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
                    "INSERT INTO event_record (id, event_type, agent_type, \
                     conversation_id, agent_phase, visibility, payload, sequence_no, \
                     quest_id, create_time) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                    rusqlite::params![
                        po.id,
                        po.event_type,
                        po.agent_type,
                        po.conversation_id,
                        po.agent_phase,
                        po.visibility,
                        po.payload,
                        po.sequence_no,
                        po.quest_id,
                        po.create_time,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn select_by_quest(
        &self,
        quest_id: &str,
        limit: i64,
    ) -> Result<Vec<EventRecordPo>> {
        let quest_id = quest_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, event_type, agent_type, conversation_id, agent_phase, \
                     visibility, payload, sequence_no, quest_id, create_time \
                     FROM event_record WHERE quest_id = ? \
                     AND agent_type NOT IN ('memory', 'ontology', 'skill')
                     ORDER BY create_time DESC, sequence_no DESC LIMIT ?",
                )?;
                let rows = stmt.query_map(
                    rusqlite::params![quest_id, limit],
                    |row| {
                        Ok(EventRecordPo {
                            id: row.get(0)?,
                            event_type: row.get(1)?,
                            agent_type: row.get(2)?,
                            conversation_id: row.get(3)?,
                            agent_phase: row.get(4)?,
                            visibility: row.get(5)?,
                            payload: row.get(6)?,
                            sequence_no: row.get(7)?,
                            quest_id: row.get(8)?,
                            create_time: row.get(9)?,
                        })
                    },
                )?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_by_quest_before(
        &self,
        quest_id: &str,
        before_create_time: Option<String>,
        before_seq: Option<i64>,
        limit: i64,
    ) -> Result<Vec<EventRecordPo>> {
        let quest_id = quest_id.to_string();
        self.db
            .query(move |conn| {
                // keyset 游标分页：使用 (create_time, sequence_no) 复合游标
                // 避免 offset 分页的 O(N²) 累积读取问题
                let sql = if before_create_time.is_some() && before_seq.is_some() {
                    "SELECT id, event_type, agent_type, conversation_id, agent_phase, \
                     visibility, payload, sequence_no, quest_id, create_time \
                     FROM event_record WHERE quest_id = ? \
                     AND agent_type NOT IN ('memory', 'ontology', 'skill') \
                     AND (create_time < ? OR (create_time = ? AND sequence_no < ?)) \
                     ORDER BY create_time DESC, sequence_no DESC LIMIT ?"
                } else {
                    "SELECT id, event_type, agent_type, conversation_id, agent_phase, \
                     visibility, payload, sequence_no, quest_id, create_time \
                     FROM event_record WHERE quest_id = ? \
                     AND agent_type NOT IN ('memory', 'ontology', 'skill') \
                     ORDER BY create_time DESC, sequence_no DESC LIMIT ?"
                };
                let mut stmt = conn.prepare(sql)?;
                let rows: Vec<EventRecordPo> = if let (Some(ct), Some(seq)) = (before_create_time.as_ref(), before_seq) {
                    let mapped = stmt.query_map(
                        rusqlite::params![quest_id, ct, ct, seq, limit],
                        |row| {
                            Ok(EventRecordPo {
                                id: row.get(0)?,
                                event_type: row.get(1)?,
                                agent_type: row.get(2)?,
                                conversation_id: row.get(3)?,
                                agent_phase: row.get(4)?,
                                visibility: row.get(5)?,
                                payload: row.get(6)?,
                                sequence_no: row.get(7)?,
                                quest_id: row.get(8)?,
                                create_time: row.get(9)?,
                            })
                        },
                    )?;
                    mapped.collect::<rusqlite::Result<Vec<_>>>()?
                } else {
                    let mapped = stmt.query_map(
                        rusqlite::params![quest_id, limit],
                        |row| {
                            Ok(EventRecordPo {
                                id: row.get(0)?,
                                event_type: row.get(1)?,
                                agent_type: row.get(2)?,
                                conversation_id: row.get(3)?,
                                agent_phase: row.get(4)?,
                                visibility: row.get(5)?,
                                payload: row.get(6)?,
                                sequence_no: row.get(7)?,
                                quest_id: row.get(8)?,
                                create_time: row.get(9)?,
                            })
                        },
                    )?;
                    mapped.collect::<rusqlite::Result<Vec<_>>>()?
                };
                Ok(rows)
            })
            .await
    }

    async fn select_by_conversation_id(
        &self,
        conversation_id: &str,
    ) -> Result<Vec<EventRecordPo>> {
        let conversation_id = conversation_id.to_string();
        self.db
            .query(move |conn| {
                // 按 rowid（插入顺序）排序：sequence_no 由运行时共享计数器生成，
                // 无状态续跑重建计数器后同一 conversation 下 sequence_no 重复，
                // 调用方（fetch_sub_agent_ref）依赖尾部为最新事件，按 sequence_no 会拿错
                let mut stmt = conn.prepare(
                    "SELECT id, event_type, agent_type, conversation_id, agent_phase, \
                     visibility, payload, sequence_no, quest_id, create_time \
                     FROM event_record WHERE conversation_id = ? \
                     ORDER BY rowid ASC",
                )?;
                let rows = stmt.query_map(rusqlite::params![conversation_id], |row| {
                    Ok(EventRecordPo {
                        id: row.get(0)?,
                        event_type: row.get(1)?,
                        agent_type: row.get(2)?,
                        conversation_id: row.get(3)?,
                        agent_phase: row.get(4)?,
                        visibility: row.get(5)?,
                        payload: row.get(6)?,
                        sequence_no: row.get(7)?,
                        quest_id: row.get(8)?,
                        create_time: row.get(9)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_by_conversation_id_before(
        &self,
        conversation_id: &str,
        before_seq: Option<i64>,
        limit: i64,
    ) -> Result<Vec<EventRecordPo>> {
        let conversation_id = conversation_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, event_type, agent_type, conversation_id, agent_phase, \
                     visibility, payload, sequence_no, quest_id, create_time \
                     FROM event_record WHERE conversation_id = ? \
                     AND agent_type NOT IN ('memory', 'ontology', 'skill') \
                     AND (? IS NULL OR sequence_no < ?) \
                     ORDER BY sequence_no DESC LIMIT ?",
                )?;
                let rows = stmt.query_map(
                    rusqlite::params![conversation_id, before_seq, before_seq, limit],
                    |row| {
                        Ok(EventRecordPo {
                            id: row.get(0)?,
                            event_type: row.get(1)?,
                            agent_type: row.get(2)?,
                            conversation_id: row.get(3)?,
                            agent_phase: row.get(4)?,
                            visibility: row.get(5)?,
                            payload: row.get(6)?,
                            sequence_no: row.get(7)?,
                            quest_id: row.get(8)?,
                            create_time: row.get(9)?,
                        })
                    },
                )?;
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
                // 第 8 列取 rowid 而非 sequence_no：sequence_no 跨轮次续跑会重置，
                // 返回 Po 的 sequence_no 字段携带 rowid，供游标分页使用
                let mut stmt = conn.prepare(
                    "SELECT id, event_type, agent_type, conversation_id, agent_phase, \
                     visibility, payload, rowid, quest_id, create_time \
                     FROM event_record WHERE quest_id = ? \
                     AND agent_type NOT IN ('memory', 'ontology', 'skill') \
                     ORDER BY rowid DESC LIMIT ?",
                )?;
                let rows = stmt.query_map(rusqlite::params![quest_id, limit], |row| {
                    Ok(EventRecordPo {
                        id: row.get(0)?,
                        event_type: row.get(1)?,
                        agent_type: row.get(2)?,
                        conversation_id: row.get(3)?,
                        agent_phase: row.get(4)?,
                        visibility: row.get(5)?,
                        payload: row.get(6)?,
                        sequence_no: row.get(7)?,
                        quest_id: row.get(8)?,
                        create_time: row.get(9)?,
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
                // 游标与排序均基于 rowid（见 select_by_quest_id 说明）
                let mut stmt = conn.prepare(
                    "SELECT id, event_type, agent_type, conversation_id, agent_phase, \
                     visibility, payload, rowid, quest_id, create_time \
                     FROM event_record WHERE quest_id = ? AND rowid < ? \
                     AND agent_type NOT IN ('memory', 'ontology', 'skill') \
                     ORDER BY rowid DESC LIMIT ?",
                )?;
                let rows = stmt.query_map(rusqlite::params![quest_id, before_seq, limit], |row| {
                    Ok(EventRecordPo {
                        id: row.get(0)?,
                        event_type: row.get(1)?,
                        agent_type: row.get(2)?,
                        conversation_id: row.get(3)?,
                        agent_phase: row.get(4)?,
                        visibility: row.get(5)?,
                        payload: row.get(6)?,
                        sequence_no: row.get(7)?,
                        quest_id: row.get(8)?,
                        create_time: row.get(9)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_main_by_quest_id(
        &self,
        quest_id: &str,
        limit: i64,
    ) -> Result<Vec<EventRecordPo>> {
        let quest_id = quest_id.to_string();
        self.db
            .query(move |conn| {
                // 第 8 列取 rowid 而非 sequence_no（见 select_by_quest_id 说明）；
                // 按 payload 顶层 subAgent 字段排除子智能体事件
                let mut stmt = conn.prepare(
                    "SELECT id, event_type, agent_type, conversation_id, agent_phase, \
                     visibility, payload, rowid, quest_id, create_time \
                     FROM event_record WHERE quest_id = ? \
                     AND agent_type NOT IN ('memory', 'ontology', 'skill') \
                     AND json_extract(payload, '$.subAgent') IS NULL \
                     ORDER BY rowid DESC LIMIT ?",
                )?;
                let rows = stmt.query_map(rusqlite::params![quest_id, limit], |row| {
                    Ok(EventRecordPo {
                        id: row.get(0)?,
                        event_type: row.get(1)?,
                        agent_type: row.get(2)?,
                        conversation_id: row.get(3)?,
                        agent_phase: row.get(4)?,
                        visibility: row.get(5)?,
                        payload: row.get(6)?,
                        sequence_no: row.get(7)?,
                        quest_id: row.get(8)?,
                        create_time: row.get(9)?,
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
                // 游标与排序均基于 rowid；仅取 payload 顶层携带 subAgent 的事件，
                // 并排除后置维护链子智能体（不展示到对话页面）
                let mut stmt = conn.prepare(
                    "SELECT id, event_type, agent_type, conversation_id, agent_phase, \
                     visibility, payload, rowid, quest_id, create_time \
                     FROM event_record WHERE quest_id = ? AND rowid < ? \
                     AND json_extract(payload, '$.subAgent') IS NOT NULL \
                     AND COALESCE(json_extract(payload, '$.subAgent.subAgentId'), '') \
                         NOT IN ('long_memory', 'ontology', 'skill_refiner') \
                     ORDER BY rowid DESC LIMIT ?",
                )?;
                let rows = stmt.query_map(
                    rusqlite::params![quest_id, before_seq, limit],
                    |row| {
                        Ok(EventRecordPo {
                            id: row.get(0)?,
                            event_type: row.get(1)?,
                            agent_type: row.get(2)?,
                            conversation_id: row.get(3)?,
                            agent_phase: row.get(4)?,
                            visibility: row.get(5)?,
                            payload: row.get(6)?,
                            sequence_no: row.get(7)?,
                            quest_id: row.get(8)?,
                            create_time: row.get(9)?,
                        })
                    },
                )?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_distinct_suspended_conversations(&self) -> Result<Vec<String>> {
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT DISTINCT conversation_id FROM event_record \
                     WHERE event_type = 'CUSTOM' AND conversation_id IS NOT NULL \
                     AND payload LIKE '%RUN_SUSPENDED%'",
                )?;
                let rows = stmt.query_map([], |row| {
                    row.get::<_, String>(0)
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_min_create_time_by_conversation(
        &self,
        conversation_id: &str,
    ) -> Result<Option<String>> {
        let conversation_id = conversation_id.to_string();
        self.db
            .query(move |conn| {
                let min_time: Option<String> = conn.query_row(
                    "SELECT MIN(create_time) FROM event_record \
                     WHERE conversation_id = ?",
                    rusqlite::params![conversation_id],
                    |row| row.get(0),
                )?;
                Ok(min_time)
            })
            .await
    }

    async fn select_distinct_conversation_ids_since(
        &self,
        quest_id: &str,
        since: &str,
    ) -> Result<Vec<String>> {
        let quest_id = quest_id.to_string();
        let since = since.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT DISTINCT conversation_id FROM event_record \
                     WHERE quest_id = ? AND create_time >= ? \
                     AND conversation_id IS NOT NULL",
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
                    "DELETE FROM event_record \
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

    async fn test_mapper() -> EventRecordMapperImpl {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            conn.execute_batch(
                "CREATE TABLE event_record (
                    id VARCHAR(60) PRIMARY KEY,
                    event_type VARCHAR(60) NOT NULL,
                    agent_type VARCHAR(30) NOT NULL DEFAULT 'main',
                    conversation_id VARCHAR(60),
                    agent_phase VARCHAR(30),
                    visibility VARCHAR(30),
                    payload TEXT,
                    sequence_no INTEGER DEFAULT 0,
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

    fn sample_po(id: &str, conversation_id: &str, seq: i32) -> EventRecordPo {
        EventRecordPo {
            id: id.to_string(),
            event_type: "CUSTOM".to_string(),
            agent_type: "main".to_string(),
            conversation_id: Some(conversation_id.to_string()),
            agent_phase: None,
            visibility: None,
            payload: Some(format!("{{\"seq\":{}}}", seq)),
            sequence_no: seq as i64,
            quest_id: Some("q1".to_string()),
            create_time: None,
        }
    }

    #[tokio::test]
    async fn test_select_by_conversation_id_scopes_and_orders() {
        let mapper = test_mapper().await;

        mapper.insert(&sample_po("e1", "conv-1", 1)).await.unwrap();
        mapper.insert(&sample_po("e2", "conv-1", 2)).await.unwrap();
        mapper.insert(&sample_po("e3", "conv-2", 3)).await.unwrap();

        let rows = mapper.select_by_conversation_id("conv-1").await.unwrap();
        let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["e1", "e2"], "只应返回 conv-1 的记录且按插入顺序升序");
    }

    #[tokio::test]
    async fn test_select_by_conversation_id_orders_by_insertion_when_sequence_no_collides() {
        let mapper = test_mapper().await;

        // 模拟无状态续跑：新一轮运行的共享计数器从 1 重新计数，sequence_no 与历史冲突；
        // 调用方（fetch_sub_agent_ref）从尾部取最新事件，必须按插入顺序（rowid）返回
        mapper.insert(&sample_po("e1", "conv-1", 1)).await.unwrap();
        mapper.insert(&sample_po("e2", "conv-1", 2)).await.unwrap();
        // 续跑产生的新事件，sequence_no 又从 1 开始
        mapper.insert(&sample_po("e3", "conv-1", 1)).await.unwrap();

        let rows = mapper.select_by_conversation_id("conv-1").await.unwrap();
        let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["e1", "e2", "e3"], "sequence_no 冲突时应按插入顺序返回");
    }

    #[tokio::test]
    async fn test_select_main_by_quest_id_excludes_sub_agent_events() {
        let mapper = test_mapper().await;

        let mut main_event = sample_po("e1", "conv-1", 1);
        main_event.payload = Some("{\"type\":\"RUN_STARTED\"}".to_string());
        let mut sub_event = sample_po("e2", "conv-1", 2);
        sub_event.payload = Some(
            "{\"type\":\"RUN_STARTED\",\"subAgent\":{\"subAgentId\":\"sub-a\",\"subAgentName\":\"子\",\"invocationId\":\"i1\"}}".to_string(),
        );
        let mut maintenance_event = sample_po("e3", "conv-1", 3);
        maintenance_event.agent_type = "memory".to_string();
        maintenance_event.payload = main_event.payload.clone();

        mapper.insert(&main_event).await.unwrap();
        mapper.insert(&sub_event).await.unwrap();
        mapper.insert(&maintenance_event).await.unwrap();

        let rows = mapper.select_main_by_quest_id("q1", 100).await.unwrap();
        let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["e1"], "主智能体历史应排除子智能体与维护链事件");
    }

    #[tokio::test]
    async fn test_select_sub_agent_by_quest_id_before_cursor_and_filters() {
        let mapper = test_mapper().await;

        let sub_payload = |id: &str| {
            format!(
                "{{\"type\":\"RUN_STARTED\",\"subAgent\":{{\"subAgentId\":\"{}\",\"subAgentName\":\"子\",\"invocationId\":\"i\"}}}}",
                id
            )
        };
        let mut e1 = sample_po("e1", "conv-1", 1);
        e1.payload = Some(sub_payload("sub-a"));
        let mut e2 = sample_po("e2", "conv-1", 2);
        e2.payload = Some(sub_payload("sub-a"));
        let mut e3 = sample_po("e3", "conv-1", 3);
        e3.payload = Some(sub_payload("sub-a"));
        // 主智能体事件（无 subAgent）不出现
        let mut e4 = sample_po("e4", "conv-1", 4);
        e4.payload = Some("{\"type\":\"RUN_STARTED\"}".to_string());
        // 后置维护链子智能体不出现
        let mut e5 = sample_po("e5", "conv-1", 5);
        e5.payload = Some(sub_payload("long_memory"));

        for po in [&e1, &e2, &e3, &e4, &e5] {
            mapper.insert(po).await.unwrap();
        }

        let page1 = mapper
            .select_sub_agent_by_quest_id_before("q1", i64::MAX, 2)
            .await
            .unwrap();
        let ids: Vec<&str> = page1.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["e3", "e2"], "只取子智能体事件且按 rowid 倒序分页");

        let cursor = page1.iter().map(|r| r.sequence_no).min().unwrap();
        let page2 = mapper
            .select_sub_agent_by_quest_id_before("q1", cursor, 10)
            .await
            .unwrap();
        let ids: Vec<&str> = page2.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["e1"], "游标应返回更旧的子智能体事件");
    }

    #[tokio::test]
    async fn test_select_distinct_suspended_conversations() {
        let mapper = test_mapper().await;

        let mut suspended = sample_po("e1", "conv-main", 1);
        suspended.payload = Some("{\"type\":\"CUSTOM\",\"name\":\"RUN_SUSPENDED\",\"value\":{}}".to_string());
        let normal = sample_po("e2", "conv-normal", 2);

        mapper.insert(&suspended).await.unwrap();
        mapper.insert(&normal).await.unwrap();
        // 重复插入同会话事件，校验去重
        let mut dup = sample_po("e3", "conv-main", 3);
        dup.payload = suspended.payload.clone();
        mapper.insert(&dup).await.unwrap();

        let mut ids = mapper.select_distinct_suspended_conversations().await.unwrap();
        ids.sort();
        assert_eq!(
            ids,
            vec!["conv-main".to_string()],
            "只应返回含 RUN_SUSPENDED 事件的去重会话"
        );
    }

    fn sample_po_at(id: &str, quest_id: &str, conversation_id: &str, create_time: &str) -> EventRecordPo {
        let mut po = sample_po(id, conversation_id, 1);
        po.quest_id = Some(quest_id.to_string());
        po.create_time = Some(create_time.to_string());
        po
    }

    #[tokio::test]
    async fn test_select_by_quest_id_before_cursor() {
        let mapper = test_mapper().await;

        for i in 1..=5 {
            let mut po = sample_po(&format!("e{i}"), "conv-1", i);
            po.quest_id = Some("q1".to_string());
            mapper.insert(&po).await.unwrap();
        }
        // 其他 quest 的记录不应出现
        let mut other = sample_po("e9", "conv-2", 1);
        other.quest_id = Some("q2".to_string());
        mapper.insert(&other).await.unwrap();

        let rows = mapper.select_by_quest_id_before("q1", 4, 10).await.unwrap();
        let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["e3", "e2", "e1"], "只应返回 rowid < 4 的记录且按插入倒序");

        let none = mapper.select_by_quest_id_before("q1", 1, 10).await.unwrap();
        assert!(none.is_empty(), "游标边界为最小值时应返回空");
    }

    #[tokio::test]
    async fn test_select_by_quest_id_before_cursor_with_duplicate_sequence_no() {
        let mapper = test_mapper().await;

        // 模拟同一 quest 两轮续跑：第二轮 sequence_no 从 1 重置，与第一轮重复
        for (id, seq) in [("e1", 1), ("e2", 2), ("e3", 3), ("e4", 1), ("e5", 2)] {
            let mut po = sample_po(id, "conv-1", seq);
            po.quest_id = Some("q1".to_string());
            mapper.insert(&po).await.unwrap();
        }

        // 第一页取最新 2 条（插入倒序 e5、e4）
        let page1 = mapper.select_by_quest_id("q1", 2).await.unwrap();
        let ids: Vec<&str> = page1.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["e5", "e4"]);

        // 游标取第一页最小游标值（e4 的 rowid），第二页应返回更早的 e3、e2、e1，
        // 而非因 sequence_no 重复误判为空
        let cursor = page1.iter().map(|r| r.sequence_no).min().unwrap();
        let page2 = mapper.select_by_quest_id_before("q1", cursor, 10).await.unwrap();
        let ids: Vec<&str> = page2.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["e3", "e2", "e1"], "sequence_no 重复时游标分页仍应返回更旧的记录");
    }

    #[tokio::test]
    async fn test_select_min_create_time_by_conversation() {
        let mapper = test_mapper().await;

        mapper.insert(&sample_po_at("e1", "q1", "conv-1", "2026-07-20T10:00:00+00:00")).await.unwrap();
        mapper.insert(&sample_po_at("e2", "q1", "conv-1", "2026-07-20T09:00:00+00:00")).await.unwrap();
        mapper.insert(&sample_po_at("e3", "q1", "conv-2", "2026-07-20T08:00:00+00:00")).await.unwrap();

        let min = mapper.select_min_create_time_by_conversation("conv-1").await.unwrap();
        assert_eq!(min.as_deref(), Some("2026-07-20T09:00:00+00:00"));

        let none = mapper.select_min_create_time_by_conversation("conv-x").await.unwrap();
        assert!(none.is_none(), "不存在的会话应返回 None");
    }

    #[tokio::test]
    async fn test_select_distinct_conversation_ids_since_scopes_quest_and_time() {
        let mapper = test_mapper().await;

        mapper.insert(&sample_po_at("e1", "q1", "conv-1", "2026-07-20T10:00:00+00:00")).await.unwrap();
        mapper.insert(&sample_po_at("e2", "q1", "conv-2", "2026-07-20T11:00:00+00:00")).await.unwrap();
        mapper.insert(&sample_po_at("e3", "q1", "conv-2", "2026-07-20T11:01:00+00:00")).await.unwrap();
        mapper.insert(&sample_po_at("e4", "q1", "conv-old", "2026-07-20T09:00:00+00:00")).await.unwrap();
        mapper.insert(&sample_po_at("e5", "q2", "conv-3", "2026-07-20T12:00:00+00:00")).await.unwrap();

        let mut ids = mapper
            .select_distinct_conversation_ids_since("q1", "2026-07-20T10:00:00+00:00")
            .await
            .unwrap();
        ids.sort();
        assert_eq!(ids, vec!["conv-1", "conv-2"], "只应返回 q1 边界时间后的去重会话");
    }

    #[tokio::test]
    async fn test_delete_since_scopes_quest_and_time() {
        let mapper = test_mapper().await;

        mapper.insert(&sample_po_at("e1", "q1", "conv-1", "2026-07-20T09:00:00+00:00")).await.unwrap();
        mapper.insert(&sample_po_at("e2", "q1", "conv-2", "2026-07-20T10:00:00+00:00")).await.unwrap();
        mapper.insert(&sample_po_at("e3", "q1", "conv-3", "2026-07-20T11:00:00+00:00")).await.unwrap();
        mapper.insert(&sample_po_at("e4", "q2", "conv-4", "2026-07-20T12:00:00+00:00")).await.unwrap();

        let deleted = mapper
            .delete_since("q1", "2026-07-20T10:00:00+00:00")
            .await
            .unwrap();
        assert_eq!(deleted, 2);

        let remaining = mapper.select_by_quest("q1", 100).await.unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, "e1", "边界时间之前的记录不应被删除");

        let other_quest = mapper.select_by_quest("q2", 100).await.unwrap();
        assert_eq!(other_quest.len(), 1, "其他 quest 的记录不应被删除");
    }
}
