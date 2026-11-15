//! 数据库数据源管理 Tauri 命令组（05-Tauri命令与前端对接 §6.24b）
//!
//! - 资产 CRUD + 连接测试：`datasource_list/add/update/delete/test_connection`
//! - SQL 执行：`datasource_exec_sql`（风险判定 → 确认流 → 截断 → 审计，§7）+
//!   `datasource_sql_confirm/cancel/sql_list`
//! - 元数据：`datasource_table_list/table_desc`（按 db_type 方言 SQL / Redis 命令模式）
//! - 指标：`datasource_refresh/metric_latest/metric_series/metric_agg_series`
//! - 主密钥：`datasource_master_key_status/reset_master_key`（§6.2）
//!
//! 凭证安全（§6）：`credential_encrypted` 一律在返回前端前置空脱敏；新增/更新时
//! 明文凭证经 `credential_crypto::encrypt`（AES-256-GCM）加密后入库，更新未传凭证保留原密文。

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tauri::State;

use crab_storage::{
    OpsDatasourceFilter, OpsDatasourceMetricPo, OpsDatasourcePo, OpsSqlExecQueryFilter,
    OpsSqlExecRecordMapper, OpsSqlExecRecordPage, OpsSqlExecRecordPo,
};

use crate::commands::ops::now_string;
use crate::commands::ops_prediction::MetricSeriesPoint;
use crate::config::credential_crypto;
use crate::config::datasource_pool::{DatasourceTestResult, SqlExecOutcome};
use crate::config::db_adapter::{DatasourceConfig, DbRow, DbType, DbValue};
use crate::config::db_confirm::ConfirmOutcome;
use crate::config::db_metric_collector::OpsDbRefreshResult;
use crate::config::db_sql_risk_judge::{DbSqlRiskJudge, DbSqlVerdict};
use crate::config::AppState;
use crate::error::{AppError, Res};

/// SQL 文本审计存储上限（64KB，§3.2）
const SQL_TEXT_MAX_LEN: usize = 64 * 1024;
/// 执行结果摘要/错误信息审计存储上限
const OUTPUT_MAX_LEN: usize = 2000;

fn validate_connection_settings(po: &OpsDatasourcePo) -> Result<(), AppError> {
    let db_type = DbType::from_str(&po.db_type)
        .ok_or_else(|| AppError::Validation(format!("不支持的数据库类型: {}", po.db_type)))?;
    if !matches!(
        db_type,
        DbType::Doris | DbType::Oceanbase | DbType::Dameng8 | DbType::Kingbase | DbType::Oracle
    ) {
        return Ok(());
    }
    if po.host.trim().is_empty() || po.username.trim().is_empty() {
        return Err(AppError::Validation("地址及账号不能为空".into()));
    }
    if db_type != DbType::Doris && po.database.trim().is_empty() {
        return Err(AppError::Validation("库名/模式不能为空".into()));
    }
    if !(1..=65535).contains(&po.port) {
        return Err(AppError::Validation("端口须为 1–65535".into()));
    }
    if po.auth_type != "password" || po.ssl_mode != "disabled" {
        return Err(AppError::Validation("该数据库类型目前仅支持密码认证，不支持 SSL 客户端证书".into()));
    }
    if po.credential_encrypted.is_none() {
        return Err(AppError::Validation("密码不能为空".into()));
    }
    let params: serde_json::Value = serde_json::from_str(if po.driver_params.trim().is_empty() { "{}" } else { &po.driver_params })
        .map_err(|_| AppError::Validation("驱动参数必须是 JSON 对象".into()))?;
    if !params.is_object() { return Err(AppError::Validation("驱动参数必须是 JSON 对象".into())); }
    let valid = match db_type {
        DbType::Oceanbase => matches!(params.get("oceanbaseMode"), None | Some(serde_json::Value::String(_)))
            && matches!(params.get("oceanbaseMode").and_then(|v| v.as_str()), None | Some("mysql") | Some("oracle"))
            && matches!(params.get("oceanbaseRoute"), None | Some(serde_json::Value::String(_)))
            && matches!(params.get("oceanbaseRoute").and_then(|v| v.as_str()), None | Some("odp") | Some("direct")),
        DbType::Oracle => matches!(params.get("oracleIdentifier"), None | Some(serde_json::Value::String(_)))
            && matches!(params.get("oracleIdentifier").and_then(|v| v.as_str()), None | Some("service") | Some("sid")),
        DbType::Kingbase => match params.get("kingbaseSchema") {
            None => true,
            Some(serde_json::Value::String(schema)) => schema.trim().chars().count() <= 128,
            Some(_) => false,
        },
        _ => true,
    };
    if !valid { return Err(AppError::Validation("数据库模式或连接标识方式无效".into())); }
    Ok(())
}

// ─── 请求 / 响应结构 ─────────────────────────────────────────

/// 新增数据源请求（前端 AddDatasourcePayload）
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddDatasourceReq {
    pub name: String,
    pub db_type: String,
    pub host: String,
    pub port: Option<i64>,
    pub database: Option<String>,
    pub username: Option<String>,
    /// password / ssl_client_cert / no_auth
    pub auth_type: Option<String>,
    /// 明文凭证，AES-GCM 加密后入库，不落库明文
    pub credential: String,
    pub ssl_mode: Option<String>,
    /// 驱动参数 JSON 字符串
    pub driver_params: Option<String>,
    pub tags: Option<Vec<String>>,
    pub location: Option<String>,
    pub group_id: Option<String>,
}

