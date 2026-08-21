//! MSSQL 适配器（异步驱动 `tiberius`，tokio）
//!
//! 线程模型（§4.2.4 / §12）：tiberius 为异步驱动，而 `DbConnection` 对外是同步接口。
//! 差异在本适配器内收敛：连接持有独立的 tokio Runtime，每次调用经
//! `block_on_scoped`（新建一个普通 OS 线程，在其上 `rt.block_on`）执行——
//! 避免在 tokio worker / spawn_blocking 线程上直接 block_on 触发
//! 「Cannot block_on within a runtime」类 panic。
//!
//! 占位符：`@pN` 风格，上层统一书写 `?`，执行前经 `convert_placeholders` 转换。
//! TLS：默认 `trust_cert`（自签证书常见）；严格校验 TODO 按 `cfg.ssl_mode` 接入。

use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::TryStreamExt;
use tiberius::{AuthMethod, Client, ColumnType, Config, Row};
use tokio::net::TcpStream;
// 异步连接用 tokio Mutex：std MutexGuard 非 Send，不能跨 await 持有
use tokio::sync::Mutex as TokioMutex;
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt};

use super::{
    convert_placeholders, effective_port, DatabaseAdapter, DatasourceConfig, DbCapability,
    DbConnection, DbExecResult, DbRow, DbType, DbValue, MetricCapability, PlaceholderStyle,
    SessionCapability,
};

/// 单条语句执行超时
const QUERY_TIMEOUT: Duration = Duration::from_secs(30);
/// TCP 连接超时
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// MSSQL 适配器
pub struct MssqlAdapter {
    capability: DbCapability,
}

impl MssqlAdapter {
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

impl Default for MssqlAdapter {
    fn default() -> Self {
        Self::new()
    }
}

/// 在新建的普通 OS 线程上跑 `rt.block_on`（从 tokio worker / spawn_blocking
/// 线程直接 block_on 会 panic；thread::scope 保证 future 内的借用安全）
fn block_on_scoped<F, T>(rt: &tokio::runtime::Runtime, fut: F) -> Result<T, String>
where
    F: Future<Output = Result<T, String>> + Send,
    T: Send,
{
    std::thread::scope(|s| {
        s.spawn(|| rt.block_on(fut))
            .join()
            .map_err(|_| "MSSQL 异步任务异常终止".to_string())?
    })
}

impl DatabaseAdapter for MssqlAdapter {
    fn db_type(&self) -> DbType {
        DbType::Mssql
    }

    fn default_port(&self) -> u16 {
        1433
    }

    fn placeholder(&self) -> PlaceholderStyle {
        PlaceholderStyle::AtName
    }

    fn capability(&self) -> &DbCapability {
        &self.capability
    }

    fn build_conn(&self, cfg: &DatasourceConfig) -> Result<Arc<dyn DbConnection>, String> {
        let mut config = Config::new();
        config.host(cfg.host.clone());
        config.port(effective_port(cfg, 1433));
        if !cfg.database.is_empty() {
            config.database(cfg.database.clone());
        }
        // tiberius 仅支持 SQL Server 认证；Windows 集成认证暂不支持（TODO 可评估）
        config.authentication(AuthMethod::sql_server(
            cfg.username.clone(),
            cfg.credential.clone(),
        ));
        // 内网自签证书场景为主，先信任服务端证书；严格校验按 ssl_mode 后续接入
        config.trust_cert();

        let addr = format!("{}:{}", cfg.host, effective_port(cfg, 1433));
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|e| format!("MSSQL 运行时创建失败: {e}"))?;
        let client = block_on_scoped(&rt, async move {
            let tcp = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(config.get_addr()))
                .await
                .map_err(|_| format!("MSSQL TCP 连接超时: {addr}"))?
                .map_err(|e| format!("MSSQL TCP 连接失败 {addr}: {e}"))?;
            tcp.set_nodelay(true)
                .map_err(|e| format!("MSSQL TCP 设置失败: {e}"))?;
            Client::connect(config, tcp.compat_write())
                .await
                .map_err(|e| format!("MSSQL 连接失败 {addr}: {e}"))
        })?;
        Ok(Arc::new(MssqlConnection {
            rt,
            client: TokioMutex::new(client),
        }))
    }

    fn metric_collect(&self) -> Option<Arc<dyn MetricCapability>> {
        // TODO(后续迭代)：MSSQL MetricCapability（sys.dm_os_performance_counters /
        // sys.dm_exec_sessions / sys.databases，§5.2）；§5.2 允许按能力收敛，
        // 本期暂不提供，None 时采集器只做连通探测
        None
    }

    fn session_ops(&self) -> Option<Arc<dyn SessionCapability>> {
        // TODO(后续迭代)：MSSQL SessionCapability（sys.dm_exec_sessions / KILL，§10.2），同上收敛
        None
    }
}

