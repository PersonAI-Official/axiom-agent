//! 任务信息 Mapper

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::QuestInfoPo;
use crate::error::{Result, StorageError};

/// 任务信息 Mapper trait
#[async_trait]
pub trait QuestInfoMapper: Send + Sync {
    async fn select_all(&self) -> Result<Vec<QuestInfoPo>>;
    /// 分页查询 quest（支持 keyset 游标分页：按 create_time DESC 排序）
    async fn select_page(
        &self,
        before_create_time: Option<String>,
        limit: i64,
    ) -> Result<Vec<QuestInfoPo>>;
    async fn get_by_id(&self, id: &str) -> Result<Option<QuestInfoPo>>;
    /// 批量按 ID 查询 quest（一次 IN 查询，仅返回存在的记录；
    /// 供运维会话列表/搜索批量关联 quest_info，避免逐条 N+1 查询）
    async fn select_by_ids(&self, ids: &[String]) -> Result<Vec<QuestInfoPo>>;
    /// 关键词模糊检索 quest：匹配标题（quest_info.name）或对话内容（short_term_memory.content）
    async fn search_by_keyword(&self, keyword: &str, limit: i64) -> Result<Vec<QuestInfoPo>>;
    async fn insert(&self, po: &QuestInfoPo) -> Result<()>;
    async fn update_name(&self, id: &str, name: &str) -> Result<()>;
    /// 更新会话模型偏好（None 表示置空，即自动选择全局配置）
    async fn update_model(&self, id: &str, model_code: Option<String>, model_type: Option<String>) -> Result<()>;
    async fn delete(&self, id: &str) -> Result<()>;
}

/// 任务信息 Mapper 实现
pub struct QuestInfoMapperImpl {
    db: Arc<DbPool>,
}

