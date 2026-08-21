//! Redis 适配器（异步驱动 `redis` crate，tokio + ConnectionManager）
//!
//! 特殊性（§4.2.2 / §12）：
//! - **非 SQL**：`exec` / `query_rows` 退化为命令执行模式——`sql` 参数为命令名
//!   （如 `GET` / `SET` / `INFO`），`params` 为参数数组（逐个 `ARG`，redis 驱动本身
//!   即参数化，禁止调用方拼接命令字符串）；结果集退化为单列 `result`
//!   （`SMEMBERS`/`KEYS` 等数组结果一行一个元素，`HGETALL` 类 Map 为 `key`/`value` 两列）；
//! - `ops_sql_exec_record.sql_type` 对 Redis 记 `redis_command`（由上层命令层标注）；
//! - `FLUSHALL / FLUSHDB / CONFIG SET / SHUTDOWN / REPLICAOF / EVAL` 等敏感命令的
//!   critical 风险分级由 SQL 风险判定器负责，**不在本适配器内拦截**；
//! - 连接复用走 `ConnectionManager`（断线自动重连），内部已做并发安全，无需外加锁；
//! - 线程模型同 mssql：独立 tokio Runtime + `block_on_scoped` 收敛为同步接口。

use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

use redis::aio::ConnectionManager;
use redis::{ConnectionAddr, ConnectionInfo, RedisConnectionInfo, Value};

use super::{
    effective_port, DatabaseAdapter, DatasourceConfig, DbCapability, DbConnection, DbExecResult,
    DbRow, DbType, DbValue, MetricCapability, PlaceholderStyle, SessionCapability,
};

/// 单命令执行超时
const COMMAND_TIMEOUT: Duration = Duration::from_secs(15);

/// Redis 适配器
pub struct RedisAdapter {
    capability: DbCapability,
}

impl RedisAdapter {
    pub fn new() -> Self {
        Self {
            capability: DbCapability {
                metric: true,
                session: true,
                slow_sql: true,
                deadlock: false,
                // 非 SQL：控制台走命令模式（§4.2.2）
                sql_console: false,
                list_table: false,
            },
        }
    }
}

impl Default for RedisAdapter {
    fn default() -> Self {
        Self::new()
    }
}

/// 在新建的普通 OS 线程上跑 `rt.block_on`（理由同 mssql.rs `block_on_scoped`）
fn block_on_scoped<F, T>(rt: &tokio::runtime::Runtime, fut: F) -> Result<T, String>
where
    F: Future<Output = Result<T, String>> + Send,
    T: Send,
{
    std::thread::scope(|s| {
        s.spawn(|| rt.block_on(fut))
            .join()
            .map_err(|_| "Redis 异步任务异常终止".to_string())?
    })
}

/// 把命令参数（DbValue 数组）转为 redis 命令 arg 字符串
fn db_value_to_arg(v: &DbValue) -> String {
    match v {
        DbValue::Text(s) => s.clone(),
        other => other.to_display_string(),
    }
}

impl DatabaseAdapter for RedisAdapter {
    fn db_type(&self) -> DbType {
        DbType::Redis
    }

    fn default_port(&self) -> u16 {
        6379
    }

    fn placeholder(&self) -> PlaceholderStyle {
        PlaceholderStyle::Command
    }

    fn capability(&self) -> &DbCapability {
        &self.capability
    }

