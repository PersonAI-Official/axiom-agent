//! 运维告警 Mapper

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::OpsAlertPo;
use crate::error::{Result, StorageError};

/// 运维告警 Mapper trait
#[async_trait]
pub trait OpsAlertMapper: Send + Sync {
    async fn insert(&self, po: &OpsAlertPo) -> Result<()>;
    async fn get_by_id(&self, id: &str) -> Result<Option<OpsAlertPo>>;
    async fn select_unresolved(&self, server_id: Option<&str>) -> Result<Vec<OpsAlertPo>>;
    /// 未恢复告警（按触发时间倒序），limit 指定时仅返回前 N 条（供仪表盘「最近告警」）
    async fn select_unresolved_limited(
        &self,
        server_id: Option<&str>,
        limit: Option<i64>,
    ) -> Result<Vec<OpsAlertPo>>;
    /// 未恢复告警按排查状态分组计数（供仪表盘统计卡，避免全量拉取）
    async fn count_unresolved_by_status(&self, server_id: Option<&str>) -> Result<Vec<(String, i64)>>;
    async fn select_resolved(&self, server_id: Option<&str>, limit: i64) -> Result<Vec<OpsAlertPo>>;
    async fn mark_resolved(&self, id: &str) -> Result<()>;
    async fn resolve_by_server_message(&self, server_id: &str, keyword: &str) -> Result<u64>;
    async fn touch_unresolved(&self, server_id: &str, keyword: &str) -> Result<u64>;
    /// 刷新未恢复告警的等级与内容（扫描聚合告警去抖：同关键字已存在则更新而不是新插）
    async fn refresh_unresolved(
        &self,
        server_id: &str,
        keyword: &str,
        level: &str,
        message: &str,
    ) -> Result<u64>;
    /// 把 message 命中 keyword 但不含 exclude 段的未恢复告警置为 resolved，返回影响行数
    /// （扫描聚合告警槽位升级为任务级后，一次性清理旧版不含任务 id 的遗留告警）
    async fn resolve_unresolved_excluding(
        &self,
        keyword: &str,
        exclude: &str,
    ) -> Result<u64>;
    async fn update_analyze(
        &self,
        id: &str,
        analyze_status: &str,
        analysis: Option<String>,
    ) -> Result<()>;
    /// 绑定告警的排查会话 quest id（排查被应用重启中断后据此续跑原会话）
    async fn update_analyze_quest(&self, id: &str, quest_id: &str) -> Result<()>;
    /// 按排查会话 quest id 反查同组告警（一个合并排查 quest 覆盖同服务器多条告警）
    async fn select_by_analyze_quest(&self, quest_id: &str) -> Result<Vec<OpsAlertPo>>;
    async fn count_recent_by_message(
        &self,
        server_id: &str,
        keyword: &str,
        minutes: i64,
    ) -> Result<i64>;
    /// 启动恢复扫描：analyze_status 为 pending / analyzing 的告警（按触发时间正序）
    async fn select_analyzing(&self) -> Result<Vec<OpsAlertPo>>;
    /// 定时轮询：analyze_status 为 pending 的告警（按触发时间正序）
    async fn select_pending(&self) -> Result<Vec<OpsAlertPo>>;
    async fn delete_by_server(&self, server_id: &str) -> Result<u64>;
    /// 按实体（类型 + id）取未恢复告警
    async fn select_unresolved_by_entity(
        &self,
        entity_type: &str,
        entity_id: &str,
    ) -> Result<Vec<OpsAlertPo>>;
    /// 实体 + 规则键去重：未恢复则刷新等级与内容（返回影响行数，0 = 需新插）
    async fn refresh_unresolved_by_entity(
        &self,
        entity_type: &str,
        entity_id: &str,
        rule_key: &str,
        level: &str,
        message: &str,
    ) -> Result<u64>;
    /// 实体 + 规则键恢复（指标回落后自动 resolve）
    async fn resolve_by_entity_rule(
        &self,
        entity_type: &str,
        entity_id: &str,
        rule_key: &str,
    ) -> Result<u64>;
    /// 删除某实体的全部告警（删除资源时清理）
    async fn delete_by_entity(&self, entity_type: &str, entity_id: &str) -> Result<u64>;
    /// 按时间桶统计新增告警数（仪表盘趋势用）
    async fn count_bucketed(
        &self,
        from: &str,
        to: &str,
        bucket_secs: i64,
    ) -> Result<Vec<(String, i64)>>;
}

