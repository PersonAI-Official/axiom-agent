//! 数据库适配器层（适配器模式）
//!
//! 设计见 `docs/服务器运维智能体设计文档/03-后端模块设计.md` §4.12：
//! 核心链路（连接池 / SQL 执行 / 指标采集）只依赖 `DatabaseAdapter` 目标接口，
//! 各数据库驱动、占位符方言、线程模型差异封装在具体适配器内；
//! 新增数据库 = 新增一个适配器 + 注册，不改核心链路。
//!
//! 线程模型（§4.2.4 / §12）：同步驱动（mysql / postgres / rusqlite）的连接对象
//! 以 `StdMutex` 持有，由上层（连接池）在 `spawn_blocking` 中调用；异步驱动
//! （tiberius / redis）在适配器内部持有独立 tokio Runtime 并收敛为同步
//! `DbConnection` 接口，对外不感知差异。

pub mod mariadb;
pub mod doris;
pub mod greatdb;
pub mod jdbc;
pub mod metadata;
pub mod mssql;
pub mod mysql;
pub mod mysql_metrics;
pub mod postgres;
pub mod redis;
pub mod sqlite;

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

/// 数据库类型（与 `ops_datasource.db_type` 取值一一对应）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DbType {
    Mysql,
    Mariadb,
    Postgresql,
    Sqlite,
    Mssql,
    Redis,
    Doris,
    Oceanbase,
    Dameng8,
    /// 人大金仓 KingbaseES（V8，经 JDBC 桥）
    Kingbase,
    /// 万里数据库 GreatDB（MySQL 协议兼容，原生适配器）
    Greatdb,
    Oracle,
}

impl DbType {
    pub fn as_str(&self) -> &'static str {
        match self {
            DbType::Mysql => "mysql",
            DbType::Mariadb => "mariadb",
            DbType::Postgresql => "postgresql",
            DbType::Sqlite => "sqlite",
            DbType::Mssql => "mssql",
            DbType::Redis => "redis",
            DbType::Doris => "doris",
            DbType::Oceanbase => "oceanbase",
            DbType::Dameng8 => "dameng8",
            DbType::Kingbase => "kingbase",
            DbType::Greatdb => "greatdb",
            DbType::Oracle => "oracle",
        }
    }

    /// 解析 `ops_datasource.db_type` 字符串；未知类型返回 None
    pub fn from_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "mysql" => Some(DbType::Mysql),
            "mariadb" => Some(DbType::Mariadb),
            "postgresql" | "postgres" | "pg" => Some(DbType::Postgresql),
            "sqlite" | "sqlite3" => Some(DbType::Sqlite),
            "mssql" | "sqlserver" | "sql_server" => Some(DbType::Mssql),
            "redis" => Some(DbType::Redis),
            "doris" => Some(DbType::Doris),
            "oceanbase" => Some(DbType::Oceanbase),
            "dameng8" | "dm8" | "dameng" | "dm" => Some(DbType::Dameng8),
            "kingbase" | "kingbase8" | "kingbasees" | "kb8" => Some(DbType::Kingbase),
            "greatdb" | "great_db" | "wanli" => Some(DbType::Greatdb),
            "oracle" => Some(DbType::Oracle),
            _ => None,
        }
    }
}

impl fmt::Display for DbType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// SQL 占位符风格
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceholderStyle {
    /// `?`（MySQL / MariaDB / SQLite）
    QuestionMark,
    /// `$1`（PostgreSQL）
    DollarN,
    /// `@pN`（MSSQL）
    AtName,
    /// Redis 命令式，非 SQL
    Command,
}

/// 数据源能力开关（不支持的能力上层跳过而不是报错）
#[derive(Debug, Clone, Default)]
pub struct DbCapability {
    /// 指标采集
    pub metric: bool,
    /// 会话列表 / 杀会话
    pub session: bool,
    /// 慢 SQL
    pub slow_sql: bool,
    /// 死锁 / 锁等待
    pub deadlock: bool,
    /// 支持 SQL 控制台（Redis 为 false，走命令模式）
    pub sql_console: bool,
    /// 表清单 / 表结构
    pub list_table: bool,
}

/// 统一的参数 / 结果单元格值
#[derive(Debug, Clone, PartialEq)]
pub enum DbValue {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
    Bytes(Vec<u8>),
}

