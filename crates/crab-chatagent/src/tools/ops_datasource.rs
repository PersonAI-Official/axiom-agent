//! 数据库数据源工具模块（运维模式）
//!
//! 对应设计文档 `docs/服务器运维智能体设计文档/04-运维智能体设计.md` §5.2.5b，
//! 提供数据源的查询、新增、连接测试、SQL 执行、表结构/会话/死锁/慢 SQL 排查与指标查询。
//!
//! execSql / killSession / setMaxConnections 的风险分级、人工确认流与审计
//! 全部在 src-tauri 侧 handler 实现内部完成（同 remoteRunCommand 的做法），
//! 本模块只做参数校验与透传；不透传凭证明文，仅传 datasourceId。

use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde::Serialize;
use serde_json::Value;

use crate::handler::{OpsDatasourceAddDto, OpsDatasourceHandler};
use crate::tools::{require_str, ToolBuildContext};

/// 执行器标识
const EXECUTOR_ID: &str = "opsDatasource";

fn to_json_text<T: Serialize>(v: &T) -> String {
    serde_json::to_string_pretty(v).unwrap_or_else(|e| format!("序列化失败: {}", e))
}

// ─── listDatasources ──────────────────────────────────────────

/// 查询数据源列表工具
pub struct ListDatasourcesTool {
    handler: Arc<dyn OpsDatasourceHandler>,
}