/// 运维告警 Mapper 实现
pub struct OpsAlertMapperImpl {
    db: Arc<DbPool>,
}

impl OpsAlertMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

const SELECT_COLUMNS: &str =
    "id, server_id, level, message, resolved, analyze_status, analysis, analyze_quest_id, \
     create_time, update_time, resolved_at, \
     COALESCE(NULLIF(entity_type, ''), 'server') AS entity_type, \
     COALESCE(NULLIF(entity_id, ''), server_id) AS entity_id, \
     COALESCE(rule_key, '') AS rule_key";

fn map_row(row: &rusqlite::Row) -> rusqlite::Result<OpsAlertPo> {
    Ok(OpsAlertPo {
        id: row.get(0)?,
        server_id: row.get(1)?,
        level: row.get(2)?,
        message: row.get(3)?,
        resolved: row.get(4)?,
        analyze_status: row.get(5)?,
        analysis: row.get(6)?,
        analyze_quest_id: row.get(7)?,
        create_time: row.get(8)?,
        update_time: row.get(9)?,
        resolved_at: row.get::<_, Option<String>>(10)?,
        entity_type: row.get(11)?,
        entity_id: row.get(12)?,
        rule_key: row.get(13)?,
    })
}

#[async_trait]
impl OpsAlertMapper for OpsAlertMapperImpl {
    async fn insert(&self, po: &OpsAlertPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO ops_alert (id, server_id, level, message, resolved, \
                     analyze_status, analysis, create_time, update_time, resolved_at, \
                     entity_type, entity_id, rule_key) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, \
                     COALESCE(?, CURRENT_TIMESTAMP), COALESCE(?, CURRENT_TIMESTAMP), ?, ?, ?, ?)",
                    rusqlite::params![
                        po.id,
                        po.server_id,
                        po.level,
                        po.message,
                        po.resolved,
                        po.analyze_status,
                        po.analysis,
                        po.create_time,
                        po.update_time,
                        po.resolved_at,
                        if po.entity_type.trim().is_empty() { "server".to_string() } else { po.entity_type.clone() },
                        po.entity_id,
                        po.rule_key,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn get_by_id(&self, id: &str) -> Result<Option<OpsAlertPo>> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_alert WHERE id = ?"
                ))?;
                let mut rows = stmt.query_map(rusqlite::params![id], map_row)?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn select_unresolved(&self, server_id: Option<&str>) -> Result<Vec<OpsAlertPo>> {
        self.select_unresolved_limited(server_id, None).await
    }

    async fn select_unresolved_limited(
        &self,
        server_id: Option<&str>,
        limit: Option<i64>,
    ) -> Result<Vec<OpsAlertPo>> {
        let server_id = server_id.map(|s| s.to_string());
        self.db
            .query(move |conn| {
                let mut sql = format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_alert WHERE resolved = 0"
                );
                if server_id.is_some() {
                    sql.push_str(" AND server_id = ?");
                }
                sql.push_str(" ORDER BY create_time DESC");
                if limit.is_some() {
                    sql.push_str(" LIMIT ?");
                }
                let mut params: Vec<rusqlite::types::Value> = Vec::new();
                if let Some(sid) = &server_id {
                    params.push(rusqlite::types::Value::Text(sid.clone()));
                }
                if let Some(l) = limit {
                    params.push(rusqlite::types::Value::Integer(l));
                }
                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt.query_map(rusqlite::params_from_iter(params), map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn count_unresolved_by_status(
        &self,
        server_id: Option<&str>,
    ) -> Result<Vec<(String, i64)>> {
        let server_id = server_id.map(|s| s.to_string());
        self.db
            .query(move |conn| {
                let mut sql = format!(
                    "SELECT analyze_status, COUNT(*) FROM ops_alert WHERE resolved = 0"
                );
                if server_id.is_some() {
                    sql.push_str(" AND server_id = ?");
                }
                sql.push_str(" GROUP BY analyze_status");
                let mut params: Vec<rusqlite::types::Value> = Vec::new();
                if let Some(sid) = &server_id {
                    params.push(rusqlite::types::Value::Text(sid.clone()));
                }
                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt.query_map(rusqlite::params_from_iter(params), |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_resolved(&self, server_id: Option<&str>, limit: i64) -> Result<Vec<OpsAlertPo>> {
        let server_id = server_id.map(|s| s.to_string());
        self.db
            .query(move |conn| {
                let sql = match server_id {
                    Some(_) => format!(
                        "SELECT {SELECT_COLUMNS} FROM ops_alert \
                         WHERE resolved = 1 AND server_id = ? ORDER BY update_time DESC LIMIT ?"
                    ),
                    None => format!(
                        "SELECT {SELECT_COLUMNS} FROM ops_alert \
                         WHERE resolved = 1 ORDER BY update_time DESC LIMIT ?"
                    ),
                };
                let mut stmt = conn.prepare(&sql)?;
                let rows = match server_id {
                    Some(sid) => stmt.query_map(rusqlite::params![sid, limit], map_row)?,
                    None => stmt.query_map(rusqlite::params![limit], map_row)?,
                };
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn mark_resolved(&self, id: &str) -> Result<()> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE ops_alert SET resolved = 1, resolved_at = CURRENT_TIMESTAMP, \
                     update_time = CURRENT_TIMESTAMP WHERE id = ?",
                    rusqlite::params![id],
                )?;
                Ok(())
            })
            .await
    }

    async fn resolve_by_server_message(&self, server_id: &str, keyword: &str) -> Result<u64> {
        let server_id = server_id.to_string();
        let keyword = format!("%{}%", keyword);
        self.db
            .query(move |conn| {
                let updated = conn.execute(
                    "UPDATE ops_alert SET resolved = 1, resolved_at = CURRENT_TIMESTAMP, \
                     update_time = CURRENT_TIMESTAMP \
                     WHERE server_id = ? AND resolved = 0 AND message LIKE ?",
                    rusqlite::params![server_id, keyword],
                )?;
                Ok(updated as u64)
            })
            .await
    }

    async fn touch_unresolved(&self, server_id: &str, keyword: &str) -> Result<u64> {
        let server_id = server_id.to_string();
        let keyword = format!("%{}%", keyword);
        self.db
            .query(move |conn| {
                let updated = conn.execute(
                    "UPDATE ops_alert SET update_time = CURRENT_TIMESTAMP \
                     WHERE server_id = ? AND resolved = 0 AND message LIKE ?",
                    rusqlite::params![server_id, keyword],
                )?;
                Ok(updated as u64)
            })
            .await
    }

    async fn refresh_unresolved(
        &self,
        server_id: &str,
        keyword: &str,
        level: &str,
        message: &str,
    ) -> Result<u64> {
        let server_id = server_id.to_string();
        let keyword = format!("%{}%", keyword);
        let level = level.to_string();
        let message = message.to_string();
        self.db
            .query(move |conn| {
                let updated = conn.execute(
                    "UPDATE ops_alert SET level = ?, message = ?, update_time = CURRENT_TIMESTAMP \
                     WHERE server_id = ? AND resolved = 0 AND message LIKE ?",
                    rusqlite::params![level, message, server_id, keyword],
                )?;
                Ok(updated as u64)
            })
            .await
    }

    async fn resolve_unresolved_excluding(
        &self,
        keyword: &str,
        exclude: &str,
    ) -> Result<u64> {
        let keyword = format!("%{}%", keyword);
        let exclude = format!("%{}%", exclude);
        self.db
            .query(move |conn| {
                let updated = conn.execute(
                    "UPDATE ops_alert SET resolved = 1, resolved_at = CURRENT_TIMESTAMP, \
                     update_time = CURRENT_TIMESTAMP \
                     WHERE resolved = 0 AND message LIKE ? AND message NOT LIKE ?",
                    rusqlite::params![keyword, exclude],
                )?;
                Ok(updated as u64)
            })
            .await
    }

    async fn update_analyze(
        &self,
        id: &str,
        analyze_status: &str,
        analysis: Option<String>,
    ) -> Result<()> {
        let id = id.to_string();
        let analyze_status = analyze_status.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE ops_alert SET analyze_status = ?, analysis = ?, \
                     update_time = CURRENT_TIMESTAMP WHERE id = ?",
                    rusqlite::params![analyze_status, analysis, id],
                )?;
                Ok(())
            })
            .await
    }

    async fn update_analyze_quest(&self, id: &str, quest_id: &str) -> Result<()> {
        let id = id.to_string();
        let quest_id = quest_id.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE ops_alert SET analyze_quest_id = ?, \
                     update_time = CURRENT_TIMESTAMP WHERE id = ?",
                    rusqlite::params![quest_id, id],
                )?;
                Ok(())
            })
            .await
    }

    async fn select_by_analyze_quest(&self, quest_id: &str) -> Result<Vec<OpsAlertPo>> {
        let quest_id = quest_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_alert \
                     WHERE analyze_quest_id = ? ORDER BY create_time ASC"
                ))?;
                let rows = stmt.query_map(rusqlite::params![quest_id], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn count_recent_by_message(
        &self,
        server_id: &str,
        keyword: &str,
        minutes: i64,
    ) -> Result<i64> {
        let server_id = server_id.to_string();
        let keyword = format!("%{}%", keyword);
        let since = format!("-{} minutes", minutes);
        self.db
            .query(move |conn| {
                let count: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM ops_alert \
                     WHERE server_id = ? AND message LIKE ? \
                     AND analyze_status IN ('pending', 'analyzing', 'done') \
                     AND create_time >= datetime('now', ?)",
                    rusqlite::params![server_id, keyword, since],
                    |row| row.get(0),
                )?;
                Ok(count)
            })
            .await
    }

    async fn select_analyzing(&self) -> Result<Vec<OpsAlertPo>> {
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_alert \
                     WHERE analyze_status IN ('pending', 'analyzing') ORDER BY create_time ASC"
                ))?;
                let rows = stmt.query_map([], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_pending(&self) -> Result<Vec<OpsAlertPo>> {
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_alert \
                     WHERE analyze_status = 'pending' ORDER BY create_time ASC"
                ))?;
                let rows = stmt.query_map([], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn delete_by_server(&self, server_id: &str) -> Result<u64> {
        let server_id = server_id.to_string();
        self.db
            .query(move |conn| {
                let deleted = conn.execute(
                    "DELETE FROM ops_alert WHERE server_id = ?",
                    rusqlite::params![server_id],
                )?;
                Ok(deleted as u64)
            })
            .await
    }

    async fn select_unresolved_by_entity(
        &self,
        entity_type: &str,
        entity_id: &str,
    ) -> Result<Vec<OpsAlertPo>> {
        let entity_type = entity_type.to_string();
        let entity_id = entity_id.to_string();
        self.db
            .query(move |conn| {
                let sql = format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_alert \
                     WHERE resolved = 0 \
                       AND COALESCE(NULLIF(entity_type, ''), 'server') = ?1 \
                       AND COALESCE(NULLIF(entity_id, ''), server_id) = ?2 \
                     ORDER BY create_time DESC"
                );
                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt.query_map(rusqlite::params![entity_type, entity_id], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(StorageError::from)
            })
            .await
    }

    async fn refresh_unresolved_by_entity(
        &self,
        entity_type: &str,
        entity_id: &str,
        rule_key: &str,
        level: &str,
        message: &str,
    ) -> Result<u64> {
        let entity_type = entity_type.to_string();
        let entity_id = entity_id.to_string();
        let rule_key = rule_key.to_string();
        let level = level.to_string();
        let message = message.to_string();
        self.db
            .query(move |conn| {
                let affected = conn.execute(
                    "UPDATE ops_alert SET level = ?, message = ?, update_time = CURRENT_TIMESTAMP \
                     WHERE resolved = 0 \
                       AND COALESCE(NULLIF(entity_type, ''), 'server') = ? \
                       AND COALESCE(NULLIF(entity_id, ''), server_id) = ? \
                       AND rule_key = ?",
                    rusqlite::params![level, message, entity_type, entity_id, rule_key],
                )?;
                Ok(affected as u64)
            })
            .await
    }

    async fn resolve_by_entity_rule(
        &self,
        entity_type: &str,
        entity_id: &str,
        rule_key: &str,
    ) -> Result<u64> {
        let entity_type = entity_type.to_string();
        let entity_id = entity_id.to_string();
        let rule_key = rule_key.to_string();
        self.db
            .query(move |conn| {
                let affected = conn.execute(
                    "UPDATE ops_alert SET resolved = 1, resolved_at = CURRENT_TIMESTAMP, \
                     update_time = CURRENT_TIMESTAMP \
                     WHERE resolved = 0 \
                       AND COALESCE(NULLIF(entity_type, ''), 'server') = ? \
                       AND COALESCE(NULLIF(entity_id, ''), server_id) = ? \
                       AND rule_key = ?",
                    rusqlite::params![entity_type, entity_id, rule_key],
                )?;
                Ok(affected as u64)
            })
            .await
    }

    async fn delete_by_entity(&self, entity_type: &str, entity_id: &str) -> Result<u64> {
        let entity_type = entity_type.to_string();
        let entity_id = entity_id.to_string();
        self.db
            .query(move |conn| {
                let affected = conn.execute(
                    "DELETE FROM ops_alert WHERE COALESCE(NULLIF(entity_type, ''), 'server') = ?1 \
                     AND COALESCE(NULLIF(entity_id, ''), server_id) = ?2",
                    rusqlite::params![entity_type, entity_id],
                )?;
                Ok(affected as u64)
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
                let sql = "SELECT CAST(strftime('%s', create_time) / ? AS INTEGER) AS bucket, \
                           COUNT(*) AS cnt \
                           FROM ops_alert \
                           WHERE create_time >= ? AND create_time <= ? \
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

    const OPS_ALERT_TABLE_DDL: &str = r#"
        CREATE TABLE IF NOT EXISTS `ops_alert` (
            `id` VARCHAR(60) PRIMARY KEY,
            `server_id` VARCHAR(60) NOT NULL,
            `level` VARCHAR(20) NOT NULL,
            `message` VARCHAR(1000) NOT NULL,
            `resolved` INTEGER NOT NULL DEFAULT 0,
            `analyze_status` VARCHAR(20) NOT NULL DEFAULT 'pending',
            `analysis` TEXT,
            `analyze_quest_id` VARCHAR(60),
            `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
            `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
            `resolved_at` DATETIME,
            `entity_type` VARCHAR(20) NOT NULL DEFAULT 'server',
            `entity_id` VARCHAR(60) NOT NULL DEFAULT '',
            `rule_key` VARCHAR(120) NOT NULL DEFAULT ''
        );
    "#;

    fn alert_po(id: &str, server_id: &str, message: &str) -> OpsAlertPo {
        OpsAlertPo {
            id: id.to_string(),
            server_id: server_id.to_string(),
            entity_type: "server".to_string(),
            entity_id: String::new(),
            rule_key: String::new(),
            level: "critical".to_string(),
            message: message.to_string(),
            resolved: 0,
            analyze_status: "pending".to_string(),
            analysis: None,
            analyze_quest_id: None,
            create_time: None,
            update_time: None,
            resolved_at: None,
        }
    }

    async fn test_db() -> Arc<DbPool> {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            conn.execute_batch(OPS_ALERT_TABLE_DDL)?;
            Ok(())
        })
        .await
        .unwrap();
        db
    }

    #[tokio::test]
    async fn test_insert_get_and_unresolved_list() {
        let db = test_db().await;
        let mapper = OpsAlertMapperImpl::new(db);
        mapper.insert(&alert_po("a1", "srv-1", "CPU 使用率 96% 超过阈值 90%")).await.unwrap();
        mapper.insert(&alert_po("a2", "srv-1", "内存使用率 91% 超过阈值 85%")).await.unwrap();
        mapper.insert(&alert_po("a3", "srv-2", "磁盘使用率 88% 超过阈值 85%")).await.unwrap();

        let found = mapper.get_by_id("a1").await.unwrap().unwrap();
        assert_eq!(found.level, "critical");
        assert_eq!(found.resolved, 0);
        assert_eq!(found.analyze_status, "pending");

        assert_eq!(mapper.select_unresolved(None).await.unwrap().len(), 3);
        assert_eq!(mapper.select_unresolved(Some("srv-1")).await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn test_mark_resolved_and_resolve_by_message() {
        let db = test_db().await;
        let mapper = OpsAlertMapperImpl::new(db);
        mapper.insert(&alert_po("a1", "srv-1", "CPU 使用率 96% 超过阈值 90%")).await.unwrap();
        mapper.insert(&alert_po("a2", "srv-1", "内存使用率 91% 超过阈值 85%")).await.unwrap();

        mapper.mark_resolved("a1").await.unwrap();
        let resolved = mapper.get_by_id("a1").await.unwrap().unwrap();
        assert_eq!(resolved.resolved, 1);
        assert!(resolved.resolved_at.is_some());

        let updated = mapper.resolve_by_server_message("srv-1", "内存使用率").await.unwrap();
        assert_eq!(updated, 1);
        assert_eq!(mapper.get_by_id("a2").await.unwrap().unwrap().resolved, 1);
        assert!(mapper.select_unresolved(Some("srv-1")).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn test_select_resolved() {
        let db = test_db().await;
        let mapper = OpsAlertMapperImpl::new(db);
        mapper.insert(&alert_po("a1", "srv-1", "CPU 使用率 96% 超过阈值 90%")).await.unwrap();
        mapper.insert(&alert_po("a2", "srv-1", "内存使用率 91% 超过阈值 85%")).await.unwrap();
        mapper.insert(&alert_po("a3", "srv-2", "磁盘使用率 88% 超过阈值 85%")).await.unwrap();

        mapper.mark_resolved("a1").await.unwrap();
        mapper.mark_resolved("a3").await.unwrap();

        let all = mapper.select_resolved(None, 50).await.unwrap();
        assert_eq!(all.len(), 2);
        assert!(all.iter().all(|a| a.resolved == 1));

        let srv1 = mapper.select_resolved(Some("srv-1"), 50).await.unwrap();
        assert_eq!(srv1.len(), 1);
        assert_eq!(srv1[0].id, "a1");

        let limited = mapper.select_resolved(None, 1).await.unwrap();
        assert_eq!(limited.len(), 1);
    }

    #[tokio::test]
    async fn test_update_analyze() {
        let db = test_db().await;
        let mapper = OpsAlertMapperImpl::new(db);
        mapper.insert(&alert_po("a1", "srv-1", "CPU 使用率 96% 超过阈值 90%")).await.unwrap();

        mapper.update_analyze("a1", "analyzing", None).await.unwrap();
        assert_eq!(mapper.get_by_id("a1").await.unwrap().unwrap().analyze_status, "analyzing");

        mapper
            .update_analyze("a1", "done", Some("java 进程 CPU 占用过高".to_string()))
            .await
            .unwrap();
        let found = mapper.get_by_id("a1").await.unwrap().unwrap();
        assert_eq!(found.analyze_status, "done");
        assert_eq!(found.analysis.as_deref(), Some("java 进程 CPU 占用过高"));
    }

    #[tokio::test]
    async fn test_touch_unresolved_and_debounce_count() {
        let db = test_db().await;
        let mapper = OpsAlertMapperImpl::new(db);
        mapper.insert(&alert_po("a1", "srv-1", "CPU 使用率 96% 超过阈值 90%")).await.unwrap();

        // 同服务器同指标 30 分钟内已有 pending 记录 -> 防抖命中
        let count = mapper.count_recent_by_message("srv-1", "CPU 使用率", 30).await.unwrap();
        assert_eq!(count, 1);

        // 不同服务器 / 不同指标关键字 -> 不命中
        assert_eq!(mapper.count_recent_by_message("srv-2", "CPU 使用率", 30).await.unwrap(), 0);
        assert_eq!(mapper.count_recent_by_message("srv-1", "内存使用率", 30).await.unwrap(), 0);

        // 重复告警只更新 update_time，不新增
        let touched = mapper.touch_unresolved("srv-1", "CPU 使用率").await.unwrap();
        assert_eq!(touched, 1);
        assert_eq!(mapper.select_unresolved(None).await.unwrap().len(), 1);

        // 防抖按排查记录判定，不过滤 resolved，恢复后 30 分钟内仍命中
        mapper.mark_resolved("a1").await.unwrap();
        assert_eq!(mapper.count_recent_by_message("srv-1", "CPU 使用率", 30).await.unwrap(), 1);
        // resolved 后 touch 不到
        assert_eq!(mapper.touch_unresolved("srv-1", "CPU 使用率").await.unwrap(), 0);
    }

    #[tokio::test]
    async fn test_debounce_ignores_old_records() {
        let db = test_db().await;
        let mapper = OpsAlertMapperImpl::new(db);
        let mut old = alert_po("a1", "srv-1", "CPU 使用率 96% 超过阈值 90%");
        old.create_time = Some("2020-01-01 00:00:00".to_string());
        old.update_time = Some("2020-01-01 00:00:00".to_string());
        mapper.insert(&old).await.unwrap();

        assert_eq!(mapper.count_recent_by_message("srv-1", "CPU 使用率", 30).await.unwrap(), 0);
    }

    #[tokio::test]
    async fn test_refresh_unresolved() {
        let db = test_db().await;
        let mapper = OpsAlertMapperImpl::new(db);
        mapper.insert(&alert_po("a1", "srv-1", "[自动扫描] 发现 1 项隐患[warning×1]：存在空密码账户")).await.unwrap();
        mapper.insert(&alert_po("a2", "srv-1", "CPU 使用率 96% 超过阈值 90%")).await.unwrap();

        // 同服务器同关键字未恢复告警：更新等级与内容，不新增
        let updated = mapper
            .refresh_unresolved("srv-1", "[自动扫描]", "critical", "[自动扫描] 发现 2 项隐患[critical×1 warning×1]：OOM 记录；存在空密码账户")
            .await
            .unwrap();
        assert_eq!(updated, 1);
        assert_eq!(mapper.select_unresolved(Some("srv-1")).await.unwrap().len(), 2);
        let found = mapper.get_by_id("a1").await.unwrap().unwrap();
        assert_eq!(found.level, "critical");
        assert!(found.message.contains("发现 2 项隐患"));
        // 不同关键字的阈值告警不受影响
        let other = mapper.get_by_id("a2").await.unwrap().unwrap();
        assert_eq!(other.message, "CPU 使用率 96% 超过阈值 90%");

        // 已恢复后不再刷新
        mapper.mark_resolved("a1").await.unwrap();
        assert_eq!(
            mapper.refresh_unresolved("srv-1", "[自动扫描]", "info", "x").await.unwrap(),
            0
        );
    }

    #[tokio::test]
    async fn test_resolve_unresolved_excluding() {
        let db = test_db().await;
        let mapper = OpsAlertMapperImpl::new(db);
        // 旧格式扫描告警：按服务器聚合，不含任务 id 段
        mapper.insert(&alert_po("a1", "srv-1", "[自动扫描] 发现 1 项隐患[warning×1]：存在空密码账户")).await.unwrap();
        // 新格式扫描告警：任务级槽位
        mapper.insert(&alert_po("a2", "srv-1", "[自动扫描][default-danger-scan-high] 发现 1 项隐患[critical×1]：OOM 记录")).await.unwrap();
        // 阈值告警不含扫描前缀
        mapper.insert(&alert_po("a3", "srv-1", "CPU 使用率 96% 超过阈值 90%")).await.unwrap();

        let updated = mapper
            .resolve_unresolved_excluding("[自动扫描]", "[自动扫描][")
            .await
            .unwrap();
        assert_eq!(updated, 1);
        assert_eq!(mapper.get_by_id("a1").await.unwrap().unwrap().resolved, 1);
        assert!(mapper.get_by_id("a1").await.unwrap().unwrap().resolved_at.is_some());
        assert_eq!(mapper.get_by_id("a2").await.unwrap().unwrap().resolved, 0);
        assert_eq!(mapper.get_by_id("a3").await.unwrap().unwrap().resolved, 0);

        // 幂等：遗留清理完后再次执行影响 0 行
        assert_eq!(
            mapper.resolve_unresolved_excluding("[自动扫描]", "[自动扫描][").await.unwrap(),
            0
        );
    }

    #[tokio::test]
    async fn test_select_analyzing() {
        let db = test_db().await;
        let mapper = OpsAlertMapperImpl::new(db);
        mapper.insert(&alert_po("a1", "srv-1", "CPU 使用率 96% 超过阈值 90%")).await.unwrap();
        mapper.insert(&alert_po("a2", "srv-1", "内存使用率 91% 超过阈值 85%")).await.unwrap();
        mapper.insert(&alert_po("a3", "srv-2", "磁盘使用率 88% 超过阈值 85%")).await.unwrap();

        mapper.update_analyze("a2", "analyzing", None).await.unwrap();
        mapper.update_analyze("a3", "done", Some("结论".to_string())).await.unwrap();

        let list = mapper.select_analyzing().await.unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, "a1");
        assert_eq!(list[1].id, "a2");
    }

    #[tokio::test]
    async fn test_select_pending() {
        let db = test_db().await;
        let mapper = OpsAlertMapperImpl::new(db);
        mapper.insert(&alert_po("a1", "srv-1", "CPU 使用率 96% 超过阈值 90%")).await.unwrap();
        mapper.insert(&alert_po("a2", "srv-1", "内存使用率 91% 超过阈值 85%")).await.unwrap();
        mapper.insert(&alert_po("a3", "srv-2", "磁盘使用率 88% 超过阈值 85%")).await.unwrap();

        // 默认 analyze_status='pending'，全部可查
        assert_eq!(mapper.select_pending().await.unwrap().len(), 3);

        // analyzing / done / skipped 均不出现在 pending 列表
        mapper.update_analyze("a1", "analyzing", None).await.unwrap();
        mapper.update_analyze("a2", "skipped", None).await.unwrap();
        mapper.update_analyze("a3", "done", Some("结论".to_string())).await.unwrap();
        assert_eq!(mapper.select_pending().await.unwrap().len(), 0);
    }
}
