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
        conn.exec_drop(&sql, values)
            .map_err(|e| format!("MySQL 执行失败: {e}"))?;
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
        let result = conn
            .exec_iter(&sql, values)
            .map_err(|e| format!("MySQL 查询失败: {e}"))?;
        // mysql 25 的 columns() 返回 SetColumns（AsRef<[Column]>）
        let columns: Vec<String> = {
            let cols = result.columns();
            cols.as_ref()
                .iter()
                .map(|c| c.name_str().into_owned())
                .collect()
        };
        let mut rows = Vec::new();
        for row in result.take(max_rows) {
            let row = row.map_err(|e| format!("MySQL 读取行失败: {e}"))?;
            let values = row.unwrap().into_iter().map(from_mysql_value).collect();
            rows.push(DbRow {
                columns: columns.clone(),
                values,
            });
        }
        Ok(rows)
    }

    fn close(&self) -> Result<(), String> {
        // mysql::Conn 的关闭为 Drop 语义（close(self) 消耗所有权），
        // 连接池移除本连接 Arc 后由 Drop 自动断开，此处无需额外动作
        Ok(())
    }
}