impl DbValue {
    /// 转为展示用字符串（结果集摘要 / 审计用；二进制以 hex 截断展示）
    pub fn to_display_string(&self) -> String {
        match self {
            DbValue::Null => "NULL".to_string(),
            DbValue::Bool(b) => b.to_string(),
            DbValue::Int(i) => i.to_string(),
            DbValue::Float(f) => f.to_string(),
            DbValue::Text(s) => s.clone(),
            DbValue::Bytes(b) => {
                let hex: String = b.iter().take(32).map(|v| format!("{v:02x}")).collect();
                if b.len() > 32 {
                    format!("0x{hex}…({} bytes)", b.len())
                } else {
                    format!("0x{hex}")
                }
            }
        }
    }
}

/// 一行查询结果（列名随行携带，便于跨驱动统一序列化）
#[derive(Debug, Clone)]
pub struct DbRow {
    pub columns: Vec<String>,
    pub values: Vec<DbValue>,
}

impl DbRow {
    /// 按列名取值
    pub fn get(&self, name: &str) -> Option<&DbValue> {
        self.columns
            .iter()
            .position(|c| c == name)
            .and_then(|i| self.values.get(i))
    }
}

/// 非查询语句（写操作 / DDL / Redis 命令）执行结果
#[derive(Debug, Clone)]
pub struct DbExecResult {
    pub affected_rows: u64,
    pub last_insert_id: Option<i64>,
}

/// 数据源连接配置（对应 `ops_datasource` 表字段）
///
/// `credential_encrypted` 为入库的密文；`credential` 为解密后的明文，
/// **仅由连接池在建立连接瞬间填充，内存中使用，不写日志、不缓存、不落盘**（§6.2.3）。
#[derive(Debug, Clone)]
pub struct DatasourceConfig {
    pub id: String,
    pub db_type: DbType,
    /// 连接地址（sqlite 类型为文件路径）
    pub host: String,
    /// 端口（sqlite 为 0）
    pub port: u16,
    /// 库名 / 连接参数（sqlite 为文件路径；redis 为 db 序号 0-15）
    pub database: String,
    pub username: String,
    /// 解密后的明文凭证（仅连接瞬间填充；`auth_type=no_auth` 时为空）
    pub credential: String,
    /// 入库的加密凭证（`credential_crypto::encrypt` 输出）
    pub credential_encrypted: String,
    /// disabled / prefer / require / verify_ca / verify_full
    pub ssl_mode: String,
    /// 驱动参数 JSON（charset、connectTimeout、MSSQL encrypt 等）
    pub driver_params: String,
}

/// 统一连接抽象：同步驱动内部包 spawn_blocking（上层连接池负责），
/// 异步驱动在适配器内收敛为同步调用，对外不感知差异（§4.2.1）
pub trait DbConnection: Send + Sync {
    /// 连通性探测，返回延迟 ms
    fn test_ping(&self) -> Result<u128, String>;
    /// 执行非查询语句（写 / DDL）；Redis 为命令执行模式（sql=命令名，params=参数数组）
    fn exec(&self, sql: &str, params: &[DbValue]) -> Result<DbExecResult, String>;
    /// 执行查询并截断到 `max_rows`；Redis 为命令执行模式，结果集退化为单列 `result`
    fn query_rows(
        &self,
        sql: &str,
        params: &[DbValue],
        max_rows: usize,
    ) -> Result<Vec<DbRow>, String>;
    /// 主动断开（驱动为 Drop 语义时可为空实现）
    fn close(&self) -> Result<(), String>;
}

/// 指标采集能力（可选；见 §5）。不支持的类型 `DatabaseAdapter::metric_collect` 返回 None。
///
/// 具体采集 SQL / 命令由实现内部组织，返回 `(指标名, 值)` 键值对，
/// 由采集器映射到 `ops_datasource_metric` 固定列。
pub trait MetricCapability: Send + Sync {
    fn collect(&self, conn: &Arc<dyn DbConnection>) -> Result<Vec<(String, String)>, String>;
}

// ── 采集 SQL 记录器（采集日志页面：数据源采集方式列展示实际脚本）──
//
// MetricCapability::collect 在采集器的 spawn_blocking 线程内同步执行，
// 各 DbConnection 实现的 exec / query_rows 调用 record_sql 即可
// 按线程局部捕获本轮实际执行的全部 SQL / 命令，无需改动各指标的 SQL 组织方式。

thread_local! {
    static SQL_RECORDER: std::cell::RefCell<Option<Vec<String>>> = std::cell::RefCell::new(None);
}

/// 开始记录本线程执行的 SQL / 命令（采集器在 spawn_blocking 内调用）
pub fn begin_sql_record() {
    SQL_RECORDER.with(|r| *r.borrow_mut() = Some(Vec::new()));
}

/// 结束记录并取走本轮 SQL 列表（未开始记录时返回空）
pub fn take_sql_record() -> Vec<String> {
    SQL_RECORDER.with(|r| r.borrow_mut().take().unwrap_or_default())
}