    fn build_conn(&self, cfg: &DatasourceConfig) -> Result<Arc<dyn DbConnection>, String> {
        // `database` 字段承载 db 序号（0-15），空按 0
        let db: i64 = if cfg.database.is_empty() {
            0
        } else {
            cfg.database
                .parse()
                .map_err(|e| format!("Redis db 序号非法 {}: {e}", cfg.database))?
        };
        let info = ConnectionInfo {
            addr: ConnectionAddr::Tcp(cfg.host.clone(), effective_port(cfg, 6379)),
            redis: RedisConnectionInfo {
                db,
                username: if cfg.username.is_empty() {
                    None
                } else {
                    Some(cfg.username.clone())
                },
                password: if cfg.credential.is_empty() {
                    None
                } else {
                    Some(cfg.credential.clone())
                },
                ..Default::default()
            },
        };
        let client = redis::Client::open(info).map_err(|e| format!("Redis 配置非法: {e}"))?;
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|e| format!("Redis 运行时创建失败: {e}"))?;
        let addr = format!("{}:{}", cfg.host, effective_port(cfg, 6379));
        let manager = block_on_scoped(&rt, async move {
            tokio::time::timeout(COMMAND_TIMEOUT, client.get_connection_manager())
                .await
                .map_err(|_| format!("Redis 连接超时: {addr}"))?
                .map_err(|e| format!("Redis 连接失败 {addr}: {e}"))
        })?;
        Ok(Arc::new(RedisConnection { rt, manager }))
    }

    fn metric_collect(&self) -> Option<Arc<dyn MetricCapability>> {
        // §5.2 Redis 段：INFO all + CLIENT LIST + SLOWLOG LEN
        Some(Arc::new(RedisMetricOps))
    }

    fn session_ops(&self) -> Option<Arc<dyn SessionCapability>> {
        // §10.2：CLIENT LIST / CLIENT KILL ID
        Some(Arc::new(RedisMetricOps))
    }
}

/// Redis 连接（ConnectionManager 自动重连，克隆即共享底层连接）
struct RedisConnection {
    rt: tokio::runtime::Runtime,
    manager: ConnectionManager,
}

impl RedisConnection {
    /// 执行命令：`sql` = 命令名，`params` = 参数数组
    async fn run_command(&self, cmd_name: &str, args: &[String]) -> Result<Value, String> {
        let cmd_name = cmd_name.trim();
        if cmd_name.is_empty() {
            return Err("Redis 命令名为空".to_string());
        }
        let mut cmd = redis::cmd(cmd_name);
        for arg in args {
            cmd.arg(arg);
        }
        let mut conn = self.manager.clone();
        tokio::time::timeout(COMMAND_TIMEOUT, cmd.query_async::<Value>(&mut conn))
            .await
            .map_err(|_| {
                format!(
                    "Redis 命令超时（{}s）: {cmd_name}",
                    COMMAND_TIMEOUT.as_secs()
                )
            })?
            .map_err(|e| format!("Redis 命令执行失败 {cmd_name}: {e}"))
    }
}

/// redis::Value → DbValue（标量）
fn scalar_to_db_value(v: &Value) -> DbValue {
    match v {
        Value::Nil => DbValue::Null,
        Value::Int(i) => DbValue::Int(*i),
        Value::BulkString(b) => match std::str::from_utf8(b) {
            Ok(s) => DbValue::Text(s.to_string()),
            Err(_) => DbValue::Bytes(b.clone()),
        },
        Value::SimpleString(s) => DbValue::Text(s.clone()),
        Value::Okay => DbValue::Text("OK".to_string()),
        Value::Double(d) => DbValue::Float(*d),
        Value::Boolean(b) => DbValue::Bool(*b),
        other => DbValue::Text(format!("{other:?}")),
    }
}

/// redis::Value → 结果集（单列 `result`；Map 为 `key`/`value` 两列）
fn value_to_rows(v: &Value, max_rows: usize) -> Vec<DbRow> {
    let single = |values: Vec<DbValue>| DbRow {
        columns: vec!["result".to_string()],
        values,
    };
    match v {
        Value::Array(items) | Value::Set(items) => items
            .iter()
            .take(max_rows)
            .map(|item| single(vec![scalar_to_db_value(item)]))
            .collect(),
        Value::Map(pairs) => pairs
            .iter()
            .take(max_rows)
            .map(|(k, val)| DbRow {
                columns: vec!["key".to_string(), "value".to_string()],
                values: vec![scalar_to_db_value(k), scalar_to_db_value(val)],
            })
            .collect(),
        other => vec![single(vec![scalar_to_db_value(other)])],
    }
}

