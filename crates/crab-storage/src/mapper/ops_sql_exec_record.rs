//! SQL 执行记录 Mapper（13-数据库安全管理设计 §3.2）
//!
//! 独立成表而非塞进 `ops_audit_log`：SQL 有库名、SQL 类型、影响行数等专属字段。
//! 保留策略：默认近 `opsDbSqlExecRecordRetentionDays`（90）天，由聚合器周期清理。

use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::db::DbPool;
use crate::entity::OpsSqlExecRecordPo;
use crate::error::{Result, StorageError};

/// SQL 执行记录查询条件（keyword 匹配 sql_text/datasource_name/database）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsSqlExecQueryFilter {
    pub datasource_id: Option<String>,
    pub risk: Option<String>,
    pub status: Option<String>,
    pub keyword: Option<String>,
    pub start_time: Option<String>,
    pub end_time: Option<String>,
    pub page: i64,
    pub size: i64,
}

/// SQL 执行记录分页结果
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsSqlExecRecordPage {
    pub records: Vec<OpsSqlExecRecordPo>,
    pub total: i64,
}

/// SQL 执行记录 Mapper trait
#[async_trait]
pub trait OpsSqlExecRecordMapper: Send + Sync {
    async fn insert(&self, po: &OpsSqlExecRecordPo) -> Result<()>;
    /// 分页查询：可按 datasource_id / risk / status（及 keyword / 时间范围）过滤，按 create_time 倒序
    async fn select_page(&self, filter: &OpsSqlExecQueryFilter) -> Result<OpsSqlExecRecordPage>;
    /// 按 id 更新执行状态；output 为 Some 时一并更新结果摘要/错误信息
    async fn update_status(&self, id: &str, status: &str, output: Option<String>) -> Result<()>;
    /// 删除超过 retention_days 天的旧执行记录
    async fn delete_expired(&self, retention_days: i64) -> Result<u64>;
}

/// SQL 执行记录 Mapper 实现
pub struct OpsSqlExecRecordMapperImpl {
    db: Arc<DbPool>,
}

impl OpsSqlExecRecordMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

const SELECT_COLUMNS: &str =
    "id, session_id, datasource_id, datasource_name, database, operator, sql_text, \
     sql_type, risk, status, rows_affected, output, duration, confirmed_by, \
     create_time, update_time";

fn build_where(filter: &OpsSqlExecQueryFilter) -> (String, Vec<String>) {
    let mut conds = vec!["1 = 1".to_string()];
    let mut values: Vec<String> = Vec::new();
    if let Some(datasource_id) = &filter.datasource_id {
        if !datasource_id.is_empty() {
            conds.push("datasource_id = ?".to_string());
            values.push(datasource_id.clone());
        }
    }
    if let Some(risk) = &filter.risk {
        if !risk.is_empty() {
            conds.push("risk = ?".to_string());
            values.push(risk.clone());
        }
    }
    if let Some(status) = &filter.status {
        if !status.is_empty() {
            conds.push("status = ?".to_string());
            values.push(status.clone());
        }
    }
    if let Some(keyword) = &filter.keyword {
        if !keyword.is_empty() {
            conds
                .push("(sql_text LIKE ? OR datasource_name LIKE ? OR database LIKE ?)".to_string());
            let like = format!("%{}%", keyword);
            values.push(like.clone());
            values.push(like.clone());
            values.push(like);
        }
    }
    if let Some(start_time) = &filter.start_time {
        if !start_time.is_empty() {
            conds.push("create_time >= ?".to_string());
            values.push(start_time.clone());
        }
    }
    if let Some(end_time) = &filter.end_time {
        if !end_time.is_empty() {
            conds.push("create_time <= ?".to_string());
            values.push(end_time.clone());
        }
    }
    (conds.join(" AND "), values)
}

fn map_row(row: &rusqlite::Row) -> rusqlite::Result<OpsSqlExecRecordPo> {
    Ok(OpsSqlExecRecordPo {
        id: row.get(0)?,
        session_id: row.get(1)?,
        datasource_id: row.get(2)?,
        datasource_name: row.get(3)?,
        database: row.get(4)?,
        operator: row.get(5)?,
        sql_text: row.get(6)?,
        sql_type: row.get(7)?,
        risk: row.get(8)?,
        status: row.get(9)?,
        rows_affected: row.get(10)?,
        output: row.get(11)?,
        duration: row.get(12)?,
        confirmed_by: row.get(13)?,
        create_time: row.get(14)?,
        update_time: row.get(15)?,
    })
}

