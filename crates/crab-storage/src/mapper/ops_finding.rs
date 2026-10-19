//! 统一隐患 Mapper（§3.2：扫描规则命中落库 + 指纹去重 + 自动恢复）

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::OpsFindingPo;
use crate::error::{Result, StorageError};

/// 统一隐患 Mapper trait
#[async_trait]
pub trait OpsFindingMapper: Send + Sync {
    /// 插入隐患（原子防重）：同 server_id + rule_id 已存在 open/ignored 记录时跳过插入
    async fn insert(&self, po: &OpsFindingPo) -> Result<()>;
    async fn get_by_id(&self, id: &str) -> Result<Option<OpsFindingPo>>;
    /// 条件过滤 + 分页（server/status/category/keyword/database 任一可空表示不过滤；
    /// keyword 匹配 title/detail；database=true 仅数据库规则（rule_id 前缀 db_），false 仅服务器规则）
    async fn select_filtered(
        &self,
        server_id: Option<&str>,
        status: Option<&str>,
        category: Option<&str>,
        keyword: Option<&str>,
        database: Option<bool>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<OpsFindingPo>>;
    /// 与 select_filtered 同条件的总数
    async fn count_filtered(
        &self,
        server_id: Option<&str>,
        status: Option<&str>,
        category: Option<&str>,
        keyword: Option<&str>,
        database: Option<bool>,
    ) -> Result<i64>;
    /// 指纹去重：同 server_id + rule_id 存在 open/ignored 记录时 touch last_seen，返回命中条数
    async fn touch_open_by_fingerprint(&self, server_id: &str, rule_id: &str) -> Result<u64>;
    /// 查询同 server_id + rule_id 是否存在 status = 'ignored' 的记录（复扫命中时判断是否计入聚合告警）
    async fn exists_ignored(&self, server_id: &str, rule_id: &str) -> Result<bool>;
    /// 查询某 (服务器, 扫描任务) 下所有 open 隐患（按 first_seen 正序，供聚合告警重算）
    async fn select_open_by_task(&self, server_id: &str, task_id: &str) -> Result<Vec<OpsFindingPo>>;
    /// 收集满足过滤条件（server_id / category / keyword / database 可空表示不过滤）的 open 隐患
    /// (server_id, task_id) 去重集合，供批量状态流转后的聚合告警重算
    async fn list_open_task_pairs(
        &self,
        server_id: Option<&str>,
        category: Option<&str>,
        keyword: Option<&str>,
        database: Option<bool>,
    ) -> Result<Vec<(String, String)>>;
    /// 复扫验证：规则不再命中且记录仍 open → 自动置 resolved，返回恢复条数
    async fn resolve_open_by_rule(&self, server_id: &str, rule_id: &str) -> Result<u64>;
    /// 状态流转（open / resolved / ignored）：resolved 记 resolved_at，reopen 清 resolved_at
    async fn update_status(&self, id: &str, status: &str) -> Result<()>;
    /// 批量状态流转：将满足过滤条件（server_id / category / keyword / database 可空表示不过滤）且当前为 open 的记录
    /// 更新为目标状态，返回更新的条数（resolved 记 resolved_at，reopen 清 resolved_at）
    async fn batch_update_status(
        &self,
        server_id: Option<&str>,
        category: Option<&str>,
        keyword: Option<&str>,
        database: Option<bool>,
        status: &str,
    ) -> Result<u64>;
    /// 按时间桶统计新增隐患数（仪表盘趋势用）
    async fn count_bucketed(
        &self,
        from: &str,
        to: &str,
        bucket_secs: i64,
    ) -> Result<Vec<(String, i64)>>;
}

/// 统一隐患 Mapper 实现
pub struct OpsFindingMapperImpl {
    db: Arc<DbPool>,
}

impl OpsFindingMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

const SELECT_COLUMNS: &str = "id, server_id, task_id, rule_id, category, level, title, detail, \
     evidence, status, first_seen, last_seen, resolved_at";

fn map_row(row: &rusqlite::Row) -> rusqlite::Result<OpsFindingPo> {
    Ok(OpsFindingPo {
        id: row.get(0)?,
        server_id: row.get(1)?,
        task_id: row.get(2)?,
        rule_id: row.get(3)?,
        category: row.get(4)?,
        level: row.get(5)?,
        title: row.get(6)?,
        detail: row.get(7)?,
        evidence: row.get(8)?,
        status: row.get(9)?,
        first_seen: row.get(10)?,
        last_seen: row.get(11)?,
        resolved_at: row.get(12)?,
    })
}

#[async_trait]
impl OpsFindingMapper for OpsFindingMapperImpl {
    async fn insert(&self, po: &OpsFindingPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                // INSERT ... SELECT ... WHERE NOT EXISTS：单条语句原子完成"查重 + 插入"，
                // 避免 touch 失败或并发复扫时同 server+rule 的 open/ignored 隐患被重复插入
                conn.execute(
                    "INSERT INTO ops_finding (id, server_id, task_id, rule_id, category, level, \
                     title, detail, evidence, status, first_seen, last_seen, resolved_at) \
                     SELECT ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, \
                     COALESCE(?, CURRENT_TIMESTAMP), COALESCE(?, CURRENT_TIMESTAMP), ? \
                     WHERE NOT EXISTS ( \
                         SELECT 1 FROM ops_finding \
                         WHERE server_id = ? AND rule_id = ? AND status IN ('open', 'ignored') \
                     )",
                    rusqlite::params![
                        po.id,
                        po.server_id,
                        po.task_id,
                        po.rule_id,
                        po.category,
                        po.level,
                        po.title,
                        po.detail,
                        po.evidence,
                        po.status,
                        po.first_seen,
                        po.last_seen,
                        po.resolved_at,
                        po.server_id,
                        po.rule_id,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn get_by_id(&self, id: &str) -> Result<Option<OpsFindingPo>> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_finding WHERE id = ?"
                ))?;
                let mut rows = stmt.query_map(rusqlite::params![id], map_row)?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn select_filtered(
        &self,
        server_id: Option<&str>,
        status: Option<&str>,
        category: Option<&str>,
        keyword: Option<&str>,
        database: Option<bool>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<OpsFindingPo>> {
        let server_id = server_id.map(|s| s.to_string());
        let status = status.map(|s| s.to_string());
        let category = category.map(|s| s.to_string());
        let keyword = keyword.map(|k| format!("%{}%", k));
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_finding \
                     WHERE (? IS NULL OR server_id = ?) \
                     AND (? IS NULL OR status = ?) \
                     AND (? IS NULL OR category = ?) \
                     AND (? IS NULL OR title LIKE ? OR detail LIKE ?) \
                     AND (? IS NULL OR (CASE WHEN rule_id LIKE 'db_%' THEN 1 ELSE 0 END) = ?) \
                     ORDER BY last_seen DESC LIMIT ? OFFSET ?"
                ))?;
                let rows = stmt.query_map(
                    rusqlite::params![
                        server_id, server_id,
                        status, status,
                        category, category,
                        keyword, keyword, keyword,
                        database, database,
                        limit, offset,
                    ],
                    map_row,
                )?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn count_filtered(
        &self,
        server_id: Option<&str>,
        status: Option<&str>,
        category: Option<&str>,
        keyword: Option<&str>,
        database: Option<bool>,
    ) -> Result<i64> {
        let server_id = server_id.map(|s| s.to_string());
        let status = status.map(|s| s.to_string());
        let category = category.map(|s| s.to_string());
        let keyword = keyword.map(|k| format!("%{}%", k));
        self.db
            .query(move |conn| {
                let count: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM ops_finding \
                     WHERE (? IS NULL OR server_id = ?) \
                     AND (? IS NULL OR status = ?) \
                     AND (? IS NULL OR category = ?) \
                     AND (? IS NULL OR title LIKE ? OR detail LIKE ?) \
                     AND (? IS NULL OR (CASE WHEN rule_id LIKE 'db_%' THEN 1 ELSE 0 END) = ?)",
                    rusqlite::params![
                        server_id, server_id,
                        status, status,
                        category, category,
                        keyword, keyword, keyword,
                        database, database,
                    ],
                    |row| row.get(0),
                )?;
                Ok(count)
            })
            .await
    }

