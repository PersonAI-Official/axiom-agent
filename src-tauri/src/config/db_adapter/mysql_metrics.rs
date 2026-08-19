//! MySQL / MariaDB 共用指标采集与会话管理（§5.2 采集项清单、§10.2 工具来源表）
//!
//! 采集 SQL（尽量合并减少往返，单项查询失败跳过不阻塞整体，§5.1 权限门槛）：
//! - `SHOW GLOBAL STATUS`（必备，失败视为本轮采集失败）→ 连接 / 吞吐 / 锁 / 缓存计数器；
//! - `SHOW GLOBAL VARIABLES` → `max_connections`；
//! - `information_schema.processlist` 一条聚合 SQL → sleep / 阻塞 / 长查询计数；
//! - `information_schema.innodb_trx` → 长事务计数；
//! - `information_schema.tables` 汇总 → 空间指标 + Top 表（`extra_json`）；
//! - `SHOW SLAVE STATUS`（MySQL 8.4+ 回退 `SHOW REPLICA STATUS`）→ 复制状态，
//!   无权限 / 无主从时不输出复制键（保持采集器 -1 默认，防误报）。
//!
//! KV 键约定见 `db_metric_collector.rs` 模块头注释；`rollback_rate` 不输出，
//! 由采集器按 `com_commit_total` / `com_rollback_total` 窗口差值计算（头注释约定）。
//!
//! 长查询 / 长事务阈值：`MetricCapability::collect` 接口不带参数，
//! 应读 `system_config` 的 `opsDbLongQuerySec` / `opsDbLongTxSec`，
//! 当前以常量 [`LONG_QUERY_SECS`] / [`LONG_TX_SECS`]（60s）兜底，接入配置后替换。

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use super::{DbConnection, DbRow, DbValue, MetricCapability, SessionCapability};

/// 长查询判定阈值（秒）；TODO 应读 `opsDbLongQuerySec`（collect 接口无法传参，先常量兜底）
const LONG_QUERY_SECS: u64 = 60;
/// 长事务判定阈值（秒）；TODO 应读 `opsDbLongTxSec`（同上）
const LONG_TX_SECS: u64 = 60;

/// MySQL / MariaDB 指标采集 + 会话管理（MariaDB 协议兼容，直接复用）
pub struct MysqlMetricOps;

/// 单元格转字符串；NULL 视为缺失
fn cell_string(v: &DbValue) -> Option<String> {
    match v {
        DbValue::Null => None,
        other => Some(other.to_display_string().trim().to_string()),
    }
}

/// `SHOW ...` 两列结果（Variable_name / Value）转 map
fn rows_to_kv(rows: &[DbRow]) -> HashMap<String, String> {
    let mut map = HashMap::with_capacity(rows.len());
    for row in rows {
        if row.values.len() >= 2 {
            if let (Some(k), Some(v)) = (cell_string(&row.values[0]), cell_string(&row.values[1])) {
                map.insert(k, v);
            }
        }
    }
    map
}

fn map_i64(map: &HashMap<String, String>, key: &str) -> Option<i64> {
    map.get(key)?.parse::<i64>().ok()
}

fn map_f64(map: &HashMap<String, String>, key: &str) -> Option<f64> {
    map.get(key)?.parse::<f64>().ok()
}

/// 单行结果按列名取 f64（SUM/DECIMAL 经 Bytes 文本化后可解析）
fn row_f64(row: &DbRow, col: &str) -> Option<f64> {
    cell_string(row.get(col)?)?.parse::<f64>().ok()
}

fn push_i64(pairs: &mut Vec<(String, String)>, key: &str, val: i64) {
    pairs.push((key.to_string(), val.to_string()));
}

fn push_f64(pairs: &mut Vec<(String, String)>, key: &str, val: f64) {
    pairs.push((key.to_string(), format!("{val:.2}")));
}

/// 从 status map 取计数器并按键名输出
fn emit_counter(
    pairs: &mut Vec<(String, String)>,
    status: &HashMap<String, String>,
    status_key: &str,
    out_key: &str,
) {
    if let Some(v) = map_i64(status, status_key) {
        push_i64(pairs, out_key, v);
    }
}

/// 可选查询：权限不足 / 引擎不支持时返回 None，不阻塞整体采集
fn try_query_rows(conn: &Arc<dyn DbConnection>, sql: &str, max_rows: usize) -> Option<Vec<DbRow>> {
    match conn.query_rows(sql, &[], max_rows) {
        Ok(rows) => Some(rows),
        Err(e) => {
            tracing::debug!(error = %e, sql, "[db-adapter] 可选采集查询失败，跳过");
            None
        }
    }
}