/// MSSQL 连接
struct MssqlConnection {
    rt: tokio::runtime::Runtime,
    client: TokioMutex<Client<Compat<TcpStream>>>,
}

/// 参数持有器（tiberius `query/execute` 需要 `&[&dyn ToSql]`，
/// 先把 DbValue 落到具体类型再取引用）
enum MssqlParam {
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
    Bytes(Vec<u8>),
    /// NULL 以 `Option<String>` 承载
    Null(Option<String>),
}

fn to_mssql_params(params: &[DbValue]) -> Vec<MssqlParam> {
    params
        .iter()
        .map(|v| match v {
            DbValue::Null => MssqlParam::Null(None),
            DbValue::Bool(b) => MssqlParam::Bool(*b),
            DbValue::Int(i) => MssqlParam::Int(*i),
            DbValue::Float(f) => MssqlParam::Float(*f),
            DbValue::Text(s) => MssqlParam::Text(s.clone()),
            DbValue::Bytes(b) => MssqlParam::Bytes(b.clone()),
        })
        .collect()
}

fn mssql_param_refs(holders: &[MssqlParam]) -> Vec<&dyn tiberius::ToSql> {
    holders
        .iter()
        .map(|h| -> &dyn tiberius::ToSql {
            match h {
                MssqlParam::Bool(v) => v,
                MssqlParam::Int(v) => v,
                MssqlParam::Float(v) => v,
                MssqlParam::Text(v) => v,
                MssqlParam::Bytes(v) => v,
                MssqlParam::Null(v) => v,
            }
        })
        .collect()
}

/// 按列类型把单元格还原为 DbValue
///
/// 注：tiberius 未启用 chrono / rust_decimal feature，日期时间与小数类型
/// 暂以「不支持」文本标记返回（TODO 可按需开启 feature 后补解码）。
fn cell_to_db_value(row: &Row, idx: usize, ty: ColumnType) -> DbValue {
    match ty {
        ColumnType::Bitn | ColumnType::Bit => row
            .try_get::<bool, usize>(idx)
            .map(|v| v.map(DbValue::Bool).unwrap_or(DbValue::Null))
            .unwrap_or(DbValue::Null),
        ColumnType::Intn
        | ColumnType::Int1
        | ColumnType::Int2
        | ColumnType::Int4
        | ColumnType::Int8 => row
            .try_get::<i64, usize>(idx)
            .map(|v| v.map(DbValue::Int).unwrap_or(DbValue::Null))
            .unwrap_or(DbValue::Null),
        ColumnType::Floatn | ColumnType::Float4 | ColumnType::Float8 => row
            .try_get::<f64, usize>(idx)
            .map(|v| v.map(DbValue::Float).unwrap_or(DbValue::Null))
            .unwrap_or(DbValue::Null),
        ColumnType::BigVarBin | ColumnType::BigBinary | ColumnType::Image => row
            .try_get::<&[u8], usize>(idx)
            .map(|v| {
                v.map(|b| DbValue::Bytes(b.to_vec()))
                    .unwrap_or(DbValue::Null)
            })
            .unwrap_or(DbValue::Null),
        ColumnType::BigVarChar
        | ColumnType::BigChar
        | ColumnType::NVarchar
        | ColumnType::NChar
        | ColumnType::Text
        | ColumnType::NText
        | ColumnType::Xml => row
            .try_get::<&str, usize>(idx)
            .map(|v| {
                v.map(|s| DbValue::Text(s.to_string()))
                    .unwrap_or(DbValue::Null)
            })
            .unwrap_or(DbValue::Null),
        other => DbValue::Text(format!("<unsupported mssql type: {other:?}>")),
    }
}

