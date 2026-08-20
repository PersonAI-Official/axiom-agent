//! 数据库数据源 Handler 的 src-tauri 侧实现（04-运维智能体设计 §5.2.5b）
//!
//! 实现 crab-chatagent `handler::ops` 的 [`OpsDatasourceHandler`] trait（14 个工具方法）：
//! - 资产写入（addDatasource / updateDatasource）：注册表校验 db_type → 凭证 AES-GCM
//!   加密入库（更新时留空保留原密文）→ 新增后后台自动连接测试回写状态、更新后断开缓存
//!   连接强制重连（同 datasource_add / datasource_update 命令）
//! - 只读工具（list / get / test / listTables / describeTable / listSessions /
//!   queryDeadlocks / querySlowSql / queryDatasourceMetrics）直读 mapper / 连接池，返回脱敏 VO；
//!   触达数据源连接的只读工具写 `ops_sql_exec_record` 审计（status success/failed）
//! - 写工具（execSql / killSession / setMaxConnections）走 §10.4 五步安全链路：
//!   风险判定（killSession / setMaxConnections 固定高危）→ 确认等级（`db_needs_confirm`，
//!   per-tool `toolPermissions.execSql.confirmLevel` 优先、回退 `opsDbConfirmLevel`）
//!   → 无人值守高危拒绝（`should_reject_in_db_auto_flow`，阈值随 `opsDbAutoHandle`）→ `ops_db_command_*` 确认流
//!   （DbConfirmManager 推送前端 + `persist_event` 持久化 event_record）→ 执行 + 审计
//!
//! 所有方法为 sync 签名，内部经 `super::block_on_async` 桥接 async mapper 与连接池；
//! 变更/执行类方法先 `authorize_datasource_id` 校验会话数据源白名单（§10.6）；
//! listDatasources / getDatasource / testDatasource 等查询类方法不校验。
//! 凭证解密只在连接池建连瞬间完成，本层不透传凭证明文。

use std::sync::Arc;
use std::time::Instant;

use serde_json::{json, Value};

use crab_chatagent::handler::{
    OpsColumnInfoVo, OpsDatasourceAddDto, OpsDatasourceDetailVo, OpsDatasourceHandler,
    OpsDatasourceMetricSampleVo, OpsDatasourceVo, OpsDbSessionVo, OpsDeadlockInfoVo,
    OpsSlowSqlVo, OpsSqlRecordBriefVo, OpsSqlResultVo, OpsTableInfoVo, OpsTestConnectionVo,
};
use crab_storage::{
    OpsDatasourceFilter, OpsDatasourceMetricPo, OpsDatasourcePo, OpsSqlExecQueryFilter,
};

use super::block_on_async;
use super::shared::{
    OpsDatasourceDeps, OpsSharedDeps, OpsSqlExecEntry, AUDIT_BLOCKED, AUDIT_CANCELLED,
    AUDIT_FAILED, AUDIT_SUCCESS, LEVEL_HIGH,
};
use super::utils::{command_event_payload, now_string, truncate_chars};
use crate::config::credential_crypto;
use crate::config::db_adapter::{DatasourceConfig, DbRow, DbType, DbValue};
use crate::config::db_confirm::{
    ConfirmOutcome, DbConfirmManager, OPS_DB_EVENT_CANCELLED, OPS_DB_EVENT_CONFIRMED,
    OPS_DB_EVENT_FINISHED, OPS_DB_EVENT_PENDING,
};
use crate::config::db_sql_risk_judge::{
    DbSqlRiskJudge, DbSqlVerdict, SQL_TYPE_OTHER, SQL_TYPE_REDIS_COMMAND, SQL_TYPE_SELECT,
};
use crate::config::ops_command_risk_judge::LEVEL_SAFE;
use crate::config::time_format::local_time;

/// 数据源指标列名清单（queryDatasourceMetrics 的 metric 过滤校验用）
use crab_storage::mapper::ops_datasource_metric::DATASOURCE_METRIC_COLUMNS;

/// 慢 SQL / 死锁 / 会话结果集截断上限
const META_QUERY_MAX_ROWS: usize = 1000;
/// setMaxConnections 允许的最大目标值（防误填天文数字）
const MAX_CONNECTIONS_CEIL: i64 = 1_000_000;

// ─── PO / 值转换 ─────────────────────────────────────────────

/// `OpsDatasourcePo` → 列表/详情 VO（VO 无凭证字段，天然脱敏）
fn datasource_po_to_vo(po: &OpsDatasourcePo) -> OpsDatasourceVo {
    OpsDatasourceVo {
        id: po.id.clone(),
        name: po.name.clone(),
        db_type: po.db_type.clone(),
        host: po.host.clone(),
        port: po.port.clamp(0, 65535) as u16,
        database: po.database.clone(),
        username: po.username.clone(),
        auth_type: po.auth_type.clone(),
        ssl_mode: po.ssl_mode.clone(),
        tags: po
            .tags
            .split(',')
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect(),
        location: if po.location.is_empty() {
            None
        } else {
            Some(po.location.clone())
        },
        group_id: if po.group_id.is_empty() {
            None
        } else {
            Some(po.group_id.clone())
        },
        status: po.status.clone(),
        last_connected_at: po.last_connected_at.as_deref().map(|t| local_time(Some(t))),
    }
}

/// 指标明细 PO → 采样 VO；`only` 指定时仅保留该指标列（其余 None），
/// datasource_id / timestamp / connected 始终保留
fn metric_po_to_vo(po: &OpsDatasourceMetricPo, only: Option<&str>) -> OpsDatasourceMetricSampleVo {
    let pick = |name: &str, v: f64| match only {
        Some(o) if o != name => None,
        _ => Some(v),
    };
    let pick_i = |name: &str, v: i64| pick(name, v as f64);
    OpsDatasourceMetricSampleVo {
        datasource_id: po.datasource_id.clone(),
        timestamp: local_time(po.create_time.as_deref()),
        connected: po.connected != 0,
        latency_ms: if only.is_some() {
            None
        } else {
            Some(po.latency_ms)
        },
        active_conns: pick_i("active_conns", po.active_conns),
        max_conns: pick_i("max_conns", po.max_conns),
        conn_used_pct: pick("conn_used_pct", po.conn_used_pct),
        max_used_conns: pick_i("max_used_conns", po.max_used_conns),
        threads_running: pick_i("threads_running", po.threads_running),
        threads_connected: pick_i("threads_connected", po.threads_connected),
        threads_created: pick_i("threads_created", po.threads_created),
        sleep_conns: pick_i("sleep_conns", po.sleep_conns),
        aborted_conns: pick_i("aborted_conns", po.aborted_conns),
        long_running_queries: pick_i("long_running_queries", po.long_running_queries),
        long_running_txs: pick_i("long_running_txs", po.long_running_txs),
        qps: pick("qps", po.qps),
        qps_select: pick("qps_select", po.qps_select),
        qps_insert: pick("qps_insert", po.qps_insert),
        qps_update: pick("qps_update", po.qps_update),
        qps_delete: pick("qps_delete", po.qps_delete),
        qps_commit: pick("qps_commit", po.qps_commit),
        tps: pick("tps", po.tps),
        slow_queries: pick_i("slow_queries", po.slow_queries),
        slow_query_rate: pick("slow_query_rate", po.slow_query_rate),
        select_scan: pick_i("select_scan", po.select_scan),
        full_join_scan: pick_i("full_join_scan", po.full_join_scan),
        tmp_disk_tables: pick_i("tmp_disk_tables", po.tmp_disk_tables),
        sort_merge_passes: pick_i("sort_merge_passes", po.sort_merge_passes),
        row_lock_waits: pick_i("row_lock_waits", po.row_lock_waits),
        row_lock_wait_us: pick("row_lock_wait_us", po.row_lock_wait_us),
        table_lock_waits: pick_i("table_lock_waits", po.table_lock_waits),
        deadlocks: pick_i("deadlocks", po.deadlocks),
        blocking_sessions: pick_i("blocking_sessions", po.blocking_sessions),
        buffer_pool_hit_ratio: pick("buffer_pool_hit_ratio", po.buffer_pool_hit_ratio),
        buffer_pool_used_pct: pick("buffer_pool_used_pct", po.buffer_pool_used_pct),
        dirty_page_pct: pick("dirty_page_pct", po.dirty_page_pct),
        repl_io_running: pick_i("repl_io_running", po.repl_io_running),
        repl_sql_running: pick_i("repl_sql_running", po.repl_sql_running),
        repl_lag_sec: pick_i("repl_lag_sec", po.repl_lag_sec),
        relay_log_pending: pick_i("relay_log_pending", po.relay_log_pending),
        data_size_mb: pick("data_size_mb", po.data_size_mb),
        index_size_mb: pick("index_size_mb", po.index_size_mb),
        data_free_mb: pick("data_free_mb", po.data_free_mb),
        log_size_mb: pick("log_size_mb", po.log_size_mb),
        connection_errors: pick_i("connection_errors", po.connection_errors),
        rollback_rate: pick("rollback_rate", po.rollback_rate),
        open_tables: pick_i("open_tables", po.open_tables),
        extra_json: if only.is_some() {
            None
        } else {
            po.extra_json.clone()
        },
    }
}

