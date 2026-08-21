//! SQLite 数据源适配器（`rusqlite`，与 crab-storage 同源依赖）
//!
//! 特殊性（§12）：
//! - `host` / `database` 语义为文件路径（`database` 优先，空则取 `host`）；无端口概念；
//! - 同一数据源的访问必须串行化，避免 `database is locked` —— 单连接 + `StdMutex`，
//!   且以 `SQLITE_OPEN_FULL_MUTEX` 打开，连接池每个 datasource_id 只持有一个连接；
//! - rusqlite 为同步驱动，调用须由上层在 `spawn_blocking` 中执行。

use std::sync::Arc;
use std::sync::Mutex as StdMutex;
use std::time::Instant;

use rusqlite::types::Value as SqliteValue;
use rusqlite::{params_from_iter, Connection, OpenFlags};

use super::{
    convert_placeholders, DatabaseAdapter, DatasourceConfig, DbCapability, DbConnection,
    DbExecResult, DbRow, DbType, DbValue, MetricCapability, PlaceholderStyle, SessionCapability,
};

/// SQLite 适配器
pub struct SqliteAdapter {
    capability: DbCapability,
}

impl SqliteAdapter {
    pub fn new() -> Self {
        Self {
            capability: DbCapability {
                metric: true,
                session: false,
                slow_sql: false,
                deadlock: false,
                sql_console: true,
                list_table: true,
            },
        }
    }
}

impl Default for SqliteAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl DatabaseAdapter for SqliteAdapter {
    fn db_type(&self) -> DbType {
        DbType::Sqlite
    }

    fn default_port(&self) -> u16 {
        0
    }

    fn placeholder(&self) -> PlaceholderStyle {
        // rusqlite 原生支持 `?` 占位符
        PlaceholderStyle::QuestionMark
    }

    fn capability(&self) -> &DbCapability {
        &self.capability
    }

    fn build_conn(&self, cfg: &DatasourceConfig) -> Result<Arc<dyn DbConnection>, String> {
        let path = if cfg.database.is_empty() {
            cfg.host.clone()
        } else {
            cfg.database.clone()
        };
        if path.is_empty() {
            return Err("SQLite 数据源未配置文件路径（host/database）".to_string());
        }
        let conn = Connection::open_with_flags(
            &path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_FULL_MUTEX,
        )
        .map_err(|e| format!("SQLite 打开失败 {path}: {e}"))?;
        // 单连接串行化下 busy_timeout 兜底，避免短暂锁竞争直接报错
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(|e| format!("SQLite busy_timeout 设置失败: {e}"))?;
        Ok(Arc::new(SqliteConnection {
            conn: StdMutex::new(conn),
        }))
    }

    fn metric_collect(&self) -> Option<Arc<dyn MetricCapability>> {
        // §5.2 SQLite 注：本地文件库仅采 connected / latency_ms / data_size_mb（文件大小）
        Some(Arc::new(SqliteMetricOps))
    }

    fn session_ops(&self) -> Option<Arc<dyn SessionCapability>> {
        // 嵌入式单连接无会话语义（session=false）；`SqliteMetricOps` 保留了
        // SessionCapability 实现（list 空 / kill 返回不支持），后续如需启用再接线
        None
    }
}

/// SQLite 连接（单连接 + Mutex 串行化）
struct SqliteConnection {
    conn: StdMutex<Connection>,
}

/// DbValue → rusqlite 值
fn to_sqlite_value(v: &DbValue) -> SqliteValue {
    match v {
        DbValue::Null => SqliteValue::Null,
        DbValue::Bool(b) => SqliteValue::Integer(if *b { 1 } else { 0 }),
        DbValue::Int(i) => SqliteValue::Integer(*i),
        DbValue::Float(f) => SqliteValue::Real(*f),
        DbValue::Text(s) => SqliteValue::Text(s.clone()),
        DbValue::Bytes(b) => SqliteValue::Blob(b.clone()),
    }
}

/// rusqlite 值 → DbValue
fn from_sqlite_value(v: SqliteValue) -> DbValue {
    match v {
        SqliteValue::Null => DbValue::Null,
        SqliteValue::Integer(i) => DbValue::Int(i),
        SqliteValue::Real(f) => DbValue::Float(f),
        SqliteValue::Text(s) => DbValue::Text(s),
        SqliteValue::Blob(b) => DbValue::Bytes(b),
    }
}

impl DbConnection for SqliteConnection {
    fn test_ping(&self) -> Result<u128, String> {
        let started = Instant::now();
        let conn = self.conn.lock().unwrap();
        conn.execute_batch("SELECT 1;")
            .map_err(|e| format!("SQLite ping 失败: {e}"))?;
        Ok(started.elapsed().as_millis())
    }