impl MysqlMetricOps {
    /// `SHOW GLOBAL STATUS` / `VARIABLES` → KV map
    fn query_kv(
        conn: &Arc<dyn DbConnection>,
        sql: &str,
    ) -> Result<HashMap<String, String>, String> {
        let rows = conn.query_rows(sql, &[], 65536)?;
        Ok(rows_to_kv(&rows))
    }

    /// processlist 一条聚合 SQL：sleep / 阻塞（LOCK WAIT）/ 长查询计数
    fn collect_processlist(conn: &Arc<dyn DbConnection>, pairs: &mut Vec<(String, String)>) {
        let sql = format!(
            "SELECT \
               SUM(CASE WHEN COMMAND = 'Sleep' THEN 1 ELSE 0 END) AS sleep_conns, \
               SUM(CASE WHEN UPPER(COALESCE(STATE, '')) LIKE '%LOCK%' THEN 1 ELSE 0 END) AS blocking_sessions, \
               SUM(CASE WHEN COMMAND NOT IN ('Sleep', 'Daemon', 'Binlog Dump', 'Binlog Dump GTID') \
                         AND COALESCE(TIME, 0) > {LONG_QUERY_SECS} THEN 1 ELSE 0 END) AS long_running_queries \
             FROM information_schema.processlist"
        );
        if let Some(rows) = try_query_rows(conn, &sql, 1) {
            if let Some(row) = rows.first() {
                if let Some(v) = row_f64(row, "sleep_conns") {
                    push_i64(pairs, "sleep_conns", v as i64);
                }
                if let Some(v) = row_f64(row, "blocking_sessions") {
                    push_i64(pairs, "blocking_sessions", v as i64);
                }
                if let Some(v) = row_f64(row, "long_running_queries") {
                    push_i64(pairs, "long_running_queries", v as i64);
                }
            }
        }
    }

    /// `information_schema.innodb_trx` 长事务计数（trx_started 超时）
    fn collect_long_txs(conn: &Arc<dyn DbConnection>, pairs: &mut Vec<(String, String)>) {
        let sql = format!(
            "SELECT COUNT(*) AS long_running_txs FROM information_schema.innodb_trx \
             WHERE TIMESTAMPDIFF(SECOND, trx_started, NOW()) > {LONG_TX_SECS}"
        );
        if let Some(rows) = try_query_rows(conn, &sql, 1) {
            if let Some(v) = rows.first().and_then(|r| row_f64(r, "long_running_txs")) {
                push_i64(pairs, "long_running_txs", v as i64);
            }
        }
    }

    /// `information_schema.tables` 空间汇总 + Top 表（extra_json）
    fn collect_space(conn: &Arc<dyn DbConnection>, pairs: &mut Vec<(String, String)>) {
        let sql = "SELECT \
             ROUND(COALESCE(SUM(data_length), 0) / 1048576, 2) AS data_size_mb, \
             ROUND(COALESCE(SUM(index_length), 0) / 1048576, 2) AS index_size_mb, \
             ROUND(COALESCE(SUM(data_free), 0) / 1048576, 2) AS data_free_mb \
           FROM information_schema.tables";
        if let Some(rows) = try_query_rows(conn, sql, 1) {
            if let Some(row) = rows.first() {
                if let Some(v) = row_f64(row, "data_size_mb") {
                    push_f64(pairs, "data_size_mb", v);
                }
                if let Some(v) = row_f64(row, "index_size_mb") {
                    push_f64(pairs, "index_size_mb", v);
                }
                if let Some(v) = row_f64(row, "data_free_mb") {
                    push_f64(pairs, "data_free_mb", v);
                }
            }
        }

        // Top 10 表（数据+索引）进 extra_json 长尾
        let top_sql = "SELECT CONCAT(table_schema, '.', table_name) AS tbl, \
             ROUND((COALESCE(data_length, 0) + COALESCE(index_length, 0)) / 1048576, 2) AS size_mb \
           FROM information_schema.tables \
           ORDER BY data_length + index_length DESC LIMIT 10";
        if let Some(rows) = try_query_rows(conn, top_sql, 10) {
            let top: Vec<serde_json::Value> = rows
                .iter()
                .filter_map(|r| {
                    let table = cell_string(r.get("tbl")?)?;
                    let size_mb = row_f64(r, "size_mb").unwrap_or(0.0);
                    Some(serde_json::json!({ "table": table, "size_mb": size_mb }))
                })
                .collect();
            if !top.is_empty() {
                pairs.push((
                    "extra_json".to_string(),
                    serde_json::json!({ "top_tables": top }).to_string(),
                ));
            }
        }
    }