impl DbConnection for RedisConnection {
    fn test_ping(&self) -> Result<u128, String> {
        let started = Instant::now();
        block_on_scoped(&self.rt, async {
            self.run_command("PING", &[]).await.map(|_| ())
        })?;
        Ok(started.elapsed().as_millis())
    }

    /// 命令执行模式：执行命令并丢弃结果（只关心成功与否 / 影响确认由审计记录）。
    /// 需要读结果的场景请走 `query_rows`。
    fn exec(&self, sql: &str, params: &[DbValue]) -> Result<DbExecResult, String> {
        let args: Vec<String> = params.iter().map(db_value_to_arg).collect();
        super::record_sql(&format!("{} {}", sql, args.join(" ")));
        block_on_scoped(&self.rt, async {
            self.run_command(sql, &args).await?;
            Ok(DbExecResult {
                affected_rows: 0,
                last_insert_id: None,
            })
        })
    }

    /// 命令执行模式：`sql` = 命令名（如 `GET` / `INFO` / `SCAN`），`params` = 参数数组
    fn query_rows(
        &self,
        sql: &str,
        params: &[DbValue],
        max_rows: usize,
    ) -> Result<Vec<DbRow>, String> {
        let args: Vec<String> = params.iter().map(db_value_to_arg).collect();
        super::record_sql(&format!("{} {}", sql, args.join(" ")));
        block_on_scoped(&self.rt, async {
            let value = self.run_command(sql, &args).await?;
            Ok(value_to_rows(&value, max_rows))
        })
    }

    fn close(&self) -> Result<(), String> {
        // ConnectionManager 无显式关闭 API，连接池移除 Arc 后（连同 Runtime）自动断开
        Ok(())
    }
}

// ── 指标采集与会话管理（§5.2 Redis 段、§10.2 工具来源表）──
//
// 采集命令（INFO all + CLIENT LIST + SLOWLOG LEN；单项失败跳过不阻塞整体）：
// - `connected_clients` → active_conns，`maxclients`（INFO clients，缺失则不输出）→ max_conns；
// - `total_commands_processed` → questions_total（差值换算由采集器完成）；
// - `total_connections_received` → aborted_conns_total（近似，见 §5.2）、
//   `rejected_connections` → connection_errors_total；
// - `keyspace_hits / (hits + misses)` → buffer_pool_hit_ratio（告警 opsRedisHitRatioWarning）；
// - `evicted_keys` / `expired_keys` → 采集器键约定无对应列，既输出 `evicted_keys_total` /
//   `expired_keys_total`（采集器忽略未知键）也打包进 extra_json；
// - `SLOWLOG LEN` → slow_queries_window（无累计源时的窗口计数）；
// - 复制段：`role=slave` 时 `master_link_status` → repl_io_running / repl_sql_running、
//   `master_link_down_since_seconds` → repl_lag_sec；其余角色不输出复制键（保持 -1 默认）；
// - `used_memory` / `maxmemory` / `connected_slaves` / `blocked_clients` / 各 db 键数等
//   进 extra_json。
// Redis 无 threads_running / tps / deadlocks / 行表锁 / 缓冲池页 / 表空间语义，相应键不输出（记 0）。

/// Redis 指标采集 + 会话管理
pub struct RedisMetricOps;

impl RedisMetricOps {
    /// 执行命令并取首行首列文本（INFO / CLIENT LIST 等 BulkString 结果）
    fn command_text(
        conn: &Arc<dyn DbConnection>,
        cmd: &str,
        args: &[&str],
    ) -> Result<String, String> {
        let params: Vec<DbValue> = args.iter().map(|a| DbValue::Text(a.to_string())).collect();
        let rows = conn.query_rows(cmd, &params, 1)?;
        let Some(row) = rows.first() else {
            return Ok(String::new());
        };
        Ok(row
            .values
            .first()
            .map(|v| v.to_display_string())
            .unwrap_or_default())
    }

