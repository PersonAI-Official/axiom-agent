//! 技能 Mapper

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::SkillPo;
use crate::error::{Result, StorageError};

/// 技能 Mapper trait
#[async_trait]
pub trait SkillMapper: Send + Sync {
    async fn select_all(&self) -> Result<Vec<SkillPo>>;
    async fn select_page(
        &self,
        keyword: &str,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<SkillPo>>;
    async fn count_by_condition(&self, keyword: &str) -> Result<i64>;
    async fn search_by_keyword(&self, keyword: &str, limit: i64) -> Result<Vec<SkillPo>>;
    async fn get_by_id(&self, id: &str) -> Result<Option<SkillPo>>;
    async fn insert(&self, po: &SkillPo) -> Result<()>;
    async fn update(&self, po: &SkillPo) -> Result<()>;
    async fn delete(&self, id: &str) -> Result<()>;
}

/// 技能 Mapper 实现
pub struct SkillMapperImpl {
    db: Arc<DbPool>,
}

/// 将查询结果行映射为 SkillPo（列顺序：id, name, description, content, create_time, update_time）
fn map_skill_row(row: &rusqlite::Row) -> rusqlite::Result<SkillPo> {
    Ok(SkillPo {
        id: row.get(0)?,
        name: row.get(1)?,
        description: row.get(2)?,
        content: row.get(3)?,
        create_time: row.get(4)?,
        update_time: row.get(5)?,
    })
}

impl SkillMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl SkillMapper for SkillMapperImpl {
    async fn select_all(&self) -> Result<Vec<SkillPo>> {
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, name, description, content, create_time, update_time \
                     FROM skill ORDER BY create_time DESC",
                )?;
                let rows = stmt.query_map([], map_skill_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_page(
        &self,
        keyword: &str,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<SkillPo>> {
        let keyword = format!("%{}%", keyword);
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, name, description, content, create_time, update_time \
                     FROM skill WHERE name LIKE ? OR description LIKE ? \
                     ORDER BY create_time DESC LIMIT ? OFFSET ?",
                )?;
                let rows = stmt.query_map(
                    rusqlite::params![keyword, keyword, limit, offset],
                    map_skill_row,
                )?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn count_by_condition(&self, keyword: &str) -> Result<i64> {
        let keyword = format!("%{}%", keyword);
        self.db
            .query(move |conn| {
                let count: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM skill \
                     WHERE name LIKE ? OR description LIKE ?",
                    rusqlite::params![keyword, keyword],
                    |row| row.get(0),
                )?;
                Ok(count)
            })
            .await
    }

    async fn search_by_keyword(&self, keyword: &str, limit: i64) -> Result<Vec<SkillPo>> {
        let keyword = keyword.to_string();
        let trigram = crate::mapper::fts_query::build_trigram_query(&keyword);
        self.db
            .query(move |conn| {
                // 优先 FTS 全文检索（trigram，≥3 字的词 OR 匹配 + <3 字的词 LIKE 兜底），按相关度排序；
                // 无命中时回退整串 LIKE 模糊匹配
                let fts_result = (|| -> rusqlite::Result<Vec<SkillPo>> {
                    let mut conditions: Vec<String> = Vec::new();
                    let mut params: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
                    if let Some(match_expr) = &trigram.match_expr {
                        conditions.push("f.fts_content MATCH ?".to_string());
                        params.push(Box::new(match_expr.clone()));
                    }
                    for term in &trigram.like_terms {
                        conditions.push("f.fts_content LIKE ? ESCAPE '\\'".to_string());
                        params.push(Box::new(crate::mapper::fts_query::like_pattern(term)));
                    }
                    if conditions.is_empty() {
                        return Ok(Vec::new());
                    }
                    let sql = format!(
                        "SELECT s.id, s.name, s.description, s.content, s.create_time, s.update_time \
                         FROM skill s \
                         JOIN skill_fts f ON f.id = s.id \
                         WHERE {} \
                         ORDER BY f.rank LIMIT ?",
                        conditions.join(" OR ")
                    );
                    params.push(Box::new(limit));
                    let param_refs: Vec<&dyn rusqlite::ToSql> =
                        params.iter().map(|p| &**p).collect();
                    let mut stmt = conn.prepare(&sql)?;
                    let rows = stmt.query_map(param_refs.as_slice(), map_skill_row)?;
                    rows.collect::<rusqlite::Result<Vec<_>>>()
                })();
                match fts_result {
                    Ok(results) if !results.is_empty() => Ok(results),
                    _ => {
                        let like_keyword = format!("%{}%", keyword);
                        let mut stmt = conn.prepare(
                            "SELECT id, name, description, content, create_time, update_time \
                             FROM skill WHERE name LIKE ? OR description LIKE ? \
                             ORDER BY create_time DESC LIMIT ?",
                        )?;
                        let rows = stmt.query_map(
                            rusqlite::params![like_keyword, like_keyword, limit],
                            map_skill_row,
                        )?;
                        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
                    }
                }
            })
            .await
    }

    async fn get_by_id(&self, id: &str) -> Result<Option<SkillPo>> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, name, description, content, create_time, update_time \
                     FROM skill WHERE id = ?",
                )?;
                let mut rows = stmt.query_map(rusqlite::params![id], map_skill_row)?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn insert(&self, po: &SkillPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO skill (id, name, description, content, create_time, \
                     update_time) VALUES (?, ?, ?, ?, ?, ?)",
                    rusqlite::params![
                        po.id,
                        po.name,
                        po.description,
                        po.content,
                        po.create_time,
                        po.update_time,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn update(&self, po: &SkillPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE skill SET name = ?, description = ?, content = ?, \
                     update_time = ? WHERE id = ?",
                    rusqlite::params![
                        po.name,
                        po.description,
                        po.content,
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
                conn.execute("DELETE FROM skill WHERE id = ?", rusqlite::params![id])?;
                Ok(())
            })
            .await
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::ffi;

    const SKILL_TABLE_DDL: &str = r#"
        CREATE TABLE IF NOT EXISTS `skill` (
            `id` VARCHAR(60) PRIMARY KEY,
            `name` VARCHAR(300) NOT NULL,
            `description` VARCHAR(1000),
            `content` TEXT,
            `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
            `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
        );
    "#;

    const SKILL_FTS_SQL: &str = r#"
        CREATE VIRTUAL TABLE IF NOT EXISTS `skill_fts` USING fts5(
            id UNINDEXED, fts_content,
            tokenize = 'trigram'
        );
        INSERT INTO `skill_fts` (id, fts_content)
        SELECT id, name || ' ' || IFNULL(description, '') FROM `skill`
        WHERE id NOT IN (SELECT id FROM `skill_fts`);
        CREATE TRIGGER IF NOT EXISTS `skill_fts_ai` AFTER INSERT ON `skill` BEGIN
            INSERT INTO `skill_fts` (id, fts_content)
            VALUES (new.id, new.name || ' ' || IFNULL(new.description, ''));
        END;
        CREATE TRIGGER IF NOT EXISTS `skill_fts_ad` AFTER DELETE ON `skill` BEGIN
            DELETE FROM `skill_fts` WHERE id = old.id;
        END;
        CREATE TRIGGER IF NOT EXISTS `skill_fts_au` AFTER UPDATE ON `skill` BEGIN
            DELETE FROM `skill_fts` WHERE id = old.id;
            INSERT INTO `skill_fts` (id, fts_content)
            VALUES (new.id, new.name || ' ' || IFNULL(new.description, ''));
        END;
    "#;

    fn skill_po(id: &str, name: &str, description: &str) -> SkillPo {
        SkillPo {
            id: id.to_string(),
            name: name.to_string(),
            description: Some(description.to_string()),
            content: None,
            create_time: None,
            update_time: None,
        }
    }

    async fn test_db() -> Arc<DbPool> {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            let resource_root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .and_then(std::path::Path::parent)
                .expect("crab-storage workspace root")
                .join("resources");
            ffi::libsimple::load_libsimple(conn, &resource_root)?;
            conn.execute_batch(SKILL_TABLE_DDL)?;
            Ok(())
        })
        .await
        .unwrap();
        db
    }

