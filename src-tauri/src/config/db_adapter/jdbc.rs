//! JDBC bridge for OceanBase, DM8, KingbaseES and Oracle. The helper is a local child process:
//! credentials and commands travel over private stdio; it never listens on a port.
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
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
            DbType::Kingbase => 54321,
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
    child: Arc<Mutex<Child>>,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    stderr: Arc<Mutex<Vec<u8>>>,
    stderr_reader: Option<std::thread::JoinHandle<()>>,
    secrets: Vec<String>,
}
impl Process {
    fn failure(&mut self, timed_out: bool) -> String {
        let status = self.child.lock().ok().and_then(|mut child| {
            if child.try_wait().ok().flatten().is_none() {
                let _ = child.kill();
            }
            child.wait().ok()
        });
        if let Some(reader) = self.stderr_reader.take() {
            let _ = reader.join();
        }
        let mut detail = self
            .stderr
            .lock()
            .map(|bytes| String::from_utf8_lossy(&bytes).trim().to_string())
            .unwrap_or_default();
        for secret in &self.secrets {
            if !secret.is_empty() {
                detail = detail.replace(secret, "[已隐藏]");
            }
        }
        let summary = if timed_out {
            "JDBC 操作超时（35 秒），辅助进程已关闭"
        } else {
            "JDBC 辅助进程已退出"
        };
        match (status, detail.is_empty()) {
            (_, false) => format!("{summary}: {detail}"),
            (Some(status), true) => format!("{summary}（{status}）"),
            _ => summary.into(),
        }
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(reader) = self.stderr_reader.take() {
            let _ = reader.join();
        }
    }
}
pub struct JdbcConnection {
    process: Mutex<Process>,
}
/// Tauri may return canonical Windows paths. HotSpot cannot locate its module
/// image when java.exe is launched with a verbatim (\\?\) executable path.
fn java_path(path: &std::path::Path) -> PathBuf {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        let mut components = path.components();
        if let Some(Component::Prefix(prefix)) = components.next() {
            let mut normal = match prefix.kind() {
                Prefix::VerbatimDisk(drive) => PathBuf::from(format!("{}:\\", drive as char)),
                Prefix::VerbatimUNC(server, share) => {
                    let mut root = std::ffi::OsString::from("\\\\");
                    root.push(server);
                    root.push("\\");
                    root.push(share);
                    root.push("\\");
                    PathBuf::from(root)
                }
                _ => return path.to_path_buf(),
            };
            for component in components {
                if component != Component::RootDir {
                    normal.push(component.as_os_str());
                }
            }
            return normal;
        }
    }
    path.to_path_buf()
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
        let runtime = java_path(&resource_dir.join("runtime"));
        let java =
            runtime
                .join("jre")
                .join("bin")
                .join(if cfg!(windows) { "java.exe" } else { "java" });
        let bridge = runtime.join("jdbc").join("jdbc-bridge.jar");
        let driver = runtime.join("jdbc").join(match cfg.db_type {
            DbType::Oceanbase => "oceanbase-client-2.4.18.jar",
            DbType::Dameng8 => "DmJdbcDriver8-8.1.5.45.jar",
            DbType::Kingbase => "kingbase8-9.0.1.jar",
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
        let mut command = Command::new(java);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000); // CREATE_NO_WINDOW
        }
        let mut child = command
            .arg("-Dfile.encoding=UTF-8")
            .arg("-cp")
            .arg(classpath)
            .arg("JdbcBridge")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("JDBC 辅助进程启动失败: {e}"))?;
        let stdin = child.stdin.take().ok_or("JDBC stdin 不可用")?;
        let stdout = BufReader::new(child.stdout.take().ok_or("JDBC stdout 不可用")?);
        let mut error_output = child.stderr.take().ok_or("JDBC stderr 不可用")?;
        let stderr = Arc::new(Mutex::new(Vec::new()));
        let stderr_buffer = stderr.clone();
        let stderr_reader = std::thread::spawn(move || {
            let mut chunk = [0u8; 1024];
            while let Ok(count) = error_output.read(&mut chunk) {
                if count == 0 {
                    break;
                }
                if let Ok(mut bytes) = stderr_buffer.lock() {
                    bytes.extend_from_slice(&chunk[..count]);
                    let excess = bytes.len().saturating_sub(8192);
                    bytes.drain(..excess);
                }
            }
        });
        let conn = Self {
            process: Mutex::new(Process {
                child: Arc::new(Mutex::new(child)),
                stdin,
                stdout,
                stderr,
                stderr_reader: Some(stderr_reader),
                secrets: vec![cfg.credential.clone(), b64(&cfg.credential)],
            }),
        };
        // 每种方言在 driver_params 里各有一个「标识」字段：Oracle 区分 service/sid，
        // KingbaseES 指定连接后的默认模式（search_path）；其余类型不需要。
        let (field, fallback) = match cfg.db_type {
            DbType::Oracle => (Some("oracleIdentifier"), "service"),
            DbType::Kingbase => (Some("kingbaseSchema"), ""),
            _ => (None, ""),
        };
        let identifier = field
            .and_then(|name| {
                serde_json::from_str::<serde_json::Value>(&cfg.driver_params)
                    .ok()
                    .and_then(|v| {
                        v.get(name)
                            .and_then(|s| s.as_str())
                            .map(str::to_owned)
                    })
            })
            .unwrap_or_else(|| fallback.to_string());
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
        let child = process.child.clone();
        let timed_out = Arc::new(AtomicBool::new(false));
        let timeout_flag = timed_out.clone();
        let (done, receiver) = mpsc::channel::<()>();
        std::thread::spawn(move || {
            if matches!(
                receiver.recv_timeout(Duration::from_secs(35)),
                Err(RecvTimeoutError::Timeout)
            ) {
                timeout_flag.store(true, Ordering::Release);
                if let Ok(mut child) = child.lock() {
                    let _ = child.kill();
                }
            }
        });
        if writeln!(process.stdin, "{line}")
            .and_then(|_| process.stdin.flush())
            .is_err()
        {
            return Err(process.failure(timed_out.load(Ordering::Acquire)));
        }
        let mut response = String::new();
        if process
            .stdout
            .read_line(&mut response)
            .map_err(|e| e.to_string())?
            == 0
        {
            return Err(process.failure(timed_out.load(Ordering::Acquire)));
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
                return Err(process.failure(timed_out.load(Ordering::Acquire)));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn java_paths_remove_windows_verbatim_prefix() {
        assert_eq!(
            java_path(std::path::Path::new(
                r"\\?\E:\安装目录\axiom agent\resources"
            )),
            PathBuf::from(r"E:\安装目录\axiom agent\resources")
        );
        assert_eq!(
            java_path(std::path::Path::new(r"\\?\UNC\server\share\runtime")),
            PathBuf::from(r"\\server\share\runtime")
        );
        assert_eq!(
            java_path(std::path::Path::new(r"E:\normal\runtime")),
            PathBuf::from(r"E:\normal\runtime")
        );
    }

    #[test]
    #[ignore = "requires prepared bundled JDBC runtime"]
    fn bundled_dameng_returns_connection_error_from_canonical_resource_path() {
        let resources = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("resources")
            .canonicalize()
            .unwrap();
        let cfg = DatasourceConfig {
            id: "jdbc-regression".into(),
            db_type: DbType::Dameng8,
            host: "127.0.0.1".into(),
            port: 1,
            database: "SYSDBA".into(),
            username: "test".into(),
            credential: "test-password".into(),
            credential_encrypted: String::new(),
            ssl_mode: "disabled".into(),
            driver_params: "{}".into(),
        };
        let error = match JdbcConnection::start(&cfg, &resources) {
            Ok(_) => panic!("test port should refuse connections"),
            Err(error) => error,
        };
        assert!(
            error.contains("DMException"),
            "expected driver error, got {error}"
        );
        assert!(!error.contains("test-password"));
    }

    struct MetricMock;

    impl DbConnection for MetricMock {
        fn test_ping(&self) -> Result<u128, String> {
            Ok(0)
        }

        fn exec(&self, _sql: &str, _params: &[DbValue]) -> Result<DbExecResult, String> {
            Err("not used".into())
        }

        fn query_rows(
            &self,
            sql: &str,
            _params: &[DbValue],
            _max_rows: usize,
        ) -> Result<Vec<DbRow>, String> {
            if sql.contains("sys_catalog.sys_stat_activity") {
                return Err("relation \"sys_catalog.sys_stat_activity\" does not exist".into());
            }
            if sql.contains("pg_catalog.pg_stat_activity") {
                let value = if sql.contains("state = 'active'") { 7 } else { 42 };
                return Ok(vec![DbRow {
                    columns: vec!["count".into()],
                    values: vec![DbValue::Int(value)],
                }]);
            }
            if sql.contains("max_connections") {
                return Ok(vec![DbRow {
                    columns: vec!["current_setting".into()],
                    values: vec![DbValue::Text("151".into())],
                }]);
            }
            Err(format!("unexpected SQL: {sql}"))
        }

        fn close(&self) -> Result<(), String> {
            Ok(())
        }
    }

    #[test]
    fn kingbase_metrics_fall_back_to_pg_catalog_and_keep_distinct_keys() {
        let metrics = JdbcMetrics {
            db_type: DbType::Kingbase,
        };
        let conn: Arc<dyn DbConnection> = Arc::new(MetricMock);
        let pairs = metrics
            .collect(&conn)
            .expect("Kingbase metrics should fall back to the pg catalog");
        let keys: Vec<&str> = pairs.iter().map(|(key, _)| key.as_str()).collect();
        assert!(keys.contains(&"active_conns"));
        assert!(keys.contains(&"threads_running"));
        assert!(keys.contains(&"max_conns"));
        assert_eq!(
            keys.iter().filter(|key| **key == "threads_running").count(),
            1,
            "threads_running must not be duplicated"
        );
        assert_eq!(
            pairs
                .iter()
                .find(|(key, _)| key.as_str() == "active_conns")
                .map(|(_, value)| value.as_str()),
            Some("42")
        );
        assert_eq!(
            pairs
                .iter()
                .find(|(key, _)| key.as_str() == "threads_running")
                .map(|(_, value)| value.as_str()),
            Some("7")
        );
    }
}
fn query_scalar_i64(conn: &Arc<dyn DbConnection>, sql: &str) -> Result<i64, String> {
    let rows = conn.query_rows(sql, &[], 1)?;
    rows.first()
        .and_then(|row| row.values.first())
        .and_then(|value| value.to_display_string().trim().parse::<i64>().ok())
        .ok_or_else(|| format!("查询结果为空或不是整数: {sql}"))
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
        if self.db_type == DbType::Kingbase {
            // KingbaseES 的系统视图在 sys_catalog（V8/V9 文档均为 sys_stat_activity），
            // 部分 PG 兼容部署才提供 pg_catalog.pg_stat_activity；逐个探测，避免静默无指标。
            let mut view = None;
            for candidate in ["sys_catalog.sys_stat_activity", "pg_catalog.pg_stat_activity"] {
                let sql = format!("SELECT COUNT(*) FROM {candidate} WHERE datname IS NOT NULL");
                match query_scalar_i64(conn, &sql) {
                    Ok(value) => {
                        pairs.push(("active_conns".into(), value.to_string()));
                        view = Some(candidate);
                        break;
                    }
                    Err(error) => {
                        tracing::warn!(
                            sql = %sql,
                            error = %error,
                            "[db-adapter] Kingbase 会话视图不可用，尝试兼容视图"
                        );
                    }
                }
            }
            if let Some(view) = view {
                let sql = format!(
                    "SELECT COUNT(*) FROM {view} WHERE state = 'active' AND datname IS NOT NULL"
                );
                match query_scalar_i64(conn, &sql) {
                    Ok(value) => pairs.push(("threads_running".into(), value.to_string())),
                    Err(error) => tracing::warn!(
                        sql = %sql,
                        error = %error,
                        "[db-adapter] Kingbase 活动会话采集失败"
                    ),
                }
                for sql in [
                    "SELECT current_setting('max_connections')",
                    "SELECT setting FROM pg_settings WHERE name = 'max_connections'",
                ] {
                    match query_scalar_i64(conn, sql) {
                        Ok(value) => {
                            pairs.push(("max_conns".into(), value.to_string()));
                            break;
                        }
                        Err(error) => tracing::debug!(
                            sql = %sql,
                            error = %error,
                            "[db-adapter] Kingbase max_connections 不可用"
                        ),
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
