//! 知识图谱实体 Mapper

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::{KgEntityContentPo, KgEntityPo, KgRelationPo};
use crate::error::{Result, StorageError};

const COLUMNS: &str = "id, agent_id, label, description, type, attributes, fts_content, \
     embedding, source_ref, valid_from, valid_to, deleted_at, strength, access_count, \
     last_accessed_at, create_time, update_time";

/// 生命周期查询过滤：默认排除已逻辑删除与已失效节点；
/// `include_expired` 放开失效过滤，`as_of` 切换为时间点查询（此时不过滤 deleted_at）
#[derive(Debug, Clone, Default)]
pub struct KgEntityQueryFilter {
    pub as_of: Option<String>,
    pub include_expired: bool,
}

impl KgEntityQueryFilter {
    fn clause(&self, now: &str) -> (String, Vec<String>) {
        if let Some(as_of) = &self.as_of {
            (
                " AND (valid_from IS NULL OR valid_from <= ?) AND (valid_to IS NULL OR valid_to > ?)"
                    .to_string(),
                vec![as_of.clone(), as_of.clone()],
            )
        } else if self.include_expired {
            (" AND deleted_at IS NULL".to_string(), Vec::new())
        } else {
            (
                " AND deleted_at IS NULL AND (valid_to IS NULL OR valid_to > ?)".to_string(),
                vec![now.to_string()],
            )
        }
    }
}

/// 知识图谱实体 Mapper trait
#[async_trait]
pub trait KgEntitiesMapper: Send + Sync {
    async fn insert(&self, po: &KgEntityPo) -> Result<()>;
    async fn update(&self, po: &KgEntityPo) -> Result<()>;
    async fn delete(&self, agent_id: &str, id: &str) -> Result<()>;
    async fn get_by_id(&self, agent_id: &str, id: &str) -> Result<Option<KgEntityPo>>;
    async fn select_by_agent_id(
        &self,
        agent_id: &str,
        filter: &KgEntityQueryFilter,
    ) -> Result<Vec<KgEntityPo>>;
    async fn search_fts(
        &self,
        agent_id: &str,
        query: &str,
        limit: i64,
        filter: &KgEntityQueryFilter,
    ) -> Result<Vec<KgEntityPo>>;
    async fn search_fts_in_scope(
        &self,
        agent_id: &str,
        query: &str,
        entity_ids: &[String],
        limit: i64,
    ) -> Result<Vec<KgEntityPo>>;
    async fn backfill_fts_content(&self, agent_id: &str) -> Result<u64>;
    async fn logic_delete(&self, agent_id: &str, id: &str, now: &str) -> Result<bool>;
    async fn record_access(&self, agent_id: &str, ids: &[String], now: &str) -> Result<u64>;
    async fn supersede(
        &self,
        agent_id: &str,
        old_id: &str,
        now: &str,
        new_po: &KgEntityPo,
        content_po: Option<KgEntityContentPo>,
        edges: Vec<KgRelationPo>,
    ) -> Result<()>;
    /// 按 raw_memory id 反查 DialogueSummary 摘要节点 id（source_ref 形如 `raw:<id1>,<id2>,...`）
    async fn select_dialogue_summary_ids_by_raw_refs(
        &self,
        agent_id: &str,
        raw_ids: &[String],
    ) -> Result<Vec<String>>;
}

/// 知识图谱实体 Mapper 实现
pub struct KgEntitiesMapperImpl {
    db: Arc<DbPool>,
}

impl KgEntitiesMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

fn map_row(row: &rusqlite::Row) -> rusqlite::Result<KgEntityPo> {
    Ok(KgEntityPo {
        id: row.get(0)?,
        agent_id: row.get(1)?,
        label: row.get(2)?,
        description: row.get(3)?,
        r#type: row.get(4)?,
        attributes: row.get(5)?,
        fts_content: row.get(6)?,
        embedding: row.get(7)?,
        source_ref: row.get(8)?,
        valid_from: row.get(9)?,
        valid_to: row.get(10)?,
        deleted_at: row.get(11)?,
        strength: row.get(12)?,
        access_count: row.get(13)?,
        last_accessed_at: row.get(14)?,
        create_time: row.get(15)?,
        update_time: row.get(16)?,
    })
}