    async fn touch_open_by_fingerprint(&self, server_id: &str, rule_id: &str) -> Result<u64> {
        let server_id = server_id.to_string();
        let rule_id = rule_id.to_string();
        self.db
            .query(move |conn| {
                let updated = conn.execute(
                    "UPDATE ops_finding SET last_seen = CURRENT_TIMESTAMP \
                     WHERE server_id = ? AND rule_id = ? AND status IN ('open', 'ignored')",
                    rusqlite::params![server_id, rule_id],
                )?;
                Ok(updated as u64)
            })
            .await
    }

    async fn exists_ignored(&self, server_id: &str, rule_id: &str) -> Result<bool> {
        let server_id = server_id.to_string();
        let rule_id = rule_id.to_string();
        self.db
            .query(move |conn| {
                let n: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM ops_finding \
                     WHERE server_id = ? AND rule_id = ? AND status = 'ignored'",
                    rusqlite::params![server_id, rule_id],
                    |row| row.get(0),
                )?;
                Ok(n > 0)
            })
            .await
    }

    async fn select_open_by_task(&self, server_id: &str, task_id: &str) -> Result<Vec<OpsFindingPo>> {
        let server_id = server_id.to_string();
        let task_id = task_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_finding \
                     WHERE server_id = ? AND task_id = ? AND status = 'open' \
                     ORDER BY first_seen ASC"
                ))?;
                let rows = stmt.query_map(rusqlite::params![server_id, task_id], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn list_open_task_pairs(
        &self,
        server_id: Option<&str>,
        category: Option<&str>,
        keyword: Option<&str>,
        database: Option<bool>,
    ) -> Result<Vec<(String, String)>> {
        let server_id = server_id.map(|s| s.to_string());
        let category = category.map(|s| s.to_string());
        let keyword = keyword.map(|k| k.to_string());
        self.db
            .query(move |conn| {
                let mut sql = String::from(
                    "SELECT DISTINCT server_id, task_id FROM ops_finding \
                     WHERE status = 'open' AND task_id IS NOT NULL",
                );
                let mut params: Vec<rusqlite::types::Value> = Vec::new();
                if let Some(sid) = &server_id {
                    sql.push_str(" AND server_id = ?");
                    params.push(rusqlite::types::Value::Text(sid.clone()));
                }
                if let Some(cat) = &category {
                    sql.push_str(" AND category = ?");
                    params.push(rusqlite::types::Value::Text(cat.clone()));
                }
                if let Some(kw) = &keyword {
                    let pattern = format!("%{kw}%");
                    sql.push_str(" AND (title LIKE ? OR detail LIKE ?)");
                    params.push(rusqlite::types::Value::Text(pattern.clone()));
                    params.push(rusqlite::types::Value::Text(pattern));
                }
                if let Some(db) = database {
                    sql.push_str(if db {
                        " AND rule_id LIKE 'db_%'"
                    } else {
                        " AND rule_id NOT LIKE 'db_%'"
                    });
                }
                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt.query_map(rusqlite::params_from_iter(params), |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn resolve_open_by_rule(&self, server_id: &str, rule_id: &str) -> Result<u64> {
        let server_id = server_id.to_string();
        let rule_id = rule_id.to_string();
        self.db
            .query(move |conn| {
                let updated = conn.execute(
                    "UPDATE ops_finding SET status = 'resolved', resolved_at = CURRENT_TIMESTAMP \
                     WHERE server_id = ? AND rule_id = ? AND status = 'open'",
                    rusqlite::params![server_id, rule_id],
                )?;
                Ok(updated as u64)
            })
            .await
    }

    async fn update_status(&self, id: &str, status: &str) -> Result<()> {
        let id = id.to_string();
        let status = status.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE ops_finding SET status = ?, \
                     resolved_at = CASE \
                         WHEN ? = 'resolved' THEN CURRENT_TIMESTAMP \
                         WHEN ? = 'open' THEN NULL \
                         ELSE resolved_at END \
                     WHERE id = ?",
                    rusqlite::params![status, status, status, id],
                )?;
                Ok(())
            })
            .await
    }

    async fn batch_update_status(
        &self,
        server_id: Option<&str>,
        category: Option<&str>,
        keyword: Option<&str>,
        database: Option<bool>,
        status: &str,
    ) -> Result<u64> {
        let server_id = server_id.map(|s| s.to_string());
        let category = category.map(|s| s.to_string());
        let keyword = keyword.map(|k| format!("%{}%", k));
        let status = status.to_string();
        self.db
            .query(move |conn| {
                let updated = conn.execute(
                    "UPDATE ops_finding SET status = ?, \
                     resolved_at = CASE \
                         WHEN ? = 'resolved' THEN CURRENT_TIMESTAMP \
                         WHEN ? = 'open' THEN NULL \
                         ELSE resolved_at END \
                     WHERE status = 'open' \
                     AND (? IS NULL OR server_id = ?) \
                     AND (? IS NULL OR category = ?) \
                     AND (? IS NULL OR title LIKE ? OR detail LIKE ?) \
                     AND (? IS NULL OR (CASE WHEN rule_id LIKE 'db_%' THEN 1 ELSE 0 END) = ?)",
                    rusqlite::params![
                        status, status, status,
                        server_id, server_id,
                        category, category,
                        keyword, keyword, keyword,
                        database, database,
                    ],
                )?;
                Ok(updated as u64)
            })
            .await
    }

    async fn count_bucketed(
        &self,
        from: &str,
        to: &str,
        bucket_secs: i64,
    ) -> Result<Vec<(String, i64)>> {
        let from = from.to_string();
        let to = to.to_string();
        let bucket_secs = bucket_secs.max(1);
        self.db
            .query(move |conn| {
                let sql = "SELECT CAST(strftime('%s', first_seen) / ? AS INTEGER) AS bucket, \
                           COUNT(*) AS cnt \
                           FROM ops_finding \
                           WHERE first_seen >= ? AND first_seen <= ? \
                           GROUP BY bucket ORDER BY bucket";
                let mut stmt = conn.prepare(sql)?;
                let rows = stmt.query_map(rusqlite::params![bucket_secs, from, to], |row| {
                    Ok((row.get::<_, i64>(0)?.to_string(), row.get::<_, i64>(1)?))
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPS_FINDING_TABLE_DDL: &str = r#"
        CREATE TABLE IF NOT EXISTS `ops_finding` (
            `id` VARCHAR(60) PRIMARY KEY,
            `server_id` VARCHAR(60) NOT NULL,
            `task_id` VARCHAR(60),
            `rule_id` VARCHAR(60) NOT NULL,
            `category` VARCHAR(20) NOT NULL,
            `level` VARCHAR(20) NOT NULL,
            `title` VARCHAR(300) NOT NULL,
            `detail` TEXT,
            `evidence` TEXT,
            `status` VARCHAR(20) NOT NULL DEFAULT 'open',
            `first_seen` DATETIME DEFAULT CURRENT_TIMESTAMP,
            `last_seen` DATETIME DEFAULT CURRENT_TIMESTAMP,
            `resolved_at` DATETIME
        );
        CREATE INDEX IF NOT EXISTS `idx_ops_finding_server_status` ON `ops_finding` (`server_id`, `status`);
        CREATE INDEX IF NOT EXISTS `idx_ops_finding_rule_server` ON `ops_finding` (`rule_id`, `server_id`);
    "#;

    fn finding_po(id: &str, server_id: &str, rule_id: &str, status: &str) -> OpsFindingPo {
        OpsFindingPo {
            id: id.to_string(),
            server_id: server_id.to_string(),
            task_id: Some("task-1".to_string()),
            rule_id: rule_id.to_string(),
            category: "security".to_string(),
            level: "critical".to_string(),
            title: "存在空密码账户".to_string(),
            detail: Some("规则说明".to_string()),
            evidence: Some("testuser".to_string()),
            status: status.to_string(),
            first_seen: None,
            last_seen: None,
            resolved_at: None,
        }
    }

    async fn test_db() -> Arc<DbPool> {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            conn.execute_batch(OPS_FINDING_TABLE_DDL)?;
            Ok(())
        })
        .await
        .unwrap();
        db
    }

    #[tokio::test]
    async fn test_insert_get_and_filtered() {
        let db = test_db().await;
        let mapper = OpsFindingMapperImpl::new(db);
        mapper.insert(&finding_po("f1", "srv-1", "sec_empty_password", "open")).await.unwrap();
        mapper.insert(&finding_po("f2", "srv-1", "sec_uid0", "open")).await.unwrap();
        mapper.insert(&finding_po("f3", "srv-2", "sec_empty_password", "resolved")).await.unwrap();

        let found = mapper.get_by_id("f1").await.unwrap().unwrap();
        assert_eq!(found.category, "security");
        assert_eq!(found.status, "open");
        assert!(found.first_seen.is_some());
        assert!(found.last_seen.is_some());
        assert!(found.resolved_at.is_none());

        assert_eq!(mapper.count_filtered(None, None, None, None, None).await.unwrap(), 3);
        assert_eq!(mapper.count_filtered(Some("srv-1"), None, None, None, None).await.unwrap(), 2);
        assert_eq!(mapper.count_filtered(None, Some("open"), None, None, None).await.unwrap(), 2);
        assert_eq!(mapper.count_filtered(Some("srv-1"), Some("open"), Some("security"), None, None).await.unwrap(), 2);
        assert_eq!(mapper.count_filtered(None, None, Some("fault"), None, None).await.unwrap(), 0);
        // 关键词匹配 title / detail（忽略大小写由 LIKE 保证）
        assert_eq!(mapper.count_filtered(None, None, None, Some("空密码"), None).await.unwrap(), 3);
        assert_eq!(mapper.count_filtered(None, None, None, Some("规则说明"), None).await.unwrap(), 3);

        let open = mapper.select_filtered(None, Some("open"), None, None, None, 50, 0).await.unwrap();
        assert_eq!(open.len(), 2);
        let paged = mapper.select_filtered(None, None, None, None, None, 1, 1).await.unwrap();
        assert_eq!(paged.len(), 1);
        let kw = mapper.select_filtered(None, None, None, Some("空密码"), None, 50, 0).await.unwrap();
        assert_eq!(kw.len(), 3);
        assert!(kw.iter().all(|f| f.title.contains("空密码") || f.detail.as_deref().unwrap_or("").contains("空密码")));
    }

    #[tokio::test]
    async fn test_filtered_by_database() {
        let db = test_db().await;
        let mapper = OpsFindingMapperImpl::new(db);
        mapper.insert(&finding_po("f1", "srv-1", "sec_empty_password", "open")).await.unwrap();
        mapper.insert(&finding_po("f2", "srv-1", "db_sec_empty_pw", "open")).await.unwrap();
        mapper.insert(&finding_po("f3", "srv-2", "db_redis_no_auth", "resolved")).await.unwrap();

        // database=true 仅数据库规则（rule_id 前缀 db_），false 仅服务器规则，None 不过滤
        assert_eq!(mapper.count_filtered(None, None, None, None, Some(true)).await.unwrap(), 2);
        assert_eq!(mapper.count_filtered(None, None, None, None, Some(false)).await.unwrap(), 1);
        assert_eq!(mapper.count_filtered(None, None, None, None, None).await.unwrap(), 3);
        let rows = mapper.select_filtered(None, None, None, None, Some(true), 50, 0).await.unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|f| f.rule_id.starts_with("db_")));
        let rows = mapper.select_filtered(None, None, None, None, Some(false), 50, 0).await.unwrap();
        assert_eq!(rows.len(), 1);
        assert!(rows.iter().all(|f| !f.rule_id.starts_with("db_")));
    }

    #[tokio::test]
    async fn test_fingerprint_dedup_and_auto_resolve() {
        let db = test_db().await;
        let mapper = OpsFindingMapperImpl::new(db);
        mapper.insert(&finding_po("f1", "srv-1", "sec_empty_password", "open")).await.unwrap();
        mapper.insert(&finding_po("f2", "srv-1", "sec_uid0", "ignored")).await.unwrap();

        // open 记录 touch 命中（去重），不新增
        assert_eq!(mapper.touch_open_by_fingerprint("srv-1", "sec_empty_password").await.unwrap(), 1);
        // ignored 记录也 touch（人工忽略的隐患不因复扫复活）
        assert_eq!(mapper.touch_open_by_fingerprint("srv-1", "sec_uid0").await.unwrap(), 1);
        // 其他服务器 / 规则不命中
        assert_eq!(mapper.touch_open_by_fingerprint("srv-2", "sec_empty_password").await.unwrap(), 0);

        // 规则不再命中 → open 自动恢复；ignored 不受影响
        assert_eq!(mapper.resolve_open_by_rule("srv-1", "sec_empty_password").await.unwrap(), 1);
        let f1 = mapper.get_by_id("f1").await.unwrap().unwrap();
        assert_eq!(f1.status, "resolved");
        assert!(f1.resolved_at.is_some());
        let f2 = mapper.get_by_id("f2").await.unwrap().unwrap();
        assert_eq!(f2.status, "ignored");
        // 已恢复后 touch 不到（下次命中需重新插入）
        assert_eq!(mapper.touch_open_by_fingerprint("srv-1", "sec_empty_password").await.unwrap(), 0);
    }

    #[tokio::test]
    async fn test_exists_ignored() {
        let db = test_db().await;
        let mapper = OpsFindingMapperImpl::new(db);
        mapper.insert(&finding_po("f1", "srv-1", "sec_empty_password", "open")).await.unwrap();
        mapper.insert(&finding_po("f2", "srv-1", "sec_uid0", "ignored")).await.unwrap();

        // 仅 status = 'ignored' 的记录算忽略，open / 其他服务器 / 不存在的规则不算
        assert!(!mapper.exists_ignored("srv-1", "sec_empty_password").await.unwrap());
        assert!(mapper.exists_ignored("srv-1", "sec_uid0").await.unwrap());
        assert!(!mapper.exists_ignored("srv-2", "sec_uid0").await.unwrap());
        assert!(!mapper.exists_ignored("srv-1", "not_exist").await.unwrap());

        // 忽略→恢复后不再算忽略
        mapper.update_status("f2", "resolved").await.unwrap();
        assert!(!mapper.exists_ignored("srv-1", "sec_uid0").await.unwrap());
    }

    #[tokio::test]
    async fn test_select_open_by_task_and_list_open_pairs() {
        let db = test_db().await;
        let mapper = OpsFindingMapperImpl::new(db);
        // task-1：srv-1 两条 open（security）、srv-2 一条 resolved（不计）+ 一条 open；task-2：srv-1 一条 open（anomaly）
        mapper.insert(&finding_po("f1", "srv-1", "sec_empty_password", "open")).await.unwrap();
        mapper.insert(&finding_po("f2", "srv-1", "sec_uid0", "open")).await.unwrap();
        mapper.insert(&finding_po("f3", "srv-2", "sec_empty_password", "resolved")).await.unwrap();
        mapper.insert(&finding_po("f5", "srv-2", "sec_uid0", "open")).await.unwrap();
        let mut f4 = finding_po("f4", "srv-1", "anom_oom", "open");
        f4.task_id = Some("task-2".to_string());
        f4.category = "anomaly".to_string();
        mapper.insert(&f4).await.unwrap();

        // select_open_by_task：仅该 (server, task) 下的 open 记录
        let open_t1 = mapper.select_open_by_task("srv-1", "task-1").await.unwrap();
        assert_eq!(open_t1.len(), 2);
        assert!(open_t1.iter().all(|f| f.status == "open" && f.task_id.as_deref() == Some("task-1")));
        assert_eq!(mapper.select_open_by_task("srv-1", "task-2").await.unwrap().len(), 1);
        assert!(mapper.select_open_by_task("srv-1", "task-99").await.unwrap().is_empty());

        // list_open_task_pairs：仅 open 且有 task_id 的记录，去重
        let mut pairs = mapper.list_open_task_pairs(None, None, None, None).await.unwrap();
        pairs.sort();
        assert_eq!(pairs, vec![
            ("srv-1".to_string(), "task-1".to_string()),
            ("srv-1".to_string(), "task-2".to_string()),
            ("srv-2".to_string(), "task-1".to_string()),
        ]);
        let pairs = mapper.list_open_task_pairs(Some("srv-1"), None, None, None).await.unwrap();
        assert_eq!(pairs.len(), 2);
        let pairs = mapper.list_open_task_pairs(Some("srv-1"), Some("security"), None, None).await.unwrap();
        assert_eq!(pairs, vec![("srv-1".to_string(), "task-1".to_string())]);
        let pairs = mapper.list_open_task_pairs(None, Some("anomaly"), None, None).await.unwrap();
        assert_eq!(pairs, vec![("srv-1".to_string(), "task-2".to_string())]);
        // 关键词过滤：所有 open 记录 title 均含「空密码」→ 与全量一致
        let pairs = mapper.list_open_task_pairs(None, None, Some("空密码"), None).await.unwrap();
        assert_eq!(pairs.len(), 3);
        // database 过滤：测试数据均为服务器规则（非 db_ 前缀），仅 false 命中
        let pairs = mapper.list_open_task_pairs(None, None, None, Some(false)).await.unwrap();
        assert_eq!(pairs.len(), 3);
        let pairs = mapper.list_open_task_pairs(None, None, None, Some(true)).await.unwrap();
        assert!(pairs.is_empty());
    }

    #[tokio::test]
    async fn test_insert_skips_duplicate_open_or_ignored() {
        let db = test_db().await;
        let mapper = OpsFindingMapperImpl::new(db);
        mapper.insert(&finding_po("f1", "srv-1", "sec_empty_password", "open")).await.unwrap();

        // 已有 open 记录：重复插入被跳过
        mapper.insert(&finding_po("f1-dup", "srv-1", "sec_empty_password", "open")).await.unwrap();
        assert_eq!(mapper.count_filtered(Some("srv-1"), None, None, None, None).await.unwrap(), 1);

        // 人工忽略后：复扫命中同样不重复插入
        mapper.update_status("f1", "ignored").await.unwrap();
        mapper.insert(&finding_po("f1-dup2", "srv-1", "sec_empty_password", "open")).await.unwrap();
        assert_eq!(mapper.count_filtered(Some("srv-1"), None, None, None, None).await.unwrap(), 1);

        // 恢复后：再次命中允许重新插入
        mapper.update_status("f1", "resolved").await.unwrap();
        mapper.insert(&finding_po("f2", "srv-1", "sec_empty_password", "open")).await.unwrap();
        assert_eq!(mapper.count_filtered(Some("srv-1"), None, None, None, None).await.unwrap(), 2);

        // 其他服务器同规则不受影响
        mapper.insert(&finding_po("f3", "srv-2", "sec_empty_password", "open")).await.unwrap();
        assert_eq!(mapper.count_filtered(Some("srv-2"), None, None, None, None).await.unwrap(), 1);
    }

    #[tokio::test]
    async fn test_update_status() {
        let db = test_db().await;
        let mapper = OpsFindingMapperImpl::new(db);
        mapper.insert(&finding_po("f1", "srv-1", "sec_empty_password", "open")).await.unwrap();

        // 人工忽略
        mapper.update_status("f1", "ignored").await.unwrap();
        let f = mapper.get_by_id("f1").await.unwrap().unwrap();
        assert_eq!(f.status, "ignored");
        assert!(f.resolved_at.is_none());

        // 人工标记恢复 → 记 resolved_at
        mapper.update_status("f1", "resolved").await.unwrap();
        let f = mapper.get_by_id("f1").await.unwrap().unwrap();
        assert_eq!(f.status, "resolved");
        assert!(f.resolved_at.is_some());

        // 重新打开 → 清 resolved_at
        mapper.update_status("f1", "open").await.unwrap();
        let f = mapper.get_by_id("f1").await.unwrap().unwrap();
        assert_eq!(f.status, "open");
        assert!(f.resolved_at.is_none());
    }

    #[tokio::test]
    async fn test_batch_update_status() {
        let db = test_db().await;
        let mapper = OpsFindingMapperImpl::new(db);
        mapper.insert(&finding_po("f1", "srv-1", "sec_empty_password", "open")).await.unwrap();
        mapper.insert(&finding_po("f2", "srv-1", "sec_uid0", "open")).await.unwrap();
        mapper.insert(&finding_po("f3", "srv-2", "sec_empty_password", "open")).await.unwrap();
        mapper.insert(&finding_po("f4", "srv-1", "fault_oom", "resolved")).await.unwrap();

        // 全量：仅 open 记录被忽略，已解决不受影响；重复批量不再命中
        assert_eq!(mapper.batch_update_status(None, None, None, None, "ignored").await.unwrap(), 3);
        assert_eq!(mapper.get_by_id("f4").await.unwrap().unwrap().status, "resolved");
        assert_eq!(mapper.batch_update_status(None, None, None, None, "ignored").await.unwrap(), 0);

        // 按服务器过滤：仅 open 记录被流转
        mapper.update_status("f3", "open").await.unwrap();
        assert_eq!(mapper.batch_update_status(Some("srv-2"), None, None, None, "resolved").await.unwrap(), 1);
        let f3 = mapper.get_by_id("f3").await.unwrap().unwrap();
        assert_eq!(f3.status, "resolved");
        assert!(f3.resolved_at.is_some());

        // 按类别过滤 + 重新打开（清 resolved_at）
        mapper.update_status("f1", "open").await.unwrap();
        assert_eq!(
            mapper.batch_update_status(Some("srv-1"), Some("security"), None, None, "open").await.unwrap(),
            1
        );
        let f1 = mapper.get_by_id("f1").await.unwrap().unwrap();
        assert_eq!(f1.status, "open");
        assert!(f1.resolved_at.is_none());

        // 按关键词过滤：仅 title 含「空密码」的 open 记录被流转
        assert_eq!(
            mapper.batch_update_status(None, None, Some("空密码"), None, "ignored").await.unwrap(),
            1
        );
        let f1 = mapper.get_by_id("f1").await.unwrap().unwrap();
        assert_eq!(f1.status, "ignored");

        // 按 database 过滤：测试数据均为服务器规则，Some(true) 不命中，Some(false) 命中
        mapper.update_status("f2", "open").await.unwrap();
        assert_eq!(mapper.batch_update_status(None, None, None, Some(true), "ignored").await.unwrap(), 0);
        assert_eq!(mapper.batch_update_status(None, None, None, Some(false), "ignored").await.unwrap(), 1);
        assert_eq!(mapper.get_by_id("f2").await.unwrap().unwrap().status, "ignored");
    }
}
