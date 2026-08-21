//! PostgreSQL 适配器（同步驱动 `postgres` crate）
//!
//! 线程模型（§4.2.4）：`postgres::Client` 为同步阻塞驱动，以 `StdMutex` 持有，
//! 所有调用须由上层在 `spawn_blocking` 中执行。
//! 占位符：`$1` 风格，上层统一书写 `?`，执行前经 `convert_placeholders` 转换（§12）。
//!
//! 说明：`ssl_mode` 当前统一按 `NoTls` 处理（postgres crate 的 TLS 需额外
//! native-tls/rustls 桥接 crate），TODO 按 `cfg.ssl_mode` 接入。

use std::sync::Arc;
use std::sync::Mutex as StdMutex;
use std::time::Instant;

use postgres::types::Type;
use postgres::{NoTls, Row};

use super::{
    convert_placeholders, effective_port, DatabaseAdapter, DatasourceConfig, DbCapability,
    DbConnection, DbExecResult, DbRow, DbType, DbValue, MetricCapability, PlaceholderStyle,
    SessionCapability,
};

/// PostgreSQL 适配器
pub struct PostgresAdapter {
    capability: DbCapability,
}

impl PostgresAdapter {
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

impl Default for PostgresAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl DatabaseAdapter for PostgresAdapter {
    fn db_type(&self) -> DbType {
        DbType::Postgresql
    }

    fn default_port(&self) -> u16 {
        5432
    }

    fn placeholder(&self) -> PlaceholderStyle {
        PlaceholderStyle::DollarN
    }

    fn capability(&self) -> &DbCapability {
        &self.capability
    }

    fn build_conn(&self, cfg: &DatasourceConfig) -> Result<Arc<dyn DbConnection>, String> {
        let conn_str = format!(
            "host={} port={} user={} password={} dbname={} connect_timeout=10",
            cfg.host,
            effective_port(cfg, 5432),
            cfg.username,
            cfg.credential,
            cfg.database
        );
        let client = postgres::Client::connect(&conn_str, NoTls)
            .map_err(|e| format!("PostgreSQL 连接失败 {}:{}: {e}", cfg.host, cfg.port))?;
        Ok(Arc::new(PostgresConnection {
            client: StdMutex::new(client),
        }))
    }

    fn metric_collect(&self) -> Option<Arc<dyn MetricCapability>> {
        // §5.2：pg_stat_activity / pg_stat_database / pg_stat_user_tables 等
        Some(Arc::new(PgMetricOps))
    }

