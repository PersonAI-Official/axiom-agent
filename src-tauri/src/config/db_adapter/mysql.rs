//! MySQL 适配器（同步驱动 `mysql` crate，MariaDB 适配器复用本模块的连接实现）
//!
//! 线程模型（§4.2.4）：`mysql::Conn` 为同步阻塞驱动，连接对象以 `StdMutex` 持有，
//! 所有调用须由上层（`DatasourceConnectionPool`）在 `spawn_blocking` 中执行。
//! `mysql` crate 默认不开启 multi-statement，天然阻断 `; DROP TABLE` 类拼接（§12）。

use std::sync::Arc;
use std::sync::Mutex as StdMutex;
use std::time::{Duration, Instant};

use mysql::prelude::Queryable;

use super::{
    convert_placeholders, effective_port, DatabaseAdapter, DatasourceConfig, DbCapability,
    DbConnection, DbExecResult, DbRow, DbType, DbValue, MetricCapability, PlaceholderStyle,
    SessionCapability,
};

/// 连接 / 读写超时
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const IO_TIMEOUT: Duration = Duration::from_secs(30);

/// MySQL 适配器
pub struct MysqlAdapter {
    capability: DbCapability,
}

impl MysqlAdapter {
    pub fn new() -> Self {
        Self {
            capability: DbCapability {
                metric: true,
                session: true,
                slow_sql: true,
                deadlock: true,
                sql_console: true,
                list_table: true,
            },
        }
    }
}

impl Default for MysqlAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl DatabaseAdapter for MysqlAdapter {
    fn db_type(&self) -> DbType {
        DbType::Mysql
    }

    fn default_port(&self) -> u16 {
        3306
    }

    fn placeholder(&self) -> PlaceholderStyle {
        PlaceholderStyle::QuestionMark
    }

    fn capability(&self) -> &DbCapability {
        &self.capability
    }

    fn build_conn(&self, cfg: &DatasourceConfig) -> Result<Arc<dyn DbConnection>, String> {
        Ok(Arc::new(MysqlConnection::connect(cfg, 3306)?))
    }

    fn metric_collect(&self) -> Option<Arc<dyn MetricCapability>> {
        // §5.2：SHOW GLOBAL STATUS / VARIABLES + processlist / innodb_trx / tables 汇总
        Some(Arc::new(super::mysql_metrics::MysqlMetricOps))
    }

    fn session_ops(&self) -> Option<Arc<dyn SessionCapability>> {
        // §10.2：information_schema.processlist / KILL [QUERY]
        Some(Arc::new(super::mysql_metrics::MysqlMetricOps))
    }
}

/// MySQL / MariaDB 共用连接（`mysql` 驱动兼容 MariaDB）
pub(crate) struct MysqlConnection {
    conn: StdMutex<mysql::Conn>,
    db_type: DbType,
}

impl MysqlConnection {
    /// 建立连接（阻塞，须在 spawn_blocking 中调用）
    pub(crate) fn connect(cfg: &DatasourceConfig, default_port: u16) -> Result<Self, String> {
        let opts = mysql::OptsBuilder::new()
            .ip_or_hostname(Some(cfg.host.clone()))
            .tcp_port(effective_port(cfg, default_port))
            .user(if cfg.username.is_empty() {
                None
            } else {
                Some(cfg.username.clone())
            })
            .pass(if cfg.credential.is_empty() {
                None
            } else {
                Some(cfg.credential.clone())
            })
            .db_name(if cfg.database.is_empty() {
                None
            } else {
                Some(cfg.database.clone())
            })
            .tcp_connect_timeout(Some(CONNECT_TIMEOUT))
            .read_timeout(Some(IO_TIMEOUT))
            .write_timeout(Some(IO_TIMEOUT));
        let conn = mysql::Conn::new(opts)
            .map_err(|e| format!("MySQL 连接失败 {}:{}: {e}", cfg.host, cfg.port))?;
        Ok(Self {
            conn: StdMutex::new(conn),
            db_type: cfg.db_type,
        })
    }
}

/// DbValue → mysql::Value
fn to_mysql_value(v: &DbValue) -> mysql::Value {
    match v {
        DbValue::Null => mysql::Value::NULL,
        DbValue::Bool(b) => mysql::Value::Int(if *b { 1 } else { 0 }),
        DbValue::Int(i) => mysql::Value::Int(*i),
        DbValue::Float(f) => mysql::Value::Double(*f),
        DbValue::Text(s) => mysql::Value::Bytes(s.clone().into_bytes()),
        DbValue::Bytes(b) => mysql::Value::Bytes(b.clone()),
    }
}