/// 记录一条 SQL / 命令（各 DbConnection 的 exec / query_rows 实现内调用；未开启记录时为空操作）
pub fn record_sql(sql: &str) {
    SQL_RECORDER.with(|r| {
        if let Some(list) = r.borrow_mut().as_mut() {
            list.push(sql.to_string());
        }
    });
}

/// 会话管理能力（可选；见 §10 会话列表 / 杀会话）
pub trait SessionCapability: Send + Sync {
    fn list_sessions(&self, conn: &Arc<dyn DbConnection>) -> Result<Vec<DbRow>, String>;
    fn kill_session(&self, conn: &Arc<dyn DbConnection>, session_id: &str) -> Result<(), String>;
}

/// 目标接口（Target）——数据库适配器（§4.2.1）
pub trait DatabaseAdapter: Send + Sync {
    fn db_type(&self) -> DbType;
    /// 默认端口：3306 / 5432 / 0 / 1433 / 6379
    fn default_port(&self) -> u16;
    fn placeholder(&self) -> PlaceholderStyle;
    fn capability(&self) -> &DbCapability;
    /// 建立连接（`cfg.credential` 须已填明文；同步驱动返回的连接须在 spawn_blocking 中使用）
    fn build_conn(&self, cfg: &DatasourceConfig) -> Result<Arc<dyn DbConnection>, String>;
    /// None = 不支持指标采集
    fn metric_collect(&self) -> Option<Arc<dyn MetricCapability>>;
    /// None = 不支持会话管理
    fn session_ops(&self) -> Option<Arc<dyn SessionCapability>>;
}

/// 适配器工厂（§4.2.3）：启动时注册全部适配器，
/// `datasource_add / test_connection / 连接池 / 采集器` 均经 `get` 取适配器
pub struct AdapterRegistry {
    adapters: HashMap<DbType, Arc<dyn DatabaseAdapter>>,
}

impl AdapterRegistry {
    pub fn new() -> Self {
        Self {
            adapters: HashMap::new(),
        }
    }

    /// 注册适配器（按 `adapter.db_type()` 键入；重复注册后者覆盖前者）
    pub fn register(&mut self, adapter: Arc<dyn DatabaseAdapter>) {
        self.adapters.insert(adapter.db_type(), adapter);
    }

    /// 取适配器；未注册类型返回错误「暂不支持的数据库类型」
    pub fn get(&self, db_type: DbType) -> Result<Arc<dyn DatabaseAdapter>, String> {
        self.adapters
            .get(&db_type)
            .cloned()
            .ok_or_else(|| format!("暂不支持的数据库类型: {db_type}"))
    }

    /// 按 `ops_datasource.db_type` 字符串取适配器
    pub fn get_by_str(&self, db_type: &str) -> Result<Arc<dyn DatabaseAdapter>, String> {
        let t =
            DbType::from_str(db_type).ok_or_else(|| format!("暂不支持的数据库类型: {db_type}"))?;
        self.get(t)
    }

    pub fn supported_types(&self) -> Vec<DbType> {
        self.adapters.keys().copied().collect()
    }
}

impl Default for AdapterRegistry {
    fn default() -> Self {
        Self::new()
    }
}

/// 构建默认适配器工厂：七种原生适配器 + 四种 JDBC 方言（Redis 不在此列，见函数内注释）
pub fn build_default_registry(resource_dir: &std::path::Path) -> AdapterRegistry {
    let mut registry = AdapterRegistry::new();
    registry.register(Arc::new(mysql::MysqlAdapter::new()));
    registry.register(Arc::new(mariadb::MariadbAdapter::new()));
    registry.register(Arc::new(postgres::PostgresAdapter::new()));
    registry.register(Arc::new(sqlite::SqliteAdapter::new()));
    registry.register(Arc::new(mssql::MssqlAdapter::new()));
    // Redis 已迁至「中间件与应用」管理（15-设计 §3：数据源只保留 SQL 类连接），
    // 这里不再注册 Redis 适配器：新建/采集 redis 数据源会以「未注册类型」失败，
    // 存量行由 migrations/V1_1_8 迁入 ops_resource 后删除。
    registry.register(Arc::new(doris::DorisAdapter::new()));
    registry.register(Arc::new(greatdb::GreatdbAdapter::new()));
    for db_type in [
        DbType::Oceanbase,
        DbType::Dameng8,
        DbType::Kingbase,
        DbType::Oracle,
    ] {
        registry.register(Arc::new(jdbc::JdbcAdapter::new(db_type, resource_dir.to_path_buf())));
    }
    registry
}

