//! 数据源指标采集定时任务（03-后端模块设计 §4.13）
//!
//! 周期采集（默认 60s，`system_config` 的 `opsDbCollectIntervalSec` 可配，每轮循环重读、
//! 修改后即时生效无需重启）并发采样（信号量上限 8）。使用等级：指标采集全等级运行
//! （数据源管理页指标图表/水位的数据来源）；高级等级跳过 offline 数据源（已失联但仍挂有
//! 未恢复「数据源失联」告警的数据源继续探测，照 `ops_metric_collector.rs` 的
//! `lost_server_ids` 过滤逻辑），低等级无告警标记、全量采集以便恢复连通自动转回 online。
//! 采集器内的告警链路（阈值判定/失联告警）仅高级等级运行，低等级只采集指标与状态
//! 供页面展示，不产生告警与通知（每轮循环重读等级，切换后下一轮生效）。
//!
//! 采样走 `DatasourceConnectionPool` + 适配器的 `MetricCapability`（§4.2，`None` 能力的
//! 数据源跳过指标采集、只做连通探测），只读系统查询，不经 SQL 风险判定器（系统内置自动
//! 流程，同服务器采集现状）；`MetricCapability::collect` 为同步接口，在 `spawn_blocking`
//! 中执行（同步/异步驱动差异已在适配器内收敛），单轮探测/采集超时 `opsDbTestTimeoutSec`
//! （默认 10s，超时只放弃等待，后台 blocking 任务随连接空闲超时回收）。
//!
//! ── 采集 KV 契约（适配器 `collect()` 返回 `Vec<(String, String)>` 的键约定）──
//! - 瞬时值/比率：直接用 `ops_datasource_metric` 列名（`active_conns` / `max_conns` /
//!   `threads_running` / `buffer_pool_hit_ratio` / `repl_lag_sec` / `data_size_mb` 等）；
//! - 计数器型指标：键为 `xxx_total`（`questions_total` / `com_select_total` /
//!   `com_insert_total` / `com_update_total` / `com_delete_total` / `com_commit_total` /
//!   `com_rollback_total` / `threads_created_total` / `aborted_conns_total` /
//!   `slow_queries_total` / `select_scan_total` / `full_join_scan_total` /
//!   `tmp_disk_tables_total` / `sort_merge_passes_total` / `row_lock_waits_total` /
//!   `table_lock_waits_total` / `deadlocks_total` / `connection_errors_total`），
//!   值为**单调累计原始值**，差值换算由采集器完成；
//! - `slow_queries_window`：无累计源时的窗口慢查询瞬时计数（PG 长查询计数 /
//!   Redis SLOWLOG 长度），仅在 `slow_queries_total` 缺失时生效；
//! - `extra_json`：长尾指标 JSON 字符串（各库表大小 Top、阻塞明细、Redis 专属等）；
//! - 未提供的键取默认：数值 0，复制类（`repl_*`）与 `buffer_pool_hit_ratio` 为 -1
//!   （-1 = 无复制 / 未采集，采集器跳过对应告警判定并恢复既有告警，防误报）；
//! - `latency_ms` 缺省时由采集器以整轮采集耗时兜底；
//! - 长查询/长事务判定阈值（`opsDbLongQuerySec` / `opsDbLongTxSec`）由适配器
//!   自行经 `SystemConfigMapper` 读取（`MetricCapability::collect` 接口不带参数）。
//!
//! 差值换算（§5.2）：速率型（QPS/TPS/按语句 QPS）= 与上次采样差值 ÷ 实际间隔，
//! 计数型（慢查询/死锁/连接错误等）取窗口差值，首次采样记 0（照服务器网络速率采样
//! 算法）；计数器复位（当前值 < 上次值，如数据库重启）按 0 处理。`conn_used_pct` /
//! `slow_query_rate` / `rollback_rate` 由采集器按水位/差值计算。
//!
//! 告警规则（§5.3，阈值取 system_config）：连接使用率 critical/warning 两级、
//! threads_running、窗口慢查询数、慢查询率、死锁（≥1 critical）、复制中断、主从延迟、
//! 事务回滚率、连接错误数、Redis 缓存命中率过低。同数据源同指标未恢复告警不重复插入只
//! touch（连接使用率两级用 `refresh_unresolved` 同步等级）；指标回落自动 resolve。
//! 告警复用 `ops_alert` 表：`server_id` 存 `datasource_id`，message 前缀「数据源 {name}」。
//!
//! 失败处理：连续 `opsDbOfflineFailCount`（默认 3）次采样失败 → `status='offline'` +
//! critical「数据源失联」告警；恢复连通自动转 online 并 resolve 失联告警。
//! 写入后清理过期明细（`opsDbMetricRetentionHours` 默认 24h）。

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crab_storage::entity::{OpsDatasourceMetricPo, OpsDatasourcePo};
use crab_storage::mapper::{
    OpsAlertMapper, OpsDatasourceMapper, OpsDatasourceMetricMapper, SystemConfigMapper,
};
use crab_storage::OpsAlertPo;
use tokio::sync::{Mutex, Semaphore};

use super::datasource_pool::DatasourceConnectionPool;
use super::db_adapter::{AdapterRegistry, DatasourceConfig, DbConnection, DbType};
use super::notify::NotifyDispatcher;

/// 默认采集间隔（秒）
const DEFAULT_INTERVAL_SECS: u64 = 60;
/// 并发采样上限
const MAX_CONCURRENT: usize = 8;
/// 默认连续失败多少次置离线
const DEFAULT_FAIL_COUNT: u32 = 3;
/// 默认明细保留时长（小时）
const DEFAULT_RETENTION_HOURS: i64 = 24;
/// 默认单轮探测超时（秒）
const DEFAULT_TEST_TIMEOUT_SECS: u64 = 10;

/// 连接使用率 critical 默认阈值 %
const CONN_PCT_CRITICAL_DEFAULT: f64 = 90.0;
/// 连接使用率 warning 默认阈值 %
const CONN_PCT_WARNING_DEFAULT: f64 = 75.0;
/// SQL 执行线程数默认告警阈值
const THREADS_RUNNING_DEFAULT: i64 = 50;
/// 窗口慢查询数默认告警阈值
const SLOW_QUERY_DEFAULT: i64 = 10;
/// 慢查询率默认告警阈值 %
const SLOW_QUERY_RATE_DEFAULT: f64 = 10.0;
/// 主从延迟 critical 默认阈值（秒）
const REPL_LAG_CRITICAL_DEFAULT: i64 = 60;
/// 事务回滚率默认告警阈值 %
const ROLLBACK_RATE_DEFAULT: f64 = 5.0;
/// 周期内连接错误数默认告警阈值
const CONN_ERRORS_DEFAULT: i64 = 10;
/// Redis 缓存命中率默认告警阈值 %（低于则 warning）
const REDIS_HIT_RATIO_DEFAULT: f64 = 90.0;

/// 失联告警关键字（message 前缀「数据源 {name}」，touch/resolve 按关键字 LIKE 匹配）
const LOST_KEYWORD: &str = "数据源失联";