#[async_trait]
impl OpsSqlExecRecordMapper for OpsSqlExecRecordMapperImpl {
    async fn insert(&self, po: &OpsSqlExecRecordPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO ops_sql_exec_record (id, session_id, datasource_id, \
                     datasource_name, database, operator, sql_text, sql_type, risk, status, \
                     rows_affected, output, duration, confirmed_by, create_time, update_time) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, \
                     COALESCE(?, CURRENT_TIMESTAMP), COALESCE(?, CURRENT_TIMESTAMP))",
                    rusqlite::params![
                        po.id,
                        po.session_id,
                        po.datasource_id,
                        po.datasource_name,
                        po.database,
                        po.operator,
                        po.sql_text,
                        po.sql_type,
                        po.risk,
                        po.status,
                        po.rows_affected,
                        po.output,
                        po.duration,
                        po.confirmed_by,
                        po.create_time,
                        po.update_time,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn select_page(&self, filter: &OpsSqlExecQueryFilter) -> Result<OpsSqlExecRecordPage> {
        let (where_sql, values) = build_where(filter);
        let page = if filter.page < 1 { 1 } else { filter.page };
        let size = if filter.size < 1 { 20 } else { filter.size };
        let offset = (page - 1) * size;
        self.db
            .query(move |conn| {
                let total: i64 = conn.query_row(
                    &format!("SELECT COUNT(*) FROM ops_sql_exec_record WHERE {where_sql}"),
                    rusqlite::params_from_iter(values.iter()),
                    |row| row.get(0),
                )?;

                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_sql_exec_record WHERE {where_sql} \
                     ORDER BY create_time DESC LIMIT ? OFFSET ?"
                ))?;
                let rows = stmt.query_map(
                    rusqlite::params_from_iter(
                        values.iter().map(|v| v as &dyn rusqlite::ToSql).chain([
                            &size as &dyn rusqlite::ToSql,
                            &offset as &dyn rusqlite::ToSql,
                        ]),
                    ),
                    map_row,
                )?;
                let records = rows
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(StorageError::from)?;
                Ok(OpsSqlExecRecordPage { records, total })
            })
            .await
    }

    async fn update_status(&self, id: &str, status: &str, output: Option<String>) -> Result<()> {
        let id = id.to_string();
        let status = status.to_string();
        self.db
            .query(move |conn| {
                match output {
                    Some(output) => conn.execute(
                        "UPDATE ops_sql_exec_record SET status = ?, output = ?, \
                         update_time = CURRENT_TIMESTAMP WHERE id = ?",
                        rusqlite::params![status, output, id],
                    )?,
                    None => conn.execute(
                        "UPDATE ops_sql_exec_record SET status = ?, \
                         update_time = CURRENT_TIMESTAMP WHERE id = ?",
                        rusqlite::params![status, id],
                    )?,
                };
                Ok(())
            })
            .await
    }

    async fn delete_expired(&self, retention_days: i64) -> Result<u64> {
        let retention_days = retention_days.max(1);
        self.db
            .query(move |conn| {
                let deleted = conn.execute(
                    "DELETE FROM ops_sql_exec_record WHERE create_time < datetime('now', ?)",
                    [format!("-{} days", retention_days)],
                )?;
                Ok(deleted as u64)
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPS_SQL_EXEC_RECORD_TABLE_DDL: &str = r#"
        CREATE TABLE IF NOT EXISTS `ops_sql_exec_record` (
            `id` VARCHAR(60) PRIMARY KEY,
            `session_id` VARCHAR(60),
            `datasource_id` VARCHAR(60) NOT NULL,
            `datasource_name` VARCHAR(300) NOT NULL DEFAULT '',
            `database` VARCHAR(300) NOT NULL DEFAULT '',
            `operator` VARCHAR(100) NOT NULL DEFAULT '',
            `sql_text` TEXT NOT NULL,
            `sql_type` VARCHAR(20) NOT NULL,
            `risk` VARCHAR(20) NOT NULL,
            `status` VARCHAR(20) NOT NULL,
            `rows_affected` INTEGER,
            `output` TEXT,
            `duration` INTEGER NOT NULL DEFAULT 0,
            `confirmed_by` VARCHAR(100),
            `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
            `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
        );
    "#;

    fn record_po(
        id: &str,
        datasource_id: &str,
        sql: &str,
        risk: &str,
        status: &str,
    ) -> OpsSqlExecRecordPo {
        OpsSqlExecRecordPo {
            id: id.to_string(),
            session_id: None,
            datasource_id: datasource_id.to_string(),
            datasource_name: format!("name-of-{}", datasource_id),
            database: "appdb".to_string(),
            operator: "agent".to_string(),
            sql_text: sql.to_string(),
            sql_type: "select".to_string(),
            risk: risk.to_string(),
            status: status.to_string(),
            rows_affected: Some(5),
            output: Some("ok".to_string()),
            duration: 35,
            confirmed_by: None,
            create_time: None,
            update_time: None,
        }
    }

    async fn test_db() -> Arc<DbPool> {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            conn.execute_batch(OPS_SQL_EXEC_RECORD_TABLE_DDL)?;
            Ok(())
        })
        .await
        .unwrap();
        db
    }

    #[tokio::test]
    async fn test_insert_and_page_all() {
        let db = test_db().await;
        let mapper = OpsSqlExecRecordMapperImpl::new(db);
        mapper
            .insert(&record_po("r1", "ds-1", "SELECT 1", "safe", "success"))
            .await
            .unwrap();

        let page = mapper
            .select_page(&OpsSqlExecQueryFilter {
                page: 1,
                size: 20,
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.records.len(), 1);
        let record = &page.records[0];
        assert_eq!(record.sql_text, "SELECT 1");
        assert_eq!(record.risk, "safe");
        assert_eq!(record.rows_affected, Some(5));
        assert!(record.create_time.is_some());
    }

    #[tokio::test]
    async fn test_filters_and_pagination() {
        let db = test_db().await;
        let mapper = OpsSqlExecRecordMapperImpl::new(db);
        for i in 0..5 {
            let mut po = record_po(&format!("r{}", i), "ds-1", "SELECT 1", "safe", "success");
            po.create_time = Some(format!("2026-08-19 10:0{}:00", i));
            po.update_time = Some(format!("2026-08-19 10:0{}:00", i));
            mapper.insert(&po).await.unwrap();
        }
        let mut blocked = record_po("rb", "ds-2", "DROP TABLE t", "critical", "blocked");
        blocked.create_time = Some("2026-08-19 11:00:00".to_string());
        blocked.update_time = Some("2026-08-19 11:00:00".to_string());
        mapper.insert(&blocked).await.unwrap();

        // risk + status 组合过滤
        let page = mapper
            .select_page(&OpsSqlExecQueryFilter {
                risk: Some("critical".to_string()),
                status: Some("blocked".to_string()),
                page: 1,
                size: 20,
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.records[0].id, "rb");

        // datasource_id 过滤
        let page = mapper
            .select_page(&OpsSqlExecQueryFilter {
                datasource_id: Some("ds-1".to_string()),
                page: 1,
                size: 20,
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(page.total, 5);

        // 时间范围过滤
        let page = mapper
            .select_page(&OpsSqlExecQueryFilter {
                start_time: Some("2026-08-19 10:02:00".to_string()),
                end_time: Some("2026-08-19 10:04:00".to_string()),
                page: 1,
                size: 20,
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(page.total, 3);

        // 分页：size=2 共 6 条 → 3 页，倒序
        let page1 = mapper
            .select_page(&OpsSqlExecQueryFilter {
                page: 1,
                size: 2,
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(page1.total, 6);
        assert_eq!(page1.records[0].id, "rb");

        let page3 = mapper
            .select_page(&OpsSqlExecQueryFilter {
                page: 3,
                size: 2,
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(page3.records[1].id, "r0");
    }

    #[tokio::test]
    async fn test_update_status() {
        let db = test_db().await;
        let mapper = OpsSqlExecRecordMapperImpl::new(db);
        mapper
            .insert(&record_po(
                "r1",
                "ds-1",
                "UPDATE t SET a = 1",
                "medium",
                "success",
            ))
            .await
            .unwrap();

        mapper
            .update_status("r1", "failed", Some("deadlock found".to_string()))
            .await
            .unwrap();
        let page = mapper
            .select_page(&OpsSqlExecQueryFilter {
                status: Some("failed".to_string()),
                page: 1,
                size: 20,
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.records[0].output.as_deref(), Some("deadlock found"));

        // output 为 None 时保留原值
        mapper.update_status("r1", "cancelled", None).await.unwrap();
        let page = mapper
            .select_page(&OpsSqlExecQueryFilter {
                page: 1,
                size: 20,
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(page.records[0].status, "cancelled");
        assert_eq!(page.records[0].output.as_deref(), Some("deadlock found"));
    }

    #[tokio::test]
    async fn test_delete_expired() {
        let db = test_db().await;
        let mapper = OpsSqlExecRecordMapperImpl::new(db);
        let mut old = record_po("old", "ds-1", "SELECT 1", "safe", "success");
        old.create_time = Some("2020-01-01 00:00:00".to_string());
        old.update_time = Some("2020-01-01 00:00:00".to_string());
        mapper.insert(&old).await.unwrap();
        mapper
            .insert(&record_po("new", "ds-1", "SELECT 2", "safe", "success"))
            .await
            .unwrap();

        let deleted = mapper.delete_expired(90).await.unwrap();
        assert_eq!(deleted, 1);

        let page = mapper
            .select_page(&OpsSqlExecQueryFilter {
                page: 1,
                size: 20,
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.records[0].id, "new");
    }
}
