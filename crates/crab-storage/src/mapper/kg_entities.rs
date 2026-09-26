//! 知识图谱实体 Mapper

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::{KgEntityContentPo, KgEntityPo, KgRelationPo};
use crate::error::{Result, StorageError};

const COLUMNS: &str = "id, label, description, type, attributes, fts_content, \
     embedding, source_ref, server_ids, quest_ids, valid_from, valid_to, deleted_at, strength, access_count, \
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

/// 图谱展示用的轻量实体行（仅渲染必要字段，不含 embedding/attributes/fts_content）
#[derive(Debug, Clone)]
pub struct KgEntitySlimPo {
    pub id: String,
    pub label: String,
    pub r#type: Option<String>,
}

/// 知识图谱实体 Mapper trait
#[async_trait]
pub trait KgEntitiesMapper: Send + Sync {
    async fn insert(&self, po: &KgEntityPo) -> Result<()>;
    async fn update(&self, po: &KgEntityPo) -> Result<()>;
    async fn delete(&self, id: &str) -> Result<()>;
    async fn get_by_id(&self, id: &str) -> Result<Option<KgEntityPo>>;
    async fn select_all(&self, filter: &KgEntityQueryFilter) -> Result<Vec<KgEntityPo>>;
    async fn select_slim(&self, filter: &KgEntityQueryFilter) -> Result<Vec<KgEntitySlimPo>>;
    async fn search_fts(
        &self,
        query: &str,
        limit: i64,
        filter: &KgEntityQueryFilter,
    ) -> Result<Vec<KgEntityPo>>;
    async fn search_fts_in_scope(
        &self,
        query: &str,
        entity_ids: &[String],
        limit: i64,
    ) -> Result<Vec<KgEntityPo>>;
    async fn backfill_fts_content(&self) -> Result<u64>;
    async fn logic_delete(&self, id: &str, now: &str) -> Result<bool>;
    /// 恢复节点有效期（清除 valid_to），用于替代者被删除后接续替代链
    async fn restore_validity(&self, id: &str, now: &str) -> Result<bool>;
    async fn record_access(&self, ids: &[String], now: &str) -> Result<u64>;
    async fn supersede(
        &self,
        old_id: &str,
        now: &str,
        new_po: &KgEntityPo,
        content_po: Option<KgEntityContentPo>,
        edges: Vec<KgRelationPo>,
    ) -> Result<()>;
    /// 按 raw_memory id 反查 DialogueSummary 摘要节点 id（source_ref 形如 `raw:<id1>,<id2>,...`）
    async fn select_dialogue_summary_ids_by_raw_refs(
        &self,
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
        label: row.get(1)?,
        description: row.get(2)?,
        r#type: row.get(3)?,
        attributes: row.get(4)?,
        fts_content: row.get(5)?,
        embedding: row.get(6)?,
        source_ref: row.get(7)?,
        server_ids: row.get(8)?,
        quest_ids: row.get(9)?,
        valid_from: row.get(10)?,
        valid_to: row.get(11)?,
        deleted_at: row.get(12)?,
        strength: row.get(13)?,
        access_count: row.get(14)?,
        last_accessed_at: row.get(15)?,
        create_time: row.get(16)?,
        update_time: row.get(17)?,
    })
}