/// `OpsDatasourcePo` → 连接池/适配器用的 `DatasourceConfig`（凭证保持密文，
/// 明文仅由连接池在建连瞬间解密填充，同 commands/datasource.rs 的凭证流）
fn to_datasource_config(ds: &OpsDatasourcePo) -> Result<DatasourceConfig, String> {
    let db_type = DbType::from_str(&ds.db_type)
        .ok_or_else(|| format!("暂不支持的数据库类型: {}", ds.db_type))?;
    Ok(DatasourceConfig {
        id: ds.id.clone(),
        db_type,
        host: ds.host.clone(),
        port: ds.port.clamp(0, 65535) as u16,
        database: ds.database.clone(),
        username: ds.username.clone(),
        credential: String::new(),
        credential_encrypted: ds.credential_encrypted.clone().unwrap_or_default(),
        ssl_mode: ds.ssl_mode.clone(),
        driver_params: ds.driver_params.clone(),
    })
}

/// DbValue → JSON（结果集透传；二进制以 hex 摘要字符串化）
fn db_value_to_json(v: &DbValue) -> Value {
    match v {
        DbValue::Null => Value::Null,
        DbValue::Bool(b) => json!(b),
        DbValue::Int(i) => json!(i),
        DbValue::Float(f) => json!(f),
        DbValue::Text(s) => json!(s),
        DbValue::Bytes(_) => json!(v.to_display_string()),
    }
}

/// 按列名候选清单取展示值（NULL 视为缺失）
fn row_get(row: &DbRow, names: &[&str]) -> Option<String> {
    names
        .iter()
        .find_map(|n| row.get(n))
        .map(|v| v.to_display_string())
        .filter(|s| s != "NULL")
}

/// Redis 命令文本分词（支持单/双引号包裹含空格的参数；同 commands/datasource.rs）
fn split_redis_command(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    for c in input.chars() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                } else {
                    cur.push(c);
                }
            }
            None => match c {
                '\'' | '"' => quote = Some(c),
                c if c.is_whitespace() => {
                    if !cur.is_empty() {
                        tokens.push(std::mem::take(&mut cur));
                    }
                }
                _ => cur.push(c),
            },
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

// ─── Handler ─────────────────────────────────────────────────

pub struct TauriOpsDatasourceHandler {
    deps: Arc<OpsSharedDeps>,
}

impl TauriOpsDatasourceHandler {
    pub fn new(deps: Arc<OpsSharedDeps>) -> Self {
        Self { deps }
    }

    /// 取数据库工具链依赖（未注入返回 Err）
    fn ddeps(&self) -> Result<Arc<OpsDatasourceDeps>, String> {
        self.deps.datasource_deps()
    }

    /// 查询数据源资产，不存在返回 Err
    fn datasource_po(
        &self,
        ddeps: &Arc<OpsDatasourceDeps>,
        datasource_id: &str,
    ) -> Result<OpsDatasourcePo, String> {
        block_on_async(ddeps.ops_datasource_mapper.get_by_id(datasource_id))
            .map_err(|e| format!("查询数据源失败: {e}"))?
            .ok_or_else(|| format!("数据源不存在: {datasource_id}"))
    }

    /// 只读工具审计（触达数据源连接的只读查询：listTables / describeTable /
    /// listSessions / queryDeadlocks / querySlowSql），status success/failed
    fn audit_read(
        &self,
        po: &OpsDatasourcePo,
        sql_text: &str,
        sql_type: &str,
        status: &str,
        output: Option<String>,
        duration_ms: i64,
    ) {
        self.deps.write_sql_exec_record(OpsSqlExecEntry {
            datasource_id: po.id.clone(),
            datasource_name: po.name.clone(),
            database: po.database.clone(),
            sql_text: sql_text.to_string(),
            sql_type: sql_type.to_string(),
            risk: LEVEL_SAFE.to_string(),
            status: status.to_string(),
            rows_affected: None,
            output,
            duration_ms,
            confirmed_by: None,
        });
    }

    /// 写工具确认流 + 审计公共骨架（§10.4 五步安全链路，仿 confirmed_remote_mutation）
    ///
    /// - 无人值守自动化流程高危直接拒绝（blocked 审计）
    /// - 无需确认 → 直接执行（confirmed_by=None）
    /// - 需要确认 → 持久化并注册 `ops_db_command_pending`（DbConfirmManager 推送前端）
    ///   → 等待确认 → 执行（confirmed_by=Some("user")）→ `ops_db_command_finished`；
    ///   取消/超时写 cancelled 审计后返回 Err
    ///
    /// `execute` 闭包负责实际执行与 success/failed 审计。
    fn confirmed_db_mutation(
        &self,
        ddeps: &Arc<OpsDatasourceDeps>,
        po: &OpsDatasourcePo,
        database: &str,
        sql: &str,
        verdict: &DbSqlVerdict,
        intent: Option<&str>,
        tool_label: &str,
        execute: impl FnOnce(Option<String>) -> Result<OpsSqlResultVo, String>,
    ) -> Result<OpsSqlResultVo, String> {
        // 1. 无人值守自动化流程（agent-auto / agent-report）无人工参与：超过执行等级限制的直接拒绝
        //    （限制值随数据源独立开关 opsDbAutoHandle 状态分别读 opsDbFixRejectLevel（缺省 high）/
        //    opsDbAnalyzeRejectLevel（缺省 medium），配置值为允许自动执行的最高等级）
        if self.deps.should_reject_in_db_auto_flow(&verdict.level) {
            let reason = format!(
                "SQL 风险等级为{}（{}），无人值守自动化流程拒绝执行，请在结论中给出手动处理建议",
                verdict.level, verdict.explanation
            );
            self.deps.write_sql_exec_record(OpsSqlExecEntry {
                datasource_id: po.id.clone(),
                datasource_name: po.name.clone(),
                database: database.to_string(),
                sql_text: sql.to_string(),
                sql_type: verdict.sql_type.clone(),
                risk: verdict.level.clone(),
                status: AUDIT_BLOCKED.to_string(),
                rows_affected: None,
                output: Some(reason.clone()),
                duration_ms: 0,
                confirmed_by: None,
            });
            return Err(reason);
        }

        // 2. 无需确认 → 直接执行
        if !self
            .deps
            .db_needs_confirm(&verdict.sql_type, &verdict.level)
        {
            return execute(None);
        }

        // 3. 需要确认：持久化 pending 事件 + 注册待确认（前端推送由 DbConfirmManager 自带 sink 完成）
        let message_id = uuid::Uuid::new_v4().to_string();
        let pending = json!({
            "messageId": message_id,
            "datasourceId": po.id,
            "datasourceName": po.name,
            "database": database,
            "sql": sql,
            "sqlType": verdict.sql_type,
            "risk": verdict.level,
            "explanation": verdict.explanation,
            "intent": intent,
            "tool": tool_label,
        });
        self.deps.persist_event(
            OPS_DB_EVENT_PENDING,
            &command_event_payload(pending.clone(), &verdict.level, "confirm", None),
        );
        let rx = ddeps
            .db_confirm_manager
            .register(&message_id, &po.id, sql, &verdict.level);
        let outcome = block_on_async(DbConfirmManager::wait(rx));

        match outcome {
            ConfirmOutcome::Confirmed => {
                self.deps.persist_event(
                    OPS_DB_EVENT_CONFIRMED,
                    &command_event_payload(
                        json!({
                            "messageId": message_id,
                            "datasourceId": po.id,
                            "sql": sql,
                        }),
                        &verdict.level,
                        "confirm",
                        None,
                    ),
                );
                let result = execute(Some("user".to_string()));
                // 完成事件：推送前端（DbConfirmManager）+ 持久化（event_record）
                let (status, output, rows_affected, duration_ms) = match &result {
                    Ok(vo) => (
                        if vo.success { "success" } else { "failed" }.to_string(),
                        vo.message.clone().or_else(|| vo.error.clone()),
                        vo.rows_affected,
                        vo.duration_ms.map(|d| d as i64),
                    ),
                    Err(e) => ("failed".to_string(), Some(e.clone()), None, None),
                };
                let finished = command_event_payload(
                    json!({
                        "messageId": message_id,
                        "datasourceId": po.id,
                        "sql": sql,
                        "sqlType": verdict.sql_type,
                        "status": status,
                        "output": output,
                        "rowsAffected": rows_affected,
                        "duration": duration_ms,
                    }),
                    &verdict.level,
                    "confirm",
                    None,
                );
                ddeps.db_confirm_manager.emit_finished(finished.clone());
                self.deps.persist_event(OPS_DB_EVENT_FINISHED, &finished);
                result
            }
            outcome => {
                let (reason, strategy) = match outcome {
                    ConfirmOutcome::Cancelled { reason } => (
                        match reason {
                            Some(r) if !r.trim().is_empty() => {
                                format!("操作失败，原因：{}", r.trim())
                            }
                            _ => "用户取消，操作未执行".to_string(),
                        },
                        "cancel",
                    ),
                    _ => ("确认超时自动取消，操作未执行".to_string(), "cancel"),
                };
                self.deps.persist_event(
                    OPS_DB_EVENT_CANCELLED,
                    &command_event_payload(
                        json!({
                            "messageId": message_id,
                            "datasourceId": po.id,
                            "sql": sql,
                            "reason": reason,
                        }),
                        &verdict.level,
                        strategy,
                        Some(&reason),
                    ),
                );
                self.deps.write_sql_exec_record(OpsSqlExecEntry {
                    datasource_id: po.id.clone(),
                    datasource_name: po.name.clone(),
                    database: database.to_string(),
                    sql_text: sql.to_string(),
                    sql_type: verdict.sql_type.clone(),
                    risk: verdict.level.clone(),
                    status: AUDIT_CANCELLED.to_string(),
                    rows_affected: None,
                    output: Some(reason.clone()),
                    duration_ms: 0,
                    confirmed_by: None,
                });
                Err(reason)
            }
        }
    }