    fn session_ops(&self) -> Option<Arc<dyn SessionCapability>> {
        // §10.2：pg_stat_activity / pg_terminate_backend / pg_cancel_backend
        Some(Arc::new(PgMetricOps))
    }
}

/// PostgreSQL 连接
struct PostgresConnection {
    client: StdMutex<postgres::Client>,
}

/// rust-postgres 的 `Error` Display 对服务端错误只输出固定的 "db error"，
/// 这里补上 SQLSTATE 码与错误消息，否则日志无法定位真实原因
fn format_pg_error(e: &postgres::Error) -> String {
    match e.as_db_error() {
        Some(db) => format!("db error [{}]: {}", db.code().code(), db.message()),
        None => e.to_string(),
    }
}

/// 参数持有器（`postgres::Client::query` 需要 `&(dyn ToSql + Sync)` 切片，
/// 先把 DbValue 落到具体类型再取引用）
enum PgParam {
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
    Bytes(Vec<u8>),
    /// NULL 以 `Option<String>` 承载（依赖 PG 侧类型推断）
    Null(Option<String>),
}

fn to_pg_params(params: &[DbValue]) -> Vec<PgParam> {
    params
        .iter()
        .map(|v| match v {
            DbValue::Null => PgParam::Null(None),
            DbValue::Bool(b) => PgParam::Bool(*b),
            DbValue::Int(i) => PgParam::Int(*i),
            DbValue::Float(f) => PgParam::Float(*f),
            DbValue::Text(s) => PgParam::Text(s.clone()),
            DbValue::Bytes(b) => PgParam::Bytes(b.clone()),
        })
        .collect()
}

fn pg_param_refs(holders: &[PgParam]) -> Vec<&(dyn postgres::types::ToSql + Sync)> {
    holders
        .iter()
        .map(|h| -> &(dyn postgres::types::ToSql + Sync) {
            match h {
                PgParam::Bool(v) => v,
                PgParam::Int(v) => v,
                PgParam::Float(v) => v,
                PgParam::Text(v) => v,
                PgParam::Bytes(v) => v,
                PgParam::Null(v) => v,
            }
        })
        .collect()
}

/// 按列类型把单元格还原为 DbValue；未覆盖类型回退为文本化的「不支持」标记
fn cell_to_db_value(row: &Row, idx: usize, ty: &Type) -> DbValue {
    match ty.name() {
        "bool" => row
            .try_get::<usize, Option<bool>>(idx)
            .map(|v| v.map(DbValue::Bool).unwrap_or(DbValue::Null))
            .unwrap_or(DbValue::Null),
        "int2" => row
            .try_get::<usize, Option<i16>>(idx)
            .map(|v| v.map(|x| DbValue::Int(x as i64)).unwrap_or(DbValue::Null))
            .unwrap_or(DbValue::Null),
        "int4" => row
            .try_get::<usize, Option<i32>>(idx)
            .map(|v| v.map(|x| DbValue::Int(x as i64)).unwrap_or(DbValue::Null))
            .unwrap_or(DbValue::Null),
        "int8" | "oid" | "xid" => row
            .try_get::<usize, Option<i64>>(idx)
            .map(|v| v.map(DbValue::Int).unwrap_or(DbValue::Null))
            .unwrap_or(DbValue::Null),
        "float4" => row
            .try_get::<usize, Option<f32>>(idx)
            .map(|v| v.map(|x| DbValue::Float(x as f64)).unwrap_or(DbValue::Null))
            .unwrap_or(DbValue::Null),
        "float8" => row
            .try_get::<usize, Option<f64>>(idx)
            .map(|v| v.map(DbValue::Float).unwrap_or(DbValue::Null))
            .unwrap_or(DbValue::Null),
        "bytea" => row
            .try_get::<usize, Option<Vec<u8>>>(idx)
            .map(|v| v.map(DbValue::Bytes).unwrap_or(DbValue::Null))
            .unwrap_or(DbValue::Null),
        "timestamp" => row
            .try_get::<usize, Option<chrono::NaiveDateTime>>(idx)
            .map(|v| {
                v.map(|x| DbValue::Text(x.format("%Y-%m-%d %H:%M:%S%.f").to_string()))
                    .unwrap_or(DbValue::Null)
            })
            .unwrap_or(DbValue::Null),
        "timestamptz" => row
            .try_get::<usize, Option<chrono::DateTime<chrono::Utc>>>(idx)
            .map(|v| {
                v.map(|x| DbValue::Text(x.format("%Y-%m-%d %H:%M:%S%.f %:z").to_string()))
                    .unwrap_or(DbValue::Null)
            })
            .unwrap_or(DbValue::Null),
        "date" => row
            .try_get::<usize, Option<chrono::NaiveDate>>(idx)
            .map(|v| {
                v.map(|x| DbValue::Text(x.format("%Y-%m-%d").to_string()))
                    .unwrap_or(DbValue::Null)
            })
            .unwrap_or(DbValue::Null),
        // 文本族及其它可按字符串解码的类型
        _ => match row.try_get::<usize, Option<String>>(idx) {
            Ok(v) => v.map(DbValue::Text).unwrap_or(DbValue::Null),
            Err(_) => DbValue::Text(format!("<unsupported pg type: {}>", ty.name())),
        },
    }
}

impl DbConnection for PostgresConnection {
    fn test_ping(&self) -> Result<u128, String> {
        let started = Instant::now();
        let mut client = self.client.lock().unwrap();
        client
            .execute("SELECT 1", &[])
            .map_err(|e| format!("PostgreSQL ping 失败: {}", format_pg_error(&e)))?;
        Ok(started.elapsed().as_millis())
    }