impl QuestInfoMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl QuestInfoMapper for QuestInfoMapperImpl {
    async fn select_all(&self) -> Result<Vec<QuestInfoPo>> {
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, name, quest_type, model_code, model_type, create_time \
                     FROM quest_info ORDER BY create_time DESC LIMIT 10",
                )?;
                let rows = stmt.query_map([], |row| {
                    Ok(QuestInfoPo {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        quest_type: row.get(2)?,
                        model_code: row.get(3)?,
                        model_type: row.get(4)?,
                        create_time: row.get(5)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_page(
        &self,
        before_create_time: Option<String>,
        limit: i64,
    ) -> Result<Vec<QuestInfoPo>> {
        self.db
            .query(move |conn| {
                let sql = if before_create_time.is_some() {
                    "SELECT id, name, quest_type, model_code, model_type, create_time \
                     FROM quest_info WHERE create_time < ? \
                     ORDER BY create_time DESC LIMIT ?"
                } else {
                    "SELECT id, name, quest_type, model_code, model_type, create_time \
                     FROM quest_info \
                     ORDER BY create_time DESC LIMIT ?"
                };
                let mut stmt = conn.prepare(sql)?;
                let rows: Vec<QuestInfoPo> = if let Some(ct) = before_create_time.as_ref() {
                    let mapped = stmt.query_map(rusqlite::params![ct, limit], |row| {
                        Ok(QuestInfoPo {
                            id: row.get(0)?,
                            name: row.get(1)?,
                            quest_type: row.get(2)?,
                            model_code: row.get(3)?,
                            model_type: row.get(4)?,
                            create_time: row.get(5)?,
                        })
                    })?;
                    mapped.collect::<rusqlite::Result<Vec<_>>>()?
                } else {
                    let mapped = stmt.query_map(rusqlite::params![limit], |row| {
                        Ok(QuestInfoPo {
                            id: row.get(0)?,
                            name: row.get(1)?,
                            quest_type: row.get(2)?,
                            model_code: row.get(3)?,
                            model_type: row.get(4)?,
                            create_time: row.get(5)?,
                        })
                    })?;
                    mapped.collect::<rusqlite::Result<Vec<_>>>()?
                };
                Ok(rows)
            })
            .await
    }

    async fn get_by_id(&self, id: &str) -> Result<Option<QuestInfoPo>> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, name, quest_type, model_code, model_type, create_time FROM quest_info WHERE id = ?",
                )?;
                let mut rows = stmt.query_map(rusqlite::params![id], |row| {
                    Ok(QuestInfoPo {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        quest_type: row.get(2)?,
                        model_code: row.get(3)?,
                        model_type: row.get(4)?,
                        create_time: row.get(5)?,
                    })
                })?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn select_by_ids(&self, ids: &[String]) -> Result<Vec<QuestInfoPo>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let ids = ids.to_vec();
        self.db
            .query(move |conn| {
                let placeholders = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
                let sql = format!(
                    "SELECT id, name, quest_type, model_code, model_type, create_time \
                     FROM quest_info WHERE id IN ({})",
                    placeholders
                );
                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt.query_map(rusqlite::params_from_iter(ids.iter()), |row| {
                    Ok(QuestInfoPo {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        quest_type: row.get(2)?,
                        model_code: row.get(3)?,
                        model_type: row.get(4)?,
                        create_time: row.get(5)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn search_by_keyword(&self, keyword: &str, limit: i64) -> Result<Vec<QuestInfoPo>> {
        let kw = format!("%{}%", keyword);
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT q.id, q.name, q.quest_type, q.model_code, q.model_type, q.create_time \
                     FROM quest_info q \
                     WHERE q.name LIKE ?1 OR EXISTS ( \
                         SELECT 1 FROM short_term_memory s \
                         WHERE s.quest_id = q.id AND s.content LIKE ?1 \
                     ) \
                     ORDER BY q.create_time DESC LIMIT ?2",
                )?;
                let rows = stmt.query_map(rusqlite::params![kw, limit], |row| {
                    Ok(QuestInfoPo {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        quest_type: row.get(2)?,
                        model_code: row.get(3)?,
                        model_type: row.get(4)?,
                        create_time: row.get(5)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn insert(&self, po: &QuestInfoPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO quest_info (id, name, quest_type, model_code, model_type, create_time) \
                     VALUES (?, ?, ?, ?, ?, ?)",
                    rusqlite::params![po.id, po.name, po.quest_type, po.model_code, po.model_type, po.create_time,],
                )?;
                Ok(())
            })
            .await
    }

    async fn update_name(&self, id: &str, name: &str) -> Result<()> {
        let id = id.to_string();
        let name = name.to_string();
        self.db
            .query(move |conn| {
                let affected = conn.execute(
                    "UPDATE quest_info SET name = ? WHERE id = ?",
                    rusqlite::params![name, id],
                )?;
                if affected == 0 {
                    return Err(StorageError::Other(format!("任务不存在: {}", id)));
                }
                Ok(())
            })
            .await
    }

    async fn update_model(&self, id: &str, model_code: Option<String>, model_type: Option<String>) -> Result<()> {
        // 空串归一为 NULL（自动选择）；model_type 无意义时一并清空
        let model_code = model_code.filter(|v| !v.is_empty());
        let model_type = model_type.filter(|v| !v.is_empty());
        let id = id.to_string();
        self.db
            .query(move |conn| {
                let affected = conn.execute(
                    "UPDATE quest_info SET model_code = ?, model_type = ? WHERE id = ?",
                    rusqlite::params![model_code, model_type, id],
                )?;
                if affected == 0 {
                    return Err(StorageError::Other(format!("任务不存在: {}", id)));
                }
                Ok(())
            })
            .await
    }

    async fn delete(&self, id: &str) -> Result<()> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                conn.execute("DELETE FROM quest_info WHERE id = ?", rusqlite::params![id])?;
                Ok(())
            })
            .await
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    async fn test_mapper() -> QuestInfoMapperImpl {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            conn.execute_batch(
                "CREATE TABLE quest_info (
                    id VARCHAR(60) PRIMARY KEY,
                    name VARCHAR(300) NOT NULL,
                    quest_type VARCHAR(30) DEFAULT '',
                    model_code VARCHAR(200),
                    model_type VARCHAR(20),
                    create_time DATETIME DEFAULT CURRENT_TIMESTAMP
                );
                CREATE TABLE short_term_memory (
                    id VARCHAR(60) PRIMARY KEY,
                    role VARCHAR(30),
                    content TEXT,
                    quest_id VARCHAR(60),
                    create_time DATETIME DEFAULT CURRENT_TIMESTAMP
                );
                INSERT INTO quest_info (id, name, create_time) VALUES
                    ('q1', '修复登录bug', '2026-08-01T10:00:00+00:00'),
                    ('q2', '优化首页性能', '2026-08-02T10:00:00+00:00'),
                    ('q3', '周报整理', '2026-08-03T10:00:00+00:00'),
                    ('q4', '修复登录bug', '2026-08-04T10:00:00+00:00');
                INSERT INTO short_term_memory (id, role, content, quest_id) VALUES
                    ('m1', 'user', '帮我排查数据库连接超时问题', 'q3'),
                    ('m2', 'user', '数据库无关内容', 'q4'),
                    ('m3', 'assistant', '已给出性能优化建议', 'q1');",
            )?;
            Ok(())
        })
        .await
        .unwrap();
        QuestInfoMapperImpl::new(db)
    }

    #[tokio::test]
    async fn test_select_by_ids() {
        let mapper = test_mapper().await;

        let rows = mapper
            .select_by_ids(&[
                "q3".to_string(),
                "q1".to_string(),
                "missing".to_string(),
            ])
            .await
            .unwrap();
        let mut ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        ids.sort();
        assert_eq!(ids, vec!["q1", "q3"], "仅返回存在的 quest，缺失 ID 被忽略");

        assert!(
            mapper.select_by_ids(&[]).await.unwrap().is_empty(),
            "空入参不触发查询，返回空集"
        );
    }

    #[tokio::test]
    async fn test_search_by_keyword_matches_title() {
        let mapper = test_mapper().await;

        let rows = mapper.search_by_keyword("登录", 50).await.unwrap();
        let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["q4", "q1"], "标题命中的 quest 按 create_time 倒序返回");
    }

    #[tokio::test]
    async fn test_search_by_keyword_matches_content() {
        let mapper = test_mapper().await;

        let rows = mapper.search_by_keyword("数据库", 50).await.unwrap();
        let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["q4", "q3"], "对话内容命中时应返回对应 quest");
    }

    #[tokio::test]
    async fn test_search_by_keyword_orders_by_create_time_desc() {
        let mapper = test_mapper().await;

        let rows = mapper.search_by_keyword("性能", 50).await.unwrap();
        let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["q2", "q1"], "标题与内容同时命中时应按 create_time 倒序");
    }

    #[tokio::test]
    async fn test_search_by_keyword_no_match() {
        let mapper = test_mapper().await;

        let rows = mapper.search_by_keyword("不存在的关键词", 50).await.unwrap();
        assert!(rows.is_empty());
    }
}