    /// 实际执行 SQL 并组装结果 + 写审计（直跑与确认后执行共用，仿 commands/datasource.rs）
    fn do_exec_sql(
        &self,
        ddeps: &Arc<OpsDatasourceDeps>,
        po: &OpsDatasourcePo,
        cfg: &DatasourceConfig,
        database: &str,
        sql: &str,
        verdict: &DbSqlVerdict,
        confirmed_by: Option<String>,
    ) -> Result<OpsSqlResultVo, String> {
        let max_rows = self.deps.db_query_max_rows();
        // Redis：sql 拆为命令名 + 参数数组（redis 驱动本身参数化，禁止命令字符串拼接，§7.3）
        let (exec_sql, params): (String, Vec<DbValue>) = if cfg.db_type == DbType::Redis {
            let tokens = split_redis_command(sql);
            let command = tokens.first().cloned().unwrap_or_default();
            let args = tokens[1..]
                .iter()
                .map(|a| DbValue::Text(a.clone()))
                .collect();
            (command, args)
        } else {
            (sql.to_string(), Vec::new())
        };

        let started = Instant::now();
        match block_on_async(
            ddeps
                .datasource_pool
                .exec_sql(cfg, &exec_sql, &params, max_rows),
        ) {
            Ok(outcome) => {
                let duration = outcome.duration_ms as i64;
                if let Some(exec) = outcome.exec {
                    let affected = exec.affected_rows as i64;
                    self.deps.write_sql_exec_record(OpsSqlExecEntry {
                        datasource_id: po.id.clone(),
                        datasource_name: po.name.clone(),
                        database: database.to_string(),
                        sql_text: sql.to_string(),
                        sql_type: verdict.sql_type.clone(),
                        risk: verdict.level.clone(),
                        status: AUDIT_SUCCESS.to_string(),
                        rows_affected: Some(affected),
                        output: Some(format!("影响行数: {affected}")),
                        duration_ms: duration,
                        confirmed_by,
                    });
                    Ok(OpsSqlResultVo {
                        success: true,
                        sql_type: verdict.sql_type.clone(),
                        risk: Some(verdict.level.clone()),
                        explanation: Some(verdict.explanation.clone()),
                        columns: Vec::new(),
                        rows: Vec::new(),
                        rows_affected: Some(affected),
                        truncated: false,
                        duration_ms: Some(outcome.duration_ms),
                        message: Some(format!("影响行数: {affected}")),
                        error: None,
                    })
                } else {
                    let columns: Vec<String> = outcome
                        .rows
                        .first()
                        .map(|r| r.columns.clone())
                        .unwrap_or_default();
                    let truncated = outcome.rows.len() >= max_rows;
                    let total = outcome.rows.len() as i64;
                    let rows: Vec<Vec<Value>> = outcome
                        .rows
                        .iter()
                        .map(|r| r.values.iter().map(db_value_to_json).collect())
                        .collect();
                    let output = format!(
                        "返回 {total} 行{}",
                        if truncated { "（已截断）" } else { "" }
                    );
                    self.deps.write_sql_exec_record(OpsSqlExecEntry {
                        datasource_id: po.id.clone(),
                        datasource_name: po.name.clone(),
                        database: database.to_string(),
                        sql_text: sql.to_string(),
                        sql_type: verdict.sql_type.clone(),
                        risk: verdict.level.clone(),
                        status: AUDIT_SUCCESS.to_string(),
                        rows_affected: Some(total),
                        output: Some(output),
                        duration_ms: duration,
                        confirmed_by,
                    });
                    Ok(OpsSqlResultVo {
                        success: true,
                        sql_type: verdict.sql_type.clone(),
                        risk: Some(verdict.level.clone()),
                        explanation: Some(verdict.explanation.clone()),
                        columns,
                        rows,
                        rows_affected: None,
                        truncated,
                        duration_ms: Some(outcome.duration_ms),
                        message: None,
                        error: None,
                    })
                }
            }
            Err(e) => {
                let duration = started.elapsed().as_millis() as i64;
                self.deps.write_sql_exec_record(OpsSqlExecEntry {
                    datasource_id: po.id.clone(),
                    datasource_name: po.name.clone(),
                    database: database.to_string(),
                    sql_text: sql.to_string(),
                    sql_type: verdict.sql_type.clone(),
                    risk: verdict.level.clone(),
                    status: AUDIT_FAILED.to_string(),
                    rows_affected: None,
                    output: Some(e.clone()),
                    duration_ms: duration,
                    confirmed_by,
                });
                Ok(OpsSqlResultVo {
                    success: false,
                    sql_type: verdict.sql_type.clone(),
                    risk: Some(verdict.level.clone()),
                    explanation: Some(verdict.explanation.clone()),
                    columns: Vec::new(),
                    rows: Vec::new(),
                    rows_affected: None,
                    truncated: false,
                    duration_ms: Some(duration as u64),
                    message: None,
                    error: Some(e),
                })
            }
        }
    }
}

impl OpsDatasourceHandler for TauriOpsDatasourceHandler {
    fn add_datasource(&self, request: OpsDatasourceAddDto) -> Result<String, String> {
        let ddeps = self.ddeps()?;
        if request.name.trim().is_empty() {
            return Err("数据源名称不能为空".to_string());
        }
        // db_type 先经注册表校验（同 datasource_add 命令：未注册类型拒绝入库）
        let adapter = ddeps
            .db_adapter_registry
            .get_by_str(&request.db_type)
            .map_err(|e| e.to_string())?;
        if request.db_type != "sqlite" && request.host.trim().is_empty() {
            return Err("连接地址不能为空".to_string());
        }

        let auth_type = request
            .auth_type
            .filter(|a| !a.trim().is_empty())
            .unwrap_or_else(|| "password".to_string());
        // 凭证加密后入库（no_auth / 空凭证不加密；同 datasource_add 命令的凭证流）
        let credential_encrypted = if auth_type == "no_auth" || request.credential.is_empty() {
            None
        } else {
            Some(
                credential_crypto::encrypt(&self.deps.data_dir, &request.credential)
                    .map_err(|e| format!("凭证加密失败: {e}"))?,
            )
        };

        let now = now_string();
        let datasource_id = uuid::Uuid::new_v4().to_string();
        let po = OpsDatasourcePo {
            id: datasource_id.clone(),
            name: request.name.trim().to_string(),
            db_type: adapter.db_type().as_str().to_string(),
            host: request.host.trim().to_string(),
            port: request
                .port
                .map(|p| p as i64)
                .unwrap_or_else(|| adapter.default_port() as i64),
            database: request.database.unwrap_or_default(),
            username: request.username.unwrap_or_default(),
            auth_type,
            credential_encrypted,
            ssl_mode: request
                .ssl_mode
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "disabled".to_string()),
            driver_params: request.driver_params.unwrap_or_default(),
            tags: request.tags.unwrap_or_default(),
            location: request.location.unwrap_or_default(),
            status: "offline".to_string(),
            last_connected_at: None,
            group_id: request.group_id.unwrap_or_default(),
            create_time: Some(now.clone()),
            update_time: Some(now),
        };
        block_on_async(ddeps.ops_datasource_mapper.insert(&po))
            .map_err(|e| format!("写入数据源资产失败: {e}"))?;