    async fn apply_skill_fts_migration(db: &Arc<DbPool>) {
        db.query(|conn| {
            conn.execute_batch(SKILL_FTS_SQL)?;
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn test_search_by_keyword_fts_backfill_and_trigger_sync() {
        let db = test_db().await;
        let mapper = SkillMapperImpl::new(db.clone());

        // 迁移前已存在的技能：验证迁移 SQL 的存量回填
        mapper
            .insert(&skill_po("s1", "配置文件解析", "解析各类配置文件"))
            .await
            .unwrap();
        apply_skill_fts_migration(&db).await;

        let hits = mapper.search_by_keyword("配置文件", 10).await.unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "s1");

        // INSERT 触发器同步
        mapper
            .insert(&skill_po("s2", "周报生成工具", "生成每周工作周报文档"))
            .await
            .unwrap();
        let hits = mapper.search_by_keyword("周报生成", 10).await.unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "s2");

        // UPDATE 触发器同步：内容改走后查不到旧词
        mapper
            .update(&skill_po("s1", "日程管理助手", "管理每日日程安排"))
            .await
            .unwrap();
        assert!(mapper
            .search_by_keyword("配置文件", 10)
            .await
            .unwrap()
            .is_empty());
        let hits = mapper.search_by_keyword("日程安排", 10).await.unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "s1");

        // DELETE 触发器同步
        mapper.delete("s1").await.unwrap();
        assert!(mapper
            .search_by_keyword("日程安排", 10)
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn test_search_by_keyword_like_fallback() {
        // 两字词无法被 trigram FTS 命中时，回退 LIKE 子串匹配
        let db = test_db().await;
        apply_skill_fts_migration(&db).await;
        let mapper = SkillMapperImpl::new(db);
        mapper
            .insert(&skill_po("s1", "数据汇总", "按月汇总销售数据"))
            .await
            .unwrap();

        let hits = mapper.search_by_keyword("汇总", 10).await.unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "s1");
    }

    #[tokio::test]
    async fn test_search_by_keyword_without_fts_table_falls_back_to_like() {
        // 未执行 FTS 迁移（无 skill_fts 表 / 无 jieba_query 之外的依赖）时回退 LIKE
        let db = test_db().await;
        let mapper = SkillMapperImpl::new(db);
        mapper
            .insert(&skill_po("s1", "数据汇总", "按月汇总销售数据"))
            .await
            .unwrap();

        let hits = mapper.search_by_keyword("汇总", 10).await.unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "s1");
    }
}