/// 适配器一次采集的解析结果（七大类瞬时值 + 累计计数器快照）。
///
/// 由 `parse_raw_sample` 从适配器 KV 对解析（键约定见模块头注释）；
/// 未提供的键取 `Default`：数值 0，复制类与 `buffer_pool_hit_ratio` 为 -1。
#[derive(Debug, Clone)]
pub struct DbMetricRawSample {
    /// 探测延迟 ms（首个轻量查询耗时；0 = 由采集器按整轮耗时兜底）
    pub latency_ms: f64,
    // ── ① 连接与会话（瞬时值）──
    pub active_conns: i64,
    pub max_conns: i64,
    pub max_used_conns: i64,
    pub threads_running: i64,
    pub threads_connected: i64,
    pub sleep_conns: i64,
    pub long_running_queries: i64,
    pub long_running_txs: i64,
    // ── ③ 锁与并发（瞬时值）──
    pub row_lock_wait_us: f64,
    pub blocking_sessions: i64,
    // ── ④ 缓存效率（比率；hit_ratio 未采集为 -1）──
    pub buffer_pool_hit_ratio: f64,
    pub buffer_pool_used_pct: f64,
    pub dirty_page_pct: f64,
    // ── ⑤ 复制状态（无主从为 -1）──
    pub repl_io_running: i64,
    pub repl_sql_running: i64,
    pub repl_lag_sec: i64,
    pub relay_log_pending: i64,
    // ── ⑥ 空间与容量（瞬时值）──
    pub data_size_mb: f64,
    pub index_size_mb: f64,
    pub data_free_mb: f64,
    pub log_size_mb: f64,
    // ── ⑦ 其他瞬时值 ──
    pub open_tables: i64,
    /// 长尾指标 JSON（各库表大小 Top、阻塞明细、等待事件、Redis 专属等）
    pub extra_json: Option<String>,
    // ── 累计计数器（单调递增；None = 无累计源，对应列记 0）──
    /// MySQL Questions / PG pg_stat_statements.calls → qps
    pub questions_total: Option<i64>,
    pub com_select_total: Option<i64>,
    pub com_insert_total: Option<i64>,
    pub com_update_total: Option<i64>,
    pub com_delete_total: Option<i64>,
    pub com_commit_total: Option<i64>,
    pub com_rollback_total: Option<i64>,
    pub threads_created_total: Option<i64>,
    pub aborted_conns_total: Option<i64>,
    pub slow_queries_total: Option<i64>,
    /// 无累计源时的窗口慢查询瞬时计数（PG 长查询计数 / Redis SLOWLOG 长度）
    pub slow_queries_window: Option<i64>,
    pub select_scan_total: Option<i64>,
    pub full_join_scan_total: Option<i64>,
    pub tmp_disk_tables_total: Option<i64>,
    pub sort_merge_passes_total: Option<i64>,
    pub row_lock_waits_total: Option<i64>,
    pub table_lock_waits_total: Option<i64>,
    pub deadlocks_total: Option<i64>,
    pub connection_errors_total: Option<i64>,
}

impl Default for DbMetricRawSample {
    fn default() -> Self {
        Self {
            latency_ms: 0.0,
            active_conns: 0,
            max_conns: 0,
            max_used_conns: 0,
            threads_running: 0,
            threads_connected: 0,
            sleep_conns: 0,
            long_running_queries: 0,
            long_running_txs: 0,
            row_lock_wait_us: 0.0,
            blocking_sessions: 0,
            buffer_pool_hit_ratio: -1.0,
            buffer_pool_used_pct: 0.0,
            dirty_page_pct: 0.0,
            repl_io_running: -1,
            repl_sql_running: -1,
            repl_lag_sec: -1,
            relay_log_pending: 0,
            data_size_mb: 0.0,
            index_size_mb: 0.0,
            data_free_mb: 0.0,
            log_size_mb: 0.0,
            open_tables: 0,
            extra_json: None,
            questions_total: None,
            com_select_total: None,
            com_insert_total: None,
            com_update_total: None,
            com_delete_total: None,
            com_commit_total: None,
            com_rollback_total: None,
            threads_created_total: None,
            aborted_conns_total: None,
            slow_queries_total: None,
            slow_queries_window: None,
            select_scan_total: None,
            full_join_scan_total: None,
            tmp_disk_tables_total: None,
            sort_merge_passes_total: None,
            row_lock_waits_total: None,
            table_lock_waits_total: None,
            deadlocks_total: None,
            connection_errors_total: None,
        }
    }
}

/// 解析适配器 `collect()` 返回的 KV 对（键约定见模块头注释）；
/// 值解析失败的键跳过，未知键忽略（长尾由适配器自行打包进 `extra_json`）
fn parse_raw_sample(pairs: &[(String, String)]) -> DbMetricRawSample {
    let mut raw = DbMetricRawSample::default();
    for (key, value) in pairs {
        let value = value.trim();
        let i64_val = || value.parse::<i64>().ok();
        let f64_val = || value.parse::<f64>().ok();
        match key.as_str() {
            "latency_ms" => raw.latency_ms = f64_val().unwrap_or(0.0),
            "active_conns" => raw.active_conns = i64_val().unwrap_or(0),
            "max_conns" => raw.max_conns = i64_val().unwrap_or(0),
            "max_used_conns" => raw.max_used_conns = i64_val().unwrap_or(0),
            "threads_running" => raw.threads_running = i64_val().unwrap_or(0),
            "threads_connected" => raw.threads_connected = i64_val().unwrap_or(0),
            "sleep_conns" => raw.sleep_conns = i64_val().unwrap_or(0),
            "long_running_queries" => raw.long_running_queries = i64_val().unwrap_or(0),
            "long_running_txs" => raw.long_running_txs = i64_val().unwrap_or(0),
            "row_lock_wait_us" => raw.row_lock_wait_us = f64_val().unwrap_or(0.0),
            "blocking_sessions" => raw.blocking_sessions = i64_val().unwrap_or(0),
            "buffer_pool_hit_ratio" => raw.buffer_pool_hit_ratio = f64_val().unwrap_or(-1.0),
            "buffer_pool_used_pct" => raw.buffer_pool_used_pct = f64_val().unwrap_or(0.0),
            "dirty_page_pct" => raw.dirty_page_pct = f64_val().unwrap_or(0.0),
            "repl_io_running" => raw.repl_io_running = i64_val().unwrap_or(-1),
            "repl_sql_running" => raw.repl_sql_running = i64_val().unwrap_or(-1),
            "repl_lag_sec" => raw.repl_lag_sec = i64_val().unwrap_or(-1),
            "relay_log_pending" => raw.relay_log_pending = i64_val().unwrap_or(0),
            "data_size_mb" => raw.data_size_mb = f64_val().unwrap_or(0.0),
            "index_size_mb" => raw.index_size_mb = f64_val().unwrap_or(0.0),
            "data_free_mb" => raw.data_free_mb = f64_val().unwrap_or(0.0),
            "log_size_mb" => raw.log_size_mb = f64_val().unwrap_or(0.0),
            "open_tables" => raw.open_tables = i64_val().unwrap_or(0),
            "extra_json" => raw.extra_json = Some(value.to_string()),
            "questions_total" => raw.questions_total = i64_val(),
            "com_select_total" => raw.com_select_total = i64_val(),
            "com_insert_total" => raw.com_insert_total = i64_val(),
            "com_update_total" => raw.com_update_total = i64_val(),
            "com_delete_total" => raw.com_delete_total = i64_val(),
            "com_commit_total" => raw.com_commit_total = i64_val(),
            "com_rollback_total" => raw.com_rollback_total = i64_val(),
            "threads_created_total" => raw.threads_created_total = i64_val(),
            "aborted_conns_total" => raw.aborted_conns_total = i64_val(),
            "slow_queries_total" => raw.slow_queries_total = i64_val(),
            "slow_queries_window" => raw.slow_queries_window = i64_val(),
            "select_scan_total" => raw.select_scan_total = i64_val(),
            "full_join_scan_total" => raw.full_join_scan_total = i64_val(),
            "tmp_disk_tables_total" => raw.tmp_disk_tables_total = i64_val(),
            "sort_merge_passes_total" => raw.sort_merge_passes_total = i64_val(),
            "row_lock_waits_total" => raw.row_lock_waits_total = i64_val(),
            "table_lock_waits_total" => raw.table_lock_waits_total = i64_val(),
            "deadlocks_total" => raw.deadlocks_total = i64_val(),
            "connection_errors_total" => raw.connection_errors_total = i64_val(),
            _ => {}
        }
    }
    raw
}