    /// `SHOW SLAVE STATUS`（MySQL 8.4+ 回退 `SHOW REPLICA STATUS`）→ 复制状态；
    /// 无权限 / 无主从（空结果）时不输出复制键，保持采集器 -1 默认
    fn collect_replication(conn: &Arc<dyn DbConnection>, pairs: &mut Vec<(String, String)>) {
        let rows = conn
            .query_rows("SHOW SLAVE STATUS", &[], 8)
            .or_else(|_| conn.query_rows("SHOW REPLICA STATUS", &[], 8))
            .unwrap_or_default();
        let Some(row) = rows.first() else {
            return;
        };
        // MySQL <8.4 / MariaDB 为 Slave_* 列名，MySQL 8.4+ 为 Replica_* 列名
        let get = |names: &[&str]| -> Option<String> {
            names.iter().find_map(|n| cell_string(row.get(n)?))
        };
        let yes_to_i64 = |v: Option<String>| -> i64 {
            match v.as_deref().map(|s| s.to_ascii_lowercase()) {
                Some(ref s) if s == "yes" => 1,
                // No / Connecting / 缺失 一律按未运行计
                _ => 0,
            }
        };
        push_i64(
            pairs,
            "repl_io_running",
            yes_to_i64(get(&["Slave_IO_Running", "Replica_IO_Running"])),
        );
        push_i64(
            pairs,
            "repl_sql_running",
            yes_to_i64(get(&["Slave_SQL_Running", "Replica_SQL_Running"])),
        );
        // Seconds_Behind_Master 为 NULL（SQL 线程停止）时不输出，保持 -1 由复制中断告警覆盖
        if let Some(v) = get(&["Seconds_Behind_Master", "Seconds_Behind_Source"])
            .and_then(|s| s.parse::<i64>().ok())
        {
            push_i64(pairs, "repl_lag_sec", v);
        }
        if let Some(v) = get(&["Relay_Log_Space"]).and_then(|s| s.parse::<i64>().ok()) {
            push_i64(pairs, "relay_log_pending", v);
        }
    }
}