/// 更新数据源请求（credential 留空/不传 = 保留原加密凭证）
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateDatasourceReq {
    pub id: String,
    pub name: Option<String>,
    pub db_type: Option<String>,
    pub host: Option<String>,
    pub port: Option<i64>,
    pub database: Option<String>,
    pub username: Option<String>,
    pub auth_type: Option<String>,
    pub credential: Option<String>,
    pub ssl_mode: Option<String>,
    pub driver_params: Option<String>,
    pub tags: Option<Vec<String>>,
    pub location: Option<String>,
    pub group_id: Option<String>,
}

/// SQL 执行请求（Redis 数据源 sql 为命令文本，如 "GET key"）
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecSqlReq {
    pub datasource_id: String,
    /// 目标库（可选，默认数据源登记的库）
    pub database: Option<String>,
    pub sql: String,
    /// 操作意图说明（审计/确认卡展示用）
    pub intent: Option<String>,
}

/// SQL 执行结果（前端 OpsSqlResult）
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsSqlResultVo {
    /// success / failed / blocked / cancelled / pending
    pub status: String,
    /// select / insert / update / delete / ddl / redis_command / other
    pub sql_type: Option<String>,
    /// safe / low / medium / high / critical
    pub risk: Option<String>,
    /// 需要人工确认（达到 opsDbConfirmLevel 阈值）
    pub need_confirm: Option<bool>,
    /// 确认流消息 ID（ops_db_command_* 事件关联键）
    pub message_id: Option<String>,
    pub columns: Option<Vec<String>>,
    /// 结果集行（按列序的值数组，展示用字符串化）
    pub rows: Option<Vec<Vec<String>>>,
    /// 总行数（截断前无法获知时等于返回行数）
    pub total_rows: Option<i64>,
    /// 结果已按 opsDbQueryMaxRows 截断
    pub truncated: Option<bool>,
    /// 生效的行数上限
    pub max_rows: Option<i64>,
    /// 影响行数（写操作）
    pub rows_affected: Option<i64>,
    /// 结果摘要 / 错误信息
    pub output: Option<String>,
    pub duration: Option<i64>,
}

/// 表清单项（Redis 为 SCAN 键名）
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsTableInfoVo {
    pub name: String,
    pub comment: Option<String>,
    pub row_count: Option<i64>,
}

/// 表结构列（Redis 为键 TYPE 信息）
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsColumnInfoVo {
    pub name: String,
    #[serde(rename = "type")]
    pub col_type: String,
    pub nullable: Option<bool>,
    pub key: Option<String>,
    pub default_value: Option<String>,
    pub comment: Option<String>,
}

/// 主密钥状态（§6.2：检查 {data_dir}/secret.key 是否存在）
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsMasterKeyStatusVo {
    pub initialized: bool,
}

// ─── 内部辅助 ────────────────────────────────────────────────

/// `OpsDatasourcePo` → 连接池/适配器用的 `DatasourceConfig`（凭证保持密文，
/// 明文仅由连接池在建连瞬间解密填充，同 `db_metric_collector.rs` 的凭证流）
fn to_datasource_config(ds: &OpsDatasourcePo) -> Result<DatasourceConfig, AppError> {
    let db_type = DbType::from_str(&ds.db_type)
        .ok_or_else(|| AppError::Validation(format!("暂不支持的数据库类型: {}", ds.db_type)))?;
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

/// 截断到上限（审计存储用，按 char 边界截断）
fn truncate_str(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &s[..end])
}

/// 读取数据源相关配置（带默认值回退）
async fn read_db_config(state: &AppState, key: &str, default: &str) -> String {
    state
        .get_config_value(key)
        .await
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| default.to_string())
}

/// Redis 命令文本分词（支持单/双引号包裹含空格的参数）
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

/// 写 SQL 执行审计记录（§7.5：每次执行写 ops_sql_exec_record）
async fn insert_exec_record(
    mapper: &Arc<dyn OpsSqlExecRecordMapper>,
    datasource: &OpsDatasourcePo,
    database: &str,
    sql: &str,
    verdict: &DbSqlVerdict,
    status: &str,
    rows_affected: Option<i64>,
    output: Option<String>,
    duration: i64,
    confirmed_by: Option<String>,
) {
    let now = now_string();
    let po = OpsSqlExecRecordPo {
        id: uuid::Uuid::new_v4().to_string(),
        session_id: None,
        datasource_id: datasource.id.clone(),
        datasource_name: datasource.name.clone(),
        database: database.to_string(),
        operator: "user".to_string(),
        sql_text: truncate_str(sql, SQL_TEXT_MAX_LEN),
        sql_type: verdict.sql_type.clone(),
        risk: verdict.level.clone(),
        status: status.to_string(),
        rows_affected,
        output: output.map(|o| truncate_str(&o, OUTPUT_MAX_LEN)),
        duration,
        confirmed_by,
        create_time: Some(now.clone()),
        update_time: Some(now),
    };
    if let Err(e) = mapper.insert(&po).await {
        tracing::warn!(datasource_id = %datasource.id, error = %e, "[ops-db] SQL 执行审计写入失败");
    }
}

