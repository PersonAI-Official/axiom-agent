//! 数据源连接池（数据库安全管理）
//!
//! 照 `SshConnectionPool` 结构：按 `datasource_id` 缓存 `Arc<dyn DbConnection>`，
//! 空闲 10 分钟自动断开（取连接时顺带清扫）。连接建立经 `AdapterRegistry` 取适配器；
//! 同步/异步驱动差异已在适配器内收敛，此处统一走 `spawn_blocking` 调用同步
//! `DbConnection` 接口（异步适配器内部有自己的 Runtime，不会阻塞 tokio worker 做 IO）。
//!
//! 凭证流（§6.2.3）：`cfg.credential_encrypted`（密文）→ 连接建立瞬间
//! `credential_crypto::decrypt` 在内存中解密 → 填入连接用配置副本 → 用完即弃。
//! 明文不写日志、不缓存、不落盘。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio::sync::Mutex;

use super::credential_crypto;
use super::db_adapter::{
    AdapterRegistry, DatasourceConfig, DbConnection, DbExecResult, DbRow, DbType, DbValue,
};

/// 空闲超时时间（10 分钟）
const IDLE_TIMEOUT: Duration = Duration::from_secs(600);

/// 数据源连接测试结果（仿 `TestConnectionResult`，失败走 `ok=false` + `error` 而非 Err）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DatasourceTestResult {
    pub ok: bool,
    pub latency_ms: u64,
    pub error: Option<String>,
}

/// SQL 统一执行出口的结果
#[derive(Debug)]
pub struct SqlExecOutcome {
    /// 查询类语句的结果集（已按 max_rows 截断）；非查询为空
    pub rows: Vec<DbRow>,
    /// 非查询语句的影响行数；查询类为 None
    pub exec: Option<DbExecResult>,
    pub duration_ms: u64,
}

/// 池化连接持有器
struct ConnectionHolder {
    conn: Arc<dyn DbConnection>,
    last_used: StdMutex<Instant>,
}

/// 数据源连接池
pub struct DatasourceConnectionPool {
    connections: Arc<Mutex<HashMap<String, Arc<ConnectionHolder>>>>,
    registry: Arc<AdapterRegistry>,
    /// 应用数据目录（`secret.key` 所在目录，凭证解密用）
    data_dir: PathBuf,
}

impl DatasourceConnectionPool {
    pub fn new(registry: Arc<AdapterRegistry>, data_dir: impl Into<PathBuf>) -> Self {
        Self {
            connections: Arc::new(Mutex::new(HashMap::new())),
            registry,
            data_dir: data_dir.into(),
        }
    }

    /// 解密凭证并填充连接用配置副本（明文仅存活于本函数返回值内）
    fn resolve_credential(&self, cfg: &DatasourceConfig) -> Result<DatasourceConfig, String> {
        let mut connect_cfg = cfg.clone();
        if !cfg.credential_encrypted.is_empty() {
            connect_cfg.credential =
                credential_crypto::decrypt(&self.data_dir, &cfg.credential_encrypted)?;
        }
        Ok(connect_cfg)
    }

    /// 取缓存连接，不存在则新建；顺带清扫空闲超时连接
    pub async fn get_or_connect(
        &self,
        cfg: &DatasourceConfig,
    ) -> Result<Arc<dyn DbConnection>, String> {
        {
            let mut connections = self.connections.lock().await;
            let now = Instant::now();
            connections.retain(|_, holder| {
                now.duration_since(*holder.last_used.lock().unwrap()) < IDLE_TIMEOUT
            });
            if let Some(holder) = connections.get(&cfg.id) {
                *holder.last_used.lock().unwrap() = now;
                return Ok(holder.conn.clone());
            }
        }

        let adapter = self.registry.get(cfg.db_type)?;
        // 凭证解密仅在连接建立瞬间进行，明文只存在于 connect_cfg 副本中
        let connect_cfg = self.resolve_credential(cfg)?;
        let conn = tokio::task::spawn_blocking(move || adapter.build_conn(&connect_cfg))
            .await
            .map_err(|e| format!("数据源连接任务异常: {e}"))??;

        let holder = Arc::new(ConnectionHolder {
            conn,
            last_used: StdMutex::new(Instant::now()),
        });
        let mut connections = self.connections.lock().await;
        connections.insert(cfg.id.clone(), holder.clone());
        Ok(holder.conn.clone())
    }