/// `OpsDatasourcePo` → 连接池/适配器用的 `DatasourceConfig`（凭证保持密文，
/// 明文仅由连接池在建连瞬间解密填充，见 `datasource_pool.rs` 凭证流注释）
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

/// 差值换算后的指标（速率型已 ÷ 实际间隔，计数型为窗口差值，首采全 0）
#[derive(Debug, Clone, Default)]
struct DiffedMetrics {
    qps: f64,
    qps_select: f64,
    qps_insert: f64,
    qps_update: f64,
    qps_delete: f64,
    qps_commit: f64,
    tps: f64,
    threads_created: i64,
    aborted_conns: i64,
    slow_queries: i64,
    slow_query_rate: f64,
    select_scan: i64,
    full_join_scan: i64,
    tmp_disk_tables: i64,
    sort_merge_passes: i64,
    row_lock_waits: i64,
    table_lock_waits: i64,
    deadlocks: i64,
    connection_errors: i64,
    rollback_rate: f64,
}

/// 计数器差值：任一缺源返回 None；计数器复位（cur < prev）按 0 处理
fn counter_delta(prev: Option<i64>, cur: Option<i64>) -> Option<i64> {
    match (prev, cur) {
        // saturating_sub 只防 i64 溢出，复位（负差值）需再 max(0) 归零
        (Some(p), Some(c)) => Some(c.saturating_sub(p).max(0)),
        _ => None,
    }
}

/// 差值 ÷ 实际间隔换算速率；无源记 0
fn rate(delta: Option<i64>, elapsed_secs: f64) -> f64 {
    delta.map(|d| d as f64 / elapsed_secs).unwrap_or(0.0)
}

/// 计数差值；无源记 0
fn count(delta: Option<i64>) -> i64 {
    delta.unwrap_or(0)
}

/// 与上次原始采样对比做差值换算（照服务器网络速率采样算法）；
/// `prev` 为 None（首采）时全部记 0。`elapsed_secs` 为距上次采样的实际秒数。
fn apply_counter_diffs(
    prev: Option<&DbMetricRawSample>,
    cur: &DbMetricRawSample,
    elapsed_secs: f64,
) -> DiffedMetrics {
    let elapsed = elapsed_secs.max(1.0);
    let delta = |pick: fn(&DbMetricRawSample) -> Option<i64>| {
        counter_delta(prev.and_then(|p| pick(p)), pick(cur))
    };
    let d_questions = delta(|s| s.questions_total);
    let d_commit = delta(|s| s.com_commit_total);
    let d_rollback = delta(|s| s.com_rollback_total);
    let d_slow = delta(|s| s.slow_queries_total);

    // 慢查询数：优先累计计数器差值；无累计源时用适配器给的窗口瞬时值
    let slow_queries = match (cur.slow_queries_total, cur.slow_queries_window) {
        (Some(_), _) => count(d_slow),
        (None, Some(window)) => window,
        (None, None) => 0,
    };
    // 慢查询率 % = 窗口慢查询差值 / 窗口总查询差值（总查询未知记 0）
    let slow_query_rate = match (d_slow, d_questions) {
        (Some(slow), Some(questions)) if questions > 0 => slow as f64 / questions as f64 * 100.0,
        _ => 0.0,
    };
    // 事务回滚率 % = 窗口回滚差值 / (窗口提交+回滚差值)
    let rollback_rate = match (d_rollback, d_commit) {
        (Some(rb), Some(cm)) if cm + rb > 0 => rb as f64 / (cm + rb) as f64 * 100.0,
        _ => 0.0,
    };
    // TPS = (Δcommit + Δrollback) / 间隔
    let tps = match (d_commit, d_rollback) {
        (Some(cm), Some(rb)) => (cm + rb) as f64 / elapsed,
        (Some(cm), None) => cm as f64 / elapsed,
        (None, Some(rb)) => rb as f64 / elapsed,
        (None, None) => 0.0,
    };

    DiffedMetrics {
        qps: rate(d_questions, elapsed),
        qps_select: rate(delta(|s| s.com_select_total), elapsed),
        qps_insert: rate(delta(|s| s.com_insert_total), elapsed),
        qps_update: rate(delta(|s| s.com_update_total), elapsed),
        qps_delete: rate(delta(|s| s.com_delete_total), elapsed),
        qps_commit: rate(d_commit, elapsed),
        tps,
        threads_created: count(delta(|s| s.threads_created_total)),
        aborted_conns: count(delta(|s| s.aborted_conns_total)),
        slow_queries,
        slow_query_rate,
        select_scan: count(delta(|s| s.select_scan_total)),
        full_join_scan: count(delta(|s| s.full_join_scan_total)),
        tmp_disk_tables: count(delta(|s| s.tmp_disk_tables_total)),
        sort_merge_passes: count(delta(|s| s.sort_merge_passes_total)),
        row_lock_waits: count(delta(|s| s.row_lock_waits_total)),
        table_lock_waits: count(delta(|s| s.table_lock_waits_total)),
        deadlocks: count(delta(|s| s.deadlocks_total)),
        connection_errors: count(delta(|s| s.connection_errors_total)),
        rollback_rate,
    }
}

/// 每轮重读的告警阈值配置（§5.3）
#[derive(Debug, Clone, Copy)]
struct DbAlertThresholds {
    conn_pct_critical: f64,
    conn_pct_warning: f64,
    threads_running: i64,
    slow_query_count: i64,
    slow_query_rate: f64,
    repl_lag_critical: i64,
    rollback_rate: f64,
    conn_errors: i64,
    redis_hit_ratio: f64,
}

/// 每轮重读的采集配置
#[derive(Debug, Clone, Copy)]
struct CollectConfig {
    max_fail_count: u32,
    retention_hours: i64,
    test_timeout_secs: u64,
    thresholds: DbAlertThresholds,
}

/// 手动刷新单个/全部数据源的结果
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsDbRefreshResult {
    pub datasource_id: String,
    pub ok: bool,
    pub error: Option<String>,
}

/// 数据源指标采集器（§5.1）
pub struct OpsDbMetricCollector {
    datasource_pool: Arc<DatasourceConnectionPool>,
    adapter_registry: Arc<AdapterRegistry>,
    ops_datasource_mapper: Arc<dyn OpsDatasourceMapper>,
    ops_datasource_metric_mapper: Arc<dyn OpsDatasourceMetricMapper>,
    ops_alert_mapper: Arc<dyn OpsAlertMapper>,
    system_config_mapper: Arc<dyn SystemConfigMapper>,
    /// 单数据源连续采样失败计数
    fail_counts: Mutex<HashMap<String, u32>>,
    /// 上次原始采样（datasource_id -> (累计计数器快照, 采样时刻)），用于差值换算
    prev_raw: Mutex<HashMap<String, (DbMetricRawSample, Instant)>>,
    /// 通知调度器（延迟注入：app_state 构造 notify_dispatcher 后回填）
    notify_dispatcher: std::sync::Mutex<Option<Arc<NotifyDispatcher>>>,
}