/// 实际执行 SQL 并组装结果 + 写审计（直跑与确认后执行共用）
async fn execute_and_audit(
    state: &AppState,
    datasource: &OpsDatasourcePo,
    database: &str,
    sql: &str,
    verdict: &DbSqlVerdict,
    max_rows: usize,
    confirmed_by: Option<String>,
) -> OpsSqlResultVo {
    let cfg = match to_datasource_config(datasource) {
        Ok(cfg) => cfg,
        Err(e) => {
            return OpsSqlResultVo {
                status: "failed".to_string(),
                sql_type: Some(verdict.sql_type.clone()),
                risk: Some(verdict.level.clone()),
                need_confirm: None,
                message_id: None,
                columns: None,
                rows: None,
                total_rows: None,
                truncated: None,
                max_rows: None,
                rows_affected: None,
                output: Some(e.to_string()),
                duration: None,
            };
        }
    };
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

    match state
        .datasource_pool
        .exec_sql(&cfg, &exec_sql, &params, max_rows)
        .await
    {
        Ok(outcome) => {
            build_success_result(
                state,
                datasource,
                database,
                sql,
                verdict,
                max_rows,
                outcome,
                confirmed_by,
            )
            .await
        }
        Err(e) => {
            insert_exec_record(
                &state.ops_sql_exec_record_mapper,
                datasource,
                database,
                sql,
                verdict,
                "failed",
                None,
                Some(e.clone()),
                0,
                confirmed_by,
            )
            .await;
            OpsSqlResultVo {
                status: "failed".to_string(),
                sql_type: Some(verdict.sql_type.clone()),
                risk: Some(verdict.level.clone()),
                need_confirm: None,
                message_id: None,
                columns: None,
                rows: None,
                total_rows: None,
                truncated: None,
                max_rows: Some(max_rows as i64),
                rows_affected: None,
                output: Some(e),
                duration: None,
            }
        }
    }
}

/// 执行成功路径：组装结果 VO + 写审计
#[allow(clippy::too_many_arguments)]
async fn build_success_result(
    state: &AppState,
    datasource: &OpsDatasourcePo,
    database: &str,
    sql: &str,
    verdict: &DbSqlVerdict,
    max_rows: usize,
    outcome: SqlExecOutcome,
    confirmed_by: Option<String>,
) -> OpsSqlResultVo {
    let duration = outcome.duration_ms as i64;
    if let Some(exec) = outcome.exec {
        let affected = exec.affected_rows as i64;
        insert_exec_record(
            &state.ops_sql_exec_record_mapper,
            datasource,
            database,
            sql,
            verdict,
            "success",
            Some(affected),
            Some(format!("影响行数: {affected}")),
            duration,
            confirmed_by,
        )
        .await;
        OpsSqlResultVo {
            status: "success".to_string(),
            sql_type: Some(verdict.sql_type.clone()),
            risk: Some(verdict.level.clone()),
            need_confirm: None,
            message_id: None,
            columns: None,
            rows: None,
            total_rows: None,
            truncated: None,
            max_rows: Some(max_rows as i64),
            rows_affected: Some(affected),
            output: Some(format!("影响行数: {affected}")),
            duration: Some(duration),
        }
    } else {
        let columns: Vec<String> = outcome
            .rows
            .first()
            .map(|r| r.columns.clone())
            .unwrap_or_default();
        let truncated = outcome.rows.len() >= max_rows;
        let total = outcome.rows.len() as i64;
        let rows: Vec<Vec<String>> = outcome
            .rows
            .iter()
            .map(|r: &DbRow| r.values.iter().map(|v| v.to_display_string()).collect())
            .collect();
        let output = format!(
            "返回 {total} 行{}",
            if truncated { "（已截断）" } else { "" }
        );
        insert_exec_record(
            &state.ops_sql_exec_record_mapper,
            datasource,
            database,
            sql,
            verdict,
            "success",
            Some(total),
            Some(output.clone()),
            duration,
            confirmed_by,
        )
        .await;
        OpsSqlResultVo {
            status: "success".to_string(),
            sql_type: Some(verdict.sql_type.clone()),
            risk: Some(verdict.level.clone()),
            need_confirm: None,
            message_id: None,
            columns: Some(columns),
            rows: Some(rows),
            total_rows: Some(total),
            truncated: Some(truncated),
            max_rows: Some(max_rows as i64),
            rows_affected: None,
            output: Some(output),
            duration: Some(duration),
        }
    }
}

// ─── 资产 CRUD ───────────────────────────────────────────────

/// 数据源列表（credential_encrypted 返回前置空脱敏）
#[tauri::command(rename_all = "camelCase")]
pub async fn datasource_list(
    state: State<'_, AppState>,
    keyword: Option<String>,
) -> Result<Res<Vec<OpsDatasourcePo>>, AppError> {
    let filter = OpsDatasourceFilter {
        keyword: keyword.filter(|k| !k.trim().is_empty()),
        ..Default::default()
    };
    let mut list = state.ops_datasource_mapper.select_list(&filter).await?;
    for po in list.iter_mut() {
        po.credential_encrypted = None;
    }
    Ok(Res::ok(list))
}

/// 数据源导出条目（含明文凭据）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsDatasourceExportVo {
    #[serde(flatten)]
    pub po: OpsDatasourcePo,
    /// 解密后的明文凭据（解密失败或无凭据时为空字符串）
    pub credential: String,
}

/// 导出数据源资产（含凭据明文），仅供前端导出 JSON 使用。
/// 与 datasource_list 不同：刻意不做凭据脱敏，调用方需自行处理安全边界。
/// 单条解密失败不中断整个导出，该条 credential 置为空字符串。
#[tauri::command(rename_all = "camelCase")]
pub async fn datasource_export(
    state: State<'_, AppState>,
) -> Result<Res<Vec<OpsDatasourceExportVo>>, AppError> {
    let list = state
        .ops_datasource_mapper
        .select_list(&OpsDatasourceFilter::default())
        .await?;
    let items = list
        .into_iter()
        .map(|mut po| {
            let credential = match po.credential_encrypted.take() {
                Some(encrypted) => credential_crypto::decrypt(&state.data_dir, &encrypted)
                    .unwrap_or_default(),
                None => String::new(),
            };
            OpsDatasourceExportVo { po, credential }
        })
        .collect();
    Ok(Res::ok(items))
}