    fn exec(&self, sql: &str, params: &[DbValue]) -> Result<DbExecResult, String> {
        let sql = convert_placeholders(sql, PlaceholderStyle::DollarN);
        super::record_sql(&sql);
        let holders = to_pg_params(params);
        let refs = pg_param_refs(&holders);
        let mut client = self.client.lock().unwrap();
        let affected = client
            .execute(&sql, &refs)
            .map_err(|e| format!("PostgreSQL 执行失败: {}", format_pg_error(&e)))?;
        Ok(DbExecResult {
            affected_rows: affected,
            // postgres crate 不直接暴露 LASTVAL；需要时由调用方 `SELECT LASTVAL()` 获取
            last_insert_id: None,
        })
    }

    fn query_rows(
        &self,
        sql: &str,
        params: &[DbValue],
        max_rows: usize,
    ) -> Result<Vec<DbRow>, String> {
        let sql = convert_placeholders(sql, PlaceholderStyle::DollarN);
        super::record_sql(&sql);
        let holders = to_pg_params(params);
        let refs = pg_param_refs(&holders);
        let mut client = self.client.lock().unwrap();
        let pg_rows = client
            .query(&sql, &refs)
            .map_err(|e| format!("PostgreSQL 查询失败: {}", format_pg_error(&e)))?;
        let mut rows = Vec::with_capacity(pg_rows.len().min(max_rows));
        for row in pg_rows.iter().take(max_rows) {
            let columns: Vec<String> = row.columns().iter().map(|c| c.name().to_string()).collect();
            let values = row
                .columns()
                .iter()
                .enumerate()
                .map(|(i, c)| cell_to_db_value(row, i, c.type_()))
                .collect();
            rows.push(DbRow { columns, values });
        }
        Ok(rows)
    }

