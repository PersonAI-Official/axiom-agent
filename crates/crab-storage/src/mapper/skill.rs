//! 技能 Mapper

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::SkillPo;
use crate::error::{Result, StorageError};

/// 技能 Mapper trait
#[async_trait]
pub trait SkillMapper: Send + Sync {
    async fn select_by_agent_id(&self, agent_id: &str) -> Result<Vec<SkillPo>>;
    async fn select_page(
        &self,
        agent_id: &str,
        keyword: &str,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<SkillPo>>;
    async fn count_by_condition(&self, agent_id: &str, keyword: &str) -> Result<i64>;
    async fn search_by_keyword(&self, agent_id: &str, keyword: &str, limit: i64) -> Result<Vec<SkillPo>>;
    async fn get_by_id(&self, id: &str) -> Result<Option<SkillPo>>;
    async fn insert(&self, po: &SkillPo) -> Result<()>;
    async fn update(&self, po: &SkillPo) -> Result<()>;
    async fn delete(&self, id: &str) -> Result<()>;
}

/// 技能 Mapper 实现
pub struct SkillMapperImpl {
    db: Arc<DbPool>,
}

/// 将查询结果行映射为 SkillPo（列顺序：id, agent_id, name, description, content, create_time, update_time）
fn map_skill_row(row: &rusqlite::Row) -> rusqlite::Result<SkillPo> {
    Ok(SkillPo {
        id: row.get(0)?,
        agent_id: row.get(1)?,
        name: row.get(2)?,
        description: row.get(3)?,
        content: row.get(4)?,
        create_time: row.get(5)?,
        update_time: row.get(6)?,
    })
}

impl SkillMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl SkillMapper for SkillMapperImpl {
    async fn select_by_agent_id(&self, agent_id: &str) -> Result<Vec<SkillPo>> {
        let agent_id = agent_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, agent_id, name, description, content, create_time, update_time \
                     FROM skill WHERE agent_id = ? ORDER BY create_time DESC",
                )?;
                let rows = stmt.query_map(rusqlite::params![agent_id], map_skill_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_page(
        &self,
        agent_id: &str,
        keyword: &str,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<SkillPo>> {
        let agent_id = agent_id.to_string();
        let keyword = format!("%{}%", keyword);
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, agent_id, name, description, content, create_time, update_time \
                     FROM skill WHERE agent_id = ? AND (name LIKE ? OR description LIKE ?) \
                     ORDER BY create_time DESC LIMIT ? OFFSET ?",
                )?;
                let rows = stmt.query_map(
                    rusqlite::params![agent_id, keyword, keyword, limit, offset],
                    map_skill_row,
                )?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn count_by_condition(&self, agent_id: &str, keyword: &str) -> Result<i64> {
        let agent_id = agent_id.to_string();
        let keyword = format!("%{}%", keyword);
        self.db
            .query(move |conn| {
                let count: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM skill WHERE agent_id = ? \
                     AND (name LIKE ? OR description LIKE ?)",
                    rusqlite::params![agent_id, keyword, keyword],
                    |row| row.get(0),
                )?;
                Ok(count)
            })
            .await
    }

    async fn search_by_keyword(&self, agent_id: &str, keyword: &str, limit: i64) -> Result<Vec<SkillPo>> {
        let agent_id = agent_id.to_string();
        let keyword = keyword.to_string();
        self.db
            .query(move |conn| {
                // 优先 FTS 全文检索（jieba 分词），按相关度排序；
                // 扩展不可用或无命中时回退 LIKE 模糊匹配
                let fts_result = (|| -> rusqlite::Result<Vec<SkillPo>> {
                    let mut stmt = conn.prepare(
                        "SELECT s.id, s.agent_id, s.name, s.description, s.content, s.create_time, s.update_time \
                         FROM skill s \
                         JOIN skill_fts f ON f.id = s.id AND f.agent_id = s.agent_id \
                         WHERE s.agent_id = ? AND f.fts_content MATCH jieba_query(?) \
                         ORDER BY f.rank LIMIT ?",
                    )?;
                    let rows = stmt.query_map(rusqlite::params![agent_id, keyword, limit], map_skill_row)?;
                    rows.collect::<rusqlite::Result<Vec<_>>>()
                })();
                match fts_result {
                    Ok(results) if !results.is_empty() => Ok(results),
                    _ => {
                        let like_keyword = format!("%{}%", keyword);
                        let mut stmt = conn.prepare(
                            "SELECT id, agent_id, name, description, content, create_time, update_time \
                             FROM skill WHERE agent_id = ? AND (name LIKE ? OR description LIKE ?) \
                             ORDER BY create_time DESC LIMIT ?",
                        )?;
                        let rows = stmt.query_map(
                            rusqlite::params![agent_id, like_keyword, like_keyword, limit],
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
                    "SELECT id, agent_id, name, description, content, create_time, update_time \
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
                    "INSERT INTO skill (id, agent_id, name, description, content, create_time, \
                     update_time) VALUES (?, ?, ?, ?, ?, ?, ?)",
                    rusqlite::params![
                        po.id,
                        po.agent_id,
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
                    "UPDATE skill SET agent_id = ?, name = ?, description = ?, content = ?, \
                     update_time = ? WHERE id = ?",
                    rusqlite::params![
                        po.agent_id,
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