impl MetricCapability for MysqlMetricOps {
    fn collect(&self, conn: &Arc<dyn DbConnection>) -> Result<Vec<(String, String)>, String> {
        let started = Instant::now();
        let mut pairs: Vec<(String, String)> = Vec::new();

        // 必备：SHOW GLOBAL STATUS（失败视为本轮采集失败，交采集器失败计数）
        let status = Self::query_kv(conn, "SHOW GLOBAL STATUS")?;
        // 可选：GLOBAL VARIABLES（max_connections）
        let variables = Self::query_kv(conn, "SHOW GLOBAL VARIABLES").unwrap_or_default();

        // ① 连接与会话
        emit_counter(&mut pairs, &status, "Threads_connected", "active_conns");
        emit_counter(
            &mut pairs,
            &status,
            "Threads_connected",
            "threads_connected",
        );
        emit_counter(&mut pairs, &status, "Threads_running", "threads_running");
        emit_counter(
            &mut pairs,
            &status,
            "Max_used_connections",
            "max_used_conns",
        );
        if let Some(v) = map_i64(&variables, "max_connections") {
            push_i64(&mut pairs, "max_conns", v);
        }

        // ② 吞吐与性能（累计计数器，差值换算由采集器完成）
        emit_counter(&mut pairs, &status, "Questions", "questions_total");
        emit_counter(&mut pairs, &status, "Com_select", "com_select_total");
        emit_counter(&mut pairs, &status, "Com_insert", "com_insert_total");
        emit_counter(&mut pairs, &status, "Com_update", "com_update_total");
        emit_counter(&mut pairs, &status, "Com_delete", "com_delete_total");
        emit_counter(&mut pairs, &status, "Com_commit", "com_commit_total");
        emit_counter(&mut pairs, &status, "Com_rollback", "com_rollback_total");
        emit_counter(
            &mut pairs,
            &status,
            "Threads_created",
            "threads_created_total",
        );
        emit_counter(
            &mut pairs,
            &status,
            "Aborted_connects",
            "aborted_conns_total",
        );
        emit_counter(&mut pairs, &status, "Slow_queries", "slow_queries_total");
        emit_counter(&mut pairs, &status, "Select_scan", "select_scan_total");
        emit_counter(
            &mut pairs,
            &status,
            "Select_full_join",
            "full_join_scan_total",
        );
        emit_counter(
            &mut pairs,
            &status,
            "Created_tmp_disk_tables",
            "tmp_disk_tables_total",
        );
        emit_counter(
            &mut pairs,
            &status,
            "Sort_merge_passes",
            "sort_merge_passes_total",
        );
        emit_counter(&mut pairs, &status, "Open_tables", "open_tables");

        // ③ 锁与并发
        emit_counter(
            &mut pairs,
            &status,
            "Innodb_row_lock_waits",
            "row_lock_waits_total",
        );
        // Innodb_row_lock_time_avg 单位为 ms，统一列语义为 µs
        if let Some(v) = map_f64(&status, "Innodb_row_lock_time_avg") {
            push_f64(&mut pairs, "row_lock_wait_us", v * 1000.0);
        }
        emit_counter(
            &mut pairs,
            &status,
            "Table_locks_waited",
            "table_lock_waits_total",
        );
        emit_counter(&mut pairs, &status, "Innodb_deadlocks", "deadlocks_total");

        // ⑦ 连接错误：Connection_errors_* 合计
        let conn_errors: i64 = status
            .iter()
            .filter(|(k, _)| k.starts_with("Connection_errors_"))
            .filter_map(|(_, v)| v.parse::<i64>().ok())
            .sum();
        push_i64(&mut pairs, "connection_errors_total", conn_errors);

        // ④ InnoDB buffer pool 命中率 / 使用率 / 脏页比例
        if let (Some(reads), Some(requests)) = (
            map_f64(&status, "Innodb_buffer_pool_reads"),
            map_f64(&status, "Innodb_buffer_pool_read_requests"),
        ) {
            let ratio = if requests > 0.0 {
                (1.0 - reads / requests) * 100.0
            } else {
                100.0
            };
            push_f64(&mut pairs, "buffer_pool_hit_ratio", ratio.clamp(0.0, 100.0));
        }
        if let (Some(data), Some(total)) = (
            map_f64(&status, "Innodb_buffer_pool_pages_data"),
            map_f64(&status, "Innodb_buffer_pool_pages_total"),
        ) {
            if total > 0.0 {
                push_f64(&mut pairs, "buffer_pool_used_pct", data / total * 100.0);
            }
        }
        if let (Some(dirty), Some(total)) = (
            map_f64(&status, "Innodb_buffer_pool_pages_dirty"),
            map_f64(&status, "Innodb_buffer_pool_pages_total"),
        ) {
            if total > 0.0 {
                push_f64(&mut pairs, "dirty_page_pct", dirty / total * 100.0);
            }
        }

        // 可选查询：单项失败跳过不阻塞整体
        Self::collect_processlist(conn, &mut pairs);
        Self::collect_long_txs(conn, &mut pairs);
        Self::collect_space(conn, &mut pairs);
        Self::collect_replication(conn, &mut pairs);

        push_f64(
            &mut pairs,
            "latency_ms",
            started.elapsed().as_secs_f64() * 1000.0,
        );
        Ok(pairs)
    }
}

impl SessionCapability for MysqlMetricOps {
    fn list_sessions(&self, conn: &Arc<dyn DbConnection>) -> Result<Vec<DbRow>, String> {
        conn.query_rows(
            "SELECT ID, USER, HOST, DB, COMMAND, TIME, STATE, INFO \
             FROM information_schema.processlist ORDER BY TIME DESC",
            &[],
            1000,
        )
    }

    /// `session_id` 为 processlist ID；带 `query:` 前缀时只中断当前语句（KILL QUERY）
    fn kill_session(&self, conn: &Arc<dyn DbConnection>, session_id: &str) -> Result<(), String> {
        let raw = session_id.trim();
        let (query_only, id) = match raw.strip_prefix("query:") {
            Some(rest) => (true, rest.trim()),
            None => (false, raw),
        };
        // KILL 不支持参数化，先严格校验为纯数字防注入
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
            return Err(format!("非法会话 ID: {session_id}"));
        }
        let sql = if query_only {
            format!("KILL QUERY {id}")
        } else {
            format!("KILL {id}")
        };
        conn.exec(&sql, &[])?;
        Ok(())
    }
}