fn insert_entity(conn: &rusqlite::Connection, po: &KgEntityPo) -> Result<()> {
    conn.execute(
        "INSERT INTO kg_entities (id, label, description, type, attributes, \
         fts_content, embedding, source_ref, server_ids, quest_ids, valid_from, valid_to, deleted_at, strength, \
         access_count, last_accessed_at, create_time, update_time) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, IFNULL(?, 1.0), IFNULL(?, 0), ?, ?, ?)",
        rusqlite::params![
            po.id,
            po.label,
            po.description,
            po.r#type,
            po.attributes,
            po.fts_content,
            po.embedding,
            po.source_ref,
            po.server_ids,
            po.quest_ids,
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
                     WHERE id = ?",
                    rusqlite::params![
                        po.label,
                        po.description,
                        po.r#type,
                        po.attributes,
                        po.fts_content,
                        po.embedding,
                        po.source_ref,
                        po.update_time,
                        po.id,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn delete(&self, id: &str) -> Result<()> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "DELETE FROM kg_entities WHERE id = ?",
                    rusqlite::params![id],
                )?;
                Ok(())
            })
            .await
    }

    async fn get_by_id(&self, id: &str) -> Result<Option<KgEntityPo>> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {} FROM kg_entities WHERE id = ?",
                    COLUMNS
                ))?;
                let mut rows = stmt.query_map(rusqlite::params![id], map_row)?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn select_all(&self, filter: &KgEntityQueryFilter) -> Result<Vec<KgEntityPo>> {
        let now = chrono::Utc::now().to_rfc3339();
        let (clause, clause_params) = filter.clause(&now);
        self.db
            .query(move |conn| {
                let sql = format!(
                    "SELECT {} FROM kg_entities WHERE 1 = 1{} ORDER BY create_time ASC",
                    COLUMNS, clause
                );
                let mut stmt = conn.prepare(&sql)?;
                let params: Vec<Box<dyn rusqlite::ToSql>> = clause_params
                    .iter()
                    .map(|p| Box::new(p.clone()) as Box<dyn rusqlite::ToSql>)
                    .collect();
                let param_refs: Vec<&dyn rusqlite::ToSql> =
                    params.iter().map(|p| &**p).collect();
                let rows = stmt.query_map(param_refs.as_slice(), map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_slim(&self, filter: &KgEntityQueryFilter) -> Result<Vec<KgEntitySlimPo>> {
        let now = chrono::Utc::now().to_rfc3339();
        let (clause, clause_params) = filter.clause(&now);
        self.db
            .query(move |conn| {
                let sql = format!(
                    "SELECT id, label, type FROM kg_entities WHERE 1 = 1{} ORDER BY create_time ASC",
                    clause
                );
                let mut stmt = conn.prepare(&sql)?;
                let params: Vec<Box<dyn rusqlite::ToSql>> = clause_params
                    .iter()
                    .map(|p| Box::new(p.clone()) as Box<dyn rusqlite::ToSql>)
                    .collect();
                let param_refs: Vec<&dyn rusqlite::ToSql> =
                    params.iter().map(|p| &**p).collect();
                let rows = stmt.query_map(param_refs.as_slice(), |row| {
                    Ok(KgEntitySlimPo {
                        id: row.get(0)?,
                        label: row.get(1)?,
                        r#type: row.get(2)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn search_fts(
        &self,
        query: &str,
        limit: i64,
        filter: &KgEntityQueryFilter,
    ) -> Result<Vec<KgEntityPo>> {
        let trigram = crate::mapper::fts_query::build_trigram_query(query);
        let now = chrono::Utc::now().to_rfc3339();
        let (clause, clause_params) = filter.clause(&now);
        self.db
            .query(move |conn| {
                // ≥3 字的词走 trigram MATCH（OR），<3 字的词 LIKE 子串兜底
                let mut conditions: Vec<String> = Vec::new();
                let mut params: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
                if let Some(match_expr) = &trigram.match_expr {
                    conditions.push(
                        "id IN (SELECT id FROM kg_entities_fts WHERE fts_content MATCH ?)"
                            .to_string(),
                    );
                    params.push(Box::new(match_expr.clone()));
                }
                for term in &trigram.like_terms {
                    conditions.push("fts_content LIKE ? ESCAPE '\\'".to_string());
                    params.push(Box::new(crate::mapper::fts_query::like_pattern(term)));
                }
                if conditions.is_empty() {
                    return Ok(Vec::new());
                }
                let sql = format!(
                    "SELECT {} FROM kg_entities \
                     WHERE ({}){} \
                     ORDER BY create_time DESC LIMIT ?",
                    COLUMNS,
                    conditions.join(" OR "),
                    clause
                );
                let mut stmt = conn.prepare(&sql)?;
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
        query: &str,
        entity_ids: &[String],
        limit: i64,
    ) -> Result<Vec<KgEntityPo>> {
        if entity_ids.is_empty() {
            return Ok(Vec::new());
        }
        let trigram = crate::mapper::fts_query::build_trigram_query(query);
        let entity_ids = entity_ids.to_vec();
        let now = chrono::Utc::now().to_rfc3339();
        self.db
            .query(move |conn| {
                let mut conditions: Vec<String> = Vec::new();
                let mut params: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
                if let Some(match_expr) = &trigram.match_expr {
                    conditions.push(
                        "id IN (SELECT id FROM kg_entities_fts WHERE fts_content MATCH ?)"
                            .to_string(),
                    );
                    params.push(Box::new(match_expr.clone()));
                }
                for term in &trigram.like_terms {
                    conditions.push("fts_content LIKE ? ESCAPE '\\'".to_string());
                    params.push(Box::new(crate::mapper::fts_query::like_pattern(term)));
                }
                if conditions.is_empty() {
                    return Ok(Vec::new());
                }
                let placeholders = entity_ids
                    .iter()
                    .map(|_| "?")
                    .collect::<Vec<_>>()
                    .join(",");
                let sql = format!(
                    "SELECT {} FROM kg_entities \
                     WHERE ({}) \
                     AND id IN ({}) \
                     AND deleted_at IS NULL AND (valid_to IS NULL OR valid_to > ?) \
                     ORDER BY create_time DESC LIMIT ?",
                    COLUMNS,
                    conditions.join(" OR "),
                    placeholders
                );
                let mut stmt = conn.prepare(&sql)?;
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

    async fn backfill_fts_content(&self) -> Result<u64> {
        self.db
            .query(move |conn| {
                let rows = conn.execute(
                    "UPDATE kg_entities \
                     SET fts_content = trim(label || ' ' || ifnull(description, '') || ' ' || ifnull(attributes, '')) \
                     WHERE fts_content IS NULL",
                    [],
                )?;
                Ok(rows as u64)
            })
            .await
    }

    async fn logic_delete(&self, id: &str, now: &str) -> Result<bool> {
        let id = id.to_string();
        let now = now.to_string();
        self.db
            .query(move |conn| {
                let rows = conn.execute(
                    "UPDATE kg_entities SET deleted_at = ?, update_time = ? \
                     WHERE id = ?",
                    rusqlite::params![now, now, id],
                )?;
                Ok(rows > 0)
            })
            .await
    }

    async fn restore_validity(&self, id: &str, now: &str) -> Result<bool> {
        let id = id.to_string();
        let now = now.to_string();
        self.db
            .query(move |conn| {
                let rows = conn.execute(
                    "UPDATE kg_entities SET valid_to = NULL, update_time = ? \
                     WHERE id = ? AND deleted_at IS NULL AND valid_to IS NOT NULL",
                    rusqlite::params![now, id],
                )?;
                Ok(rows > 0)
            })
            .await
    }

    async fn record_access(&self, ids: &[String], now: &str) -> Result<u64> {
        if ids.is_empty() {
            return Ok(0);
        }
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
                     WHERE id IN ({})",
                    placeholders
                );
                let mut params: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
                params.push(Box::new(now.clone()));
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
        old_id: &str,
        now: &str,
        new_po: &KgEntityPo,
        content_po: Option<KgEntityContentPo>,
        edges: Vec<KgRelationPo>,
    ) -> Result<()> {
        let old_id = old_id.to_string();
        let now = now.to_string();
        let new_po = new_po.clone();
        self.db
            .query(move |conn| {
                conn.execute_batch("BEGIN IMMEDIATE")?;
                let result = (|| -> Result<()> {
                    conn.execute(
                        "UPDATE kg_entities SET valid_to = ?, update_time = ? \
                         WHERE id = ?",
                        rusqlite::params![now, now, old_id],
                    )?;
                    insert_entity(conn, &new_po)?;
                    if let Some(content) = &content_po {
                        conn.execute(
                            "INSERT INTO kg_entity_content (id, content, create_time, update_time) \
                             VALUES (?, ?, ?, ?)",
                            rusqlite::params![
                                content.id,
                                content.content,
                                content.create_time,
                                content.update_time,
                            ],
                        )?;
                    }
                    for edge in &edges {
                        conn.execute(
                            "INSERT INTO kg_relations (id, source_id, target_id, relation_label, path, create_time) \
                             VALUES (?, ?, ?, ?, ?, ?)",
                            rusqlite::params![
                                edge.id,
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
        raw_ids: &[String],
    ) -> Result<Vec<String>> {
        if raw_ids.is_empty() {
            return Ok(Vec::new());
        }
        let raw_ids = raw_ids.to_vec();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id FROM kg_entities \
                     WHERE type = 'DialogueSummary' AND source_ref LIKE '%'||?||'%'",
                )?;
                let mut ids = Vec::new();
                let mut seen = std::collections::HashSet::new();
                for raw_id in &raw_ids {
                    let rows = stmt.query_map(rusqlite::params![raw_id], |row| {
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

    /// 与 V1_1_9 迁移后 schema 对齐的最小测试建表语句
    /// （kg_entities / kg_entity_content / kg_relations + FTS 虚拟表与触发器）
    const TEST_DDL: &str = r#"
CREATE TABLE `kg_entities` (
    `id` VARCHAR(60) PRIMARY KEY,
    `label` VARCHAR(300) NOT NULL,
    `description` VARCHAR(1000),
    `type` VARCHAR(100),
    `attributes` TEXT,
    `fts_content` TEXT,
    `embedding` TEXT,
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `source_ref` TEXT,
    `server_ids` TEXT,
    `quest_ids` TEXT,
    `valid_from` TEXT,
    `valid_to` TEXT,
    `deleted_at` TEXT,
    `strength` REAL DEFAULT 1.0,
    `access_count` INTEGER DEFAULT 0,
    `last_accessed_at` TEXT
);
CREATE TABLE `kg_entity_content` (
    `id` VARCHAR(60) PRIMARY KEY,
    `content` TEXT,
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    FOREIGN KEY (`id`) REFERENCES `kg_entities`(`id`) ON DELETE CASCADE
);
CREATE TABLE `kg_relations` (
    `id` VARCHAR(60) PRIMARY KEY,
    `source_id` VARCHAR(60) NOT NULL,
    `target_id` VARCHAR(60) NOT NULL,
    `relation_label` VARCHAR(300) NOT NULL,
    `path` VARCHAR(1000),
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);
CREATE VIRTUAL TABLE `kg_entities_fts` USING fts5(id UNINDEXED, fts_content, tokenize = 'trigram');
CREATE TRIGGER `kg_entities_ai` AFTER INSERT ON `kg_entities` BEGIN
    INSERT INTO `kg_entities_fts` (id, fts_content) VALUES (new.id, new.fts_content);
END;
CREATE TRIGGER `kg_entities_ad` AFTER DELETE ON `kg_entities` BEGIN
    DELETE FROM `kg_entities_fts` WHERE id = old.id;
END;
CREATE TRIGGER `kg_entities_au` AFTER UPDATE ON `kg_entities` BEGIN
    DELETE FROM `kg_entities_fts` WHERE id = old.id;
    INSERT INTO `kg_entities_fts` (id, fts_content) VALUES (new.id, new.fts_content);
END;
"#;

    async fn test_db() -> Arc<DbPool> {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            conn.execute_batch(TEST_DDL)?;
            Ok(())
        })
        .await
        .unwrap();
        db
    }

    fn entity_po(id: &str, label: &str) -> KgEntityPo {
        KgEntityPo {
            id: id.to_string(),
            label: label.to_string(),
            description: Some(format!("{} 的描述", label)),
            r#type: Some("FactMemory".to_string()),
            attributes: None,
            fts_content: Some(label.to_string()),
            embedding: None,
            source_ref: None,
            server_ids: None,
            quest_ids: None,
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
    async fn insert_roundtrips_scope_columns() {
        let db = test_db().await;
        let mapper = KgEntitiesMapperImpl::new(db);
        let mut po = entity_po("scoped", "主机相关记忆");
        po.server_ids = Some("srv-1,srv-2".to_string());
        po.quest_ids = Some("q-1".to_string());
        mapper.insert(&po).await.unwrap();

        let loaded = mapper.get_by_id("scoped").await.unwrap().unwrap();
        assert_eq!(loaded.server_ids.as_deref(), Some("srv-1,srv-2"));
        assert_eq!(loaded.quest_ids.as_deref(), Some("q-1"));

        // 未设置出处时保持 NULL（表示通用记忆）
        let plain = mapper.get_by_id("n1").await.unwrap();
        assert!(plain.is_none());
        mapper.insert(&entity_po("plain", "通用记忆")).await.unwrap();
        let plain = mapper.get_by_id("plain").await.unwrap().unwrap();
        assert!(plain.server_ids.is_none());
        assert!(plain.quest_ids.is_none());
    }

    #[tokio::test]
    async fn insert_applies_lifecycle_defaults_and_roundtrip() {
        let db = test_db().await;
        let mapper = KgEntitiesMapperImpl::new(db);
        mapper.insert(&entity_po("n1", "节点甲")).await.unwrap();

        let po = mapper.get_by_id("n1").await.unwrap().unwrap();
        assert_eq!(po.valid_from.as_deref(), Some("2026-01-01T00:00:00+00:00"));
        assert_eq!(po.strength, Some(1.0));
        assert_eq!(po.access_count, Some(0));
        assert!(po.valid_to.is_none());
        assert!(po.deleted_at.is_none());
    }

    #[tokio::test]
    async fn search_fts_matches_chinese_two_char_terms_via_like_fallback() {
        // 回归：FTS 表为 trigram 分词，双字中文词无法走索引，须由 LIKE 兜底命中
        let db = test_db().await;
        let mapper = KgEntitiesMapperImpl::new(db);
        let mut po = entity_po("pref-1", "喜欢吃西红柿");
        po.fts_content = Some(
            "喜欢吃西红柿 用户喜欢吃西红柿，在涉及会议用餐、差旅订餐等餐饮场景时优先选择".to_string(),
        );
        mapper.insert(&po).await.unwrap();

        let hits = mapper
            .search_fts("吃饭 美食 口味 餐饮", 10, &KgEntityQueryFilter::default())
            .await
            .unwrap();
        assert!(hits.iter().any(|e| e.id == "pref-1"), "双字词查询应命中: {:?}", hits.iter().map(|e| &e.id).collect::<Vec<_>>());

        // ≥3 字词走 trigram 子串匹配
        let hits = mapper
            .search_fts("西红柿", 10, &KgEntityQueryFilter::default())
            .await
            .unwrap();
        assert!(hits.iter().any(|e| e.id == "pref-1"));

        // 无关联词不命中
        let hits = mapper
            .search_fts("量子计算机", 10, &KgEntityQueryFilter::default())
            .await
            .unwrap();
        assert!(hits.is_empty());
    }

    #[tokio::test]
    async fn search_fts_in_scope_also_supports_short_terms() {
        let db = test_db().await;
        let mapper = KgEntitiesMapperImpl::new(db);
        let mut po = entity_po("pref-2", "喜欢吃西红柿");
        po.fts_content = Some("喜欢吃西红柿 餐饮场景优先".to_string());
        mapper.insert(&po).await.unwrap();

        let hits = mapper
            .search_fts_in_scope("餐饮", &["pref-2".to_string()], 10)
            .await
            .unwrap();
        assert_eq!(hits.len(), 1);

        let hits = mapper
            .search_fts_in_scope("餐饮", &["other".to_string()], 10)
            .await
            .unwrap();
        assert!(hits.is_empty());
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
            .select_all(&KgEntityQueryFilter::default())
            .await
            .unwrap();
        assert_eq!(default.len(), 1);
        assert_eq!(default[0].id, "live");

        let include_expired = mapper
            .select_all(&KgEntityQueryFilter {
                as_of: None,
                include_expired: true,
            })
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
            .select_all(&KgEntityQueryFilter {
                as_of: Some("2026-03-01T00:00:00+00:00".to_string()),
                include_expired: false,
            })
            .await
            .unwrap();
        assert_eq!(before.len(), 1);
        assert_eq!(before[0].id, "old");

        mapper
            .supersede("old", "2026-06-01T00:00:00+00:00", &new_version, None, Vec::new())
            .await
            .unwrap();

        let before = mapper
            .select_all(&KgEntityQueryFilter {
                as_of: Some("2026-03-01T00:00:00+00:00".to_string()),
                include_expired: false,
            })
            .await
            .unwrap();
        assert_eq!(before.len(), 1);
        assert_eq!(before[0].id, "old");

        let after = mapper
            .select_all(&KgEntityQueryFilter {
                as_of: Some("2026-07-01T00:00:00+00:00".to_string()),
                include_expired: false,
            })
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
            content: Some("新事实的完整内容".to_string()),
            create_time: None,
            update_time: None,
        };
        let edges = vec![
            KgRelationPo {
                id: "e1".to_string(),
                source_id: "parent".to_string(),
                target_id: "new".to_string(),
                relation_label: "包含".to_string(),
                path: None,
                create_time: None,
            },
            KgRelationPo {
                id: "e2".to_string(),
                source_id: "new".to_string(),
                target_id: "old".to_string(),
                relation_label: "替代".to_string(),
                path: None,
                create_time: None,
            },
        ];
        mapper
            .supersede("old", "2026-06-01T00:00:00+00:00", &new_po, Some(content), edges)
            .await
            .unwrap();

        let old = mapper.get_by_id("old").await.unwrap().unwrap();
        assert_eq!(old.valid_to.as_deref(), Some("2026-06-01T00:00:00+00:00"));

        let visible = mapper
            .select_all(&KgEntityQueryFilter::default())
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
                "old",
                "2026-06-01T00:00:00+00:00",
                &entity_po("dup", "冲突主键"),
                None,
                Vec::new(),
            )
            .await;
        assert!(result.is_err());

        let old = mapper.get_by_id("old").await.unwrap().unwrap();
        assert!(old.valid_to.is_none());
    }

    #[tokio::test]
    async fn logic_delete_marks_deleted_at_and_hides_from_default_queries() {
        let db = test_db().await;
        let mapper = KgEntitiesMapperImpl::new(db);
        mapper.insert(&entity_po("n1", "节点甲")).await.unwrap();

        let deleted = mapper
            .logic_delete("n1", "2026-06-01T00:00:00+00:00")
            .await
            .unwrap();
        assert!(deleted);

        let po = mapper.get_by_id("n1").await.unwrap().unwrap();
        assert_eq!(po.deleted_at.as_deref(), Some("2026-06-01T00:00:00+00:00"));
        assert!(mapper
            .select_all(&KgEntityQueryFilter::default())
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn restore_validity_clears_valid_to() {
        let db = test_db().await;
        let mapper = KgEntitiesMapperImpl::new(db);
        let mut po = entity_po("n1", "节点甲");
        po.valid_to = Some("2026-06-01T00:00:00+00:00".to_string());
        mapper.insert(&po).await.unwrap();

        let restored = mapper
            .restore_validity("n1", "2026-08-07T00:00:00+00:00")
            .await
            .unwrap();
        assert!(restored);
        let po = mapper.get_by_id("n1").await.unwrap().unwrap();
        assert!(po.valid_to.is_none());

        let again = mapper
            .restore_validity("n1", "2026-08-07T00:00:00+00:00")
            .await
            .unwrap();
        assert!(!again);
    }

    #[tokio::test]
    async fn record_access_strengthens_and_caps_at_five() {
        let db = test_db().await;
        let mapper = KgEntitiesMapperImpl::new(db);
        mapper.insert(&entity_po("n1", "节点甲")).await.unwrap();

        let updated = mapper
            .record_access(&["n1".to_string()], "2026-06-01T00:00:00+00:00")
            .await
            .unwrap();
        assert_eq!(updated, 1);
        let po = mapper.get_by_id("n1").await.unwrap().unwrap();
        assert_eq!(po.access_count, Some(1));
        assert_eq!(po.strength, Some(1.05));
        assert_eq!(
            po.last_accessed_at.as_deref(),
            Some("2026-06-01T00:00:00+00:00")
        );

        for _ in 0..200 {
            mapper
                .record_access(&["n1".to_string()], "2026-06-01T00:00:00+00:00")
                .await
                .unwrap();
        }
        let po = mapper.get_by_id("n1").await.unwrap().unwrap();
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
            .select_dialogue_summary_ids_by_raw_refs(&["r2".to_string(), "r4".to_string()])
            .await
            .unwrap();
        assert_eq!(ids.len(), 2);
        assert!(ids.contains(&"sum1".to_string()));
        assert!(ids.contains(&"sum2".to_string()));

        let ids = mapper
            .select_dialogue_summary_ids_by_raw_refs(&["r1".to_string(), "r2".to_string()])
            .await
            .unwrap();
        assert_eq!(ids, vec!["sum1".to_string()], "多个 raw id 命中同一摘要节点时应去重");

        let ids = mapper
            .select_dialogue_summary_ids_by_raw_refs(&[])
            .await
            .unwrap();
        assert!(ids.is_empty(), "空 raw id 列表应返回空");
    }
}