impl DbConnection for MssqlConnection {
    fn test_ping(&self) -> Result<u128, String> {
        let started = Instant::now();
        let client = &self.client;
        block_on_scoped(&self.rt, async move {
            let mut guard = client.lock().await;
            guard
                .simple_query("SELECT 1")
                .await
                .map_err(|e| format!("MSSQL ping 失败: {e}"))?;
            Ok(())
        })?;
        Ok(started.elapsed().as_millis())
    }

    fn exec(&self, sql: &str, params: &[DbValue]) -> Result<DbExecResult, String> {
        let sql = convert_placeholders(sql, PlaceholderStyle::AtName);
        super::record_sql(&sql);
        let holders = to_mssql_params(params);
        let refs = mssql_param_refs(&holders);
        let client = &self.client;
        block_on_scoped(&self.rt, async move {
            let mut guard = client.lock().await;
            let result = tokio::time::timeout(QUERY_TIMEOUT, guard.execute(&sql, &refs))
                .await
                .map_err(|_| format!("MSSQL 执行超时（{}s）", QUERY_TIMEOUT.as_secs()))?
                .map_err(|e| format!("MSSQL 执行失败: {e}"))?;
            Ok(DbExecResult {
                affected_rows: result.total(),
                // tiberius 不直接暴露 SCOPE_IDENTITY；需要时由调用方查询
                last_insert_id: None,
            })
        })
    }

    fn query_rows(
        &self,
        sql: &str,
        params: &[DbValue],
        max_rows: usize,
    ) -> Result<Vec<DbRow>, String> {
        let sql = convert_placeholders(sql, PlaceholderStyle::AtName);
        super::record_sql(&sql);
        let holders = to_mssql_params(params);
        let refs = mssql_param_refs(&holders);
        let client = &self.client;
        block_on_scoped(&self.rt, async move {
            let mut guard = client.lock().await;
            let stream = tokio::time::timeout(QUERY_TIMEOUT, guard.query(&sql, &refs))
                .await
                .map_err(|_| format!("MSSQL 查询超时（{}s）", QUERY_TIMEOUT.as_secs()))?
                .map_err(|e| format!("MSSQL 查询失败: {e}"))?;
            // 只取第一个结果集（多语句被驱动层限制，单语句场景足够）
            let mut row_stream = stream.into_row_stream();
            let mut rows = Vec::new();
            while let Some(row) = row_stream
                .try_next()
                .await
                .map_err(|e| format!("MSSQL 读取行失败: {e}"))?
            {
                if rows.len() >= max_rows {
                    break;
                }
                let columns: Vec<String> =
                    row.columns().iter().map(|c| c.name().to_string()).collect();
                let values = row
                    .columns()
                    .iter()
                    .enumerate()
                    .map(|(i, c)| cell_to_db_value(&row, i, c.column_type()))
                    .collect();
                rows.push(DbRow { columns, values });
            }
            Ok(rows)
        })
    }

    fn close(&self) -> Result<(), String> {
        // tiberius Client 关闭为 Drop 语义，连接池移除 Arc 后（连同 Runtime）自动断开
        Ok(())
    }
}