    fn close(&self) -> Result<(), String> {
        // postgres::Client 关闭为 Drop 语义，连接池移除 Arc 后自动断开
        Ok(())
    }
}

// ── 指标采集与会话管理（§5.2 采集项清单、§10.2 工具来源表）──
//
// 采集 SQL（单项查询失败跳过不阻塞整体，§5.1 权限门槛）：
// - `SHOW max_connections` → max_conns；
// - `pg_stat_activity` 一条聚合 SQL → 连接 / 会话 / 长查询 / 长事务 / 锁阻塞计数；
// - `pg_stat_database` → xact 提交回滚 / 死锁 / blks 命中 / temp_files；
// - `pg_stat_user_tables` → seq_scan / 表计数 / 索引大小；
// - `pg_database_size(current_database())` → data_size_mb；
// - `pg_ls_waldir()`（需 superuser，失败跳过）→ log_size_mb；
// - `pg_stat_statements`（未启用则查询失败跳过，按语句 QPS 记 0，见 §5.2 注）；
// - `pg_stat_replication` / `pg_stat_wal_receiver` → 复制状态（无主从不输出复制键）。
//
// 长查询 / 长事务阈值：`MetricCapability::collect` 接口不带参数，
// 应读 `system_config` 的 `opsDbLongQuerySec` / `opsDbLongTxSec`，
// 当前以常量 60s 兜底，接入配置后替换。

/// 长查询判定阈值（秒）；TODO 应读 `opsDbLongQuerySec`（collect 接口无法传参，先常量兜底）
const LONG_QUERY_SECS: u64 = 60;
/// 长事务判定阈值（秒）；TODO 应读 `opsDbLongTxSec`（同上）
const LONG_TX_SECS: u64 = 60;

/// PostgreSQL 指标采集 + 会话管理
pub struct PgMetricOps;

/// 单元格转字符串；NULL 视为缺失
fn cell_string(v: &DbValue) -> Option<String> {
    match v {
        DbValue::Null => None,
        other => Some(other.to_display_string().trim().to_string()),
    }
}

/// 单行结果按列名取 f64
fn row_f64(row: &DbRow, col: &str) -> Option<f64> {
    cell_string(row.get(col)?)?.parse::<f64>().ok()
}

fn push_i64(pairs: &mut Vec<(String, String)>, key: &str, val: i64) {
    pairs.push((key.to_string(), val.to_string()));
}

fn push_f64(pairs: &mut Vec<(String, String)>, key: &str, val: f64) {
    pairs.push((key.to_string(), format!("{val:.2}")));
}

/// 可选查询：权限不足 / 视图不存在（pg_stat_statements 未启用等）时返回 None
fn try_query_rows(conn: &Arc<dyn DbConnection>, sql: &str, max_rows: usize) -> Option<Vec<DbRow>> {
    match conn.query_rows(sql, &[], max_rows) {
        Ok(rows) => Some(rows),
        Err(e) => {
            tracing::debug!(error = %e, sql, "[db-adapter] 可选采集查询失败，跳过");
            None
        }
    }
}

/// 单行聚合查询：把 (列名, 值) 按映射表输出到 pairs。
/// `as_int` 为 true 时按整数输出（`*_total` 计数器键，采集器以 i64 解析，
/// 输出浮点格式如 "123.00" 会导致解析失败）；false 时保留两位小数。
fn emit_row(
    pairs: &mut Vec<(String, String)>,
    rows: Option<Vec<DbRow>>,
    mapping: &[(&str, &str)],
    as_int: bool,
) {
    if let Some(row) = rows.and_then(|r| r.into_iter().next()) {
        for (col, out_key) in mapping {
            if let Some(v) = row_f64(&row, col) {
                if as_int {
                    push_i64(pairs, out_key, v as i64);
                } else {
                    push_f64(pairs, out_key, v);
                }
            }
        }
    }
}

impl PgMetricOps {
    /// pg_stat_activity 聚合（含长查询 / 长事务 / 锁阻塞）
    fn collect_activity(conn: &Arc<dyn DbConnection>, pairs: &mut Vec<(String, String)>) {
        let sql = format!(
            "SELECT count(*) AS active_conns, \
               count(*) FILTER (WHERE state = 'active') AS threads_running, \
               count(*) FILTER (WHERE state = 'idle') AS sleep_conns, \
               count(*) FILTER (WHERE state = 'active' AND query_start IS NOT NULL \
                   AND query_start < now() - interval '{LONG_QUERY_SECS} seconds') AS long_running_queries, \
               count(*) FILTER (WHERE xact_start IS NOT NULL \
                   AND xact_start < now() - interval '{LONG_TX_SECS} seconds') AS long_running_txs, \
               count(*) FILTER (WHERE wait_event_type = 'Lock') AS blocking_sessions \
             FROM pg_stat_activity"
        );
        let Some(row) = try_query_rows(conn, &sql, 1).and_then(|r| r.into_iter().next()) else {
            return;
        };
        for col in [
            "active_conns",
            "threads_running",
            "sleep_conns",
            "long_running_queries",
            "long_running_txs",
            "blocking_sessions",
        ] {
            if let Some(v) = row_f64(&row, col) {
                push_i64(pairs, col, v as i64);
            }
        }
        // 总会话数 = 连接数
        if let Some(v) = row_f64(&row, "active_conns") {
            push_i64(pairs, "threads_connected", v as i64);
        }
        // PG 无累计慢查询源：长查询瞬时计数走 slow_queries_window（采集器约定）
        if let Some(v) = row_f64(&row, "long_running_queries") {
            push_i64(pairs, "slow_queries_window", v as i64);
        }
    }

    /// pg_stat_database → TPS 计数器 / 死锁 / 缓存命中 / 临时文件落盘
    fn collect_database(conn: &Arc<dyn DbConnection>, pairs: &mut Vec<(String, String)>) {
        let sql = "SELECT COALESCE(sum(xact_commit), 0) AS com_commit_total, \
             COALESCE(sum(xact_rollback), 0) AS com_rollback_total, \
             COALESCE(sum(deadlocks), 0) AS deadlocks_total, \
             COALESCE(sum(blks_hit), 0) AS blks_hit, \
             COALESCE(sum(blks_read), 0) AS blks_read, \
             COALESCE(sum(temp_files), 0) AS tmp_disk_tables_total \
           FROM pg_stat_database";
        let Some(row) = try_query_rows(conn, sql, 1).and_then(|r| r.into_iter().next()) else {
            return;
        };
        for (col, out_key) in [
            ("com_commit_total", "com_commit_total"),
            ("com_rollback_total", "com_rollback_total"),
            ("deadlocks_total", "deadlocks_total"),
            ("tmp_disk_tables_total", "tmp_disk_tables_total"),
        ] {
            if let Some(v) = row_f64(&row, col) {
                push_i64(pairs, out_key, v as i64);
            }
        }
        if let (Some(hit), Some(read)) = (row_f64(&row, "blks_hit"), row_f64(&row, "blks_read")) {
            if hit + read > 0.0 {
                push_f64(pairs, "buffer_pool_hit_ratio", hit / (hit + read) * 100.0);
            }
        }
    }