    fn exec(&self, sql: &str, params: &[DbValue]) -> Result<DbExecResult, String> {
        let sql = convert_placeholders(sql, PlaceholderStyle::QuestionMark);
        super::record_sql(&sql);
        let values: Vec<SqliteValue> = params.iter().map(to_sqlite_value).collect();
        let conn = self.conn.lock().unwrap();
        let affected = conn
            .execute(&sql, params_from_iter(values))
            .map_err(|e| format!("SQLite 执行失败: {e}"))?;
        Ok(DbExecResult {
            affected_rows: affected as u64,
            last_insert_id: Some(conn.last_insert_rowid()),
        })
    }

    fn query_rows(
        &self,
        sql: &str,
        params: &[DbValue],
        max_rows: usize,
    ) -> Result<Vec<DbRow>, String> {
        let sql = convert_placeholders(sql, PlaceholderStyle::QuestionMark);
        super::record_sql(&sql);
        let values: Vec<SqliteValue> = params.iter().map(to_sqlite_value).collect();
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(&sql)
            .map_err(|e| format!("SQLite 预编译失败: {e}"))?;
        let columns: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
        let col_count = columns.len();
        let mut raw_rows = stmt
            .query(params_from_iter(values))
            .map_err(|e| format!("SQLite 查询失败: {e}"))?;
        let mut rows = Vec::new();
        while rows.len() < max_rows {
            let Some(raw) = raw_rows
                .next()
                .map_err(|e| format!("SQLite 读取行失败: {e}"))?
            else {
                break;
            };
            let mut values = Vec::with_capacity(col_count);
            for i in 0..col_count {
                let v = raw
                    .get::<usize, SqliteValue>(i)
                    .map_err(|e| format!("SQLite 读取列失败: {e}"))?;
                values.push(from_sqlite_value(v));
            }
            rows.push(DbRow {
                columns: columns.clone(),
                values,
            });
        }
        Ok(rows)
    }

    fn close(&self) -> Result<(), String> {
        // rusqlite Connection 关闭为 Drop 语义，连接池移除 Arc 后自动断开
        Ok(())
    }
}

// ── 指标采集与会话管理（§5.2 SQLite 注）──
//
// SQLite 为本地文件库，无服务进程与统计视图：仅采 latency_ms 与 data_size_mb
// （主库文件大小），`connected` 语义由采集器探测路径落 1，其余列保持默认 0。

/// SQLite 指标采集（会话管理无语义，见 adapter `session_ops` 注释）
pub struct SqliteMetricOps;

impl MetricCapability for SqliteMetricOps {
    fn collect(&self, conn: &Arc<dyn DbConnection>) -> Result<Vec<(String, String)>, String> {
        let started = Instant::now();
        // 轻量查询探活并测延迟
        conn.query_rows("SELECT 1", &[], 1)?;
        let mut pairs: Vec<(String, String)> = vec![(
            "latency_ms".to_string(),
            format!("{:.2}", started.elapsed().as_secs_f64() * 1000.0),
        )];

        // 主库文件大小 → data_size_mb（PRAGMA database_list 列为 seq/name/file）
        if let Ok(rows) = conn.query_rows("PRAGMA database_list", &[], 16) {
            for row in &rows {
                let name = row.get("name").map(|v| v.to_display_string());
                if name.as_deref() != Some("main") {
                    continue;
                }
                let Some(file) = row.get("file").map(|v| v.to_display_string()) else {
                    continue;
                };
                // :memory: 无文件，跳过
                if file.is_empty() || file == ":memory:" {
                    continue;
                }
                match std::fs::metadata(&file) {
                    Ok(meta) => {
                        let mb = meta.len() as f64 / 1048576.0;
                        pairs.push(("data_size_mb".to_string(), format!("{mb:.2}")));
                    }
                    Err(e) => {
                        tracing::debug!(error = %e, file, "[db-adapter] SQLite 文件大小读取失败，跳过");
                    }
                }
            }
        }
        Ok(pairs)
    }
}

impl SessionCapability for SqliteMetricOps {
    fn list_sessions(&self, _conn: &Arc<dyn DbConnection>) -> Result<Vec<DbRow>, String> {
        // 嵌入式单连接，无会话清单
        Ok(Vec::new())
    }

    fn kill_session(&self, _conn: &Arc<dyn DbConnection>, _session_id: &str) -> Result<(), String> {
        Err("SQLite 不支持会话管理（嵌入式单连接）".to_string())
    }
}