impl OpsDbMetricCollector {
    pub fn new(
        datasource_pool: Arc<DatasourceConnectionPool>,
        adapter_registry: Arc<AdapterRegistry>,
        ops_datasource_mapper: Arc<dyn OpsDatasourceMapper>,
        ops_datasource_metric_mapper: Arc<dyn OpsDatasourceMetricMapper>,
        ops_alert_mapper: Arc<dyn OpsAlertMapper>,
        system_config_mapper: Arc<dyn SystemConfigMapper>,
    ) -> Self {
        Self {
            datasource_pool,
            adapter_registry,
            ops_datasource_mapper,
            ops_datasource_metric_mapper,
            ops_alert_mapper,
            system_config_mapper,
            fail_counts: Mutex::new(HashMap::new()),
            prev_raw: Mutex::new(HashMap::new()),
            notify_dispatcher: std::sync::Mutex::new(None),
        }
    }

    /// 注入通知调度器（app_state 构造 notify_dispatcher 后回填）
    pub fn set_notify_dispatcher(&self, dispatcher: Arc<NotifyDispatcher>) {
        let mut guard = self.notify_dispatcher.lock().unwrap();
        *guard = Some(dispatcher);
    }

    /// 启动后台采集循环（集成代理在 lib.rs setup 调用）
    pub fn start(self: &Arc<Self>) {
        let collector = self.clone();
        tauri::async_runtime::spawn(async move {
            collector.run().await;
        });
    }

    /// 后台运行：每轮先重读采集周期 sleep，再采集全部目标数据源（周期修改即时生效）
    pub async fn run(self: &Arc<Self>) {
        tracing::info!("[ops-db] 数据源指标采集器已启动");
        super::ops_log_bridge::emit_collect_log(
            "INFO",
            "数据源采集",
            "数据源指标采集器",
            "定时任务",
            "已启动",
        );
        loop {
            // tokio::time::interval 创建后周期不可变，改用 sleep 循环以便每轮重读配置
            let interval_secs = self.read_interval_secs().await;
            tokio::time::sleep(Duration::from_secs(interval_secs)).await;
            // 指标采集全等级运行（数据源管理页指标数据来源）；
            // 采集器内告警链路仅高级（collect_targets 每轮重读等级，切换后下一轮生效）
            match self.collect_all().await {
                Ok(()) => {
                    tracing::info!("[ops-db] 周期采集完成");
                    super::ops_log_bridge::emit_collect_log(
                        "INFO",
                        "数据源采集",
                        "数据源周期采集",
                        "定时任务",
                        "采集完成",
                    );
                }
                Err(e) => {
                    tracing::warn!(error = %e, "[ops-db] 周期采集失败");
                    super::ops_log_bridge::emit_collect_log(
                        "WARN",
                        "数据源采集",
                        "数据源周期采集",
                        "定时任务",
                        &format!("采集失败：{e}"),
                    );
                }
            }
        }
    }

    async fn read_interval_secs(&self) -> u64 {
        self.read_u64_config("opsDbCollectIntervalSec", 10, 3600, DEFAULT_INTERVAL_SECS)
            .await
    }

    async fn read_collect_config(&self) -> CollectConfig {
        CollectConfig {
            max_fail_count: self
                .read_u32_config("opsDbOfflineFailCount", 1, 100, DEFAULT_FAIL_COUNT)
                .await,
            retention_hours: self
                .read_i64_config(
                    "opsDbMetricRetentionHours",
                    1,
                    8760,
                    DEFAULT_RETENTION_HOURS,
                )
                .await,
            test_timeout_secs: self
                .read_u64_config("opsDbTestTimeoutSec", 3, 60, DEFAULT_TEST_TIMEOUT_SECS)
                .await,
            thresholds: DbAlertThresholds {
                conn_pct_critical: self
                    .read_f64_config(
                        "opsDbConnPctCritical",
                        0.0,
                        100.0,
                        CONN_PCT_CRITICAL_DEFAULT,
                    )
                    .await,
                conn_pct_warning: self
                    .read_f64_config("opsDbConnPctWarning", 0.0, 100.0, CONN_PCT_WARNING_DEFAULT)
                    .await,
                threads_running: self
                    .read_i64_config(
                        "opsDbThreadsRunningThreshold",
                        1,
                        100000,
                        THREADS_RUNNING_DEFAULT,
                    )
                    .await,
                slow_query_count: self
                    .read_i64_config("opsDbSlowQueryThreshold", 1, 1000000, SLOW_QUERY_DEFAULT)
                    .await,
                slow_query_rate: self
                    .read_f64_config(
                        "opsDbSlowQueryRateWarning",
                        0.0,
                        100.0,
                        SLOW_QUERY_RATE_DEFAULT,
                    )
                    .await,
                repl_lag_critical: self
                    .read_i64_config("opsDbReplLagCritical", 1, 86400, REPL_LAG_CRITICAL_DEFAULT)
                    .await,
                rollback_rate: self
                    .read_f64_config(
                        "opsDbRollbackRateWarning",
                        0.0,
                        100.0,
                        ROLLBACK_RATE_DEFAULT,
                    )
                    .await,
                conn_errors: self
                    .read_i64_config("opsDbConnErrorsWarning", 1, 1000000, CONN_ERRORS_DEFAULT)
                    .await,
                redis_hit_ratio: self
                    .read_f64_config(
                        "opsRedisHitRatioWarning",
                        0.0,
                        100.0,
                        REDIS_HIT_RATIO_DEFAULT,
                    )
                    .await,
            },
        }
    }

    async fn read_u64_config(&self, key: &str, min: u64, max: u64, default: u64) -> u64 {
        self.system_config_mapper
            .select_by_key(key)
            .await
            .ok()
            .flatten()
            .and_then(|po| po.config_value)
            .and_then(|v| v.trim().parse::<u64>().ok())
            .filter(|&v| (min..=max).contains(&v))
            .unwrap_or(default)
    }

    async fn read_u32_config(&self, key: &str, min: u32, max: u32, default: u32) -> u32 {
        self.system_config_mapper
            .select_by_key(key)
            .await
            .ok()
            .flatten()
            .and_then(|po| po.config_value)
            .and_then(|v| v.trim().parse::<u32>().ok())
            .filter(|&v| (min..=max).contains(&v))
            .unwrap_or(default)
    }

    async fn read_i64_config(&self, key: &str, min: i64, max: i64, default: i64) -> i64 {
        self.system_config_mapper
            .select_by_key(key)
            .await
            .ok()
            .flatten()
            .and_then(|po| po.config_value)
            .and_then(|v| v.trim().parse::<i64>().ok())
            .filter(|&v| (min..=max).contains(&v))
            .unwrap_or(default)
    }

    async fn read_f64_config(&self, key: &str, min: f64, max: f64, default: f64) -> f64 {
        self.system_config_mapper
            .select_by_key(key)
            .await
            .ok()
            .flatten()
            .and_then(|po| po.config_value)
            .and_then(|v| v.trim().parse::<f64>().ok())
            .filter(|&v| v >= min && v <= max)
            .unwrap_or(default)
    }