/// 占位符转换（§12：方言差异由适配器收敛）。
///
/// 以 `?` 为书写规范（上层统一写 `?`），按目标风格转换；
/// 跳过单引号 / 双引号字符串字面量中的 `?`，避免误转。
/// `QuestionMark` / `Command` 原样返回。
pub fn convert_placeholders(sql: &str, style: PlaceholderStyle) -> String {
    match style {
        PlaceholderStyle::QuestionMark | PlaceholderStyle::Command => sql.to_string(),
        PlaceholderStyle::DollarN | PlaceholderStyle::AtName => {
            let mut out = String::with_capacity(sql.len() + 8);
            let mut idx = 0usize;
            let mut in_single = false;
            let mut in_double = false;
            let mut chars = sql.chars().peekable();
            while let Some(c) = chars.next() {
                match c {
                    '\'' if !in_double => {
                        // 处理 SQL 转义的 ''（两个单引号表示一个字面单引号）
                        if in_single && chars.peek() == Some(&'\'') {
                            out.push('\'');
                            out.push(chars.next().unwrap());
                            continue;
                        }
                        in_single = !in_single;
                        out.push(c);
                    }
                    '"' if !in_single => {
                        in_double = !in_double;
                        out.push(c);
                    }
                    '?' if !in_single && !in_double => {
                        idx += 1;
                        match style {
                            PlaceholderStyle::DollarN => out.push_str(&format!("${idx}")),
                            PlaceholderStyle::AtName => out.push_str(&format!("@p{idx}")),
                            _ => unreachable!(),
                        }
                    }
                    _ => out.push(c),
                }
            }
            out
        }
    }
}

/// 同步驱动通用：从 DatasourceConfig 解析主机与有效端口（0 则用适配器默认端口）
pub(crate) fn effective_port(cfg: &DatasourceConfig, default_port: u16) -> u16 {
    if cfg.port == 0 {
        default_port
    } else {
        cfg.port
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_db_type_str_roundtrip() {
        for t in [
            DbType::Mysql,
            DbType::Mariadb,
            DbType::Postgresql,
            DbType::Sqlite,
            DbType::Mssql,
            DbType::Redis,
            DbType::Doris,
            DbType::Oceanbase,
            DbType::Dameng8,
            DbType::Kingbase,
            DbType::Greatdb,
            DbType::Oracle,
        ] {
            assert_eq!(DbType::from_str(t.as_str()), Some(t));
        }
        assert_eq!(DbType::from_str("unknown"), None);
    }

    #[test]
    fn test_convert_placeholders() {
        let sql = "SELECT * FROM t WHERE a = ? AND b = '?' AND c = ?";
        assert_eq!(
            convert_placeholders(sql, PlaceholderStyle::DollarN),
            "SELECT * FROM t WHERE a = $1 AND b = '?' AND c = $2"
        );
        assert_eq!(
            convert_placeholders(sql, PlaceholderStyle::AtName),
            "SELECT * FROM t WHERE a = @p1 AND b = '?' AND c = @p2"
        );
        assert_eq!(
            convert_placeholders(sql, PlaceholderStyle::QuestionMark),
            sql
        );
    }

    #[test]
    fn test_registry_unsupported_error() {
        let registry = AdapterRegistry::new();
        // unwrap_err 不可用（dyn DatabaseAdapter 未实现 Debug），改用 match 取错
        let err = match registry.get(DbType::Mysql) {
            Ok(_) => panic!("空注册表应返回不支持错误"),
            Err(e) => e,
        };
        assert!(err.contains("暂不支持的数据库类型"), "{err}");
    }

    #[test]
    fn test_default_registry_covers_supported_types() {
        let registry = build_default_registry(std::path::Path::new("."));
        let mut types = registry.supported_types();
        types.sort_by_key(|t| t.as_str());
        // 七种原生适配器（mysql / mariadb / postgresql / sqlite / mssql / doris / greatdb）
        // + 四种 JDBC 方言（oceanbase / dameng8 / kingbase / oracle）；Redis 已迁至「中间件与应用」，
        // 不再是数据源类型（见 build_default_registry 注释）
        let names: Vec<&str> = types.iter().map(|t| t.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "dameng8", "doris", "greatdb", "kingbase", "mariadb", "mssql", "mysql",
                "oceanbase", "oracle", "postgresql", "sqlite"
            ]
        );
        assert!(registry.get_by_str("postgresql").is_ok());
        assert!(registry.get_by_str("oracle").is_ok());
        assert!(registry.get_by_str("kingbase8").is_ok());
        assert!(registry.get_by_str("greatdb").is_ok());
        assert!(registry.get_by_str("redis").is_err());
    }
}