    /// 连接测试：建立（或复用）连接并 ping，失败返回 `ok=false` + `error`
    pub async fn test_connection(
        &self,
        cfg: &DatasourceConfig,
    ) -> Result<DatasourceTestResult, String> {
        let started = Instant::now();
        match self.get_or_connect(cfg).await {
            Ok(conn) => {
                let ping = tokio::task::spawn_blocking(move || conn.test_ping())
                    .await
                    .map_err(|e| format!("数据源 ping 任务异常: {e}"))?;
                match ping {
                    Ok(latency) => Ok(DatasourceTestResult {
                        ok: true,
                        latency_ms: latency as u64,
                        error: None,
                    }),
                    Err(e) => {
                        // ping 失败的连接可能已坏，从池中移除以便下次重建
                        self.disconnect(&cfg.id).await;
                        Ok(DatasourceTestResult {
                            ok: false,
                            latency_ms: started.elapsed().as_millis() as u64,
                            error: Some(e),
                        })
                    }
                }
            }
            Err(e) => Ok(DatasourceTestResult {
                ok: false,
                latency_ms: started.elapsed().as_millis() as u64,
                error: Some(e),
            }),
        }
    }

    /// SQL 统一执行出口（查询 / 非查询按首关键字分流；风险分级与确认流由命令层负责）
    ///
    /// Redis 数据源不区分流，`sql` 视为命令名、`params` 为参数数组，一律走
    /// `query_rows` 命令模式（见 `db_adapter/redis.rs` 注释）。
    pub async fn exec_sql(
        &self,
        cfg: &DatasourceConfig,
        sql: &str,
        params: &[DbValue],
        max_rows: usize,
    ) -> Result<SqlExecOutcome, String> {
        let conn = self.get_or_connect(cfg).await?;
        let sql_owned = sql.to_string();
        let params_owned = params.to_vec();
        let is_query = cfg.db_type == DbType::Redis || is_query_statement(sql);
        let started = Instant::now();
        let outcome = tokio::task::spawn_blocking(move || {
            if is_query {
                conn.query_rows(&sql_owned, &params_owned, max_rows)
                    .map(|rows| SqlExecOutcome {
                        rows,
                        exec: None,
                        duration_ms: 0,
                    })
            } else {
                conn.exec(&sql_owned, &params_owned)
                    .map(|exec| SqlExecOutcome {
                        rows: Vec::new(),
                        exec: Some(exec),
                        duration_ms: 0,
                    })
            }
        })
        .await
        .map_err(|e| format!("SQL 执行任务异常: {e}"))?;
        let mut outcome = match outcome {
            Ok(value) => value,
            Err(error) => {
                if matches!(cfg.db_type, DbType::Oceanbase | DbType::Dameng8 | DbType::Oracle) {
                    self.disconnect(&cfg.id).await;
                }
                return Err(error);
            }
        };
        outcome.duration_ms = started.elapsed().as_millis() as u64;
        Ok(outcome)
    }

    /// 断开指定数据源的连接
    pub async fn disconnect(&self, datasource_id: &str) {
        let holder = {
            let mut connections = self.connections.lock().await;
            connections.remove(datasource_id)
        };
        if let Some(holder) = holder {
            let _ = holder.conn.close();
        }
    }

    /// 断开全部连接
    pub async fn disconnect_all(&self) {
        let holders: Vec<Arc<ConnectionHolder>> = {
            let mut connections = self.connections.lock().await;
            connections.drain().map(|(_, h)| h).collect()
        };
        for holder in holders {
            let _ = holder.conn.close();
        }
    }
}

/// 简单首关键字判断查询类语句（风险分级由 `DbSqlRiskJudge` 负责，此处仅分流接口）
fn is_query_statement(sql: &str) -> bool {
    let head: String = sql
        .trim_start()
        .chars()
        .take_while(|c| c.is_ascii_alphabetic())
        .collect::<String>()
        .to_ascii_uppercase();
    matches!(
        head.as_str(),
        "SELECT" | "SHOW" | "DESC" | "DESCRIBE" | "EXPLAIN" | "WITH" | "PRAGMA" | "TABLE"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_query_statement() {
        assert!(is_query_statement("select * from t"));
        assert!(is_query_statement("  SHOW GLOBAL STATUS"));
        assert!(is_query_statement("WITH x AS (SELECT 1) SELECT * FROM x"));
        assert!(!is_query_statement("UPDATE t SET a = 1"));
        assert!(!is_query_statement("-- comment\nINSERT INTO t VALUES (1)"));
    }
}