    /// 采集全部目标数据源（信号量限流 8 并发）；
    /// 有未恢复「数据源失联」告警的离线数据源也一并探测，恢复连通即可自动转 online
    pub async fn collect_all(self: &Arc<Self>) -> Result<(), String> {
        // 使用等级每轮重读：告警链路仅高级运行（等级切换后下一轮生效，无需重启）
        let alerts_enabled = super::usage_level::read_usage_level(&self.system_config_mapper)
            .await
            .at_least(crab_chatagent::UsageLevel::Advanced);
        let datasources = self
            .ops_datasource_mapper
            .select_all()
            .await
            .map_err(|e| format!("查询数据源列表失败: {e}"))?;
        let targets: Vec<OpsDatasourcePo> = if alerts_enabled {
            let lost_datasource_ids: Vec<String> = self
                .ops_alert_mapper
                .select_unresolved(None)
                .await
                .unwrap_or_default()
                .into_iter()
                .filter(|a| a.message.contains(LOST_KEYWORD))
                .map(|a| a.server_id)
                .collect();
            datasources
                .into_iter()
                .filter(|ds| ds.status != "offline" || lost_datasource_ids.contains(&ds.id))
                .collect()
        } else {
            // 低等级无「数据源失联」告警标记：offline 数据源也纳入采集，
            // 恢复连通后由状态流转自动转回 online
            datasources
        };
        self.collect_targets(targets, alerts_enabled).await;
        Ok(())
    }

    /// 手动刷新：指定数据源或全部（含 offline，用于人工触发重连 / 新增后立即采集一次）
    pub async fn refresh(
        self: &Arc<Self>,
        id: Option<String>,
    ) -> Result<Vec<OpsDbRefreshResult>, String> {
        let targets = match id {
            Some(ds_id) => vec![self
                .ops_datasource_mapper
                .get_by_id(&ds_id)
                .await
                .map_err(|e| format!("查询数据源失败: {e}"))?
                .ok_or_else(|| "数据源不存在".to_string())?],
            None => self
                .ops_datasource_mapper
                .select_all()
                .await
                .map_err(|e| format!("查询数据源列表失败: {e}"))?,
        };
        let ids: Vec<String> = targets.iter().map(|ds| ds.id.clone()).collect();
        let alerts_enabled = super::usage_level::read_usage_level(&self.system_config_mapper)
            .await
            .at_least(crab_chatagent::UsageLevel::Advanced);
        self.collect_targets(targets, alerts_enabled).await;

        let fail_counts = self.fail_counts.lock().await;
        let results = ids
            .into_iter()
            .map(|ds_id| {
                let fails = fail_counts.get(&ds_id).copied().unwrap_or(0);
                OpsDbRefreshResult {
                    ok: fails == 0,
                    datasource_id: ds_id,
                    error: if fails == 0 {
                        None
                    } else {
                        Some(format!("采样失败（连续 {fails} 次）"))
                    },
                }
            })
            .collect();
        Ok(results)
    }

    async fn collect_targets(
        self: &Arc<Self>,
        targets: Vec<OpsDatasourcePo>,
        alerts_enabled: bool,
    ) {
        let config = self.read_collect_config().await;
        let semaphore = Arc::new(Semaphore::new(MAX_CONCURRENT));
        let mut handles = Vec::with_capacity(targets.len());
        for datasource in targets {
            let collector = self.clone();
            let permit = semaphore.clone().acquire_owned().await.unwrap();
            handles.push(tokio::spawn(async move {
                let _permit = permit;
                let method = format!("SQL 查询（{}）", datasource.db_type);
                match collector
                    .collect_datasource(&datasource, &config, alerts_enabled)
                    .await
                {
                    // 成功行的明细（方式 + 指标键值对）由 collect_datasource 内部推送
                    Ok(()) => {}
                    Err(e) => {
                        tracing::warn!(datasource_id = %datasource.id, error = %e, "[ops-db] 采样失败");
                        super::ops_log_bridge::emit_collect_log(
                            "WARN",
                            "数据源采集",
                            &datasource.name,
                            &method,
                            &format!("采样失败：{e}"),
                        );
                        collector
                            .on_collect_failure(&datasource, config.max_fail_count, alerts_enabled)
                            .await;
                    }
                }
            }));
        }
        for handle in handles {
            let _ = handle.await;
        }
    }

    /// 采集单个数据源：连通探测 →（有 MetricCapability 时）指标采集（spawn_blocking）→
    /// 差值换算 → 落库 + 过期清理 → 告警判定（仅高级）→ 状态流转
    async fn collect_datasource(
        self: &Arc<Self>,
        ds: &OpsDatasourcePo,
        config: &CollectConfig,
        alerts_enabled: bool,
    ) -> Result<(), String> {
        let cfg = to_datasource_config(ds)?;
        let timeout = Duration::from_secs(config.test_timeout_secs);
        // 采集日志用的方式与结果明细（方式=探测/采集手段，结果=采集到的内容）
        let mut log_method = format!("指标 SQL 采集（{}）", ds.db_type);
        // 两个分支都会在读取前赋值
        let log_detail;
        // 适配器无采集能力 / 未注册类型：只做连通探测（§5.1）
        let capability = self
            .adapter_registry
            .get_by_str(&ds.db_type)
            .ok()
            .and_then(|adapter| adapter.metric_collect());

        let metric_po = match capability {
            None => {
                let result =
                    tokio::time::timeout(timeout, self.datasource_pool.test_connection(&cfg))
                        .await
                        .map_err(|_| format!("连接探测超时（{}s）", config.test_timeout_secs))??;
                if !result.ok {
                    return Err(result.error.unwrap_or_else(|| "连接探测失败".to_string()));
                }
                log_method = "连通探测".to_string();
                log_detail = format!("连接正常，延迟 {}ms", result.latency_ms);
                let mut raw = DbMetricRawSample::default();
                raw.extra_json = Some(r#"{"available_metrics":["latency_ms"]}"#.into());
                self.build_metric_po(
                    &ds.id,
                    1,
                    result.latency_ms as f64,
                    &raw,
                    &DiffedMetrics::default(),
                )
            }
            Some(capability) => {
                let started = Instant::now();
                let conn: Arc<dyn DbConnection> = self.datasource_pool.get_or_connect(&cfg).await?;
                // spawn_blocking 线程内开启 SQL 记录，采集到的语句列表作为采集日志的"方式"列
                let collect_attempt = tokio::time::timeout(
                    timeout,
                    tokio::task::spawn_blocking(move || {
                        super::db_adapter::begin_sql_record();
                        let result = capability.collect(&conn);
                        (result, super::db_adapter::take_sql_record())
                    }),
                )
                .await;
                let (collect_result, sqls) = match collect_attempt {
                    Ok(Ok(result)) => result,
                    Ok(Err(e)) => return Err(format!("指标采集任务异常: {e}")),
                    Err(_) => {
                        if matches!(
                            cfg.db_type,
                            DbType::Doris
                                | DbType::Oceanbase
                                | DbType::Dameng8
                                | DbType::Kingbase
                                | DbType::Oracle
                        ) {
                            // JDBC 辅助进程或长连接可能已挂死，断开缓存连接便于下一轮重建
                            let pool = self.datasource_pool.clone();
                            let id = ds.id.clone();
                            tokio::spawn(async move { pool.disconnect(&id).await; });
                        }
                        return Err(format!(
                            "指标采集超时（{}s）",
                            config.test_timeout_secs
                        ));
                    }
                };
                let pairs = collect_result?;
                if !sqls.is_empty() {
                    log_method = super::ops_log_bridge::truncate(&sqls.join("\n"), 500);
                }
                // 采集内容：本轮采集到的 (指标名, 值) 键值对
                log_detail = super::ops_log_bridge::truncate(
                    &pairs
                        .iter()
                        .map(|(k, v)| format!("{k}={v}"))
                        .collect::<Vec<_>>()
                        .join(" · "),
                    300,
                );
                let mut raw = parse_raw_sample(&pairs);
                if matches!(cfg.db_type, DbType::Doris | DbType::Oceanbase | DbType::Dameng8 | DbType::Kingbase | DbType::Oracle) {
                    let mut extra = raw.extra_json.as_deref().and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok()).unwrap_or_else(|| serde_json::json!({}));
                    if let Some(object) = extra.as_object_mut() {
                        let mut keys = pairs.iter().map(|(key, _)| key.as_str()).collect::<Vec<_>>();
                        keys.push("latency_ms");
                        object.insert("available_metrics".into(), serde_json::json!(keys));
                    }
                    raw.extra_json = Some(extra.to_string());
                }
                let latency_ms = if raw.latency_ms > 0.0 {
                    raw.latency_ms
                } else {
                    started.elapsed().as_secs_f64() * 1000.0
                };

                // 差值换算：与上次原始采样对比（首采记 0）
                let (diffed, qps_available, slow_available) = {
                    let mut prev = self.prev_raw.lock().await;
                    let now = Instant::now();
                    let previous = prev.insert(ds.id.clone(), (raw.clone(), now));
                    let (prev_raw, elapsed_secs) = previous
                        .map(|(p, at)| (Some(p), at.elapsed().as_secs_f64()))
                        .unwrap_or((None, 0.0));
                    let qps_available = prev_raw.as_ref().and_then(|p| p.questions_total).is_some() && raw.questions_total.is_some();
                    let slow_available = raw.slow_queries_window.is_some()
                        || (prev_raw.as_ref().and_then(|p| p.slow_queries_total).is_some() && raw.slow_queries_total.is_some());
                    (apply_counter_diffs(prev_raw.as_ref(), &raw, elapsed_secs), qps_available, slow_available)
                };
                if matches!(cfg.db_type, DbType::Doris | DbType::Oceanbase | DbType::Dameng8 | DbType::Kingbase | DbType::Oracle) {
                    if let Some(extra) = raw.extra_json.as_deref().and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok()) {
                        let mut extra = extra;
                        if let Some(keys) = extra.get_mut("available_metrics").and_then(|v| v.as_array_mut()) {
                            if qps_available { keys.push(serde_json::json!("qps")); }
                            if slow_available { keys.push(serde_json::json!("slow_queries")); }
                        }
                        raw.extra_json = Some(extra.to_string());
                    }
                }

                // 阈值告警（仅完整采集路径判定；探测路径不判定防误报）；
                // 告警链路仅高级运行，低等级只采集指标供页面展示
                if alerts_enabled && !matches!(cfg.db_type, DbType::Doris | DbType::Oceanbase | DbType::Dameng8 | DbType::Kingbase | DbType::Oracle) {
                    self.check_alerts(ds, &raw, &diffed, &config.thresholds)
                        .await;
                }

                self.build_metric_po(&ds.id, 1, latency_ms, &raw, &diffed)
            }
        };