/// 新增数据源（凭证加密入库，后台自动连接测试回写 status，接入后立即触发一次采集，
/// 并延迟 5 分钟触发一次数据库安全巡检——同服务器接入的 on_server_added）
#[tauri::command(rename_all = "camelCase")]
pub async fn datasource_add(
    state: State<'_, AppState>,
    req: AddDatasourceReq,
) -> Result<Res<OpsDatasourcePo>, AppError> {
    if req.name.trim().is_empty() {
        return Err(AppError::Validation("数据源名称不能为空".into()));
    }
    // db_type 先经注册表校验（§4.2.3：未注册类型拒绝入库）
    let adapter = state
        .db_adapter_registry
        .get_by_str(&req.db_type)
        .map_err(AppError::Validation)?;
    if req.db_type != "sqlite" && req.host.trim().is_empty() {
        return Err(AppError::Validation("连接地址不能为空".into()));
    }

    let auth_type = req.auth_type.unwrap_or_else(|| "password".to_string());
    // 凭证加密后入库（no_auth / 空凭证不加密）
    let credential_encrypted = if auth_type == "no_auth" || req.credential.is_empty() {
        None
    } else {
        Some(credential_crypto::encrypt(
            &state.data_dir,
            &req.credential,
        )?)
    };

    let now = now_string();
    let datasource_id = uuid::Uuid::new_v4().to_string();
    let default_port = if adapter.db_type() == DbType::Oceanbase
        && req.driver_params.as_deref().and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
            .and_then(|v| v.get("oceanbaseRoute").and_then(|r| r.as_str()).map(str::to_owned)).as_deref() == Some("direct") {
        2881
    } else {
        adapter.default_port() as i64
    };
    let po = OpsDatasourcePo {
        id: datasource_id.clone(),
        name: req.name.trim().to_string(),
        db_type: adapter.db_type().as_str().to_string(),
        host: req.host.trim().to_string(),
        port: req.port.unwrap_or(default_port),
        database: req.database.unwrap_or_default(),
        username: req.username.unwrap_or_default(),
        auth_type,
        credential_encrypted,
        ssl_mode: req.ssl_mode.unwrap_or_else(|| "disabled".to_string()),
        driver_params: req.driver_params.unwrap_or_default(),
        tags: req.tags.unwrap_or_default().join(","),
        location: req.location.unwrap_or_default(),
        status: "offline".to_string(),
        last_connected_at: None,
        group_id: req.group_id.unwrap_or_default(),
        create_time: Some(now.clone()),
        update_time: Some(now),
    };
    validate_connection_settings(&po)?;
    state.ops_datasource_mapper.insert(&po).await?;

    // 后台自动连接测试并回写 status / last_connected_at，成功后立即触发一次采集
    {
        let pool = state.datasource_pool.clone();
        let mapper = state.ops_datasource_mapper.clone();
        let collector = state.ops_db_metric_collector.clone();
        let ds = po.clone();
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
                    if let Err(e) = mapper.update_status(&ds.id, status, connected_at).await {
                        tracing::warn!(datasource_id = %ds.id, error = %e, "[ops-db] 回写连接状态失败");
                    }
                    if result.ok {
                        let _ = collector.refresh(Some(ds.id.clone())).await;
                    }
                }
                Err(e) => {
                    tracing::warn!(datasource_id = %ds.id, error = %e, "[ops-db] 自动连接测试失败")
                }
            }
        });
    }

    // 新数据源接入：确保默认扫描任务存在，并在 5 分钟后触发一次数据库安全巡检
    if !matches!(
        adapter.db_type(),
        DbType::Doris | DbType::Oceanbase | DbType::Dameng8 | DbType::Kingbase | DbType::Oracle
    ) {
        state.ops_scan_engine.on_datasource_added(datasource_id.clone());
    }

    let mut saved = state
        .ops_datasource_mapper
        .get_by_id(&datasource_id)
        .await?
        .ok_or_else(|| AppError::Internal("数据源写入失败".into()))?;
    // 返回前脱敏：凭证密文不下发前端
    saved.credential_encrypted = None;
    Ok(Res::ok(saved))
}

