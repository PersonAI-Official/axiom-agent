//! JDBC bridge for OceanBase, DM8 and Oracle. The helper is a local child process:
//! credentials and commands travel over private stdio; it never listens on a port.
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use std::time::Instant;

use super::{
    DatabaseAdapter, DatasourceConfig, DbCapability, DbConnection, DbExecResult, DbRow, DbType,
    DbValue, MetricCapability, PlaceholderStyle, SessionCapability,
};
use base64::{engine::general_purpose::STANDARD as B64, Engine};

pub struct JdbcAdapter {
    db_type: DbType,
    resource_dir: PathBuf,
    capability: DbCapability,
}
impl JdbcAdapter {
    pub fn new(db_type: DbType, resource_dir: PathBuf) -> Self {
        Self {
            db_type,
            resource_dir,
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
impl DatabaseAdapter for JdbcAdapter {
    fn db_type(&self) -> DbType {
        self.db_type
    }
    fn default_port(&self) -> u16 {
        match self.db_type {
            DbType::Oceanbase => 2883,
            DbType::Dameng8 => 5236,
            DbType::Oracle => 1521,
            _ => 0,
        }
    }
    fn placeholder(&self) -> PlaceholderStyle {
        PlaceholderStyle::QuestionMark
    }
    fn capability(&self) -> &DbCapability {
        &self.capability
    }
    fn build_conn(&self, cfg: &DatasourceConfig) -> Result<Arc<dyn DbConnection>, String> {
        Ok(Arc::new(JdbcConnection::start(cfg, &self.resource_dir)?))
    }
    fn metric_collect(&self) -> Option<Arc<dyn MetricCapability>> {
        Some(Arc::new(JdbcMetrics {
            db_type: self.db_type,
        }))
    }
    fn session_ops(&self) -> Option<Arc<dyn SessionCapability>> {
        None
    }
}

struct Process {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
pub struct JdbcConnection {
    process: Mutex<Process>,
}
fn b64(value: &str) -> String {
    B64.encode(value.as_bytes())
}
fn unb64(value: &str) -> Result<String, String> {
    let data = B64
        .decode(value)
        .map_err(|e| format!("JDBC 响应解码失败: {e}"))?;
    String::from_utf8(data).map_err(|e| format!("JDBC 响应 UTF-8 错误: {e}"))
}
fn value_field(value: &DbValue) -> String {
    match value {
        DbValue::Null => "N".into(),
        DbValue::Bool(v) => format!("B{}", if *v { "1" } else { "0" }),
        DbValue::Int(v) => format!("I{v}"),
        DbValue::Float(v) => format!("F{v}"),
        DbValue::Text(v) => format!("T{}", b64(v)),
        DbValue::Bytes(v) => format!("X{}", B64.encode(v)),
    }
}
impl JdbcConnection {
    fn start(cfg: &DatasourceConfig, resource_dir: &PathBuf) -> Result<Self, String> {
        let runtime = resource_dir.join("runtime");
        let java =
            runtime
                .join("jre")
                .join("bin")
                .join(if cfg!(windows) { "java.exe" } else { "java" });
        let bridge = runtime.join("jdbc").join("jdbc-bridge.jar");
        let driver = runtime.join("jdbc").join(match cfg.db_type {
            DbType::Oceanbase => "oceanbase-client-2.4.18.jar",
            DbType::Dameng8 => "DmJdbcDriver8-8.1.5.45.jar",
            DbType::Oracle => "ojdbc11-23.26.3.0.0.jar",
            _ => return Err("JDBC 类型无效".into()),
        });
        for file in [&java, &bridge, &driver] {
            if !file.is_file() {
                return Err(format!(
                    "JDBC 运行资源缺失: {}。请使用完整安装包或运行 JDBC 资源准备脚本",
                    file.display()
                ));
            }
        }
        let classpath = std::env::join_paths([bridge.as_os_str(), driver.as_os_str()])
            .map_err(|e| e.to_string())?;
        // Rust std::env::join_paths uses PATH syntax, not Java classpath on all hosts;
        // both use ';' on Windows and ':' on Unix.
        let mut child = Command::new(java)
            .arg("-cp")
            .arg(classpath)
            .arg("JdbcBridge")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("JDBC 辅助进程启动失败: {e}"))?;
        let stdin = child.stdin.take().ok_or("JDBC stdin 不可用")?;
        let stdout = BufReader::new(child.stdout.take().ok_or("JDBC stdout 不可用")?);
        let conn = Self {
            process: Mutex::new(Process {
                child,
                stdin,
                stdout,
            }),
        };
        let identifier = serde_json::from_str::<serde_json::Value>(&cfg.driver_params)
            .ok()
            .and_then(|v| {
                v.get("oracleIdentifier")
                    .and_then(|s| s.as_str())
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| "service".to_string());
        let request = format!(
            "CONNECT\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            cfg.db_type.as_str(),
            b64(&cfg.host),
            cfg.port,
            b64(&cfg.database),
            b64(&cfg.username),
            b64(&cfg.credential),
            b64(&cfg.driver_params),
            b64(&cfg.ssl_mode),
            b64(&identifier)
        );
        conn.request(&request)?;
        Ok(conn)
    }
    fn request(&self, line: &str) -> Result<Vec<String>, String> {
        let mut process = self.process.lock().map_err(|_| "JDBC 进程锁损坏")?;
        let pid = process.child.id();
        let (done, receiver) = mpsc::channel::<()>();
        std::thread::spawn(move || {
            if matches!(
                receiver.recv_timeout(Duration::from_secs(35)),
                Err(RecvTimeoutError::Timeout)
            ) {
                #[cfg(windows)]
                let _ = Command::new("taskkill")
                    .args(["/F", "/PID", &pid.to_string()])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
                #[cfg(not(windows))]
                let _ = Command::new("kill")
                    .args(["-9", &pid.to_string()])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
        });
        writeln!(process.stdin, "{line}")
            .and_then(|_| process.stdin.flush())
            .map_err(|e| format!("JDBC 请求发送失败: {e}"))?;
        let mut response = String::new();
        if process
            .stdout
            .read_line(&mut response)
            .map_err(|e| e.to_string())?
            == 0
        {
            return Err("JDBC 辅助进程已退出".into());
        }
        let parts: Vec<String> = response
            .trim_end_matches(['\r', '\n'])
            .split('\t')
            .map(String::from)
            .collect();
        if parts.first().map(String::as_str) == Some("ERR") {
            return Err(parts
                .get(1)
                .map(|s| unb64(s))
                .transpose()?
                .unwrap_or_else(|| "JDBC 操作失败".into()));
        }
        if parts.first().map(String::as_str) != Some("OK") {
            return Err("JDBC 响应格式错误".into());
        }
        if parts.get(1).map(String::as_str) != Some("QUERY") {
            let _ = done.send(());
            return Ok(parts);
        }
        let row_count: usize = parts
            .get(3)
            .ok_or("JDBC 查询缺少行数")?
            .parse()
            .map_err(|_| "JDBC 行数格式错误")?;
        let mut all = parts;
        for _ in 0..row_count {
            let mut row = String::new();
            if process
                .stdout
                .read_line(&mut row)
                .map_err(|e| e.to_string())?
                == 0
            {
                return Err("JDBC 结果集意外结束".into());
            }
            all.push(row.trim_end_matches(['\r', '\n']).to_string());
        }
        let _ = done.send(());
        Ok(all)
    }
    fn query(&self, sql: &str, params: &[DbValue], max_rows: usize) -> Result<Vec<DbRow>, String> {
        let mut fields = vec!["QUERY".to_string(), b64(sql), max_rows.to_string()];
        fields.extend(params.iter().map(value_field));
        let response = self.request(&fields.join("\t"))?;
        let column_names = response
            .get(2)
            .ok_or("JDBC 查询缺少列名")?
            .split(',')
            .filter(|s| !s.is_empty())
            .map(unb64)
            .collect::<Result<Vec<_>, _>>()?;
        response
            .iter()
            .skip(4)
            .map(|line| {
                let values = line
                    .split('\t')
                    .map(|field| match field.split_at(1) {
                        ("N", _) => Ok(DbValue::Null),
                        ("B", v) => Ok(DbValue::Bool(v == "1")),
                        ("I", v) => v
                            .parse()
                            .map(DbValue::Int)
                            .map_err(|_| "JDBC 整数格式错误".into()),
                        ("F", v) => v
                            .parse()
                            .map(DbValue::Float)
                            .map_err(|_| "JDBC 浮点数格式错误".into()),
                        ("T", v) => unb64(v).map(DbValue::Text),
                        ("X", v) => B64.decode(v).map(DbValue::Bytes).map_err(|e| e.to_string()),
                        _ => Err("JDBC 单元格格式错误".into()),
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                Ok(DbRow {
                    columns: column_names.clone(),
                    values,
                })
            })
            .collect()
    }
}
impl DbConnection for JdbcConnection {
    fn test_ping(&self) -> Result<u128, String> {
        let started = Instant::now();
        self.request("PING")?;
        Ok(started.elapsed().as_millis())
    }
    fn exec(&self, sql: &str, params: &[DbValue]) -> Result<DbExecResult, String> {
        super::record_sql(sql);
        let mut fields = vec!["EXEC".to_string(), b64(sql)];
        fields.extend(params.iter().map(value_field));
        let result = self.request(&fields.join("\t"))?;
        Ok(DbExecResult {
            affected_rows: result.get(2).and_then(|v| v.parse().ok()).unwrap_or(0),
            last_insert_id: None,
        })
    }
    fn query_rows(
        &self,
        sql: &str,
        params: &[DbValue],
        max_rows: usize,
    ) -> Result<Vec<DbRow>, String> {
        super::record_sql(sql);
        self.query(sql, params, max_rows)
    }
    fn close(&self) -> Result<(), String> {
        self.request("CLOSE").map(|_| ())
    }
}

struct JdbcMetrics {
    db_type: DbType,
}
impl MetricCapability for JdbcMetrics {
    fn collect(&self, conn: &Arc<dyn DbConnection>) -> Result<Vec<(String, String)>, String> {
        let mut pairs = Vec::new();
        if self.db_type == DbType::Oceanbase {
            if let Ok(rows) = conn.query_rows("SHOW GLOBAL STATUS", &[], 1000) {
                for row in rows {
                    if row.values.len() < 2 {
                        continue;
                    }
                    let key = row.values[0].to_display_string().to_ascii_lowercase();
                    let output = match key.as_str() {
                        "threads_connected" => Some("active_conns"),
                        "threads_running" => Some("threads_running"),
                        "questions" => Some("questions_total"),
                        "slow_queries" => Some("slow_queries_total"),
                        _ => None,
                    };
                    if let Some(name) = output {
                        pairs.push((name.into(), row.values[1].to_display_string()));
                    }
                }
            }
            if let Ok(rows) =
                conn.query_rows("SHOW GLOBAL VARIABLES LIKE 'max_connections'", &[], 1)
            {
                if let Some(row) = rows.first() {
                    if row.values.len() > 1 {
                        pairs.push(("max_conns".into(), row.values[1].to_display_string()));
                    }
                }
            }
        }
        let session_sql = match self.db_type {
            DbType::Oracle => Some((
                "SELECT COUNT(*) FROM V$SESSION WHERE STATUS = 'ACTIVE'",
                "threads_running",
            )),
            DbType::Dameng8 => Some(("SELECT COUNT(*) FROM V$SESSIONS", "active_conns")),
            DbType::Oceanbase if pairs.is_empty() => {
                Some(("SELECT COUNT(*) FROM GV$OB_PROCESSLIST", "active_conns"))
            }
            _ => None,
        };
        if let Some((sql, metric)) = session_sql {
            if let Ok(rows) = conn.query_rows(sql, &[], 1) {
                if let Some(value) = rows.first().and_then(|r| r.values.first()) {
                    pairs.push((metric.into(), value.to_display_string()));
                    if matches!(self.db_type, DbType::Dameng8 | DbType::Oceanbase) {
                        pairs.push(("threads_running".into(), value.to_display_string()));
                    }
                }
            }
        }
        if self.db_type == DbType::Oracle {
            if let Ok(rows) = conn.query_rows("SELECT COUNT(*) FROM V$SESSION", &[], 1) {
                if let Some(value) = rows.first().and_then(|r| r.values.first()) {
                    pairs.push(("active_conns".into(), value.to_display_string()));
                }
            }
            if let Ok(rows) = conn.query_rows(
                "SELECT VALUE FROM V$SYSSTAT WHERE NAME = 'execute count'",
                &[],
                1,
            ) {
                if let Some(value) = rows.first().and_then(|r| r.values.first()) {
                    pairs.push(("questions_total".into(), value.to_display_string()));
                }
            }
        }
        // Privileged views are optional. A query error must not hide a live connection.
        Ok(pairs)
    }
}
