//! 运维审计日志 Mapper

use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::db::DbPool;
use crate::entity::OpsAuditLogPo;
use crate::error::{Result, StorageError};

/// 审计日志查询条件（keyword 匹配 command/explanation/server_name）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsAuditQueryFilter {
    pub keyword: Option<String>,
    pub risk: Option<String>,
    pub status: Option<String>,
    pub risks: Option<Vec<String>>,
    pub statuses: Option<Vec<String>>,
    pub server_id: Option<String>,
    /// 目标类型筛选：server 服务器 / local 本地（ops_audit_log 中 server_id = 'local' 的记录）/
    /// database 数据库（改查 ops_sql_exec_record）/ all 全部（两表 UNION 合并）；
    /// None 保持旧行为：仅查 ops_audit_log（服务器 + 本地）
    pub target_type: Option<String>,
    pub target_types: Option<Vec<String>>,
    pub start_time: Option<String>,
    pub end_time: Option<String>,
    pub page: i64,
    pub size: i64,
}

/// 审计日志分页结果
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsAuditLogPage {
    pub records: Vec<OpsAuditLogPo>,
    pub total: i64,
}

/// 运维审计日志 Mapper trait
#[async_trait]
pub trait OpsAuditLogMapper: Send + Sync {
    async fn insert(&self, po: &OpsAuditLogPo) -> Result<()>;
    async fn select_page(&self, filter: &OpsAuditQueryFilter) -> Result<OpsAuditLogPage>;
}

/// 运维审计日志 Mapper 实现
pub struct OpsAuditLogMapperImpl {
    db: Arc<DbPool>,
}

impl OpsAuditLogMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

const SELECT_COLUMNS: &str =
    "id, session_id, server_id, server_name, operator, intent, explanation, command, \
     risk, status, output, exit_code, duration, confirmed_by, create_time, update_time";

/// 数据库 SQL 执行记录映射为审计日志列（列序与 SELECT_COLUMNS 一致）：
/// server_id/server_name ← datasource_id/datasource_name，intent ← sql_type，
/// command ← sql_text，explanation/exit_code 无对应字段置 NULL
const DB_SELECT: &str =
    "SELECT id, session_id, datasource_id AS server_id, datasource_name AS server_name, \
     operator, sql_type AS intent, NULL AS explanation, sql_text AS command, risk, status, \
     output, NULL AS exit_code, duration, confirmed_by, create_time, update_time \
     FROM ops_sql_exec_record";

/// 本地执行的 server_id 哨兵值（与 src-tauri ops_handlers/utils.rs 的 LOCAL_SERVER_ID 一致）
const LOCAL_SERVER_ID: &str = "local";

/// 按 target_type 选择数据源：None/server/local 查 ops_audit_log，
/// database 查 ops_sql_exec_record（映射子查询），all 两表 UNION
fn from_clause(filter: &OpsAuditQueryFilter) -> String {
    if let Some(types) = &filter.target_types {
        let mut sources = Vec::new();
        if types.is_empty() || types.iter().any(|t| t == "server") {
            sources.push(format!("SELECT {SELECT_COLUMNS} FROM ops_audit_log WHERE server_id != '{LOCAL_SERVER_ID}'"));
        }
        if types.is_empty() || types.iter().any(|t| t == "local") {
            sources.push(format!("SELECT {SELECT_COLUMNS} FROM ops_audit_log WHERE server_id = '{LOCAL_SERVER_ID}'"));
        }
        if types.is_empty() || types.iter().any(|t| t == "database") {
            sources.push(DB_SELECT.to_string());
        }
        if !sources.is_empty() {
            return format!("({})", sources.join(" UNION ALL "));
        }
        return format!("(SELECT {SELECT_COLUMNS} FROM ops_audit_log WHERE 0)");
    }
    match filter.target_type.as_deref() {
        Some("database") => format!("({DB_SELECT})"),
        Some("all") => format!(
            "(SELECT {SELECT_COLUMNS} FROM ops_audit_log UNION ALL {DB_SELECT})"
        ),
        _ => "ops_audit_log".to_string(),
    }
}