        // 后台自动连接测试并回写 status / last_connected_at（仿 datasource_add 命令；
        // 首次指标采集由 OpsDbMetricCollector 周期轮询自动覆盖，这里不单独触发）
        {
            let pool = ddeps.datasource_pool.clone();
            let mapper = ddeps.ops_datasource_mapper.clone();
            let ds = po.clone();
            block_on_async(async move {
                tokio::spawn(async move {
                    let cfg = match to_datasource_config(&ds) {
                        Ok(cfg) => cfg,
                        Err(e) => {
                            tracing::warn!(datasource_id = %ds.id, error = %e, "[ops-db] 自动连接测试配置构建失败");
                            return;
                        }
                    };
                    match pool.test_connection(&cfg).await {
                        Ok(result) => {
                            let (status, connected_at) = if result.ok {
                                ("online", Some(now_string()))
                            } else {
                                ("offline", None)
                            };
                            if let Err(e) =
                                mapper.update_status(&ds.id, status, connected_at).await
                            {
                                tracing::warn!(datasource_id = %ds.id, error = %e, "[ops-db] 回写连接状态失败");
                            }
                        }
                        Err(e) => {
                            tracing::warn!(datasource_id = %ds.id, error = %e, "[ops-db] 自动连接测试失败")
                        }
                    }
                });
            });
        }

        // 新数据源接入：确保默认扫描任务存在，并在 5 分钟后触发一次数据库安全巡检
        //（on_datasource_added 内部 tokio::spawn，需经 block_on_async 进入运行时上下文）
        if let Some(engine) = self.deps.scan_engine() {
            let dsid = datasource_id.clone();
            block_on_async(async move {
                engine.on_datasource_added(dsid);
            });
        }