    /// 可选命令：失败（权限不足 / 命令不存在）返回 None，不阻塞整体
    fn try_command_text(conn: &Arc<dyn DbConnection>, cmd: &str, args: &[&str]) -> Option<String> {
        match Self::command_text(conn, cmd, args) {
            Ok(text) => Some(text),
            Err(e) => {
                tracing::debug!(error = %e, cmd, "[db-adapter] 可选采集命令失败，跳过");
                None
            }
        }
    }

    /// INFO 文本 → KV map（跳过 `# Section` 与空行）
    fn parse_info(text: &str) -> std::collections::HashMap<String, String> {
        text.lines()
            .filter_map(|line| {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    return None;
                }
                let (k, v) = line.split_once(':')?;
                Some((k.to_string(), v.trim().to_string()))
            })
            .collect()
    }

    fn info_i64(info: &std::collections::HashMap<String, String>, key: &str) -> Option<i64> {
        info.get(key)?.parse::<i64>().ok()
    }

    fn push_i64(pairs: &mut Vec<(String, String)>, key: &str, val: i64) {
        pairs.push((key.to_string(), val.to_string()));
    }

    fn push_f64(pairs: &mut Vec<(String, String)>, key: &str, val: f64) {
        pairs.push((key.to_string(), format!("{val:.2}")));
    }

    /// CLIENT LIST 各行解析为 `k=v` map（行格式：`id=3 addr=... ...`）
    fn parse_client_list(text: &str) -> Vec<std::collections::HashMap<String, String>> {
        text.lines()
            .filter(|l| !l.trim().is_empty())
            .map(|line| {
                line.split_whitespace()
                    .filter_map(|kv| kv.split_once('='))
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect()
            })
            .collect()
    }
}