    /// pg_stat_user_tables → 全表扫描 / 打开表数 / 索引大小
    fn collect_tables(conn: &Arc<dyn DbConnection>, pairs: &mut Vec<(String, String)>) {
        let sql = "SELECT COALESCE(sum(seq_scan), 0) AS select_scan_total, \
             count(*) AS open_tables, \
             ROUND(COALESCE(sum(pg_indexes_size(relid)), 0) / 1048576.0, 2) AS index_size_mb \
           FROM pg_stat_user_tables";
        let Some(row) = try_query_rows(conn, sql, 1).and_then(|r| r.into_iter().next()) else {
            return;
        };
        if let Some(v) = row_f64(&row, "select_scan_total") {
            push_i64(pairs, "select_scan_total", v as i64);
        }
        if let Some(v) = row_f64(&row, "open_tables") {
            push_i64(pairs, "open_tables", v as i64);
        }
        if let Some(v) = row_f64(&row, "index_size_mb") {
            push_f64(pairs, "index_size_mb", v);
        }
    }

    /// pg_stat_statements（未启用则跳过；§5.2 注：未启用时按语句 QPS 记 0）
    fn collect_statements(conn: &Arc<dyn DbConnection>, pairs: &mut Vec<(String, String)>) {
        let sql = "SELECT COALESCE(sum(calls), 0) AS questions_total, \
             COALESCE(sum(calls) FILTER (WHERE query ~* '^\\s*select'), 0) AS com_select_total, \
             COALESCE(sum(calls) FILTER (WHERE query ~* '^\\s*insert'), 0) AS com_insert_total, \
             COALESCE(sum(calls) FILTER (WHERE query ~* '^\\s*update'), 0) AS com_update_total, \
             COALESCE(sum(calls) FILTER (WHERE query ~* '^\\s*delete'), 0) AS com_delete_total \
           FROM pg_stat_statements";
        emit_row(
            pairs,
            try_query_rows(conn, sql, 1),
            &[
                ("questions_total", "questions_total"),
                ("com_select_total", "com_select_total"),
                ("com_insert_total", "com_insert_total"),
                ("com_update_total", "com_update_total"),
                ("com_delete_total", "com_delete_total"),
            ],
            true,
        );
    }