/// mysql::Value → DbValue（Bytes 优先按 UTF-8 文本还原，失败保留二进制）
fn from_mysql_value(v: mysql::Value) -> DbValue {
    match v {
        mysql::Value::NULL => DbValue::Null,
        mysql::Value::Int(i) => DbValue::Int(i),
        mysql::Value::UInt(u) => DbValue::Int(u as i64),
        mysql::Value::Float(f) => DbValue::Float(f as f64),
        mysql::Value::Double(d) => DbValue::Float(d),
        mysql::Value::Bytes(b) => match String::from_utf8(b) {
            Ok(s) => DbValue::Text(s),
            Err(e) => DbValue::Bytes(e.into_bytes()),
        },
        mysql::Value::Date(y, m, d, hh, mi, ss, us) => DbValue::Text(format!(
            "{y:04}-{m:02}-{d:02} {hh:02}:{mi:02}:{ss:02}.{us:06}"
        )),
        mysql::Value::Time(neg, d, hh, mi, ss, us) => DbValue::Text(format!(
            "{}{d}d {hh:02}:{mi:02}:{ss:02}.{us:06}",
            if neg { "-" } else { "" }
        )),
    }
}

/// Doris versions may only support COM_STMT_PREPARE for point queries. Render
/// positional parameters with the driver's SQL literal encoder, preserving SQL
/// strings, identifiers and comments rather than replacing every question mark.
fn text_query(sql: &str, params: &[DbValue], no_backslash_escape: bool) -> Result<String, String> {
    if params.is_empty() {
        return Ok(sql.into());
    }
    let chars: Vec<char> = sql.chars().collect();
    let mut out = String::with_capacity(sql.len());
    let mut i = 0;
    let mut param = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if matches!(c, '\'' | '"' | '`') {
            let quote = c;
            out.push(c);
            i += 1;
            while i < chars.len() {
                let c = chars[i];
                out.push(c);
                i += 1;
                if c == '\\' && !no_backslash_escape && i < chars.len() {
                    out.push(chars[i]);
                    i += 1;
                } else if c == quote {
                    if chars.get(i) == Some(&quote) {
                        out.push(quote);
                        i += 1;
                    } else {
                        break;
                    }
                }
            }
        } else if c == '#'
            || (c == '-'
                && next == Some('-')
                && chars.get(i + 2).map(|c| c.is_whitespace()).unwrap_or(true))
        {
            while i < chars.len() && !matches!(chars[i], '\n' | '\r') {
                out.push(chars[i]);
                i += 1;
            }
        } else if c == '/' && next == Some('*') {
            // Executable comments cannot safely contain bound parameters.
            if chars.get(i + 2) == Some(&'!') {
                return Err("Doris 参数查询不支持可执行注释".into());
            }
            out.push('/');
            out.push('*');
            i += 2;
            while i < chars.len() {
                let end = chars[i] == '*' && chars.get(i + 1) == Some(&'/');
                out.push(chars[i]);
                i += 1;
                if end {
                    out.push('/');
                    i += 1;
                    break;
                }
            }
        } else if c == '?' {
            let value = params.get(param).ok_or("Doris 查询参数不足")?;
            if matches!(value, DbValue::Float(value) if !value.is_finite()) {
                return Err("Doris 查询参数不能为非有限数值".into());
            }
            out.push_str(&to_mysql_value(value).as_sql(no_backslash_escape));
            param += 1;
            i += 1;
        } else {
            out.push(c);
            i += 1;
        }
    }
    if param != params.len() {
        return Err("Doris 查询参数数量与占位符不匹配".into());
    }
    Ok(out)
}

fn collect_rows<P: mysql::prelude::Protocol>(
    result: mysql::QueryResult<'_, '_, '_, P>,
    max_rows: usize,
) -> Result<Vec<DbRow>, String> {
    let columns: Vec<String> = result
        .columns()
        .as_ref()
        .iter()
        .map(|c| c.name_str().into_owned())
        .collect();
    result
        .take(max_rows)
        .map(|row| {
            let row = row.map_err(|e| format!("MySQL 读取行失败: {e}"))?;
            Ok(DbRow {
                columns: columns.clone(),
                values: row.unwrap().into_iter().map(from_mysql_value).collect(),
            })
        })
        .collect()
}

impl DbConnection for MysqlConnection {
    fn test_ping(&self) -> Result<u128, String> {
        let started = Instant::now();
        let mut conn = self.conn.lock().unwrap();
        conn.ping().map_err(|e| format!("MySQL ping 失败: {e}"))?;
        Ok(started.elapsed().as_millis())
    }