/// 更新数据源（未传/留空 credential 保留原加密凭证）
#[tauri::command(rename_all = "camelCase")]
pub async fn datasource_update(
    state: State<'_, AppState>,
    req: UpdateDatasourceReq,
) -> Result<Res<OpsDatasourcePo>, AppError> {
    let mut po = state
        .ops_datasource_mapper
        .get_by_id(&req.id)
        .await?
        .ok_or_else(|| AppError::NotFound("数据源不存在".into()))?;

    if let Some(name) = req.name {
        po.name = name;
    }
    if let Some(db_type) = req.db_type {
        let adapter = state
            .db_adapter_registry
            .get_by_str(&db_type)
            .map_err(AppError::Validation)?;
        if adapter.db_type().as_str() != po.db_type {
            return Err(AppError::Validation("编辑时不可更改数据库类型".into()));
        }
    }
    if let Some(host) = req.host {
        po.host = host;
    }
    if let Some(port) = req.port {
        po.port = port;
    }
    if let Some(database) = req.database {
        po.database = database;
    }
    if let Some(username) = req.username {
        po.username = username;
    }
    if let Some(auth_type) = req.auth_type {
        po.auth_type = auth_type;
    }
    // 凭证变更：非空时加密替换；空字符串/未传表示保留原密文
    if let Some(credential) = req.credential {
        if !credential.is_empty() {
            po.credential_encrypted =
                Some(credential_crypto::encrypt(&state.data_dir, &credential)?);
        }
    }
    if let Some(ssl_mode) = req.ssl_mode {
        po.ssl_mode = ssl_mode;
    }
    if let Some(driver_params) = req.driver_params {
        po.driver_params = driver_params;
    }
    if let Some(tags) = req.tags {
        po.tags = tags.join(",");
    }
    if let Some(location) = req.location {
        po.location = location;
    }
    if let Some(group_id) = req.group_id {
        po.group_id = group_id;
    }

    validate_connection_settings(&po)?;
    state.ops_datasource_mapper.update(&po).await?;
    // 连接信息可能已变更，断开缓存连接强制重连
    state.datasource_pool.disconnect(&req.id).await;
    // 返回前脱敏
    po.credential_encrypted = None;
    Ok(Res::ok(po))
}