impl ListDatasourcesTool {
    pub fn new(handler: Arc<dyn OpsDatasourceHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ListDatasourcesTool {
    fn name(&self) -> &str {
        "listDatasources"
    }

    fn description(&self) -> &str {
        "查询数据库数据源列表与实时状态（名称/类型/地址/库名/标签/连接状态）；了解数据源规模或按标签定位目标数据源时使用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("keyword", "string", Some(false), "按名称/地址/库名过滤"),
            FunctionToolParam::new("tag", "string", Some(false), "按标签过滤"),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let keyword = arguments["keyword"].as_str();
        let tag = arguments["tag"].as_str();

        match self.handler.list_datasources(keyword, tag) {
            Ok(datasources) if datasources.is_empty() => {
                FunctionToolResult::success("无数据源记录", EXECUTOR_ID)
            }
            Ok(datasources) => FunctionToolResult::success(to_json_text(&datasources), EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── getDatasource ────────────────────────────────────────────

/// 查询单个数据源详情工具
pub struct GetDatasourceTool {
    handler: Arc<dyn OpsDatasourceHandler>,
}

impl GetDatasourceTool {
    pub fn new(handler: Arc<dyn OpsDatasourceHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for GetDatasourceTool {
    fn name(&self) -> &str {
        "getDatasource"
    }

    fn description(&self) -> &str {
        "查询单个数据源详情（连接信息、最新指标、最近 SQL 执行记录）"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "datasourceId",
            "string",
            Some(true),
            "数据源 ID",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let datasource_id = match require_str(&arguments, "datasourceId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };

        match self.handler.get_datasource(datasource_id) {
            Ok(Some(detail)) => FunctionToolResult::success(to_json_text(&detail), EXECUTOR_ID),
            Ok(None) => {
                FunctionToolResult::failure(format!("数据源不存在: {}", datasource_id), EXECUTOR_ID)
            }
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── testDatasource ───────────────────────────────────────────

/// 数据源连接测试工具
pub struct TestDatasourceTool {
    handler: Arc<dyn OpsDatasourceHandler>,
}

impl TestDatasourceTool {
    pub fn new(handler: Arc<dyn OpsDatasourceHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for TestDatasourceTool {
    fn name(&self) -> &str {
        "testDatasource"
    }

    fn description(&self) -> &str {
        "对指定数据源发起连接测试，返回连通性与延迟"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "datasourceId",
            "string",
            Some(true),
            "数据源 ID",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let datasource_id = match require_str(&arguments, "datasourceId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };

        match self.handler.test_datasource(datasource_id) {
            Ok(vo) => FunctionToolResult::success(to_json_text(&vo), EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── listTables ───────────────────────────────────────────────

/// 列出数据源表/视图工具
pub struct ListTablesTool {
    handler: Arc<dyn OpsDatasourceHandler>,
}

impl ListTablesTool {
    pub fn new(handler: Arc<dyn OpsDatasourceHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ListTablesTool {
    fn name(&self) -> &str {
        "listTables"
    }

    fn description(&self) -> &str {
        "列出数据源的表/视图清单（名称/类型/估算行数/大小）；Redis 数据源为键空间概览"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "datasourceId",
            "string",
            Some(true),
            "数据源 ID",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let datasource_id = match require_str(&arguments, "datasourceId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };

        match self.handler.list_tables(datasource_id) {
            Ok(tables) if tables.is_empty() => {
                FunctionToolResult::success("该数据源下无表/视图", EXECUTOR_ID)
            }
            Ok(tables) => FunctionToolResult::success(to_json_text(&tables), EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── describeTable ────────────────────────────────────────────

/// 查看表结构工具
pub struct DescribeTableTool {
    handler: Arc<dyn OpsDatasourceHandler>,
}

impl DescribeTableTool {
    pub fn new(handler: Arc<dyn OpsDatasourceHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for DescribeTableTool {
    fn name(&self) -> &str {
        "describeTable"
    }

    fn description(&self) -> &str {
        "查看指定表的列结构（列名/类型/可空/主键/默认值/注释）；Redis 数据源为键类型"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("datasourceId", "string", Some(true), "数据源 ID"),
            FunctionToolParam::new("table", "string", Some(true), "表名"),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let datasource_id = match require_str(&arguments, "datasourceId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let table = match require_str(&arguments, "table", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };

        match self.handler.describe_table(datasource_id, table) {
            Ok(columns) if columns.is_empty() => {
                FunctionToolResult::failure(format!("表不存在或无列定义: {}", table), EXECUTOR_ID)
            }
            Ok(columns) => FunctionToolResult::success(to_json_text(&columns), EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── listSessions ─────────────────────────────────────────────

/// 查询数据库会话列表工具
pub struct ListSessionsTool {
    handler: Arc<dyn OpsDatasourceHandler>,
}

impl ListSessionsTool {
    pub fn new(handler: Arc<dyn OpsDatasourceHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ListSessionsTool {
    fn name(&self) -> &str {
        "listSessions"
    }

    fn description(&self) -> &str {
        "查询数据源当前会话/连接列表（线程 ID、用户、客户端、状态、执行中的 SQL）；排查连接占用或长查询时使用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("datasourceId", "string", Some(true), "数据源 ID"),
            FunctionToolParam::new(
                "state",
                "string",
                Some(false),
                "按状态过滤（如 active / idle / Sleep）",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let datasource_id = match require_str(&arguments, "datasourceId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let state = arguments["state"].as_str();

        match self.handler.list_sessions(datasource_id, state) {
            Ok(sessions) if sessions.is_empty() => {
                FunctionToolResult::success("当前无匹配会话", EXECUTOR_ID)
            }
            Ok(sessions) => FunctionToolResult::success(to_json_text(&sessions), EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── queryDeadlocks ───────────────────────────────────────────

/// 查询死锁与锁等待工具
pub struct QueryDeadlocksTool {
    handler: Arc<dyn OpsDatasourceHandler>,
}

impl QueryDeadlocksTool {
    pub fn new(handler: Arc<dyn OpsDatasourceHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for QueryDeadlocksTool {
    fn name(&self) -> &str {
        "queryDeadlocks"
    }

    fn description(&self) -> &str {
        "查询数据源当前死锁与锁等待（等待方/阻塞方会话、等待时长、执行中的 SQL）；Redis 数据源不支持"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "datasourceId",
            "string",
            Some(true),
            "数据源 ID",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let datasource_id = match require_str(&arguments, "datasourceId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };

        match self.handler.query_deadlocks(datasource_id) {
            Ok(deadlocks) if deadlocks.is_empty() => {
                FunctionToolResult::success("当前无死锁与锁等待", EXECUTOR_ID)
            }
            Ok(deadlocks) => FunctionToolResult::success(to_json_text(&deadlocks), EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── querySlowSql ─────────────────────────────────────────────

/// 查询慢 SQL 排行工具
pub struct QuerySlowSqlTool {
    handler: Arc<dyn OpsDatasourceHandler>,
}

impl QuerySlowSqlTool {
    pub fn new(handler: Arc<dyn OpsDatasourceHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for QuerySlowSqlTool {
    fn name(&self) -> &str {
        "querySlowSql"
    }

    fn description(&self) -> &str {
        "查询数据源慢 SQL 排行（按累计耗时降序，含执行次数/平均耗时/扫描行数）；Redis 数据源取 SLOWLOG"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("datasourceId", "string", Some(true), "数据源 ID"),
            FunctionToolParam::new("topN", "integer", Some(false), "返回条数，默认 10"),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let datasource_id = match require_str(&arguments, "datasourceId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let top_n = arguments["topN"].as_i64();

        match self.handler.query_slow_sql(datasource_id, top_n) {
            Ok(slow_sql) if slow_sql.is_empty() => {
                FunctionToolResult::success("无慢 SQL 记录", EXECUTOR_ID)
            }
            Ok(slow_sql) => FunctionToolResult::success(to_json_text(&slow_sql), EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── queryDatasourceMetrics ──────────────────────────────────

/// 查询数据源指标序列工具
pub struct QueryDatasourceMetricsTool {
    handler: Arc<dyn OpsDatasourceHandler>,
}

impl QueryDatasourceMetricsTool {
    pub fn new(handler: Arc<dyn OpsDatasourceHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for QueryDatasourceMetricsTool {
    fn name(&self) -> &str {
        "queryDatasourceMetrics"
    }

    fn description(&self) -> &str {
        "查询指定数据源的指标采样序列（连接与会话/QPS/TPS/慢查询/锁与死锁/缓存命中率/复制延迟/容量/错误率七大类）"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("datasourceId", "string", Some(true), "数据源 ID"),
            FunctionToolParam::new(
                "metric",
                "string",
                Some(false),
                "指标列名过滤（如 qps / conn_used_pct / slow_queries / deadlocks），缺省返回全量列",
            ),
            FunctionToolParam::new(
                "minutes",
                "integer",
                Some(false),
                "回看时长（分钟），缺省由后端按默认窗口处理",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let datasource_id = match require_str(&arguments, "datasourceId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let metric = arguments["metric"].as_str();
        let minutes = arguments["minutes"].as_i64();

        match self.handler.query_metrics(datasource_id, metric, minutes) {
            Ok(samples) if samples.is_empty() => {
                FunctionToolResult::success("该时间窗口内无指标采样", EXECUTOR_ID)
            }
            Ok(samples) => FunctionToolResult::success(to_json_text(&samples), EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── execSql ──────────────────────────────────────────────────

/// 执行 SQL 工具
///
/// 风险分级（只读/写/DDL 三档）、人工确认流与审计落库在 src-tauri 侧
/// handler 实现内部完成（仿 remoteRunCommand），本工具只做参数校验与透传。
pub struct ExecSqlTool {
    handler: Arc<dyn OpsDatasourceHandler>,
}

impl ExecSqlTool {
    pub fn new(handler: Arc<dyn OpsDatasourceHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ExecSqlTool {
    fn name(&self) -> &str {
        "execSql"
    }

    fn description(&self) -> &str {
        "在指定数据源执行 SQL（Redis 数据源为命令执行）；只读查询直接执行，写操作/DDL 按风险分级进入人工确认，全量审计"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("datasourceId", "string", Some(true), "数据源 ID"),
            FunctionToolParam::new(
                "database",
                "string",
                Some(false),
                "目标库名，缺省用数据源配置的库",
            ),
            FunctionToolParam::new(
                "sql",
                "string",
                Some(true),
                "要执行的 SQL（单条，禁止多语句拼接）",
            ),
            FunctionToolParam::new(
                "intent",
                "string",
                Some(false),
                "操作意图说明，写入审计与确认卡片",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let datasource_id = match require_str(&arguments, "datasourceId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let sql = match require_str(&arguments, "sql", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let database = arguments["database"].as_str();
        let intent = arguments["intent"].as_str();

        match self.handler.exec_sql(datasource_id, database, sql, intent) {
            Ok(result) => FunctionToolResult::success(to_json_text(&result), EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── killSession ──────────────────────────────────────────────

/// 终止数据库会话工具
///
/// 高危操作，确认流与审计在 src-tauri 侧 handler 实现内部完成。
pub struct KillSessionTool {
    handler: Arc<dyn OpsDatasourceHandler>,
}

impl KillSessionTool {
    pub fn new(handler: Arc<dyn OpsDatasourceHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for KillSessionTool {
    fn name(&self) -> &str {
        "killSession"
    }

    fn description(&self) -> &str {
        "终止指定数据库会话/执行线程（MySQL KILL / PG pg_terminate_backend / Redis CLIENT KILL）；高危操作，需人工确认；Redis 以外可仅终止当前查询"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("datasourceId", "string", Some(true), "数据源 ID"),
            FunctionToolParam::new(
                "sessionId",
                "string",
                Some(true),
                "会话/线程 ID（取自 listSessions 的 sessionId）",
            ),
            FunctionToolParam::new(
                "killQuery",
                "boolean",
                Some(false),
                "true 时仅终止当前查询（KILL QUERY / pg_cancel_backend），缺省终止整个会话",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let datasource_id = match require_str(&arguments, "datasourceId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let session_id = match require_str(&arguments, "sessionId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let kill_query = arguments["killQuery"].as_bool();

        match self
            .handler
            .kill_session(datasource_id, session_id, kill_query)
        {
            Ok(result) => FunctionToolResult::success(to_json_text(&result), EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── setMaxConnections ────────────────────────────────────────

/// 设置最大连接数工具
///
/// 高危操作，确认流与审计在 src-tauri 侧 handler 实现内部完成。
pub struct SetMaxConnectionsTool {
    handler: Arc<dyn OpsDatasourceHandler>,
}

impl SetMaxConnectionsTool {
    pub fn new(handler: Arc<dyn OpsDatasourceHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for SetMaxConnectionsTool {
    fn name(&self) -> &str {
        "setMaxConnections"
    }

    fn description(&self) -> &str {
        "运行期调整数据源最大连接数（MySQL SET GLOBAL / PG ALTER SYSTEM，重启后是否生效以后端返回为准）；高危操作，需人工确认；Redis 数据源不支持"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("datasourceId", "string", Some(true), "数据源 ID"),
            FunctionToolParam::new("maxConnections", "integer", Some(true), "最大连接数目标值"),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let datasource_id = match require_str(&arguments, "datasourceId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let max_connections = match arguments["maxConnections"].as_i64() {
            Some(n) if n > 0 => n,
            _ => {
                return FunctionToolResult::failure(
                    "Missing required parameter: maxConnections（正整数）",
                    EXECUTOR_ID,
                )
            }
        };

        match self
            .handler
            .set_max_connections(datasource_id, max_connections)
        {
            Ok(result) => FunctionToolResult::success(to_json_text(&result), EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── addDatasource ───────────────────────────────────────────

/// 新增数据源资产工具
pub struct AddDatasourceTool {
    handler: Arc<dyn OpsDatasourceHandler>,
}

impl AddDatasourceTool {
    pub fn new(handler: Arc<dyn OpsDatasourceHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for AddDatasourceTool {
    fn name(&self) -> &str {
        "addDatasource"
    }

    fn description(&self) -> &str {
        "新增数据库数据源资产（凭证加密入库、不回显；写入后自动做连接测试并回写状态）"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("name", "string", Some(true), "数据源名"),
            FunctionToolParam::new(
                "dbType",
                "string",
                Some(true),
                "数据库类型：mysql / mariadb / postgresql / sqlite / mssql / redis",
            ),
            FunctionToolParam::new(
                "host",
                "string",
                Some(true),
                "连接地址（sqlite 为文件路径）",
            ),
            FunctionToolParam::new(
                "port",
                "integer",
                Some(false),
                "端口（缺省按数据库类型默认端口；sqlite 为 0）",
            ),
            FunctionToolParam::new(
                "database",
                "string",
                Some(false),
                "库名（sqlite 为文件路径；redis 为 db 序号 0-15）",
            ),
            FunctionToolParam::new("username", "string", Some(false), "登录用户"),
            FunctionToolParam::new(
                "authType",
                "string",
                Some(false),
                "认证方式：password / ssl_client_cert / no_auth（缺省 password）",
            ),
            FunctionToolParam::new(
                "credential",
                "string",
                Some(false),
                "明文凭证（password / ssl_client_cert 认证时必填，no_auth 时可空）；加密后入库，不回显",
            ),
            FunctionToolParam::new(
                "sslMode",
                "string",
                Some(false),
                "SSL 模式：disabled / prefer / require / verify_ca / verify_full（缺省 disabled）",
            ),
            FunctionToolParam::new(
                "driverParams",
                "string",
                Some(false),
                "驱动参数 JSON 字符串",
            ),
            FunctionToolParam::new("tags", "string", Some(false), "标签，逗号分隔"),
            FunctionToolParam::new("location", "string", Some(false), "机房/位置"),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let name = match require_str(&arguments, "name", EXECUTOR_ID) {
            Ok(s) => s.to_string(),
            Err(e) => return e,
        };
        let db_type = match require_str(&arguments, "dbType", EXECUTOR_ID) {
            Ok(s) => s.to_string(),
            Err(e) => return e,
        };
        let host = match require_str(&arguments, "host", EXECUTOR_ID) {
            Ok(s) => s.to_string(),
            Err(e) => return e,
        };
        let opt_str = |key: &str| {
            arguments[key]
                .as_str()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        };
        let port = arguments["port"].as_u64().map(|p| p as u16);
        let auth_type = opt_str("authType").unwrap_or_else(|| "password".to_string());
        let credential = opt_str("credential").unwrap_or_default();
        if auth_type == "password" && credential.is_empty() {
            return FunctionToolResult::failure(
                "Missing required parameter: credential（password 认证时必填）",
                EXECUTOR_ID,
            );
        }

        let request = OpsDatasourceAddDto {
            name,
            db_type,
            host,
            port,
            database: opt_str("database"),
            username: opt_str("username"),
            auth_type: Some(auth_type),
            credential,
            ssl_mode: opt_str("sslMode"),
            driver_params: opt_str("driverParams"),
            tags: opt_str("tags"),
            location: opt_str("location"),
            group_id: None,
        };

        match self.handler.add_datasource(request) {
            Ok(id) => FunctionToolResult::success(
                format!("数据源已新增，ID: {}（后台自动连接测试中）", id),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── updateDatasource ────────────────────────────────────────

/// 修改数据源资产信息工具
pub struct UpdateDatasourceTool {
    handler: Arc<dyn OpsDatasourceHandler>,
}

impl UpdateDatasourceTool {
    pub fn new(handler: Arc<dyn OpsDatasourceHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for UpdateDatasourceTool {
    fn name(&self) -> &str {
        "updateDatasource"
    }

    fn description(&self) -> &str {
        "修改数据源资产信息（标签、位置、连接参数、凭证等）；不影响数据库本身；credential 留空表示保留原凭证"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("datasourceId", "string", Some(true), "数据源 ID"),
            FunctionToolParam::new(
                "fields",
                "object",
                Some(true),
                "待更新字段（name/dbType/host/port/database/username/authType/credential/sslMode/driverParams/tags/location）；credential 留空表示保留原凭证；tags 为逗号分隔字符串或字符串数组",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let datasource_id = match require_str(&arguments, "datasourceId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let fields = match arguments.get("fields").filter(|v| v.is_object()) {
            Some(v) => v.clone(),
            None => {
                return FunctionToolResult::failure(
                    "Missing required parameter: fields（object）",
                    EXECUTOR_ID,
                )
            }
        };

        match self.handler.update_datasource(datasource_id, fields) {
            Ok(()) => FunctionToolResult::success(
                format!("数据源 {} 更新成功", datasource_id),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── 工具构建 ────────────────────────────────────────────────

/// 构建数据库数据源分类的全部工具；handler 缺失时返回空（分类由外层隐藏）
pub fn build_ops_datasource_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    match &ctx.ops_datasource_handler {
        Some(handler) => vec![
            Arc::new(ListDatasourcesTool::new(handler.clone())),
            Arc::new(GetDatasourceTool::new(handler.clone())),
            Arc::new(AddDatasourceTool::new(handler.clone())),
            Arc::new(UpdateDatasourceTool::new(handler.clone())),
            Arc::new(TestDatasourceTool::new(handler.clone())),
            Arc::new(ListTablesTool::new(handler.clone())),
            Arc::new(DescribeTableTool::new(handler.clone())),
            Arc::new(ListSessionsTool::new(handler.clone())),
            Arc::new(QueryDeadlocksTool::new(handler.clone())),
            Arc::new(QuerySlowSqlTool::new(handler.clone())),
            Arc::new(QueryDatasourceMetricsTool::new(handler.clone())),
            Arc::new(ExecSqlTool::new(handler.clone())),
            Arc::new(KillSessionTool::new(handler.clone())),
            Arc::new(SetMaxConnectionsTool::new(handler.clone())),
        ],
        None => vec![],
    }
}