        self.ops_datasource_metric_mapper
            .insert(&metric_po)
            .await
            .map_err(|e| format!("写入数据源指标失败: {e}"))?;
        let _ = self
            .ops_datasource_metric_mapper
            .delete_expired(config.retention_hours)
            .await;

        // 采集日志：结果列放本轮采集到的指标键值对（或连通探测延迟）
        super::ops_log_bridge::emit_collect_log(
            "INFO",
            "数据源采集",
            &ds.name,
            &log_method,
            &log_detail,
        );

        // 连通恢复：清失败计数 + 恢复失联告警（告警链路仅高级运行）
        {
            let mut fail_counts = self.fail_counts.lock().await;
            fail_counts.remove(&ds.id);
        }
        if alerts_enabled {
            let _ = self
                .ops_alert_mapper
                .resolve_by_server_message(&ds.id, LOST_KEYWORD)
                .await;
        }

        // 状态流转：有未恢复告警 → warning，无 → online（同时刷新 last_connected_at）
        let has_unresolved = self
            .ops_alert_mapper
            .select_unresolved(Some(&ds.id))
            .await
            .map(|alerts| !alerts.is_empty())
            .unwrap_or(false);
        let status = if has_unresolved { "warning" } else { "online" };
        if ds.status != status {
            let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
            if let Err(e) = self
                .ops_datasource_mapper
                .update_status(&ds.id, status, Some(now))
                .await
            {
                tracing::warn!(datasource_id = %ds.id, error = %e, "[ops-db] 更新数据源状态失败");
            }
        }
        Ok(())
    }

    /// 组装指标采样行：conn_used_pct 由 active/max 计算（§5.2 标注「计算」）；
    /// hit_ratio 未采集（-1）时落库记 0
    fn build_metric_po(
        &self,
        datasource_id: &str,
        connected: i64,
        latency_ms: f64,
        raw: &DbMetricRawSample,
        diffed: &DiffedMetrics,
    ) -> OpsDatasourceMetricPo {
        let conn_used_pct = if raw.max_conns > 0 {
            raw.active_conns as f64 / raw.max_conns as f64 * 100.0
        } else {
            0.0
        };
        OpsDatasourceMetricPo {
            id: uuid::Uuid::new_v4().to_string(),
            datasource_id: datasource_id.to_string(),
            connected,
            latency_ms,
            active_conns: raw.active_conns,
            max_conns: raw.max_conns,
            conn_used_pct,
            max_used_conns: raw.max_used_conns,
            threads_running: raw.threads_running,
            threads_connected: raw.threads_connected,
            threads_created: diffed.threads_created,
            sleep_conns: raw.sleep_conns,
            aborted_conns: diffed.aborted_conns,
            long_running_queries: raw.long_running_queries,
            long_running_txs: raw.long_running_txs,
            qps: diffed.qps,
            qps_select: diffed.qps_select,
            qps_insert: diffed.qps_insert,
            qps_update: diffed.qps_update,
            qps_delete: diffed.qps_delete,
            qps_commit: diffed.qps_commit,
            tps: diffed.tps,
            slow_queries: diffed.slow_queries,
            slow_query_rate: diffed.slow_query_rate,
            select_scan: diffed.select_scan,
            full_join_scan: diffed.full_join_scan,
            tmp_disk_tables: diffed.tmp_disk_tables,
            sort_merge_passes: diffed.sort_merge_passes,
            row_lock_waits: diffed.row_lock_waits,
            row_lock_wait_us: raw.row_lock_wait_us,
            table_lock_waits: diffed.table_lock_waits,
            deadlocks: diffed.deadlocks,
            blocking_sessions: raw.blocking_sessions,
            buffer_pool_hit_ratio: raw.buffer_pool_hit_ratio.max(0.0),
            buffer_pool_used_pct: raw.buffer_pool_used_pct,
            dirty_page_pct: raw.dirty_page_pct,
            repl_io_running: raw.repl_io_running,
            repl_sql_running: raw.repl_sql_running,
            repl_lag_sec: raw.repl_lag_sec,
            relay_log_pending: raw.relay_log_pending,
            data_size_mb: raw.data_size_mb,
            index_size_mb: raw.index_size_mb,
            data_free_mb: raw.data_free_mb,
            log_size_mb: raw.log_size_mb,
            connection_errors: diffed.connection_errors,
            rollback_rate: diffed.rollback_rate,
            open_tables: raw.open_tables,
            extra_json: raw.extra_json.clone(),
            create_time: None,
        }
    }

    /// §5.3 告警规则判定（仅完整采集路径调用）
    async fn check_alerts(
        &self,
        ds: &OpsDatasourcePo,
        raw: &DbMetricRawSample,
        diffed: &DiffedMetrics,
        thresholds: &DbAlertThresholds,
    ) {
        // 连接使用率：critical/warning 两级（max_conns 不可用时不判定并恢复既有告警）
        if raw.max_conns > 0 {
            let conn_used_pct = raw.active_conns as f64 / raw.max_conns as f64 * 100.0;
            self.check_conn_usage(ds, conn_used_pct, thresholds).await;
        } else {
            let _ = self
                .ops_alert_mapper
                .resolve_by_server_message(&ds.id, "连接使用率")
                .await;
        }

        self.check_threshold(
            ds,
            "SQL 执行线程",
            raw.threads_running as f64,
            thresholds.threads_running as f64,
            " 个",
            "warning",
        )
        .await;
        self.check_threshold(
            ds,
            "慢查询数",
            diffed.slow_queries as f64,
            thresholds.slow_query_count as f64,
            " 个",
            "warning",
        )
        .await;
        self.check_threshold(
            ds,
            "慢查询率",
            diffed.slow_query_rate,
            thresholds.slow_query_rate,
            "%",
            "warning",
        )
        .await;

        // 死锁：窗口内 ≥ 1 → critical
        if diffed.deadlocks >= 1 {
            self.raise_alert(
                ds,
                "死锁",
                "critical",
                format!("窗口内死锁 {} 次", diffed.deadlocks),
            )
            .await;
        } else {
            let _ = self
                .ops_alert_mapper
                .resolve_by_server_message(&ds.id, "死锁")
                .await;
        }

        // 复制中断：任一线程观测为停止（0）→ critical；-1 无复制不判定并恢复既有告警
        if raw.repl_io_running == 0 || raw.repl_sql_running == 0 {
            self.raise_alert(
                ds,
                "复制中断",
                "critical",
                format!(
                    "复制线程停止（IO={}, SQL={}）",
                    raw.repl_io_running, raw.repl_sql_running
                ),
            )
            .await;
        } else {
            let _ = self
                .ops_alert_mapper
                .resolve_by_server_message(&ds.id, "复制中断")
                .await;
        }
        // 主从延迟：-1 无复制不判定并恢复既有告警
        if raw.repl_lag_sec >= 0 {
            self.check_threshold(
                ds,
                "主从延迟",
                raw.repl_lag_sec as f64,
                thresholds.repl_lag_critical as f64,
                " 秒",
                "critical",
            )
            .await;
        } else {
            let _ = self
                .ops_alert_mapper
                .resolve_by_server_message(&ds.id, "主从延迟")
                .await;
        }

        self.check_threshold(
            ds,
            "事务回滚率",
            diffed.rollback_rate,
            thresholds.rollback_rate,
            "%",
            "warning",
        )
        .await;
        self.check_threshold(
            ds,
            "连接错误数",
            diffed.connection_errors as f64,
            thresholds.conn_errors as f64,
            " 次",
            "warning",
        )
        .await;

        // Redis 缓存命中率过低：低于阈值 → warning；未采集（-1）跳过判定并恢复既有告警
        if ds.db_type == "redis" {
            if raw.buffer_pool_hit_ratio >= 0.0
                && raw.buffer_pool_hit_ratio < thresholds.redis_hit_ratio
            {
                self.raise_alert(
                    ds,
                    "缓存命中率过低",
                    "warning",
                    format!(
                        "缓存命中率 {:.1}% 低于阈值 {}%",
                        raw.buffer_pool_hit_ratio, thresholds.redis_hit_ratio as i64
                    ),
                )
                .await;
            } else {
                let _ = self
                    .ops_alert_mapper
                    .resolve_by_server_message(&ds.id, "缓存命中率过低")
                    .await;
            }
        }
    }

    /// 连接使用率两级告警：≥ critical → critical，≥ warning → warning，回落自动恢复；
    /// 已有未恢复告警用 `refresh_unresolved` 同步等级与内容（不重复插入）
    async fn check_conn_usage(
        &self,
        ds: &OpsDatasourcePo,
        value: f64,
        thresholds: &DbAlertThresholds,
    ) {
        let (level, threshold) = if value >= thresholds.conn_pct_critical {
            ("critical", thresholds.conn_pct_critical)
        } else if value >= thresholds.conn_pct_warning {
            ("warning", thresholds.conn_pct_warning)
        } else {
            let _ = self
                .ops_alert_mapper
                .resolve_by_server_message(&ds.id, "连接使用率")
                .await;
            return;
        };
        let message = format!(
            "数据源 {}：连接使用率 {:.1}% 超过阈值 {}%",
            ds.name, value, threshold as i64
        );
        let refreshed = self
            .ops_alert_mapper
            .refresh_unresolved(&ds.id, "连接使用率", level, &message)
            .await
            .unwrap_or(0);
        if refreshed == 0 {
            self.insert_alert(ds, "连接使用率", level, message).await;
        }
    }

    /// 阈值检查：超阈值 → 未恢复告警已存在只 touch，否则插入（analyze_status=pending）；
    /// 回落至阈值以下 → 自动恢复
    async fn check_threshold(
        &self,
        ds: &OpsDatasourcePo,
        keyword: &str,
        value: f64,
        threshold: f64,
        unit: &str,
        level: &str,
    ) {
        if value >= threshold {
            let message = format!(
                "{} {:.1}{} 超过阈值 {}{}",
                keyword, value, unit, threshold as i64, unit
            );
            self.raise_alert(ds, keyword, level, message).await;
        } else if let Err(e) = self
            .ops_alert_mapper
            .resolve_by_server_message(&ds.id, keyword)
            .await
        {
            tracing::warn!(datasource_id = %ds.id, error = %e, "[ops-db] 恢复告警失败");
        }
    }

    /// 通用告警写入：message 前缀「数据源 {name}」；同关键字已有未恢复告警只 touch，
    /// 否则插入（analyze_status=pending）并触发通知；§5.3b 联动排查由 OpsAlertAnalyzer 轮询拾取
    async fn raise_alert(&self, ds: &OpsDatasourcePo, keyword: &str, level: &str, detail: String) {
        let touched = self
            .ops_alert_mapper
            .touch_unresolved(&ds.id, keyword)
            .await
            .unwrap_or(0);
        if touched > 0 {
            return;
        }
        self.insert_alert(
            ds,
            keyword,
            level,
            format!("数据源 {}：{}", ds.name, detail),
        )
        .await;
    }

    /// 插入告警（message 需已含「数据源 {name}」前缀）并触发通知分发
    async fn insert_alert(&self, ds: &OpsDatasourcePo, title: &str, level: &str, message: String) {
        let alert = OpsAlertPo {
            id: uuid::Uuid::new_v4().to_string(),
            server_id: ds.id.clone(),
            entity_type: "datasource".to_string(),
            entity_id: String::new(),
            rule_key: String::new(),
            level: level.to_string(),
            message,
            resolved: 0,
            analyze_status: "pending".to_string(),
            analysis: None,
            analyze_quest_id: None,
            create_time: None,
            update_time: None,
            resolved_at: None,
        };
        if let Err(e) = self.ops_alert_mapper.insert(&alert).await {
            tracing::warn!(datasource_id = %ds.id, error = %e, "[ops-db] 插入告警失败");
        } else {
            self.try_dispatch_alert(&alert.id, &ds.id, level, title, &alert.message);
        }
    }

    /// 采样失败：连续 max_fail_count 次 → 置离线 + critical 失联告警（已有未恢复失联告警只 touch）
    async fn on_collect_failure(
        self: &Arc<Self>,
        ds: &OpsDatasourcePo,
        max_fail_count: u32,
        alerts_enabled: bool,
    ) {
        // 探测失败也落一条 connected=0 的明细（§3.3：探测失败时其余字段为 0）
        let mut raw = DbMetricRawSample::default();
        raw.extra_json = Some(r#"{"available_metrics":[]}"#.into());
        let _ = self
            .ops_datasource_metric_mapper
            .insert(&self.build_metric_po(
                &ds.id,
                0,
                0.0,
                &raw,
                &DiffedMetrics::default(),
            ))
            .await;

        let count = {
            let mut fail_counts = self.fail_counts.lock().await;
            let count = fail_counts.entry(ds.id.clone()).or_insert(0);
            *count += 1;
            *count
        };
        if count < max_fail_count {
            return;
        }
        if let Err(e) = self
            .ops_datasource_mapper
            .update_status(&ds.id, "offline", None)
            .await
        {
            tracing::warn!(datasource_id = %ds.id, error = %e, "[ops-db] 置数据源离线失败");
        }
        // 告警链路仅高级运行：低等级只置离线状态，不产生告警与通知
        if !alerts_enabled {
            return;
        }
        let touched = self
            .ops_alert_mapper
            .touch_unresolved(&ds.id, LOST_KEYWORD)
            .await
            .unwrap_or(0);
        if touched == 0 {
            self.insert_alert(
                ds,
                LOST_KEYWORD,
                "critical",
                format!(
                    "数据源 {}：{}，健康检查连续失败 {} 次",
                    ds.name, LOST_KEYWORD, max_fail_count
                ),
            )
            .await;
        }
    }

    /// 尝试分发告警通知（如果已注入调度器）
    fn try_dispatch_alert(
        &self,
        alert_id: &str,
        datasource_id: &str,
        level: &str,
        title: &str,
        message: &str,
    ) {
        let dispatcher = {
            let guard = self.notify_dispatcher.lock().unwrap();
            guard.clone()
        };
        if let Some(dispatcher) = dispatcher {
            let alert_id = alert_id.to_string();
            let datasource_id = datasource_id.to_string();
            let level = level.to_string();
            let title = title.to_string();
            let message = message.to_string();
            let triggered_at = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
            tokio::spawn(async move {
                dispatcher
                    .dispatch_alert(
                        &alert_id,
                        &datasource_id,
                        &level,
                        &title,
                        &message,
                        &triggered_at,
                    )
                    .await;
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw_with_counters(
        questions: i64,
        commit: i64,
        rollback: i64,
        slow: i64,
    ) -> DbMetricRawSample {
        DbMetricRawSample {
            questions_total: Some(questions),
            com_commit_total: Some(commit),
            com_rollback_total: Some(rollback),
            slow_queries_total: Some(slow),
            ..Default::default()
        }
    }

    #[test]
    fn parse_raw_sample_reads_known_keys() {
        let pairs = vec![
            ("active_conns".to_string(), "42".to_string()),
            ("max_conns".to_string(), "151".to_string()),
            ("buffer_pool_hit_ratio".to_string(), "99.5".to_string()),
            ("repl_lag_sec".to_string(), "3".to_string()),
            ("questions_total".to_string(), "123456".to_string()),
            ("extra_json".to_string(), "{\"top_tables\":[]}".to_string()),
            ("unknown_key".to_string(), "x".to_string()),
        ];
        let raw = parse_raw_sample(&pairs);
        assert_eq!(raw.active_conns, 42);
        assert_eq!(raw.max_conns, 151);
        assert_eq!(raw.buffer_pool_hit_ratio, 99.5);
        assert_eq!(raw.repl_lag_sec, 3);
        assert_eq!(raw.questions_total, Some(123456));
        assert_eq!(raw.extra_json.as_deref(), Some("{\"top_tables\":[]}"));
        // 未提供的键取默认：复制类 -1、计数器 None
        assert_eq!(raw.repl_io_running, -1);
        assert_eq!(raw.deadlocks_total, None);
    }

    #[test]
    fn parse_raw_sample_skips_bad_values() {
        let pairs = vec![
            ("active_conns".to_string(), "abc".to_string()),
            ("questions_total".to_string(), "".to_string()),
        ];
        let raw = parse_raw_sample(&pairs);
        assert_eq!(raw.active_conns, 0);
        assert_eq!(raw.questions_total, None);
    }

    #[test]
    fn first_sample_records_zero() {
        let cur = raw_with_counters(1000, 100, 10, 5);
        let diffed = apply_counter_diffs(None, &cur, 60.0);
        assert_eq!(diffed.qps, 0.0);
        assert_eq!(diffed.tps, 0.0);
        assert_eq!(diffed.slow_queries, 0);
        assert_eq!(diffed.slow_query_rate, 0.0);
        assert_eq!(diffed.rollback_rate, 0.0);
    }

    #[test]
    fn second_sample_diffs_by_actual_interval() {
        let prev = raw_with_counters(1000, 100, 10, 5);
        let cur = raw_with_counters(1600, 160, 20, 11);
        let diffed = apply_counter_diffs(Some(&prev), &cur, 60.0);
        assert_eq!(diffed.qps, 10.0); // 600 / 60
        assert_eq!(diffed.qps_commit, 1.0); // 60 / 60
        assert_eq!(diffed.tps, (60.0 + 10.0) / 60.0);
        assert_eq!(diffed.slow_queries, 6);
        assert_eq!(diffed.slow_query_rate, 1.0); // 6 / 600 * 100
                                                 // 回滚率 = 10 / (60 + 10) * 100
        assert!((diffed.rollback_rate - 10.0 / 70.0 * 100.0).abs() < 1e-9);
    }

    #[test]
    fn counter_reset_treated_as_zero() {
        let prev = raw_with_counters(5000, 100, 10, 5);
        // 数据库重启后计数器归零
        let cur = raw_with_counters(30, 2, 1, 0);
        let diffed = apply_counter_diffs(Some(&prev), &cur, 60.0);
        assert_eq!(diffed.qps, 0.0);
        assert_eq!(diffed.tps, 0.0);
        assert_eq!(diffed.slow_queries, 0);
    }

    #[test]
    fn missing_counter_source_records_zero() {
        let prev = raw_with_counters(1000, 100, 10, 5);
        // PG 未启用 pg_stat_statements：无累计源
        let cur = DbMetricRawSample::default();
        let diffed = apply_counter_diffs(Some(&prev), &cur, 60.0);
        assert_eq!(diffed.qps, 0.0);
        assert_eq!(diffed.slow_queries, 0);
    }

    #[test]
    fn slow_queries_window_gauge_fallback() {
        // 无累计源时直接用适配器给的窗口瞬时值（PG 长查询计数 / Redis SLOWLOG 长度）
        let cur = DbMetricRawSample {
            slow_queries_window: Some(7),
            ..Default::default()
        };
        let diffed = apply_counter_diffs(None, &cur, 60.0);
        assert_eq!(diffed.slow_queries, 7);
    }
}