    /// 复制状态：本机为主库看 pg_stat_replication，为备库看 pg_stat_wal_receiver；
    /// 两者皆无（单机）时不输出复制键，保持采集器 -1 默认
    fn collect_replication(conn: &Arc<dyn DbConnection>, pairs: &mut Vec<(String, String)>) {
        // 主库视角（replay_lag 为 PG10+ 列，失败回退不带延迟的查询）
        let primary_sql = "SELECT count(*) AS replicas, \
             count(*) FILTER (WHERE state = 'streaming') AS streaming, \
             COALESCE(max(EXTRACT(EPOCH FROM replay_lag))::bigint, 0) AS max_replay_lag \
           FROM pg_stat_replication";
        let fallback_sql = "SELECT count(*) AS replicas, \
             count(*) FILTER (WHERE state = 'streaming') AS streaming \
           FROM pg_stat_replication";
        let row = try_query_rows(conn, primary_sql, 1)
            .or_else(|| try_query_rows(conn, fallback_sql, 1))
            .and_then(|r| r.into_iter().next());
        if let Some(row) = row {
            let replicas = row_f64(&row, "replicas").unwrap_or(0.0) as i64;
            if replicas > 0 {
                let streaming = row_f64(&row, "streaming").unwrap_or(0.0) as i64;
                push_i64(pairs, "repl_io_running", i64::from(streaming > 0));
                push_i64(pairs, "repl_sql_running", i64::from(streaming > 0));
                if let Some(lag) = row_f64(&row, "max_replay_lag") {
                    push_i64(pairs, "repl_lag_sec", lag as i64);
                }
                return;
            }
        }
        // 备库视角
        let standby_sql = "SELECT status, \
             COALESCE(EXTRACT(EPOCH FROM (now() - pg_last_xact_replay_timestamp()))::bigint, 0) AS lag \
           FROM pg_stat_wal_receiver";
        if let Some(row) = try_query_rows(conn, standby_sql, 1).and_then(|r| r.into_iter().next()) {
            let up = cell_string(row.get("status").unwrap_or(&DbValue::Null))
                .map(|s| s == "streaming")
                .unwrap_or(false);
            push_i64(pairs, "repl_io_running", i64::from(up));
            push_i64(pairs, "repl_sql_running", i64::from(up));
            if let Some(lag) = row_f64(&row, "lag") {
                push_i64(pairs, "repl_lag_sec", lag as i64);
            }
        }
    }
}

impl MetricCapability for PgMetricOps {
    fn collect(&self, conn: &Arc<dyn DbConnection>) -> Result<Vec<(String, String)>, String> {
        let started = Instant::now();
        let mut pairs: Vec<(String, String)> = Vec::new();

        // 必备：pg_stat_activity 聚合（无 pg_read_all_stats 时只能看到自身会话，
        // 仍返回行不报错，视为可采集；彻底失败则交采集器失败计数）
        Self::collect_activity(conn, &mut pairs);
        if pairs.is_empty() {
            return Err("pg_stat_activity 聚合查询失败，无可用指标".to_string());
        }

        // SHOW max_connections
        if let Some(row) =
            try_query_rows(conn, "SHOW max_connections", 1).and_then(|r| r.into_iter().next())
        {
            if let Some(v) = row
                .values
                .first()
                .and_then(cell_string)
                .and_then(|s| s.parse::<i64>().ok())
            {
                push_i64(&mut pairs, "max_conns", v);
            }
        }

        Self::collect_database(conn, &mut pairs);
        Self::collect_tables(conn, &mut pairs);

        // 数据文件大小（当前库）
        emit_row(
            &mut pairs,
            try_query_rows(
                conn,
                "SELECT ROUND(pg_database_size(current_database()) / 1048576.0, 2) AS data_size_mb",
                1,
            ),
            &[("data_size_mb", "data_size_mb")],
            false,
        );
        // WAL 目录大小（pg_ls_waldir 需 superuser，失败跳过）
        emit_row(
            &mut pairs,
            try_query_rows(
                conn,
                "SELECT ROUND(COALESCE(sum(size), 0) / 1048576.0, 2) AS log_size_mb FROM pg_ls_waldir()",
                1,
            ),
            &[("log_size_mb", "log_size_mb")],
            false,
        );

        Self::collect_statements(conn, &mut pairs);
        Self::collect_replication(conn, &mut pairs);

        push_f64(
            &mut pairs,
            "latency_ms",
            started.elapsed().as_secs_f64() * 1000.0,
        );
        Ok(pairs)
    }
}

impl SessionCapability for PgMetricOps {
    fn list_sessions(&self, conn: &Arc<dyn DbConnection>) -> Result<Vec<DbRow>, String> {
        conn.query_rows(
            "SELECT pid, usename, datname, client_addr::text AS client_addr, state, \
               wait_event_type, wait_event, backend_start, xact_start, query_start, \
               left(query, 4096) AS query \
             FROM pg_stat_activity ORDER BY query_start DESC NULLS LAST",
            &[],
            1000,
        )
    }

    /// `session_id` 为 pid；带 `query:` 前缀时只取消当前语句（pg_cancel_backend）
    fn kill_session(&self, conn: &Arc<dyn DbConnection>, session_id: &str) -> Result<(), String> {
        let raw = session_id.trim();
        let (cancel_only, id) = match raw.strip_prefix("query:") {
            Some(rest) => (true, rest.trim()),
            None => (false, raw),
        };
        // pg_terminate_backend 不支持参数化 kill 语义，先严格校验为纯数字防注入
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
            return Err(format!("非法会话 ID: {session_id}"));
        }
        let sql = if cancel_only {
            format!("SELECT pg_cancel_backend({id})")
        } else {
            format!("SELECT pg_terminate_backend({id})")
        };
        conn.query_rows(&sql, &[], 1)?;
        Ok(())
    }
}