    fn exec(&self, sql: &str, params: &[DbValue]) -> Result<DbExecResult, String> {
        let sql = convert_placeholders(sql, PlaceholderStyle::QuestionMark);
        super::record_sql(&sql);
        let values: Vec<mysql::Value> = params.iter().map(to_mysql_value).collect();
        let mut conn = self.conn.lock().unwrap();
        if self.db_type == DbType::Doris {
            let sql = text_query(&sql, params, conn.no_backslash_escape())?;
            conn.query_drop(sql)
                .map_err(|e| format!("Doris 执行失败: {e}"))?;
        } else {
            conn.exec_drop(&sql, values)
                .map_err(|e| format!("MySQL 执行失败: {e}"))?;
        }
        let last_id = conn.last_insert_id();
        Ok(DbExecResult {
            affected_rows: conn.affected_rows(),
            // mysql crate 25 返回 u64（无自增时为 0），0 归一化为 None
            last_insert_id: if last_id > 0 {
                Some(last_id as i64)
            } else {
                None
            },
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
        let values: Vec<mysql::Value> = params.iter().map(to_mysql_value).collect();
        let mut conn = self.conn.lock().unwrap();
        if self.db_type == DbType::Doris {
            let sql = text_query(&sql, params, conn.no_backslash_escape())?;
            let result = conn
                .query_iter(sql)
                .map_err(|e| format!("Doris 查询失败: {e}"))?;
            collect_rows(result, max_rows)
        } else {
            let result = conn
                .exec_iter(&sql, values)
                .map_err(|e| format!("MySQL 查询失败: {e}"))?;
            collect_rows(result, max_rows)
        }
    }

    fn close(&self) -> Result<(), String> {
        // mysql::Conn 的关闭为 Drop 语义（close(self) 消耗所有权），
        // 连接池移除本连接 Arc 后由 Drop 自动断开，此处无需额外动作
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn doris_parameters_preserve_quoted_strings_and_comments() {
        let sql = "SELECT '?', \"?\", `?` FROM t WHERE a = ? /* ? */ AND b = ? -- ?\n# ?\n";
        assert_eq!(
            text_query(sql, &[DbValue::Int(7), DbValue::Null], false).unwrap(),
            "SELECT '?', \"?\", `?` FROM t WHERE a = 7 /* ? */ AND b = NULL -- ?\n# ?\n"
        );
        assert_eq!(text_query("SELECT '?'", &[], false).unwrap(), "SELECT '?'");
    }

    #[test]
    fn doris_parameters_escape_strings_and_validate_counts() {
        assert_eq!(
            text_query(
                "SELECT ?",
                &[DbValue::Text("x'; DROP TABLE t; --".into())],
                false
            )
            .unwrap(),
            "SELECT 'x\\'; DROP TABLE t; --'"
        );
        assert_eq!(
            text_query("SELECT ?", &[DbValue::Text("x'\\y".into())], true).unwrap(),
            "SELECT 'x''\\y'"
        );
        assert!(text_query("SELECT ?, ?", &[DbValue::Int(1)], false).is_err());
        assert!(text_query("SELECT '?'", &[DbValue::Int(1)], false).is_err());
        assert!(text_query("SELECT /*! ? */ ?", &[DbValue::Int(1)], false).is_err());
        assert!(text_query("SELECT ?", &[DbValue::Float(f64::NAN)], false).is_err());
    }

    #[test]
    #[ignore = "requires an installed Doris datasource; set AXIOM_DORIS_TEST_DATA_DIR"]
    fn live_doris_queries_and_metadata_use_text_protocol() {
        let data = PathBuf::from(
            std::env::var("AXIOM_DORIS_TEST_DATA_DIR").expect("test data directory required"),
        );
        let db = crab_storage::Connection::open(format!(
            "file:{}?mode=ro&immutable=1",
            data.join("axiom-agent.db")
                .to_string_lossy()
                .replace('\\', "/")
        ))
        .unwrap();
        let mut cfg = db.query_row("SELECT id, host, port, database, username, credential_encrypted, ssl_mode, driver_params FROM ops_datasource WHERE db_type = 'doris' LIMIT 1", [], |row| {
            Ok(DatasourceConfig { id: row.get(0)?, db_type: DbType::Doris,
                host: row.get(1)?, port: row.get(2)?, database: row.get(3)?, username: row.get(4)?,
                credential: String::new(), credential_encrypted: row.get::<_, Option<String>>(5)?.unwrap_or_default(),
                ssl_mode: row.get(6)?, driver_params: row.get(7)? })
        }).unwrap();
        if !cfg.credential_encrypted.is_empty() {
            cfg.credential =
                crate::config::credential_crypto::decrypt(&data, &cfg.credential_encrypted)
                    .unwrap();
        }
        let conn = MysqlConnection::connect(&cfg, 9030).unwrap();
        conn.test_ping().unwrap();
        assert_eq!(conn.query_rows("SELECT 1", &[], 1).unwrap().len(), 1);
        let value = "x'; SELECT 2; --";
        let rows = conn
            .query_rows("SELECT ? AS value", &[DbValue::Text(value.into())], 1)
            .unwrap();
        assert_eq!(rows[0].values[0].to_display_string(), value);
        let (sql, params) = super::super::metadata::list_tables(&cfg, 100);
        conn.query_rows(&sql, &params, 100).unwrap();
        if let Ok(table) = std::env::var("AXIOM_DORIS_TEST_TABLE") {
            let (sql, params) = super::super::metadata::columns(&cfg, &table);
            conn.query_rows(&sql, &params, 100).unwrap();
        }
        if let Ok(sql) = std::env::var("AXIOM_DORIS_TEST_SQL") {
            conn.query_rows(&sql, &[], 2).unwrap();
        }
    }
}