fn insert_entity(conn: &rusqlite::Connection, po: &KgEntityPo) -> Result<()> {
    conn.execute(
        "INSERT INTO kg_entities (id, agent_id, label, description, type, attributes, \
         fts_content, embedding, source_ref, valid_from, valid_to, deleted_at, strength, \
         access_count, last_accessed_at, create_time, update_time) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, IFNULL(?, 1.0), IFNULL(?, 0), ?, ?, ?)",
        rusqlite::params![
            po.id,
            po.agent_id,
            po.label,
            po.description,
            po.r#type,
            po.attributes,
            po.fts_content,
            po.embedding,
            po.source_ref,
            po.valid_from,
            po.valid_to,
            po.deleted_at,
            po.strength,
            po.access_count,
            po.last_accessed_at,
            po.create_time,
            po.update_time,
        ],
    )?;
    Ok(())
}

#[async_trait]
impl KgEntitiesMapper for KgEntitiesMapperImpl {
    async fn insert(&self, po: &KgEntityPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| insert_entity(conn, &po))
            .await
    }

    async fn update(&self, po: &KgEntityPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE kg_entities SET label = ?, description = ?, type = ?, attributes = ?, \
                     fts_content = ?, embedding = ?, source_ref = ?, update_time = ? \
                     WHERE agent_id = ? AND id = ?",
                    rusqlite::params![
                        po.label,
                        po.description,
                        po.r#type,
                        po.attributes,
                        po.fts_content,
                        po.embedding,
                        po.source_ref,
                        po.update_time,
                        po.agent_id,
                        po.id,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn delete(&self, agent_id: &str, id: &str) -> Result<()> {
        let agent_id = agent_id.to_string();
        let id = id.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "DELETE FROM kg_entities WHERE agent_id = ? AND id = ?",
                    rusqlite::params![agent_id, id],
                )?;
                Ok(())
            })
            .await
    }

    async fn get_by_id(&self, agent_id: &str, id: &str) -> Result<Option<KgEntityPo>> {
        let agent_id = agent_id.to_string();
        let id = id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {} FROM kg_entities WHERE agent_id = ? AND id = ?",
                    COLUMNS
                ))?;
                let mut rows = stmt.query_map(rusqlite::params![agent_id, id], map_row)?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn select_by_agent_id(
        &self,
        agent_id: &str,
        filter: &KgEntityQueryFilter,
    ) -> Result<Vec<KgEntityPo>> {
        let agent_id = agent_id.to_string();
        let now = chrono::Utc::now().to_rfc3339();
        let (clause, clause_params) = filter.clause(&now);
        self.db
            .query(move |conn| {
                let sql = format!(
                    "SELECT {} FROM kg_entities WHERE agent_id = ?{} ORDER BY create_time ASC",
                    COLUMNS, clause
                );
                let mut stmt = conn.prepare(&sql)?;
                let mut params: Vec<Box<dyn rusqlite::ToSql>> = vec![Box::new(agent_id.clone())];
                for p in &clause_params {
                    params.push(Box::new(p.clone()));
                }
                let param_refs: Vec<&dyn rusqlite::ToSql> =
                    params.iter().map(|p| &**p).collect();
                let rows = stmt.query_map(param_refs.as_slice(), map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn search_fts(
        &self,
        agent_id: &str,
        query: &str,
        limit: i64,
        filter: &KgEntityQueryFilter,
    ) -> Result<Vec<KgEntityPo>> {
        let agent_id = agent_id.to_string();
        let query = query.to_string();
        let now = chrono::Utc::now().to_rfc3339();
        let (clause, clause_params) = filter.clause(&now);
        self.db
            .query(move |conn| {
                let sql = format!(
                    "SELECT {} FROM kg_entities \
                     WHERE agent_id = ? \
                     AND id IN (SELECT id FROM kg_entities_fts WHERE agent_id = ? \
                     AND fts_content MATCH jieba_query(?)){} \
                     ORDER BY create_time DESC LIMIT ?",
                    COLUMNS, clause
                );
                let mut stmt = conn.prepare(&sql)?;
                let mut params: Vec<Box<dyn rusqlite::ToSql>> = vec![
                    Box::new(agent_id.clone()),
                    Box::new(agent_id.clone()),
                    Box::new(query.clone()),
                ];
                for p in &clause_params {
                    params.push(Box::new(p.clone()));
                }
                params.push(Box::new(limit));
                let param_refs: Vec<&dyn rusqlite::ToSql> =
                    params.iter().map(|p| &**p).collect();
                let rows = stmt.query_map(param_refs.as_slice(), map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn search_fts_in_scope(
        &self,
        agent_id: &str,
        query: &str,
        entity_ids: &[String],
        limit: i64,
    ) -> Result<Vec<KgEntityPo>> {
        if entity_ids.is_empty() {
            return Ok(Vec::new());
        }
        let agent_id = agent_id.to_string();
        let query = query.to_string();
        let entity_ids = entity_ids.to_vec();
        let now = chrono::Utc::now().to_rfc3339();
        self.db
            .query(move |conn| {
                let placeholders = entity_ids
                    .iter()
                    .map(|_| "?")
                    .collect::<Vec<_>>()
                    .join(",");
                let sql = format!(
                    "SELECT {} FROM kg_entities \
                     WHERE agent_id = ? \
                     AND id IN (SELECT id FROM kg_entities_fts WHERE agent_id = ? \
                     AND fts_content MATCH jieba_query(?)) \
                     AND id IN ({}) \
                     AND deleted_at IS NULL AND (valid_to IS NULL OR valid_to > ?) \
                     ORDER BY create_time DESC LIMIT ?",
                    COLUMNS, placeholders
                );
                let mut stmt = conn.prepare(&sql)?;
                let mut params: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
                params.push(Box::new(agent_id.clone()));
                params.push(Box::new(agent_id.clone()));
                params.push(Box::new(query.clone()));
                for id in &entity_ids {
                    params.push(Box::new(id.clone()));
                }
                params.push(Box::new(now.clone()));
                params.push(Box::new(limit));
                let param_refs: Vec<&dyn rusqlite::ToSql> =
                    params.iter().map(|p| &**p).collect();
                let rows = stmt.query_map(param_refs.as_slice(), map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn backfill_fts_content(&self, agent_id: &str) -> Result<u64> {
        let agent_id = agent_id.to_string();
        self.db
            .query(move |conn| {
                let rows = conn.execute(
                    "UPDATE kg_entities \
                     SET fts_content = trim(label || ' ' || ifnull(description, '') || ' ' || ifnull(attributes, '')) \
                     WHERE agent_id = ? AND fts_content IS NULL",
                    rusqlite::params![agent_id],
                )?;
                Ok(rows as u64)
            })
            .await
    }

    async fn logic_delete(&self, agent_id: &str, id: &str, now: &str) -> Result<bool> {
        let agent_id = agent_id.to_string();
        let id = id.to_string();
        let now = now.to_string();
        self.db
            .query(move |conn| {
                let rows = conn.execute(
                    "UPDATE kg_entities SET deleted_at = ?, update_time = ? \
                     WHERE agent_id = ? AND id = ?",
                    rusqlite::params![now, now, agent_id, id],
                )?;
                Ok(rows > 0)
            })
            .await
    }

    async fn record_access(&self, agent_id: &str, ids: &[String], now: &str) -> Result<u64> {
        if ids.is_empty() {
            return Ok(0);
        }
        let agent_id = agent_id.to_string();
        let ids = ids.to_vec();
        let now = now.to_string();
        self.db
            .query(move |conn| {
                let placeholders = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
                let sql = format!(
                    "UPDATE kg_entities SET \
                     access_count = IFNULL(access_count, 0) + 1, \
                     last_accessed_at = ?, \
                     strength = MIN(IFNULL(strength, 1.0) + 0.05, 5.0) \
                     WHERE agent_id = ? AND id IN ({})",
                    placeholders
                );
                let mut params: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
                params.push(Box::new(now.clone()));
                params.push(Box::new(agent_id.clone()));
                for id in &ids {
                    params.push(Box::new(id.clone()));
                }
                let param_refs: Vec<&dyn rusqlite::ToSql> =
                    params.iter().map(|p| &**p).collect();
                let rows = conn.execute(&sql, param_refs.as_slice())?;
                Ok(rows as u64)
            })
            .await
    }

    async fn supersede(
        &self,
        agent_id: &str,
        old_id: &str,
        now: &str,
        new_po: &KgEntityPo,
        content_po: Option<KgEntityContentPo>,
        edges: Vec<KgRelationPo>,
    ) -> Result<()> {
        let agent_id = agent_id.to_string();
        let old_id = old_id.to_string();
        let now = now.to_string();
        let new_po = new_po.clone();
        self.db
            .query(move |conn| {
                conn.execute_batch("BEGIN IMMEDIATE")?;
                let result = (|| -> Result<()> {
                    conn.execute(
                        "UPDATE kg_entities SET valid_to = ?, update_time = ? \
                         WHERE agent_id = ? AND id = ?",
                        rusqlite::params![now, now, agent_id, old_id],
                    )?;
                    insert_entity(conn, &new_po)?;
                    if let Some(content) = &content_po {
                        conn.execute(
                            "INSERT INTO kg_entity_content (id, agent_id, content, create_time, update_time) \
                             VALUES (?, ?, ?, ?, ?)",
                            rusqlite::params![
                                content.id,
                                content.agent_id,
                                content.content,
                                content.create_time,
                                content.update_time,
                            ],
                        )?;
                    }
                    for edge in &edges {
                        conn.execute(
                            "INSERT INTO kg_relations (id, agent_id, source_id, target_id, relation_label, path, create_time) \
                             VALUES (?, ?, ?, ?, ?, ?, ?)",
                            rusqlite::params![
                                edge.id,
                                edge.agent_id,
                                edge.source_id,
                                edge.target_id,
                                edge.relation_label,
                                edge.path,
                                edge.create_time,
                            ],
                        )?;
                    }
                    Ok(())
                })();
                match result {
                    Ok(()) => {
                        conn.execute_batch("COMMIT")?;
                        Ok(())
                    }
                    Err(e) => {
                        let _ = conn.execute_batch("ROLLBACK");
                        Err(e)
                    }
                }
            })
            .await
    }

    async fn select_dialogue_summary_ids_by_raw_refs(
        &self,
        agent_id: &str,
        raw_ids: &[String],
    ) -> Result<Vec<String>> {
        if raw_ids.is_empty() {
            return Ok(Vec::new());
        }
        let agent_id = agent_id.to_string();
        let raw_ids = raw_ids.to_vec();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id FROM kg_entities \
                     WHERE agent_id = ? AND type = 'DialogueSummary' AND source_ref LIKE '%'||?||'%'",
                )?;
                let mut ids = Vec::new();
                let mut seen = std::collections::HashSet::new();
                for raw_id in &raw_ids {
                    let rows = stmt.query_map(rusqlite::params![agent_id, raw_id], |row| {
                        row.get::<_, String>(0)
                    })?;
                    for id in rows {
                        let id = id?;
                        if seen.insert(id.clone()) {
                            ids.push(id);
                        }
                    }
                }
                Ok(ids)
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ffi;

    const INIT_DDL: &str = include_str!("../../../../migrations/V1_1_2_20260416__init.sql");
    const V1_1_3_DDL: &str = include_str!("../../../../migrations/V1_1_3_20260724__memory_upgrade.sql");
    const V1_1_4_DDL: &str =
        include_str!("../../../../migrations/V1_1_4_20260724__memory_lifecycle.sql");

    async fn test_db() -> Arc<DbPool> {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            ffi::sqlite_vec::load_sqlite_vec(conn)?;
            ffi::libsimple::load_libsimple(conn)?;
            conn.execute_batch(INIT_DDL)?;
            conn.execute_batch(V1_1_3_DDL)?;
            conn.execute_batch(V1_1_4_DDL)?;
            Ok(())
        })
        .await
        .unwrap();
        db
    }

    fn entity_po(id: &str, label: &str) -> KgEntityPo {
        KgEntityPo {
            id: id.to_string(),
            agent_id: "a1".to_string(),
            label: label.to_string(),
            description: Some(format!("{} 的描述", label)),
            r#type: Some("FactMemory".to_string()),
            attributes: None,
            fts_content: Some(label.to_string()),
            embedding: None,
            source_ref: None,
            valid_from: Some("2026-01-01T00:00:00+00:00".to_string()),
            valid_to: None,
            deleted_at: None,
            strength: None,
            access_count: None,
            last_accessed_at: None,
            create_time: Some("2026-01-01T00:00:00+00:00".to_string()),
            update_time: None,
        }
    }

    #[tokio::test]
    async fn insert_applies_lifecycle_defaults_and_roundtrip() {
        let db = test_db().await;
        let mapper = KgEntitiesMapperImpl::new(db);
        mapper.insert(&entity_po("n1", "节点甲")).await.unwrap();

        let po = mapper.get_by_id("a1", "n1").await.unwrap().unwrap();
        assert_eq!(po.valid_from.as_deref(), Some("2026-01-01T00:00:00+00:00"));
        assert_eq!(po.strength, Some(1.0));
        assert_eq!(po.access_count, Some(0));
        assert!(po.valid_to.is_none());
        assert!(po.deleted_at.is_none());
    }

    #[tokio::test]
    async fn default_filter_excludes_deleted_and_expired() {
        let db = test_db().await;
        let mapper = KgEntitiesMapperImpl::new(db);
        mapper.insert(&entity_po("live", "存活节点")).await.unwrap();

        let mut expired = entity_po("expired", "失效节点");
        expired.valid_to = Some("2026-06-01T00:00:00+00:00".to_string());
        mapper.insert(&expired).await.unwrap();

        let mut deleted = entity_po("deleted", "已删节点");
        deleted.deleted_at = Some("2026-06-01T00:00:00+00:00".to_string());
        mapper.insert(&deleted).await.unwrap();

        let default = mapper
            .select_by_agent_id("a1", &KgEntityQueryFilter::default())
            .await
            .unwrap();
        assert_eq!(default.len(), 1);
        assert_eq!(default[0].id, "live");

        let include_expired = mapper
            .select_by_agent_id(
                "a1",
                &KgEntityQueryFilter {
                    as_of: None,
                    include_expired: true,
                },
            )
            .await
            .unwrap();
        assert_eq!(include_expired.len(), 2);
        assert!(include_expired.iter().all(|e| e.id != "deleted"));
    }

    #[tokio::test]
    async fn as_of_returns_nodes_valid_at_that_time() {
        let db = test_db().await;
        let mapper = KgEntitiesMapperImpl::new(db);
        mapper.insert(&entity_po("old", "旧版本")).await.unwrap();

        let mut new_version = entity_po("new", "新版本");
        new_version.valid_from = Some("2026-06-01T00:00:00+00:00".to_string());

        let before = mapper
            .select_by_agent_id(
                "a1",
                &KgEntityQueryFilter {
                    as_of: Some("2026-03-01T00:00:00+00:00".to_string()),
                    include_expired: false,
                },
            )
            .await
            .unwrap();
        assert_eq!(before.len(), 1);
        assert_eq!(before[0].id, "old");

        mapper
            .supersede("a1", "old", "2026-06-01T00:00:00+00:00", &new_version, None, Vec::new())
            .await
            .unwrap();

        let before = mapper
            .select_by_agent_id(
                "a1",
                &KgEntityQueryFilter {
                    as_of: Some("2026-03-01T00:00:00+00:00".to_string()),
                    include_expired: false,
                },
            )
            .await
            .unwrap();
        assert_eq!(before.len(), 1);
        assert_eq!(before[0].id, "old");

        let after = mapper
            .select_by_agent_id(
                "a1",
                &KgEntityQueryFilter {
                    as_of: Some("2026-07-01T00:00:00+00:00".to_string()),
                    include_expired: false,
                },
            )
            .await
            .unwrap();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].id, "new");
    }

    #[tokio::test]
    async fn supersede_transaction_closes_old_and_writes_new_with_edges() {
        let db = test_db().await;
        let mapper = KgEntitiesMapperImpl::new(db.clone());
        mapper.insert(&entity_po("old", "旧事实")).await.unwrap();

        let new_po = entity_po("new", "新事实");
        let content = KgEntityContentPo {
            id: "new".to_string(),
            agent_id: "a1".to_string(),
            content: Some("新事实的完整内容".to_string()),
            create_time: None,
            update_time: None,
        };
        let edges = vec![
            KgRelationPo {
                id: "e1".to_string(),
                agent_id: "a1".to_string(),
                source_id: "parent".to_string(),
                target_id: "new".to_string(),
                relation_label: "包含".to_string(),
                path: None,
                create_time: None,
            },
            KgRelationPo {
                id: "e2".to_string(),
                agent_id: "a1".to_string(),
                source_id: "new".to_string(),
                target_id: "old".to_string(),
                relation_label: "替代".to_string(),
                path: None,
                create_time: None,
            },
        ];
        mapper
            .supersede("a1", "old", "2026-06-01T00:00:00+00:00", &new_po, Some(content), edges)
            .await
            .unwrap();

        let old = mapper.get_by_id("a1", "old").await.unwrap().unwrap();
        assert_eq!(old.valid_to.as_deref(), Some("2026-06-01T00:00:00+00:00"));

        let visible = mapper
            .select_by_agent_id("a1", &KgEntityQueryFilter::default())
            .await
            .unwrap();
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].id, "new");

        let relations: Vec<(String, String, String)> = db
            .query(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT source_id, target_id, relation_label FROM kg_relations ORDER BY id",
                )?;
                let rows = stmt.query_map([], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(StorageError::from)
            })
            .await
            .unwrap();
        assert_eq!(relations.len(), 2);
        assert!(relations.contains(&("new".to_string(), "old".to_string(), "替代".to_string())));

        let content_text: Option<String> = db
            .query(|conn| {
                conn.query_row(
                    "SELECT content FROM kg_entity_content WHERE id = 'new'",
                    [],
                    |row| row.get(0),
                )
                .map(Some)
                .map_err(StorageError::from)
            })
            .await
            .unwrap();
        assert_eq!(content_text.as_deref(), Some("新事实的完整内容"));
    }

    #[tokio::test]
    async fn supersede_rolls_back_when_insert_fails() {
        let db = test_db().await;
        let mapper = KgEntitiesMapperImpl::new(db);
        mapper.insert(&entity_po("old", "旧事实")).await.unwrap();
        mapper.insert(&entity_po("dup", "已存在")).await.unwrap();

        let result = mapper
            .supersede(
                "a1",
                "old",
                "2026-06-01T00:00:00+00:00",
                &entity_po("dup", "冲突主键"),
                None,
                Vec::new(),
            )
            .await;
        assert!(result.is_err());

        let old = mapper.get_by_id("a1", "old").await.unwrap().unwrap();
        assert!(old.valid_to.is_none());
    }

    #[tokio::test]
    async fn logic_delete_marks_deleted_at_and_hides_from_default_queries() {
        let db = test_db().await;
        let mapper = KgEntitiesMapperImpl::new(db);
        mapper.insert(&entity_po("n1", "节点甲")).await.unwrap();

        let deleted = mapper
            .logic_delete("a1", "n1", "2026-06-01T00:00:00+00:00")
            .await
            .unwrap();
        assert!(deleted);

        let po = mapper.get_by_id("a1", "n1").await.unwrap().unwrap();
        assert_eq!(po.deleted_at.as_deref(), Some("2026-06-01T00:00:00+00:00"));
        assert!(mapper
            .select_by_agent_id("a1", &KgEntityQueryFilter::default())
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn record_access_strengthens_and_caps_at_five() {
        let db = test_db().await;
        let mapper = KgEntitiesMapperImpl::new(db);
        mapper.insert(&entity_po("n1", "节点甲")).await.unwrap();

        let updated = mapper
            .record_access("a1", &["n1".to_string()], "2026-06-01T00:00:00+00:00")
            .await
            .unwrap();
        assert_eq!(updated, 1);
        let po = mapper.get_by_id("a1", "n1").await.unwrap().unwrap();
        assert_eq!(po.access_count, Some(1));
        assert_eq!(po.strength, Some(1.05));
        assert_eq!(
            po.last_accessed_at.as_deref(),
            Some("2026-06-01T00:00:00+00:00")
        );

        for _ in 0..200 {
            mapper
                .record_access("a1", &["n1".to_string()], "2026-06-01T00:00:00+00:00")
                .await
                .unwrap();
        }
        let po = mapper.get_by_id("a1", "n1").await.unwrap().unwrap();
        assert_eq!(po.strength, Some(5.0));
    }

    #[tokio::test]
    async fn select_dialogue_summary_ids_by_raw_refs_matches_and_dedups() {
        let db = test_db().await;
        let mapper = KgEntitiesMapperImpl::new(db);

        let mut s1 = entity_po("sum1", "摘要一");
        s1.r#type = Some("DialogueSummary".to_string());
        s1.source_ref = Some("raw:r1,r2,r3".to_string());
        mapper.insert(&s1).await.unwrap();

        let mut s2 = entity_po("sum2", "摘要二");
        s2.r#type = Some("DialogueSummary".to_string());
        s2.source_ref = Some("raw:r3,r4".to_string());
        mapper.insert(&s2).await.unwrap();

        let mut other = entity_po("fact1", "普通事实");
        other.source_ref = Some("raw:r2".to_string());
        mapper.insert(&other).await.unwrap();

        let ids = mapper
            .select_dialogue_summary_ids_by_raw_refs("a1", &["r2".to_string(), "r4".to_string()])
            .await
            .unwrap();
        assert_eq!(ids.len(), 2);
        assert!(ids.contains(&"sum1".to_string()));
        assert!(ids.contains(&"sum2".to_string()));

        let ids = mapper
            .select_dialogue_summary_ids_by_raw_refs("a1", &["r1".to_string(), "r2".to_string()])
            .await
            .unwrap();
        assert_eq!(ids, vec!["sum1".to_string()], "多个 raw id 命中同一摘要节点时应去重");

        let ids = mapper
            .select_dialogue_summary_ids_by_raw_refs("a1", &[])
            .await
            .unwrap();
        assert!(ids.is_empty(), "空 raw id 列表应返回空");

        let ids = mapper
            .select_dialogue_summary_ids_by_raw_refs("a2", &["r2".to_string()])
            .await
            .unwrap();
        assert!(ids.is_empty(), "其他 agent 不应命中");
    }
}