        Ok(datasource_id)
    }

    fn update_datasource(&self, datasource_id: &str, fields: Value) -> Result<(), String> {
        self.deps.authorize_datasource_id(datasource_id)?;
        let ddeps = self.ddeps()?;
        let mut po = self.datasource_po(&ddeps, datasource_id)?;

        let obj = fields
            .as_object()
            .ok_or_else(|| "fields 必须为 JSON 对象".to_string())?;
        // tags 等字段兼容字符串与字符串数组（同 updateServer 的 get_str）
        let get_str = |key: &str| -> Option<String> {
            obj.get(key).and_then(|v| match v {
                Value::String(s) => Some(s.clone()),
                Value::Array(arr) => Some(
                    arr.iter()
                        .filter_map(|x| x.as_str())
                        .collect::<Vec<_>>()
                        .join(","),
                ),
                _ => None,
            })
        };

        if let Some(v) = get_str("name") {
            po.name = v;
        }
        if let Some(v) = get_str("dbType") {
            // db_type 变更先经注册表校验（同 datasource_update 命令）
            let adapter = ddeps
                .db_adapter_registry
                .get_by_str(&v)
                .map_err(|e| e.to_string())?;
            po.db_type = adapter.db_type().as_str().to_string();
        }
        if let Some(v) = get_str("host") {
            po.host = v;
        }
        if let Some(v) = obj.get("port").and_then(|v| v.as_i64()) {
            po.port = v;
        }
        if let Some(v) = get_str("database") {
            po.database = v;
        }
        if let Some(v) = get_str("username") {
            po.username = v;
        }
        if let Some(v) = get_str("authType") {
            po.auth_type = v;
        }
        // 凭证变更：非空时加密替换；空字符串/未传表示保留原密文（同 datasource_update 命令）
        if let Some(credential) = get_str("credential") {
            if !credential.is_empty() {
                po.credential_encrypted = Some(
                    credential_crypto::encrypt(&self.deps.data_dir, &credential)
                        .map_err(|e| format!("凭证加密失败: {e}"))?,
                );
            }
        }
        if let Some(v) = get_str("sslMode") {
            po.ssl_mode = v;
        }
        if let Some(v) = get_str("driverParams") {
            po.driver_params = v;
        }
        if let Some(v) = get_str("tags") {
            po.tags = v;
        }
        if let Some(v) = get_str("location") {
            po.location = v;
        }
        if let Some(v) = get_str("groupId") {
            po.group_id = v;
        }

        block_on_async(ddeps.ops_datasource_mapper.update(&po))
            .map_err(|e| format!("更新数据源失败: {e}"))?;
        // 连接信息可能已变更，断开缓存连接强制重连（同 datasource_update 命令）
        block_on_async(ddeps.datasource_pool.disconnect(datasource_id));
        Ok(())
    }

    fn list_datasources(
        &self,
        keyword: Option<&str>,
        tag: Option<&str>,
    ) -> Result<Vec<OpsDatasourceVo>, String> {
        let ddeps = self.ddeps()?;
        let filter = OpsDatasourceFilter {
            keyword: keyword
                .map(|k| k.trim().to_string())
                .filter(|k| !k.is_empty()),
            tag: tag.map(|t| t.trim().to_string()).filter(|t| !t.is_empty()),
            ..Default::default()
        };
        let list = block_on_async(ddeps.ops_datasource_mapper.select_list(&filter))
            .map_err(|e| format!("查询数据源列表失败: {e}"))?;
        Ok(list.iter().map(datasource_po_to_vo).collect())
    }

    fn get_datasource(&self, datasource_id: &str) -> Result<Option<OpsDatasourceDetailVo>, String> {
        let ddeps = self.ddeps()?;
        let po = match block_on_async(ddeps.ops_datasource_mapper.get_by_id(datasource_id))
            .map_err(|e| format!("查询数据源失败: {e}"))?
        {
            Some(po) => po,
            None => return Ok(None),
        };

        let latest = block_on_async(ddeps.ops_datasource_metric_mapper.select_latest_all())
            .unwrap_or_default();
        let latest_metric = latest
            .iter()
            .find(|m| m.datasource_id == po.id)
            .map(|m| metric_po_to_vo(m, None));

        let page = block_on_async(ddeps.ops_sql_exec_record_mapper.select_page(
            &OpsSqlExecQueryFilter {
                datasource_id: Some(datasource_id.to_string()),
                page: 1,
                size: 5,
                ..Default::default()
            },
        ))
        .map_err(|e| format!("查询 SQL 执行记录失败: {e}"))?;

        let recent_sql_records = page
            .records
            .iter()
            .map(|r| OpsSqlRecordBriefVo {
                time: local_time(r.create_time.as_deref()),
                database: if r.database.is_empty() {
                    None
                } else {
                    Some(r.database.clone())
                },
                sql_text: truncate_chars(&r.sql_text, 500),
                sql_type: r.sql_type.clone(),
                risk: r.risk.clone(),
                status: r.status.clone(),
                rows_affected: r.rows_affected,
                operator: if r.operator.is_empty() {
                    None
                } else {
                    Some(r.operator.clone())
                },
            })
            .collect();

        Ok(Some(OpsDatasourceDetailVo {
            datasource: datasource_po_to_vo(&po),
            latest_metric,
            recent_sql_records,
        }))
    }

    fn test_datasource(&self, datasource_id: &str) -> Result<OpsTestConnectionVo, String> {
        let ddeps = self.ddeps()?;
        let po = self.datasource_po(&ddeps, datasource_id)?;
        let cfg = to_datasource_config(&po)?;
        // 强制新建连接做测试
        block_on_async(ddeps.datasource_pool.disconnect(datasource_id));
        let result = block_on_async(ddeps.datasource_pool.test_connection(&cfg))?;
        // 回写 status / last_connected_at（同 datasource_test_connection 命令）
        let (status, connected_at) = if result.ok {
            ("online", Some(now_string()))
        } else {
            ("offline", None)
        };
        let _ = block_on_async(ddeps.ops_datasource_mapper.update_status(
            datasource_id,
            status,
            connected_at,
        ));
        Ok(OpsTestConnectionVo {
            success: result.ok,
            latency_ms: Some(result.latency_ms),
            os_release: None,
            error: result.error,
        })
    }

    fn exec_sql(
        &self,
        datasource_id: &str,
        database: Option<&str>,
        sql: &str,
        intent: Option<&str>,
    ) -> Result<OpsSqlResultVo, String> {
        self.deps.authorize_datasource_id(datasource_id)?;
        let ddeps = self.ddeps()?;
        let po = self.datasource_po(&ddeps, datasource_id)?;
        let sql = sql.trim().to_string();
        if sql.is_empty() {
            return Err("SQL 不能为空".to_string());
        }
        let database = database
            .map(|d| d.trim().to_string())
            .filter(|d| !d.is_empty())
            .unwrap_or_else(|| po.database.clone());
        let cfg = to_datasource_config(&po)?;

        // 1. 风险判定（Redis 走命令关键字分级）
        let verdict = if cfg.db_type == DbType::Redis {
            let tokens = split_redis_command(&sql);
            let command = tokens.first().cloned().unwrap_or_default();
            DbSqlRiskJudge::judge_redis(&command, &tokens[1..])
        } else {
            DbSqlRiskJudge::judge_sql(&sql)
        };

        // §7.3 禁止多语句串行执行：拦截并写 blocked 审计
        if verdict.multi_statement {
            self.deps.write_sql_exec_record(OpsSqlExecEntry {
                datasource_id: po.id.clone(),
                datasource_name: po.name.clone(),
                database: database.clone(),
                sql_text: sql.clone(),
                sql_type: verdict.sql_type.clone(),
                risk: verdict.level.clone(),
                status: AUDIT_BLOCKED.to_string(),
                rows_affected: None,
                output: Some(format!("禁止多语句串行执行：{}", verdict.explanation)),
                duration_ms: 0,
                confirmed_by: None,
            });
            return Ok(OpsSqlResultVo {
                success: false,
                sql_type: verdict.sql_type,
                risk: Some(verdict.level),
                explanation: Some(verdict.explanation),
                message: Some("禁止多语句串行执行，请逐条执行".to_string()),
                error: Some("禁止多语句串行执行，请逐条执行".to_string()),
                ..Default::default()
            });
        }

        // 2~5. 确认等级 → 无人值守拦截 → 确认流 → 执行 + 审计
        self.confirmed_db_mutation(
            &ddeps,
            &po,
            &database,
            &sql,
            &verdict,
            intent,
            "execSql",
            |confirmed_by| {
                self.do_exec_sql(&ddeps, &po, &cfg, &database, &sql, &verdict, confirmed_by)
            },
        )
    }

    fn list_tables(&self, datasource_id: &str) -> Result<Vec<OpsTableInfoVo>, String> {
        self.deps.authorize_datasource_id(datasource_id)?;
        let ddeps = self.ddeps()?;
        let po = self.datasource_po(&ddeps, datasource_id)?;
        let cfg = to_datasource_config(&po)?;
        let max_rows = self.deps.db_query_max_rows();

        // 按 db_type 方言查询（同 datasource_table_list 命令；Redis 为 SCAN 键清单）
        let (sql, params): (String, Vec<DbValue>) = match cfg.db_type {
            DbType::Redis => (
                "SCAN".to_string(),
                vec![
                    DbValue::Text("0".to_string()),
                    DbValue::Text("COUNT".to_string()),
                    DbValue::Text(max_rows.to_string()),
                ],
            ),
            DbType::Sqlite => (
                "SELECT name FROM sqlite_master WHERE type = 'table' \
                 AND name NOT LIKE 'sqlite_%' ORDER BY name"
                    .to_string(),
                Vec::new(),
            ),
            DbType::Mysql | DbType::Mariadb => (
                "SELECT TABLE_NAME, TABLE_COMMENT, TABLE_ROWS FROM information_schema.TABLES \
                 WHERE TABLE_SCHEMA = ? ORDER BY TABLE_NAME"
                    .to_string(),
                vec![DbValue::Text(po.database.clone())],
            ),
            DbType::Postgresql => (
                "SELECT tablename FROM pg_tables \
                 WHERE schemaname NOT IN ('pg_catalog', 'information_schema') ORDER BY tablename"
                    .to_string(),
                Vec::new(),
            ),
            DbType::Mssql => (
                "SELECT TABLE_NAME FROM INFORMATION_SCHEMA.TABLES \
                 WHERE TABLE_TYPE = 'BASE TABLE' ORDER BY TABLE_NAME"
                    .to_string(),
                Vec::new(),
            ),
        };

        let started = Instant::now();
        let sql_type = if cfg.db_type == DbType::Redis {
            SQL_TYPE_REDIS_COMMAND
        } else {
            SQL_TYPE_SELECT
        };
        match block_on_async(
            ddeps
                .datasource_pool
                .exec_sql(&cfg, &sql, &params, max_rows),
        ) {
            Ok(outcome) => {
                let tables = outcome
                    .rows
                    .iter()
                    .map(|row| OpsTableInfoVo {
                        name: row
                            .values
                            .first()
                            .map(|v| v.to_display_string())
                            .unwrap_or_default(),
                        table_type: if cfg.db_type == DbType::Redis {
                            "redis_key".to_string()
                        } else {
                            "table".to_string()
                        },
                        row_count: row
                            .get("TABLE_ROWS")
                            .and_then(|v| v.to_display_string().parse::<i64>().ok()),
                        size_mb: None,
                        comment: row.get("TABLE_COMMENT").map(|v| v.to_display_string()),
                    })
                    .collect::<Vec<_>>();
                self.audit_read(
                    &po,
                    &sql,
                    sql_type,
                    AUDIT_SUCCESS,
                    Some(format!("返回 {} 条", tables.len())),
                    started.elapsed().as_millis() as i64,
                );
                Ok(tables)
            }
            Err(e) => {
                self.audit_read(
                    &po,
                    &sql,
                    sql_type,
                    AUDIT_FAILED,
                    Some(e.clone()),
                    started.elapsed().as_millis() as i64,
                );
                Err(format!("查询表清单失败: {e}"))
            }
        }
    }

    fn describe_table(
        &self,
        datasource_id: &str,
        table: &str,
    ) -> Result<Vec<OpsColumnInfoVo>, String> {
        self.deps.authorize_datasource_id(datasource_id)?;
        let ddeps = self.ddeps()?;
        let po = self.datasource_po(&ddeps, datasource_id)?;
        let cfg = to_datasource_config(&po)?;
        let started = Instant::now();

        // Redis：TYPE <key> 单列结果
        if cfg.db_type == DbType::Redis {
            let audit_sql = format!("TYPE {table}");
            return match block_on_async(ddeps.datasource_pool.exec_sql(
                &cfg,
                "TYPE",
                &[DbValue::Text(table.to_string())],
                1,
            )) {
                Ok(outcome) => {
                    let col_type = outcome
                        .rows
                        .first()
                        .and_then(|r| r.values.first())
                        .map(|v| v.to_display_string())
                        .unwrap_or_else(|| "none".to_string());
                    self.audit_read(
                        &po,
                        &audit_sql,
                        SQL_TYPE_REDIS_COMMAND,
                        AUDIT_SUCCESS,
                        Some(col_type.clone()),
                        started.elapsed().as_millis() as i64,
                    );
                    Ok(vec![OpsColumnInfoVo {
                        name: table.to_string(),
                        data_type: col_type,
                        nullable: false,
                        primary_key: false,
                        default_value: None,
                        comment: None,
                    }])
                }
                Err(e) => {
                    self.audit_read(
                        &po,
                        &audit_sql,
                        SQL_TYPE_REDIS_COMMAND,
                        AUDIT_FAILED,
                        Some(e.clone()),
                        started.elapsed().as_millis() as i64,
                    );
                    Err(format!("查询键类型失败: {e}"))
                }
            };
        }

        // 按 db_type 方言查询（同 datasource_table_desc 命令）
        let (sql, params): (String, Vec<DbValue>) = match cfg.db_type {
            DbType::Sqlite => (
                "SELECT name, type, \"notnull\", dflt_value, pk FROM pragma_table_info(?)"
                    .to_string(),
                vec![DbValue::Text(table.to_string())],
            ),
            DbType::Mysql | DbType::Mariadb => (
                "SELECT COLUMN_NAME, COLUMN_TYPE, IS_NULLABLE, COLUMN_KEY, COLUMN_DEFAULT, \
                 COLUMN_COMMENT FROM information_schema.COLUMNS \
                 WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? ORDER BY ORDINAL_POSITION"
                    .to_string(),
                vec![
                    DbValue::Text(po.database.clone()),
                    DbValue::Text(table.to_string()),
                ],
            ),
            DbType::Postgresql => (
                "SELECT column_name, data_type, is_nullable, column_default \
                 FROM information_schema.columns \
                 WHERE table_schema = current_schema() AND table_name = $1 ORDER BY ordinal_position"
                    .to_string(),
                vec![DbValue::Text(table.to_string())],
            ),
            DbType::Mssql => (
                "SELECT COLUMN_NAME, DATA_TYPE, IS_NULLABLE, COLUMN_DEFAULT \
                 FROM INFORMATION_SCHEMA.COLUMNS WHERE TABLE_NAME = @p1 ORDER BY ORDINAL_POSITION"
                    .to_string(),
                vec![DbValue::Text(table.to_string())],
            ),
            DbType::Redis => unreachable!(),
        };

        match block_on_async(ddeps.datasource_pool.exec_sql(&cfg, &sql, &params, 10000)) {
            Ok(outcome) => {
                let get = |row: &DbRow, names: &[&str]| row_get(row, names);
                let columns = outcome
                    .rows
                    .iter()
                    .map(|row| {
                        let nullable_raw = get(row, &["IS_NULLABLE", "is_nullable", "notnull"]);
                        let nullable = nullable_raw
                            .as_deref()
                            .map(|v| matches!(v, "YES" | "0"))
                            .unwrap_or(true);
                        OpsColumnInfoVo {
                            name: get(row, &["COLUMN_NAME", "column_name", "name"])
                                .unwrap_or_default(),
                            data_type: get(row, &["COLUMN_TYPE", "DATA_TYPE", "data_type", "type"])
                                .unwrap_or_default(),
                            nullable,
                            primary_key: get(row, &["COLUMN_KEY", "pk"])
                                .map(|k| !k.is_empty() && k != "0")
                                .unwrap_or(false),
                            default_value: get(
                                row,
                                &["COLUMN_DEFAULT", "column_default", "dflt_value"],
                            ),
                            comment: get(row, &["COLUMN_COMMENT"]),
                        }
                    })
                    .collect::<Vec<_>>();
                self.audit_read(
                    &po,
                    &sql,
                    SQL_TYPE_SELECT,
                    AUDIT_SUCCESS,
                    Some(format!("表 {table} 共 {} 列", columns.len())),
                    started.elapsed().as_millis() as i64,
                );
                Ok(columns)
            }
            Err(e) => {
                self.audit_read(
                    &po,
                    &sql,
                    SQL_TYPE_SELECT,
                    AUDIT_FAILED,
                    Some(e.clone()),
                    started.elapsed().as_millis() as i64,
                );
                Err(format!("查询表结构失败: {e}"))
            }
        }
    }

    fn list_sessions(
        &self,
        datasource_id: &str,
        state: Option<&str>,
    ) -> Result<Vec<OpsDbSessionVo>, String> {
        self.deps.authorize_datasource_id(datasource_id)?;
        let ddeps = self.ddeps()?;
        let po = self.datasource_po(&ddeps, datasource_id)?;
        let cfg = to_datasource_config(&po)?;
        let adapter = ddeps.db_adapter_registry.get(cfg.db_type)?;
        let Some(session_ops) = adapter.session_ops() else {
            return Err(format!("{} 数据源不支持会话查询", po.db_type));
        };

        let started = Instant::now();
        let conn = block_on_async(ddeps.datasource_pool.get_or_connect(&cfg))?;
        let join = block_on_async(async move {
            tokio::task::spawn_blocking(move || session_ops.list_sessions(&conn)).await
        });
        let sql_type = if cfg.db_type == DbType::Redis {
            SQL_TYPE_REDIS_COMMAND
        } else {
            SQL_TYPE_SELECT
        };
        let rows = match join {
            Ok(Ok(rows)) => rows,
            Ok(Err(e)) => {
                self.audit_read(
                    &po,
                    "listSessions",
                    sql_type,
                    AUDIT_FAILED,
                    Some(e.clone()),
                    started.elapsed().as_millis() as i64,
                );
                return Err(format!("查询会话列表失败: {e}"));
            }
            Err(e) => {
                let e = format!("会话查询任务异常: {e}");
                self.audit_read(
                    &po,
                    "listSessions",
                    sql_type,
                    AUDIT_FAILED,
                    Some(e.clone()),
                    started.elapsed().as_millis() as i64,
                );
                return Err(e);
            }
        };

        let state_filter = state.map(|s| s.trim().to_ascii_lowercase());
        let sessions = rows
            .iter()
            .map(|row| OpsDbSessionVo {
                session_id: row_get(row, &["ID", "pid", "id"]).unwrap_or_default(),
                user: row_get(row, &["USER", "usename", "name"]),
                host: row_get(row, &["HOST", "client_addr", "addr"]),
                database: row_get(row, &["DB", "datname", "db"]),
                command: row_get(row, &["COMMAND", "cmd"]),
                state: row_get(row, &["STATE", "state"]),
                duration_sec: row_get(row, &["TIME", "age"]).and_then(|v| v.parse::<i64>().ok()),
                current_sql: row_get(row, &["INFO", "query"]).map(|s| truncate_chars(&s, 2000)),
                wait_event: row_get(row, &["wait_event"]),
            })
            .filter(|s| {
                state_filter.as_ref().map_or(true, |f| {
                    // 匹配会话状态或命令列（MySQL 的 Sleep/Query 在 COMMAND 列）
                    s.state
                        .as_deref()
                        .map(|v| v.to_ascii_lowercase().contains(f.as_str()))
                        .unwrap_or(false)
                        || s.command
                            .as_deref()
                            .map(|v| v.to_ascii_lowercase().contains(f.as_str()))
                            .unwrap_or(false)
                })
            })
            .collect::<Vec<_>>();
        self.audit_read(
            &po,
            "listSessions",
            sql_type,
            AUDIT_SUCCESS,
            Some(format!("返回 {} 个会话", sessions.len())),
            started.elapsed().as_millis() as i64,
        );
        Ok(sessions)
    }

    fn query_deadlocks(&self, datasource_id: &str) -> Result<Vec<OpsDeadlockInfoVo>, String> {
        self.deps.authorize_datasource_id(datasource_id)?;
        let ddeps = self.ddeps()?;
        let po = self.datasource_po(&ddeps, datasource_id)?;
        let cfg = to_datasource_config(&po)?;
        let adapter = ddeps.db_adapter_registry.get(cfg.db_type)?;
        if !adapter.capability().deadlock {
            return Err(format!("{} 数据源不支持死锁/锁等待查询", po.db_type));
        }

        let started = Instant::now();
        // 方言只读 SQL（§10.2）：MySQL 8 用 performance_schema.data_lock_waits 关联阻塞方，
        // 旧版本无该视图时回退 innodb_trx 的 LOCK WAIT 清单；PG 用 pg_stat_activity + pg_blocking_pids
        let rows: Vec<DbRow> = match cfg.db_type {
            DbType::Mysql | DbType::Mariadb => {
                let sql = "SELECT r.trx_mysql_thread_id AS waiting_session, \
                           b.trx_mysql_thread_id AS blocking_session, \
                           r.trx_state AS waiting_state, \
                           LEFT(r.trx_query, 4096) AS waiting_query, \
                           LEFT(b.trx_query, 4096) AS blocking_query, \
                           TIMESTAMPDIFF(SECOND, r.trx_wait_started, NOW()) AS wait_sec \
                           FROM performance_schema.data_lock_waits w \
                           JOIN information_schema.innodb_trx b \
                             ON b.trx_id = w.blocking_engine_transaction_id \
                           JOIN information_schema.innodb_trx r \
                             ON r.trx_id = w.requesting_engine_transaction_id";
                match block_on_async(ddeps.datasource_pool.exec_sql(
                    &cfg,
                    sql,
                    &[],
                    META_QUERY_MAX_ROWS,
                )) {
                    Ok(outcome) => outcome.rows,
                    Err(_) => {
                        // 回退：仅等待方清单（无阻塞方信息）
                        let fallback = "SELECT trx_mysql_thread_id AS waiting_session, \
                                        trx_state AS waiting_state, \
                                        LEFT(trx_query, 4096) AS waiting_query, \
                                        TIMESTAMPDIFF(SECOND, trx_wait_started, NOW()) AS wait_sec \
                                        FROM information_schema.innodb_trx \
                                        WHERE trx_state = 'LOCK WAIT'";
                        block_on_async(ddeps.datasource_pool.exec_sql(
                            &cfg,
                            fallback,
                            &[],
                            META_QUERY_MAX_ROWS,
                        ))
                        .map(|o| o.rows)
                        .map_err(|e| {
                            self.audit_read(
                                &po,
                                "queryDeadlocks",
                                SQL_TYPE_SELECT,
                                AUDIT_FAILED,
                                Some(e.clone()),
                                started.elapsed().as_millis() as i64,
                            );
                            format!("查询锁等待失败: {e}")
                        })?
                    }
                }
            }
            DbType::Postgresql => {
                let sql = "SELECT a.pid AS waiting_session, bp.pid AS blocking_session, \
                           a.state AS waiting_state, a.usename AS user_name, \
                           a.datname AS database_name, left(a.query, 4096) AS waiting_query, \
                           EXTRACT(EPOCH FROM (now() - a.query_start))::bigint AS wait_sec \
                           FROM pg_stat_activity a \
                           LEFT JOIN LATERAL (SELECT unnest(pg_blocking_pids(a.pid)) AS pid) bp ON true \
                           WHERE a.wait_event_type = 'Lock'";
                block_on_async(
                    ddeps
                        .datasource_pool
                        .exec_sql(&cfg, sql, &[], META_QUERY_MAX_ROWS),
                )
                .map(|o| o.rows)
                .map_err(|e| {
                    self.audit_read(
                        &po,
                        "queryDeadlocks",
                        SQL_TYPE_SELECT,
                        AUDIT_FAILED,
                        Some(e.clone()),
                        started.elapsed().as_millis() as i64,
                    );
                    format!("查询锁等待失败: {e}")
                })?
            }
            other => {
                return Err(format!("{} 数据源暂不支持死锁/锁等待查询", other.as_str()));
            }
        };

        let deadlocks = rows
            .iter()
            .map(|row| OpsDeadlockInfoVo {
                session_id: row_get(row, &["waiting_session"]).unwrap_or_default(),
                state: row_get(row, &["waiting_state"]),
                blocking_session_id: row_get(row, &["blocking_session"]),
                user: row_get(row, &["user_name"]),
                database: row_get(row, &["database_name"]),
                wait_sec: row_get(row, &["wait_sec"]).and_then(|v| v.parse::<i64>().ok()),
                current_sql: row_get(row, &["waiting_query"]),
                detail: row_get(row, &["blocking_query"]).map(|q| format!("阻塞方 SQL: {q}")),
            })
            .collect::<Vec<_>>();
        self.audit_read(
            &po,
            "queryDeadlocks",
            SQL_TYPE_SELECT,
            AUDIT_SUCCESS,
            Some(format!("返回 {} 条锁等待", deadlocks.len())),
            started.elapsed().as_millis() as i64,
        );
        Ok(deadlocks)
    }

    fn query_slow_sql(
        &self,
        datasource_id: &str,
        top_n: Option<i64>,
    ) -> Result<Vec<OpsSlowSqlVo>, String> {
        self.deps.authorize_datasource_id(datasource_id)?;
        let ddeps = self.ddeps()?;
        let po = self.datasource_po(&ddeps, datasource_id)?;
        let cfg = to_datasource_config(&po)?;
        let adapter = ddeps.db_adapter_registry.get(cfg.db_type)?;
        if !adapter.capability().slow_sql {
            return Err(format!("{} 数据源不支持慢 SQL 查询", po.db_type));
        }
        let top_n = top_n.unwrap_or(10).clamp(1, 100);
        let started = Instant::now();

        // Redis：SLOWLOG GET n（每条为慢日志项的调试串）
        if cfg.db_type == DbType::Redis {
            return match block_on_async(ddeps.datasource_pool.exec_sql(
                &cfg,
                "SLOWLOG",
                &[
                    DbValue::Text("GET".to_string()),
                    DbValue::Text(top_n.to_string()),
                ],
                top_n as usize,
            )) {
                Ok(outcome) => {
                    let items = outcome
                        .rows
                        .iter()
                        .filter_map(|row| row.values.first())
                        .map(|v| OpsSlowSqlVo {
                            sql_text: truncate_chars(&v.to_display_string(), 4000),
                            ..Default::default()
                        })
                        .collect::<Vec<_>>();
                    self.audit_read(
                        &po,
                        "SLOWLOG GET",
                        SQL_TYPE_REDIS_COMMAND,
                        AUDIT_SUCCESS,
                        Some(format!("返回 {} 条", items.len())),
                        started.elapsed().as_millis() as i64,
                    );
                    Ok(items)
                }
                Err(e) => {
                    self.audit_read(
                        &po,
                        "SLOWLOG GET",
                        SQL_TYPE_REDIS_COMMAND,
                        AUDIT_FAILED,
                        Some(e.clone()),
                        started.elapsed().as_millis() as i64,
                    );
                    Err(format!("查询 Redis 慢日志失败: {e}"))
                }
            };
        }

        // 方言只读 SQL（§10.2；top_n 已夹紧为整数，直接内联 LIMIT 避免方言占位符差异）
        let sql = match cfg.db_type {
            DbType::Mysql | DbType::Mariadb => format!(
                "SELECT DIGEST_TEXT AS sql_text, SCHEMA_NAME AS schema_name, \
                 COUNT_STAR AS exec_count, \
                 SUM_TIMER_WAIT/1000000000 AS total_ms, AVG_TIMER_WAIT/1000000000 AS avg_ms, \
                 MAX_TIMER_WAIT/1000000000 AS max_ms, \
                 SUM_ROWS_EXAMINED AS rows_examined, SUM_ROWS_SENT AS rows_sent, \
                 LAST_SEEN AS last_seen \
                 FROM performance_schema.events_statements_summary_by_digest \
                 WHERE DIGEST_TEXT IS NOT NULL ORDER BY SUM_TIMER_WAIT DESC LIMIT {top_n}"
            ),
            DbType::Postgresql => format!(
                "SELECT s.query AS sql_text, d.datname AS schema_name, s.calls AS exec_count, \
                 s.total_exec_time AS total_ms, s.mean_exec_time AS avg_ms, \
                 s.max_exec_time AS max_ms, s.rows AS rows_sent \
                 FROM pg_stat_statements s JOIN pg_database d ON d.oid = s.dbid \
                 ORDER BY s.total_exec_time DESC LIMIT {top_n}"
            ),
            other => {
                return Err(format!("{} 数据源暂不支持慢 SQL 查询", other.as_str()));
            }
        };

        match block_on_async(
            ddeps
                .datasource_pool
                .exec_sql(&cfg, &sql, &[], META_QUERY_MAX_ROWS),
        ) {
            Ok(outcome) => {
                let parse_f = |row: &DbRow, name: &str| {
                    row_get(row, &[name]).and_then(|v| v.parse::<f64>().ok())
                };
                let parse_i = |row: &DbRow, name: &str| {
                    row_get(row, &[name]).and_then(|v| v.parse::<i64>().ok())
                };
                let items = outcome
                    .rows
                    .iter()
                    .map(|row| OpsSlowSqlVo {
                        sql_text: row_get(row, &["sql_text"])
                            .map(|s| truncate_chars(&s, 4000))
                            .unwrap_or_default(),
                        database: row_get(row, &["schema_name"]),
                        exec_count: parse_i(row, "exec_count"),
                        total_time_ms: parse_f(row, "total_ms"),
                        avg_time_ms: parse_f(row, "avg_ms"),
                        max_time_ms: parse_f(row, "max_ms"),
                        rows_examined: parse_i(row, "rows_examined"),
                        rows_sent: parse_i(row, "rows_sent"),
                        last_seen: row_get(row, &["last_seen"]),
                    })
                    .collect::<Vec<_>>();
                self.audit_read(
                    &po,
                    "querySlowSql",
                    SQL_TYPE_SELECT,
                    AUDIT_SUCCESS,
                    Some(format!("返回 {} 条", items.len())),
                    started.elapsed().as_millis() as i64,
                );
                Ok(items)
            }
            Err(e) => {
                self.audit_read(
                    &po,
                    "querySlowSql",
                    SQL_TYPE_SELECT,
                    AUDIT_FAILED,
                    Some(e.clone()),
                    started.elapsed().as_millis() as i64,
                );
                // 能力缺失（performance_schema 未启用 / pg_stat_statements 未安装）返回提示而非裸错
                let hint = match cfg.db_type {
                    DbType::Postgresql => "（pg_stat_statements 扩展可能未启用）",
                    _ => "（performance_schema 可能未启用）",
                };
                Err(format!("慢 SQL 统计不可用{hint}: {e}"))
            }
        }
    }

    fn kill_session(
        &self,
        datasource_id: &str,
        session_id: &str,
        kill_query: Option<bool>,
    ) -> Result<OpsSqlResultVo, String> {
        self.deps.authorize_datasource_id(datasource_id)?;
        let ddeps = self.ddeps()?;
        let po = self.datasource_po(&ddeps, datasource_id)?;
        let cfg = to_datasource_config(&po)?;
        let adapter = ddeps.db_adapter_registry.get(cfg.db_type)?;
        let Some(session_ops) = adapter.session_ops() else {
            return Err(format!("{} 数据源不支持会话管理", po.db_type));
        };
        let kill_query = kill_query.unwrap_or(false);
        // killSession 固定高危（§10.4，不依赖模型判定）
        let verdict = DbSqlVerdict {
            sql_type: SQL_TYPE_OTHER.to_string(),
            level: LEVEL_HIGH.to_string(),
            multi_statement: false,
            explanation: if kill_query {
                "终止会话当前查询，可能中断业务操作".to_string()
            } else {
                "终止数据库会话/线程，可能中断业务连接".to_string()
            },
        };
        let display_sql = match cfg.db_type {
            DbType::Mysql | DbType::Mariadb => {
                if kill_query {
                    format!("KILL QUERY {session_id}")
                } else {
                    format!("KILL {session_id}")
                }
            }
            DbType::Postgresql => {
                if kill_query {
                    format!("SELECT pg_cancel_backend({session_id})")
                } else {
                    format!("SELECT pg_terminate_backend({session_id})")
                }
            }
            DbType::Redis => format!("CLIENT KILL ID {session_id}"),
            other => format!("killSession {other} {session_id}"),
        };
        let database = po.database.clone();
        let message = if kill_query {
            format!("已终止会话 {session_id} 的当前查询")
        } else {
            format!("已终止会话 {session_id}")
        };

        self.confirmed_db_mutation(
            &ddeps,
            &po,
            &database,
            &display_sql,
            &verdict,
            None,
            "killSession",
            |confirmed_by| {
                let started = Instant::now();
                let conn = block_on_async(ddeps.datasource_pool.get_or_connect(&cfg))?;
                // 仅终止当前查询经 `query:` 前缀传递（MySQL KILL QUERY / PG pg_cancel_backend；
                // Redis 无查询级终止语义，直接整会话 KILL）
                let sid = if kill_query
                    && matches!(
                        cfg.db_type,
                        DbType::Mysql | DbType::Mariadb | DbType::Postgresql
                    ) {
                    format!("query:{}", session_id.trim())
                } else {
                    session_id.trim().to_string()
                };
                let session_ops = session_ops.clone();
                let result = match block_on_async(async move {
                    tokio::task::spawn_blocking(move || session_ops.kill_session(&conn, &sid)).await
                }) {
                    Ok(r) => r,
                    Err(e) => Err(format!("终止会话任务异常: {e}")),
                };
                let duration = started.elapsed().as_millis() as i64;
                let (status, output) = match &result {
                    Ok(()) => (AUDIT_SUCCESS, Some(message.clone())),
                    Err(e) => (AUDIT_FAILED, Some(e.clone())),
                };
                self.deps.write_sql_exec_record(OpsSqlExecEntry {
                    datasource_id: po.id.clone(),
                    datasource_name: po.name.clone(),
                    database: database.clone(),
                    sql_text: display_sql.clone(),
                    sql_type: verdict.sql_type.clone(),
                    risk: verdict.level.clone(),
                    status: status.to_string(),
                    rows_affected: None,
                    output,
                    duration_ms: duration,
                    confirmed_by,
                });
                result.map(|()| OpsSqlResultVo {
                    success: true,
                    sql_type: verdict.sql_type.clone(),
                    risk: Some(verdict.level.clone()),
                    explanation: Some(verdict.explanation.clone()),
                    duration_ms: Some(duration as u64),
                    message: Some(message.clone()),
                    ..Default::default()
                })
            },
        )
    }

    fn set_max_connections(
        &self,
        datasource_id: &str,
        max_connections: i64,
    ) -> Result<OpsSqlResultVo, String> {
        self.deps.authorize_datasource_id(datasource_id)?;
        let ddeps = self.ddeps()?;
        let po = self.datasource_po(&ddeps, datasource_id)?;
        let cfg = to_datasource_config(&po)?;
        if !(1..=MAX_CONNECTIONS_CEIL).contains(&max_connections) {
            return Err(format!(
                "maxConnections 超出允许范围（1..={MAX_CONNECTIONS_CEIL}）: {max_connections}"
            ));
        }
        // setMaxConnections 固定高危（§10.4，不依赖模型判定）
        let verdict = DbSqlVerdict {
            sql_type: SQL_TYPE_OTHER.to_string(),
            level: LEVEL_HIGH.to_string(),
            multi_statement: false,
            explanation: "运行期调整数据库最大连接数，影响实例承载能力".to_string(),
        };
        // max_connections 已校验为整数，内联拼接无注入面（不支持参数化 SET/ALTER SYSTEM）
        let (display_sql, message) = match cfg.db_type {
            DbType::Mysql | DbType::Mariadb => (
                format!("SET GLOBAL max_connections = {max_connections}"),
                format!(
                    "已将运行期最大连接数调整为 {max_connections}（重启后失效，持久化需修改配置文件）"
                ),
            ),
            DbType::Postgresql => (
                format!("ALTER SYSTEM SET max_connections = {max_connections}"),
                format!(
                    "已写入 postgresql.auto.conf（max_connections={max_connections}）并重载配置，需重启后对新连接完全生效"
                ),
            ),
            other => {
                return Err(format!("{} 数据源不支持运行期调整最大连接数", other.as_str()));
            }
        };
        let database = po.database.clone();

        self.confirmed_db_mutation(
            &ddeps,
            &po,
            &database,
            &display_sql,
            &verdict,
            None,
            "setMaxConnections",
            |confirmed_by| {
                let started = Instant::now();
                let result: Result<(), String> = (|| {
                    block_on_async(ddeps.datasource_pool.exec_sql(&cfg, &display_sql, &[], 1))?;
                    if cfg.db_type == DbType::Postgresql {
                        // ALTER SYSTEM 后需 pg_reload_conf() 加载（max_connections 仍需重启完全生效）
                        block_on_async(ddeps.datasource_pool.exec_sql(
                            &cfg,
                            "SELECT pg_reload_conf()",
                            &[],
                            1,
                        ))?;
                    }
                    Ok(())
                })();
                let duration = started.elapsed().as_millis() as i64;
                let (status, output) = match &result {
                    Ok(()) => (AUDIT_SUCCESS, Some(message.clone())),
                    Err(e) => (AUDIT_FAILED, Some(e.clone())),
                };
                self.deps.write_sql_exec_record(OpsSqlExecEntry {
                    datasource_id: po.id.clone(),
                    datasource_name: po.name.clone(),
                    database: database.clone(),
                    sql_text: display_sql.clone(),
                    sql_type: verdict.sql_type.clone(),
                    risk: verdict.level.clone(),
                    status: status.to_string(),
                    rows_affected: None,
                    output,
                    duration_ms: duration,
                    confirmed_by,
                });
                result.map(|()| OpsSqlResultVo {
                    success: true,
                    sql_type: verdict.sql_type.clone(),
                    risk: Some(verdict.level.clone()),
                    explanation: Some(verdict.explanation.clone()),
                    duration_ms: Some(duration as u64),
                    message: Some(message.clone()),
                    ..Default::default()
                })
            },
        )
    }

    fn query_metrics(
        &self,
        datasource_id: &str,
        metric: Option<&str>,
        minutes: Option<i64>,
    ) -> Result<Vec<OpsDatasourceMetricSampleVo>, String> {
        self.deps.authorize_datasource_id(datasource_id)?;
        let ddeps = self.ddeps()?;
        // 确认数据源存在（指标序列为空与数据源不存在需可区分）
        self.datasource_po(&ddeps, datasource_id)?;
        let metric = metric
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty());
        if let Some(m) = &metric {
            if !DATASOURCE_METRIC_COLUMNS.contains(&m.as_str()) {
                return Err(format!(
                    "未知指标列: {m}（可选值见 ops_datasource_metric 表列，如 qps / conn_used_pct / slow_queries / deadlocks）"
                ));
            }
        }
        let minutes = minutes.unwrap_or(60).clamp(1, 1440);
        let end = chrono::Utc::now();
        let start = end - chrono::Duration::minutes(minutes);
        let fmt = "%Y-%m-%d %H:%M:%S";
        let rows = block_on_async(
            ddeps
                .ops_datasource_metric_mapper
                .select_by_datasource_time_range(
                    datasource_id,
                    &start.format(fmt).to_string(),
                    &end.format(fmt).to_string(),
                ),
        )
        .map_err(|e| format!("查询数据源指标失败: {e}"))?;
        Ok(rows
            .iter()
            .map(|m| metric_po_to_vo(m, metric.as_deref()))
            .collect())
    }
}