fn build_where(filter: &OpsAuditQueryFilter) -> (String, Vec<String>) {
    let mut conds = vec!["1 = 1".to_string()];
    let mut values: Vec<String> = Vec::new();
    // server / local 在单表查询上追加 server_id 条件（database/all 由 from_clause 处理）
    match filter.target_type.as_deref() {
        Some("server") => conds.push(format!("server_id != '{LOCAL_SERVER_ID}'")),
        Some("local") => conds.push(format!("server_id = '{LOCAL_SERVER_ID}'")),
        _ => {}
    }
    if let Some(keyword) = &filter.keyword {
        if !keyword.is_empty() {
            conds.push(
                "(command LIKE ? OR explanation LIKE ? OR server_name LIKE ?)".to_string(),
            );
            let like = format!("%{}%", keyword);
            values.push(like.clone());
            values.push(like.clone());
            values.push(like);
        }
    }
    if let Some(risks) = filter.risks.as_ref().filter(|values| !values.is_empty()) {
        conds.push(format!("risk IN ({})", vec!["?"; risks.len()].join(", ")));
        values.extend(risks.iter().cloned());
    } else if let Some(risk) = &filter.risk {
        if !risk.is_empty() {
            conds.push("risk = ?".to_string());
            values.push(risk.clone());
        }
    }
    if let Some(statuses) = filter.statuses.as_ref().filter(|values| !values.is_empty()) {
        conds.push(format!("status IN ({})", vec!["?"; statuses.len()].join(", ")));
        values.extend(statuses.iter().cloned());
    } else if let Some(status) = &filter.status {
        if !status.is_empty() {
            conds.push("status = ?".to_string());
            values.push(status.clone());
        }
    }
    if let Some(server_id) = &filter.server_id {
        if !server_id.is_empty() {
            conds.push("server_id = ?".to_string());
            values.push(server_id.clone());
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

#[async_trait]
impl OpsAuditLogMapper for OpsAuditLogMapperImpl {
    async fn insert(&self, po: &OpsAuditLogPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO ops_audit_log (id, session_id, server_id, server_name, operator, \
                     intent, explanation, command, risk, status, output, exit_code, duration, \
                     confirmed_by, create_time, update_time) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, \
                     COALESCE(?, CURRENT_TIMESTAMP), COALESCE(?, CURRENT_TIMESTAMP))",
                    rusqlite::params![
                        po.id,
                        po.session_id,
                        po.server_id,
                        po.server_name,
                        po.operator,
                        po.intent,
                        po.explanation,
                        po.command,
                        po.risk,
                        po.status,
                        po.output,
                        po.exit_code,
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

    async fn select_page(&self, filter: &OpsAuditQueryFilter) -> Result<OpsAuditLogPage> {
        let (where_sql, values) = build_where(filter);
        let from_sql = from_clause(filter);
        let page = if filter.page < 1 { 1 } else { filter.page };
        let size = if filter.size < 1 { 20 } else { filter.size };
        let offset = (page - 1) * size;
        self.db
            .query(move |conn| {
                let total: i64 = conn.query_row(
                    &format!("SELECT COUNT(*) FROM {from_sql} WHERE {where_sql}"),
                    rusqlite::params_from_iter(values.iter()),
                    |row| row.get(0),
                )?;

                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM {from_sql} WHERE {where_sql} \
                     ORDER BY create_time DESC LIMIT ? OFFSET ?"
                ))?;
                let rows = stmt.query_map(
                    rusqlite::params_from_iter(
                        values.iter().map(|v| v as &dyn rusqlite::ToSql).chain(
                            [&size as &dyn rusqlite::ToSql, &offset as &dyn rusqlite::ToSql],
                        ),
                    ),
                    |row| {
                        Ok(OpsAuditLogPo {
                            id: row.get(0)?,
                            session_id: row.get(1)?,
                            server_id: row.get(2)?,
                            server_name: row.get(3)?,
                            operator: row.get(4)?,
                            intent: row.get(5)?,
                            explanation: row.get(6)?,
                            command: row.get(7)?,
                            risk: row.get(8)?,
                            status: row.get(9)?,
                            output: row.get(10)?,
                            exit_code: row.get(11)?,
                            duration: row.get(12)?,
                            confirmed_by: row.get(13)?,
                            create_time: row.get(14)?,
                            update_time: row.get(15)?,
                        })
                    },
                )?;
                let records =
                    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)?;
                Ok(OpsAuditLogPage { records, total })
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPS_AUDIT_LOG_TABLE_DDL: &str = r#"
        CREATE TABLE IF NOT EXISTS `ops_audit_log` (
            `id` VARCHAR(60) PRIMARY KEY,
            `session_id` VARCHAR(60),
            `server_id` VARCHAR(60) NOT NULL,
            `server_name` VARCHAR(300) NOT NULL DEFAULT '',
            `operator` VARCHAR(100) NOT NULL DEFAULT '',
            `intent` VARCHAR(300) NOT NULL DEFAULT '',
            `explanation` TEXT,
            `command` TEXT NOT NULL,
            `risk` VARCHAR(20) NOT NULL,
            `status` VARCHAR(20) NOT NULL,
            `output` TEXT,
            `exit_code` INTEGER,
            `duration` INTEGER NOT NULL DEFAULT 0,
            `confirmed_by` VARCHAR(100),
            `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
            `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
        );
    "#;

    fn audit_po(id: &str, server_id: &str, command: &str, risk: &str, status: &str) -> OpsAuditLogPo {
        OpsAuditLogPo {
            id: id.to_string(),
            session_id: None,
            server_id: server_id.to_string(),
            server_name: format!("name-of-{}", server_id),
            operator: "agent".to_string(),
            intent: "查看磁盘占用".to_string(),
            explanation: Some("列出各分区磁盘使用率".to_string()),
            command: command.to_string(),
            risk: risk.to_string(),
            status: status.to_string(),
            output: Some("ok".to_string()),
            exit_code: Some(0),
            duration: 120,
            confirmed_by: Some("admin".to_string()),
            create_time: None,
            update_time: None,
        }
    }

    async fn test_db() -> Arc<DbPool> {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            conn.execute_batch(OPS_AUDIT_LOG_TABLE_DDL)?;
            Ok(())
        })
        .await
        .unwrap();
        db
    }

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

    async fn test_db_with_sql_record() -> Arc<DbPool> {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            conn.execute_batch(OPS_AUDIT_LOG_TABLE_DDL)?;
            conn.execute_batch(OPS_SQL_EXEC_RECORD_TABLE_DDL)?;
            Ok(())
        })
        .await
        .unwrap();
        db
    }

    async fn insert_sql_record(db: &Arc<DbPool>, id: &str, datasource_id: &str, sql: &str) {
        let id = id.to_string();
        let datasource_id = datasource_id.to_string();
        let sql = sql.to_string();
        db.query(move |conn| {
            conn.execute(
                "INSERT INTO ops_sql_exec_record (id, datasource_id, datasource_name, database, \
                 operator, sql_text, sql_type, risk, status, duration) \
                 VALUES (?, ?, ?, 'appdb', 'agent', ?, 'select', 'safe', 'success', 35)",
                rusqlite::params![id, datasource_id, format!("name-of-{datasource_id}"), sql],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn test_target_type_filters() {
        let db = test_db_with_sql_record().await;
        let mapper = OpsAuditLogMapperImpl::new(db.clone());
        mapper.insert(&audit_po("srv1", "srv-1", "df -h", "safe", "success")).await.unwrap();
        mapper.insert(&audit_po("loc1", "local", "ls /tmp", "safe", "success")).await.unwrap();
        insert_sql_record(&db, "db1", "ds-1", "SELECT * FROM users").await;

        // None 保持旧行为：仅 ops_audit_log（服务器 + 本地）
        let page = mapper
            .select_page(&OpsAuditQueryFilter { page: 1, size: 20, ..Default::default() })
            .await
            .unwrap();
        assert_eq!(page.total, 2);

        // server：排除本地记录
        let page = mapper
            .select_page(&OpsAuditQueryFilter {
                target_type: Some("server".to_string()),
                page: 1,
                size: 20,
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.records[0].id, "srv1");

        // local：仅本地记录
        let page = mapper
            .select_page(&OpsAuditQueryFilter {
                target_type: Some("local".to_string()),
                page: 1,
                size: 20,
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.records[0].id, "loc1");

        // database：改查 ops_sql_exec_record，字段按审计日志列映射
        let page = mapper
            .select_page(&OpsAuditQueryFilter {
                target_type: Some("database".to_string()),
                page: 1,
                size: 20,
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(page.total, 1);
        let record = &page.records[0];
        assert_eq!(record.id, "db1");
        assert_eq!(record.server_id, "ds-1");
        assert_eq!(record.server_name, "name-of-ds-1");
        assert_eq!(record.command, "SELECT * FROM users");
        assert_eq!(record.intent, "select");
        assert_eq!(record.explanation, None);
        assert_eq!(record.exit_code, None);

        // all：两表合并
        let page = mapper
            .select_page(&OpsAuditQueryFilter {
                target_type: Some("all".to_string()),
                page: 1,
                size: 20,
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(page.total, 3);

        // all + keyword：同时命中两张表
        let page = mapper
            .select_page(&OpsAuditQueryFilter {
                target_type: Some("all".to_string()),
                keyword: Some("users".to_string()),
                page: 1,
                size: 20,
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.records[0].id, "db1");
    }

    #[tokio::test]
    async fn test_insert_and_page_all() {
        let db = test_db().await;
        let mapper = OpsAuditLogMapperImpl::new(db);
        mapper.insert(&audit_po("l1", "srv-1", "df -h", "safe", "success")).await.unwrap();

        let page = mapper
            .select_page(&OpsAuditQueryFilter { page: 1, size: 20, ..Default::default() })
            .await
            .unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.records.len(), 1);
        let record = &page.records[0];
        assert_eq!(record.command, "df -h");
        assert_eq!(record.risk, "safe");
        assert_eq!(record.exit_code, Some(0));
        assert!(record.create_time.is_some());
    }

    #[tokio::test]
    async fn test_keyword_filter_matches_command_explanation_server_name() {
        let db = test_db().await;
        let mapper = OpsAuditLogMapperImpl::new(db);
        mapper.insert(&audit_po("l1", "srv-1", "df -h", "safe", "success")).await.unwrap();
        let mut l2 = audit_po("l2", "srv-2", "systemctl restart nginx", "high", "success");
        l2.explanation = Some("重启 nginx 服务".to_string());
        mapper.insert(&l2).await.unwrap();

        // 匹配 command
        let page = mapper
            .select_page(&OpsAuditQueryFilter {
                keyword: Some("nginx".to_string()),
                page: 1,
                size: 20,
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.records[0].id, "l2");

        // 匹配 explanation
        let page = mapper
            .select_page(&OpsAuditQueryFilter {
                keyword: Some("磁盘使用率".to_string()),
                page: 1,
                size: 20,
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.records[0].id, "l1");

        // 匹配 server_name
        let page = mapper
            .select_page(&OpsAuditQueryFilter {
                keyword: Some("name-of-srv-1".to_string()),
                page: 1,
                size: 20,
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.records[0].id, "l1");
    }

    #[tokio::test]
    async fn test_risk_status_server_time_filters_and_pagination() {
        let db = test_db().await;
        let mapper = OpsAuditLogMapperImpl::new(db);
        for i in 0..5 {
            let mut po = audit_po(&format!("l{}", i), "srv-1", "df -h", "safe", "success");
            po.create_time = Some(format!("2026-07-29 10:0{}:00", i));
            po.update_time = Some(format!("2026-07-29 10:0{}:00", i));
            mapper.insert(&po).await.unwrap();
        }
        let mut blocked = audit_po("lb", "srv-2", "rm -rf /", "critical", "blocked");
        blocked.create_time = Some("2026-07-29 11:00:00".to_string());
        blocked.update_time = Some("2026-07-29 11:00:00".to_string());
        mapper.insert(&blocked).await.unwrap();

        // risk + status 组合过滤
        let page = mapper
            .select_page(&OpsAuditQueryFilter {
                risk: Some("critical".to_string()),
                status: Some("blocked".to_string()),
                page: 1,
                size: 20,
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.records[0].id, "lb");

        // server_id 过滤
        let page = mapper
            .select_page(&OpsAuditQueryFilter {
                server_id: Some("srv-1".to_string()),
                page: 1,
                size: 20,
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(page.total, 5);

        // 时间范围过滤
        let page = mapper
            .select_page(&OpsAuditQueryFilter {
                start_time: Some("2026-07-29 10:02:00".to_string()),
                end_time: Some("2026-07-29 10:04:00".to_string()),
                page: 1,
                size: 20,
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(page.total, 3);

        // 分页：size=2 共 6 条 → 3 页，倒序
        let page1 = mapper
            .select_page(&OpsAuditQueryFilter { page: 1, size: 2, ..Default::default() })
            .await
            .unwrap();
        assert_eq!(page1.total, 6);
        assert_eq!(page1.records.len(), 2);
        assert_eq!(page1.records[0].id, "lb");

        let page3 = mapper
            .select_page(&OpsAuditQueryFilter { page: 3, size: 2, ..Default::default() })
            .await
            .unwrap();
        assert_eq!(page3.records.len(), 2);
        assert_eq!(page3.records[1].id, "l0");

        let page4 = mapper
            .select_page(&OpsAuditQueryFilter { page: 4, size: 2, ..Default::default() })
            .await
            .unwrap();
        assert!(page4.records.is_empty());
    }
}