impl MetricCapability for RedisMetricOps {
    fn collect(&self, conn: &Arc<dyn DbConnection>) -> Result<Vec<(String, String)>, String> {
        let started = Instant::now();
        let mut pairs: Vec<(String, String)> = Vec::new();

        // 必备：INFO all（失败视为本轮采集失败）
        let info_text = Self::command_text(conn, "INFO", &["all"])?;
        let info = Self::parse_info(&info_text);

        // ① 连接
        if let Some(v) = Self::info_i64(&info, "connected_clients") {
            Self::push_i64(&mut pairs, "active_conns", v);
        }
        // maxclients 由 INFO clients 提供（旧版本缺失时不输出；driver_params 兜底
        // 需在采集器侧读取 cfg，collect 接口不带 DatasourceConfig，暂不实现）
        if let Some(v) = Self::info_i64(&info, "maxclients") {
            Self::push_i64(&mut pairs, "max_conns", v);
        }

        // ② 吞吐（累计计数器）
        if let Some(v) = Self::info_i64(&info, "total_commands_processed") {
            Self::push_i64(&mut pairs, "questions_total", v);
        }
        // total_connections_received 近似 aborted_conns（§5.2）
        if let Some(v) = Self::info_i64(&info, "total_connections_received") {
            Self::push_i64(&mut pairs, "aborted_conns_total", v);
        }
        // ⑦ 连接错误
        if let Some(v) = Self::info_i64(&info, "rejected_connections") {
            Self::push_i64(&mut pairs, "connection_errors_total", v);
        }

        // ④ keyspace 命中率 → buffer_pool_hit_ratio（告警 opsRedisHitRatioWarning）
        if let (Some(hits), Some(misses)) = (
            Self::info_i64(&info, "keyspace_hits"),
            Self::info_i64(&info, "keyspace_misses"),
        ) {
            if hits + misses > 0 {
                Self::push_f64(
                    &mut pairs,
                    "buffer_pool_hit_ratio",
                    hits as f64 / (hits + misses) as f64 * 100.0,
                );
            }
        }

        // evicted / expired：采集器键约定无对应列，未知键被忽略，同时打包进 extra_json
        let evicted = Self::info_i64(&info, "evicted_keys").unwrap_or(0);
        let expired = Self::info_i64(&info, "expired_keys").unwrap_or(0);
        Self::push_i64(&mut pairs, "evicted_keys_total", evicted);
        Self::push_i64(&mut pairs, "expired_keys_total", expired);

        // 慢查询：无累计源，SLOWLOG LEN 走窗口计数
        if let Some(text) = Self::try_command_text(conn, "SLOWLOG", &["LEN"]) {
            if let Some(v) = text.trim().parse::<i64>().ok() {
                Self::push_i64(&mut pairs, "slow_queries_window", v);
            }
        }

        // ⑤ 复制：仅 slave（replica）角色输出复制键
        if info.get("role").map(|r| r == "slave" || r == "replica") == Some(true) {
            let up = info.get("master_link_status").map(|s| s == "up") == Some(true);
            Self::push_i64(&mut pairs, "repl_io_running", i64::from(up));
            Self::push_i64(&mut pairs, "repl_sql_running", i64::from(up));
            // 断链时 master_link_down_since_seconds 为已断秒数；正常时延迟取 0
            let lag = if up {
                0
            } else {
                Self::info_i64(&info, "master_link_down_since_seconds").unwrap_or(0)
            };
            Self::push_i64(&mut pairs, "repl_lag_sec", lag);
        }

        // extra_json：内存 / 复制 / 键空间等 Redis 专属长尾
        let total_keys: i64 = info
            .iter()
            .filter(|(k, _)| k.starts_with("db") && k[2..].chars().all(|c| c.is_ascii_digit()))
            .filter_map(|(_, v)| {
                v.split(',')
                    .find_map(|part| part.strip_prefix("keys=")?.parse::<i64>().ok())
            })
            .sum();
        let mb = |key: &str| Self::info_i64(&info, key).map(|v| v as f64 / 1048576.0);
        let extra = serde_json::json!({
            "used_memory_mb": mb("used_memory"),
            "used_memory_peak_mb": mb("used_memory_peak"),
            "maxmemory_mb": mb("maxmemory"),
            "mem_fragmentation_ratio": info.get("mem_fragmentation_ratio"),
            "connected_slaves": Self::info_i64(&info, "connected_slaves"),
            "blocked_clients": Self::info_i64(&info, "blocked_clients"),
            "evicted_keys": evicted,
            "expired_keys": expired,
            "total_keys": total_keys,
            "instantaneous_ops_per_sec": Self::info_i64(&info, "instantaneous_ops_per_sec"),
            "role": info.get("role"),
        });
        pairs.push(("extra_json".to_string(), extra.to_string()));

        Self::push_f64(
            &mut pairs,
            "latency_ms",
            started.elapsed().as_secs_f64() * 1000.0,
        );
        Ok(pairs)
    }
}

impl SessionCapability for RedisMetricOps {
    /// CLIENT LIST 解析为会话行（id / addr / name / db / cmd / age / idle）
    fn list_sessions(&self, conn: &Arc<dyn DbConnection>) -> Result<Vec<DbRow>, String> {
        let text = Self::command_text(conn, "CLIENT", &["LIST"])?;
        let columns: Vec<String> = ["id", "addr", "name", "db", "cmd", "age", "idle"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let rows = Self::parse_client_list(&text)
            .into_iter()
            .map(|client| DbRow {
                values: columns
                    .iter()
                    .map(|c| {
                        client
                            .get(c)
                            .map(|v| DbValue::Text(v.clone()))
                            .unwrap_or(DbValue::Null)
                    })
                    .collect(),
                columns: columns.clone(),
            })
            .collect();
        Ok(rows)
    }

    /// CLIENT KILL ID <id>；`session_id` 为 CLIENT LIST 的 id 字段
    fn kill_session(&self, conn: &Arc<dyn DbConnection>, session_id: &str) -> Result<(), String> {
        let id = session_id.trim();
        // 命令参数虽由驱动参数化，仍严格校验为纯数字，语义更明确
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
            return Err(format!("非法会话 ID: {session_id}"));
        }
        conn.exec(
            "CLIENT",
            &[
                DbValue::Text("KILL".to_string()),
                DbValue::Text("ID".to_string()),
                DbValue::Text(id.to_string()),
            ],
        )?;
        Ok(())
    }
}