/// 删除数据源（清理连接池 + 指标 + 关联告警 + 在途待确认单，保留执行记录）
#[tauri::command(rename_all = "camelCase")]
pub async fn datasource_delete(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<bool>, AppError> {
    if state.ops_datasource_mapper.get_by_id(&id).await?.is_none() {
        return Err(AppError::NotFound("数据源不存在".into()));
    }

    state.datasource_pool.disconnect(&id).await;
    // 取消该数据源在途待确认 SQL（推送 ops_db_command_cancelled）
    state.db_confirm_manager.cancel_for_datasource(&id);
    state.ops_datasource_mapper.delete(&id).await?;
    // 关联指标明细与告警清理（告警复用 ops_alert，server_id 存 datasource_id）；
    // 小时/日聚合由保留策略周期清理；执行记录保留（§4.4）
    state
        .ops_datasource_metric_mapper
        .delete_by_datasource(&id)
        .await?;
    state.ops_alert_mapper.delete_by_server(&id).await?;
    Ok(Res::ok(true))
}

/// 连接测试（返回 ok/latencyMs/error，并回写 status / last_connected_at）
#[tauri::command(rename_all = "camelCase")]
pub async fn datasource_test_connection(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<DatasourceTestResult>, AppError> {
    let po = state
        .ops_datasource_mapper
        .get_by_id(&id)
        .await?
        .ok_or_else(|| AppError::NotFound("数据源不存在".into()))?;

    // 强制新建连接做测试
    state.datasource_pool.disconnect(&id).await;
    let cfg = to_datasource_config(&po)?;
    let result = state.datasource_pool.test_connection(&cfg).await?;
    let (status, connected_at) = if result.ok {
        ("online", Some(now_string()))
    } else {
        ("offline", None)
    };
    state
        .ops_datasource_mapper
        .update_status(&id, status, connected_at)
        .await?;
    Ok(Res::ok(result))
}

// ─── SQL 执行与确认流 ────────────────────────────────────────

/// SQL 执行：风险判定 → 需确认走 DbConfirmManager 确认流（返回 pending + messageId，
/// 终态经 ops_db_command_finished 事件下发）；只读/低危直跑；结果按 opsDbQueryMaxRows 截断；
/// 每次执行写 ops_sql_exec_record 审计（§7）
#[tauri::command(rename_all = "camelCase")]
pub async fn datasource_exec_sql(
    state: State<'_, AppState>,
    req: ExecSqlReq,
) -> Result<Res<OpsSqlResultVo>, AppError> {
    let po = state
        .ops_datasource_mapper
        .get_by_id(&req.datasource_id)
        .await?
        .ok_or_else(|| AppError::NotFound("数据源不存在".into()))?;
    let sql = req.sql.trim().to_string();
    if sql.is_empty() {
        return Err(AppError::Validation("SQL 不能为空".into()));
    }
    let database = req
        .database
        .filter(|d| !d.trim().is_empty())
        .unwrap_or_else(|| po.database.clone());

    // 风险判定（Redis 走命令关键字分级）
    let db_type = DbType::from_str(&po.db_type)
        .ok_or_else(|| AppError::Validation(format!("暂不支持的数据库类型: {}", po.db_type)))?;
    let verdict = if db_type == DbType::Redis {
        let tokens = split_redis_command(&sql);
        let command = tokens.first().cloned().unwrap_or_default();
        DbSqlRiskJudge::judge_redis(&command, &tokens[1..])
    } else {
        DbSqlRiskJudge::judge_sql(&sql)
    };

    // §7.3 禁止多语句串行执行：拦截并写 blocked 审计
    if verdict.multi_statement {
        insert_exec_record(
            &state.ops_sql_exec_record_mapper,
            &po,
            &database,
            &sql,
            &verdict,
            "blocked",
            None,
            Some(format!("禁止多语句串行执行：{}", verdict.explanation)),
            0,
            None,
        )
        .await;
        return Ok(Res::ok(OpsSqlResultVo {
            status: "blocked".to_string(),
            sql_type: Some(verdict.sql_type),
            risk: Some(verdict.level),
            need_confirm: None,
            message_id: None,
            columns: None,
            rows: None,
            total_rows: None,
            truncated: None,
            max_rows: None,
            rows_affected: None,
            output: Some("禁止多语句串行执行，请逐条执行".to_string()),
            duration: None,
        }));
    }

    let confirm_level = read_db_config(&state, "opsDbConfirmLevel", "medium").await;
    let read_only_enabled = read_db_config(&state, "opsDbReadOnlyEnabled", "true")
        .await
        .trim()
        .eq_ignore_ascii_case("true");
    let max_rows = read_db_config(&state, "opsDbQueryMaxRows", "1000")
        .await
        .trim()
        .parse::<usize>()
        .unwrap_or(1000)
        .clamp(1, 100000);

    if DbSqlRiskJudge::needs_confirmation(
        &verdict.sql_type,
        &verdict.level,
        &confirm_level,
        read_only_enabled,
    ) {
        // 确认流：注册待确认（推送 ops_db_command_pending），后台等待确认结果，
        // 确认后执行 + 审计 + 推送 ops_db_command_finished；取消/超时写 cancelled 审计
        let message_id = uuid::Uuid::new_v4().to_string();
        let rx = state
            .db_confirm_manager
            .register(&message_id, &po.id, &sql, &verdict.level);
        {
            let state_pool = state.datasource_pool.clone();
            let record_mapper = state.ops_sql_exec_record_mapper.clone();
            let confirm_manager = state.db_confirm_manager.clone();
            let datasource = po.clone();
            let verdict_clone = verdict.clone();
            let message_id_clone = message_id.clone();
            // 执行需要完整 AppState 依赖，改为内联实现（等价于 execute_and_audit）
            tokio::spawn(async move {
                let outcome = crate::config::db_confirm::DbConfirmManager::wait(rx).await;
                match outcome {
                    ConfirmOutcome::Confirmed => {
                        let cfg = match to_datasource_config(&datasource) {
                            Ok(cfg) => cfg,
                            Err(e) => {
                                confirm_manager.emit_finished(serde_json::json!({
                                    "messageId": message_id_clone,
                                    "datasourceId": datasource.id,
                                    "status": "failed",
                                    "output": e.to_string(),
                                }));
                                return;
                            }
                        };
                        let (exec_sql, params): (String, Vec<DbValue>) =
                            if cfg.db_type == DbType::Redis {
                                let tokens = split_redis_command(&sql);
                                let command = tokens.first().cloned().unwrap_or_default();
                                let args = tokens[1..]
                                    .iter()
                                    .map(|a| DbValue::Text(a.clone()))
                                    .collect();
                                (command, args)
                            } else {
                                (sql.clone(), Vec::new())
                            };
                        match state_pool
                            .exec_sql(&cfg, &exec_sql, &params, max_rows)
                            .await
                        {
                            Ok(outcome) => {
                                let duration = outcome.duration_ms as i64;
                                let (status, rows_affected, output) = match &outcome.exec {
                                    Some(exec) => (
                                        "success",
                                        Some(exec.affected_rows as i64),
                                        format!("影响行数: {}", exec.affected_rows),
                                    ),
                                    None => (
                                        "success",
                                        Some(outcome.rows.len() as i64),
                                        format!("返回 {} 行", outcome.rows.len()),
                                    ),
                                };
                                insert_exec_record(
                                    &record_mapper,
                                    &datasource,
                                    &database,
                                    &sql,
                                    &verdict_clone,
                                    status,
                                    rows_affected,
                                    Some(output.clone()),
                                    duration,
                                    Some("user".to_string()),
                                )
                                .await;
                                confirm_manager.emit_finished(serde_json::json!({
                                    "messageId": message_id_clone,
                                    "datasourceId": datasource.id,
                                    "status": status,
                                    "output": output,
                                    "rowsAffected": rows_affected,
                                    "duration": duration,
                                }));
                            }
                            Err(e) => {
                                insert_exec_record(
                                    &record_mapper,
                                    &datasource,
                                    &database,
                                    &sql,
                                    &verdict_clone,
                                    "failed",
                                    None,
                                    Some(e.clone()),
                                    0,
                                    Some("user".to_string()),
                                )
                                .await;
                                confirm_manager.emit_finished(serde_json::json!({
                                    "messageId": message_id_clone,
                                    "datasourceId": datasource.id,
                                    "status": "failed",
                                    "output": e,
                                }));
                            }
                        }
                    }
                    ConfirmOutcome::Cancelled { reason } => {
                        insert_exec_record(
                            &record_mapper,
                            &datasource,
                            &database,
                            &sql,
                            &verdict_clone,
                            "cancelled",
                            None,
                            reason.clone(),
                            0,
                            None,
                        )
                        .await;
                        confirm_manager.emit_finished(serde_json::json!({
                            "messageId": message_id_clone,
                            "datasourceId": datasource.id,
                            "status": "cancelled",
                            "output": reason,
                        }));
                    }
                    ConfirmOutcome::Timeout => {
                        insert_exec_record(
                            &record_mapper,
                            &datasource,
                            &database,
                            &sql,
                            &verdict_clone,
                            "cancelled",
                            None,
                            Some("确认超时自动取消".to_string()),
                            0,
                            None,
                        )
                        .await;
                        confirm_manager.emit_finished(serde_json::json!({
                            "messageId": message_id_clone,
                            "datasourceId": datasource.id,
                            "status": "cancelled",
                            "output": "确认超时自动取消",
                        }));
                    }
                }
            });
        }
        return Ok(Res::ok(OpsSqlResultVo {
            status: "pending".to_string(),
            sql_type: Some(verdict.sql_type),
            risk: Some(verdict.level),
            need_confirm: Some(true),
            message_id: Some(message_id),
            columns: None,
            rows: None,
            total_rows: None,
            truncated: None,
            max_rows: Some(max_rows as i64),
            rows_affected: None,
            output: req.intent,
            duration: None,
        }));
    }

    // 只读/低危直跑
    let result = execute_and_audit(&state, &po, &database, &sql, &verdict, max_rows, None).await;
    Ok(Res::ok(result))
}

/// 确认执行待确认 SQL（前端 SQL 控制台手动执行的确认流，DbConfirmManager）
#[tauri::command(rename_all = "camelCase")]
pub async fn datasource_sql_confirm(
    state: State<'_, AppState>,
    message_id: String,
) -> Result<Res<bool>, AppError> {
    if state.db_confirm_manager.resolve(&message_id, true, None) {
        Ok(Res::ok(true))
    } else {
        Err(AppError::Business("确认已超时或已处理".into()))
    }
}

/// 取消待确认 SQL（可选携带取消原因）
#[tauri::command(rename_all = "camelCase")]
pub async fn datasource_sql_cancel(
    state: State<'_, AppState>,
    message_id: String,
    reason: Option<String>,
) -> Result<Res<bool>, AppError> {
    if state.db_confirm_manager.resolve(&message_id, false, reason) {
        Ok(Res::ok(true))
    } else {
        Err(AppError::Business("确认已超时或已处理".into()))
    }
}

/// SQL 执行记录分页查询（仿 ops_audit_list）
#[tauri::command(rename_all = "camelCase")]
pub async fn datasource_sql_list(
    state: State<'_, AppState>,
    filter: OpsSqlExecQueryFilter,
) -> Result<Res<OpsSqlExecRecordPage>, AppError> {
    let page = state
        .ops_sql_exec_record_mapper
        .select_page(&filter)
        .await?;
    Ok(Res::ok(page))
}

// ─── 表清单 / 表结构 ─────────────────────────────────────────

/// 表清单（按 db_type 方言查询；Redis 为 SCAN 键清单）
#[tauri::command(rename_all = "camelCase")]
pub async fn datasource_table_list(
    state: State<'_, AppState>,
    datasource_id: String,
) -> Result<Res<Vec<OpsTableInfoVo>>, AppError> {
    let po = state
        .ops_datasource_mapper
        .get_by_id(&datasource_id)
        .await?
        .ok_or_else(|| AppError::NotFound("数据源不存在".into()))?;
    let cfg = to_datasource_config(&po)?;
    let max_rows = read_db_config(&state, "opsDbQueryMaxRows", "1000")
        .await
        .trim()
        .parse::<usize>()
        .unwrap_or(1000)
        .clamp(1, 100000);

    let (sql, params) = crate::config::db_adapter::metadata::list_tables(&cfg, max_rows);

    let outcome = state
        .datasource_pool
        .exec_sql(&cfg, &sql, &params, max_rows)
        .await?;
    let tables = outcome
        .rows
        .iter()
        .map(|row| OpsTableInfoVo {
            name: row
                .values
                .first()
                .map(|v| v.to_display_string())
                .unwrap_or_default(),
            comment: row.get("TABLE_COMMENT").map(|v| v.to_display_string()),
            row_count: row
                .get("TABLE_ROWS")
                .and_then(|v| v.to_display_string().parse::<i64>().ok()),
        })
        .collect();
    Ok(Res::ok(tables))
}

/// 表结构（Redis 为键 TYPE 信息）
#[tauri::command(rename_all = "camelCase")]
pub async fn datasource_table_desc(
    state: State<'_, AppState>,
    datasource_id: String,
    table: String,
) -> Result<Res<Vec<OpsColumnInfoVo>>, AppError> {
    let po = state
        .ops_datasource_mapper
        .get_by_id(&datasource_id)
        .await?
        .ok_or_else(|| AppError::NotFound("数据源不存在".into()))?;
    let cfg = to_datasource_config(&po)?;

    // Redis：TYPE <key> 单列结果
    if cfg.db_type == DbType::Redis {
        let outcome = state
            .datasource_pool
            .exec_sql(&cfg, "TYPE", &[DbValue::Text(table.clone())], 1)
            .await?;
        let col_type = outcome
            .rows
            .first()
            .and_then(|r| r.values.first())
            .map(|v| v.to_display_string())
            .unwrap_or_else(|| "none".to_string());
        return Ok(Res::ok(vec![OpsColumnInfoVo {
            name: table,
            col_type,
            nullable: None,
            key: None,
            default_value: None,
            comment: None,
        }]));
    }

    let (sql, params) = crate::config::db_adapter::metadata::columns(&cfg, &table);

    let outcome = state
        .datasource_pool
        .exec_sql(&cfg, &sql, &params, 10000)
        .await?;
    let get = |row: &DbRow, names: &[&str]| {
        names
            .iter()
            .find_map(|n| row.get(n))
            .map(|v| v.to_display_string())
    };
    let columns = outcome
        .rows
        .iter()
        .map(|row| {
            let nullable_raw = get(row, &["IS_NULLABLE", "is_nullable", "notnull"]);
            let nullable = nullable_raw.as_deref().map(|v| {
                // information_schema: YES/NO；sqlite pragma: notnull 0/1
                matches!(v, "YES" | "Y" | "0")
            });
            OpsColumnInfoVo {
                name: get(row, &["COLUMN_NAME", "column_name", "name"]).unwrap_or_default(),
                col_type: get(row, &["COLUMN_TYPE", "DATA_TYPE", "data_type", "type"])
                    .unwrap_or_default(),
                nullable,
                key: get(row, &["COLUMN_KEY", "pk"]).filter(|k| !k.is_empty() && k != "0"),
                default_value: get(row, &["COLUMN_DEFAULT", "column_default", "dflt_value"]),
                comment: get(row, &["COLUMN_COMMENT"]),
            }
        })
        .collect();
    Ok(Res::ok(columns))
}

// ─── 指标 ────────────────────────────────────────────────────

/// 手动触发单台（id 提供时）或全部数据源立即采集一次（仿 ops_server_refresh）；
/// 指标采集全等级可用（采集器内告警判定仍仅高级运行）
#[tauri::command(rename_all = "camelCase")]
pub async fn datasource_refresh(
    state: State<'_, AppState>,
    id: Option<String>,
) -> Result<Res<Vec<OpsDbRefreshResult>>, AppError> {
    let results = state.ops_db_metric_collector.refresh(id).await?;
    Ok(Res::ok(results))
}

/// 每个数据源最新一条采样（列表页/仪表盘水位展示，仿 ops_metric_latest）
#[tauri::command(rename_all = "camelCase")]
pub async fn datasource_metric_latest(
    state: State<'_, AppState>,
) -> Result<Res<Vec<OpsDatasourceMetricPo>>, AppError> {
    let rows = state
        .ops_datasource_metric_mapper
        .select_latest_all()
        .await?;
    Ok(Res::ok(rows))
}

/// 指定数据源近 N 分钟指标明细序列（默认 60 分钟，升序，仿 ops_metric_series）；
/// 更长周期趋势由小时/日聚合表承载（DbMetricAggregator 滚算）
#[tauri::command(rename_all = "camelCase")]
pub async fn datasource_metric_series(
    state: State<'_, AppState>,
    datasource_id: String,
    minutes: Option<i64>,
) -> Result<Res<Vec<OpsDatasourceMetricPo>>, AppError> {
    let minutes = minutes.unwrap_or(60).clamp(1, 1440);
    let end = chrono::Utc::now();
    let start = end - chrono::Duration::minutes(minutes);
    let fmt = "%Y-%m-%d %H:%M:%S";
    let rows = state
        .ops_datasource_metric_mapper
        .select_by_datasource_time_range(
            &datasource_id,
            &start.format(fmt).to_string(),
            &end.format(fmt).to_string(),
        )
        .await?;
    Ok(Res::ok(rows))
}

/// 指定数据源某指标的小时/日聚合序列（§4.4，仿 ops_metric_daily_series）。
/// level = "hourly" 查小时聚合表，"day"（默认）查日聚合表；
/// from/to 与粒度对齐：hourly 为 'YYYY-MM-DD HH:MM:SS'，day 为 'YYYY-MM-DD'。
#[tauri::command(rename_all = "camelCase")]
pub async fn datasource_metric_agg_series(
    state: State<'_, AppState>,
    datasource_id: String,
    metric: String,
    level: Option<String>,
    from: String,
    to: String,
) -> Result<Res<Vec<MetricSeriesPoint>>, AppError> {
    let points: Vec<MetricSeriesPoint> = match level.as_deref().unwrap_or("day") {
        "hourly" => state
            .ops_datasource_metric_hourly_mapper
            .select_series(&datasource_id, &metric, &from, &to)
            .await?
            .into_iter()
            .map(|r| MetricSeriesPoint {
                label: r.hour,
                avg: r.avg,
                min: r.min,
                max: r.max,
                p95: r.p95,
                sample_count: r.sample_count,
            })
            .collect(),
        "day" => state
            .ops_datasource_metric_daily_mapper
            .select_series(&datasource_id, &metric, &from, &to)
            .await?
            .into_iter()
            .map(|r| MetricSeriesPoint {
                label: r.day,
                avg: r.avg,
                min: r.min,
                max: r.max,
                p95: r.p95,
                sample_count: r.sample_count,
            })
            .collect(),
        other => {
            return Err(AppError::Validation(format!(
                "不支持的聚合粒度: {other}（hourly/day）"
            )))
        }
    };
    Ok(Res::ok(points))
}

// ─── 主密钥（§6.2）───────────────────────────────────────────

/// 主密钥状态（是否已初始化 {data_dir}/secret.key）
#[tauri::command(rename_all = "camelCase")]
pub async fn datasource_master_key_status(
    state: State<'_, AppState>,
) -> Result<Res<OpsMasterKeyStatusVo>, AppError> {
    Ok(Res::ok(OpsMasterKeyStatusVo {
        initialized: credential_crypto::is_master_key_initialized(&state.data_dir),
    }))
}

/// 重置主密钥：删除 secret.key 并重新生成。
/// 重置后所有已存加密凭证无法解密，各数据源凭证需重新录入（§12 逃生通道）。
#[tauri::command(rename_all = "camelCase")]
pub async fn datasource_reset_master_key(
    state: State<'_, AppState>,
) -> Result<Res<bool>, AppError> {
    let path = credential_crypto::master_key_path(&state.data_dir);
    if path.exists() {
        std::fs::remove_file(&path)
            .map_err(|e| AppError::Internal(format!("删除主密钥文件失败: {e}")))?;
    }
    credential_crypto::ensure_master_key(&state.data_dir)?;
    // 旧密钥加密的连接全部失效，清空连接池强制重建（重建会因解密失败报错并提示重录凭证）
    state.datasource_pool.disconnect_all().await;
    tracing::warn!("[ops-db] 主密钥已重置，所有加密凭证失效，需重新录入各数据源凭证");
    Ok(Res::ok(true))
}
