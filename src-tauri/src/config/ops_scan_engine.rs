//! 自动扫描引擎（§3.2）
//!
//! 周期调度（`system_config` 的 `opsScanEnabled` 全局开关、`opsScanIntervalSec` 调度周期，
//! 默认 300s，钳制 60~86400）驱动 `ops_scan_task` 中 enabled 且到期的任务：任务设置了
//! `daily_time`（HH:MM，本地时区）时为每日定点任务（当天时刻已过且当天未执行即到期，
//! 错过定点会补跑），否则按间隔到期（距 last_run_at ≥ 任务自身 interval_secs）：
//! 生效规则 = 任务 rule_ids ∩ 有效启用规则（`opsScanRuleStates` 用户覆盖，无覆盖默认 `!heavy`）；
//! 解析目标服务器（`server_scope` = "all" 或逗号分隔 server_id 列表）→ `Semaphore::new(8)`
//! 并发逐台 → 把任务启用规则的只读命令用 `echo '@@RULE_<id>@@'` 分段拼成一次 SSH exec →
//! 按分段解析输出：输出非空且非 "0" 即命中，upsert `ops_finding`（同 server+rule 指纹
//! open/ignored 记录只 touch last_seen 去重）；已人工忽略（ignored）的规则复扫命中不再
//! 计入聚合告警（隐患列表不重复插入，告警也不被刷新/重发）；规则不再命中且记录仍 open
//! → 自动置 resolved（复扫验证语义，为后续修复闭环服务）。
//!
//! 单台失败只记 warn 不影响其他服务器与调度循环；任务结束回写 last_run_at / last_status
//!（ok / partial）。`run_task_now` 供命令层手动触发（不要求任务 enabled）。
//!
//! 扫描开始时先把 last_status 标记为 running（不动 last_run_at），每完成一台服务器经
//! `ops_scan_progress` 事件推送进度（已执行规则数 / 规则总数 = 规则数 × 服务器数）；
//! 应用重启后 `recover_interrupted` 把停留在 running 的任务（即被重启中断的）重新补跑
//!（扫描幂等：隐患按指纹去重，复扫自动恢复已修复项）。
//!
//! 单台扫描结束后把本轮全部命中聚合为**一条** `ops_alert` 告警（message 以 `[自动扫描][task_id]`
//! 任务级前缀与阈值告警及其他扫描任务的告警区分，只 refresh / resolve 本任务产生的告警）：
//! 有命中 → 本任务已有未恢复扫描告警只刷新等级与内容，否则新插（analyze_status=pending）并触发
//! 通知与 AI 排查联动；零命中 → 自动 resolve 本任务未恢复的扫描告警。等级取命中项最高级
//!（critical > warning > info）。引擎启动时一次性恢复旧版按服务器聚合（不含任务 id）的遗留
//! 扫描告警——任务级槽位不再触碰它们，避免永远滞留未恢复。
//!
//! 新服务器接入（`on_server_added`）：幂等创建默认的三级分级危险扫描任务
//!（高等 critical 每日 02:00 / 中等 warning 每 8 小时 / 初等 info 每 3 分钟，固定 id
//! `default-danger-scan-high|medium|low`），并在 5 分钟后对该服务器触发一次全量危险扫描
//!（全局开关关闭或服务器仍离线时跳过）。应用启动时也会幂等补齐这三个默认任务；
//! 存量默认任务的规则集每次启动都会刷新为当前内置库对应等级的全集（内置库扩充自动生效）。
//! 新数据源接入（`on_datasource_added`）同理：延迟 5 分钟对该数据源触发一次数据库安全
//! 巡检（等待自动连接测试回写状态；全局开关关闭、数据源已删除或仍离线时跳过）。
//!
//! 数据库安全巡检（§8 / §8.1）：`probe = Sql` 的 `db_sec_*` / `db_redis_*` 规则不经 SSH，
//! 由 `scan_datasource` 经数据源连接池执行只读查询（实际 SQL/命令按 (rule_id, db_type)
//! 见 `db_scan_queries`），命中明细拼成 `@@KEY@@` 分段后复用 `split_sections` / `record_hit`
//! / `[自动扫描][task_id]` 聚合告警，隐患的 server_id 字段承载 datasource_id 语义。
//! 默认任务 `default-db-security-scan`（固定 id，规则 = 全部 db_* 巡检规则，每小时一次）
//! 由 `ensure_default_tasks` 幂等创建。任务范围读 `ops_scan_task.scope_type` 列
//!（server / datasource；幂等加列语句见 `OPS_SCAN_TASK_SCOPE_TYPE_ALTER`，已并入 run_migrations）。

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use crab_storage::entity::OpsDatasourcePo;
use crab_storage::{
    OpsAlertMapper, OpsAlertPo, OpsDatasourceMapper, OpsFindingMapper, OpsFindingPo,
    OpsScanTaskMapper, OpsScanTaskPo, OpsServerMapper, SystemConfigMapper,
};
use tauri::{AppHandle, Emitter};
use tokio::sync::Semaphore;

use super::datasource_pool::DatasourceConnectionPool;
use super::db_adapter::{DatasourceConfig, DbType, DbValue};
use super::db_scan_queries;
use super::notify::NotifyDispatcher;
use super::ops_scan_rules::{
    builtin_rules, parse_rule_states, rule_enabled, rules_for_platform, RulePlatform, RuleProbe,
    ScanRule, VirusFingerprints, RULE_STATES_KEY, VIRUS_FILE_PATTERN_KEY, VIRUS_LKM_FP_KEY,
    VIRUS_PROC_FP_KEY,
};
use super::ssh_connection_pool::SshConnectionPool;

/// 默认调度周期（秒）
const DEFAULT_INTERVAL_SECS: u64 = 300;
/// 并发扫描上限
const MAX_CONCURRENT: usize = 8;
/// 隐患证据截断长度
const MAX_EVIDENCE_LEN: usize = 2000;
/// 扫描聚合告警的 message 前缀（与阈值告警隔离）
const SCAN_ALERT_KEYWORD: &str = "[自动扫描]";

/// 扫描聚合告警的去抖关键字（任务级槽位）：`[自动扫描][task_id]`。
/// 三级默认任务各扫各的规则子集，告警槽位必须按任务隔离——否则零命中的任务会把
/// 其他任务产生的告警误恢复、有命中的任务会把告警内容覆盖成自己子集的命中
fn scan_alert_keyword(task_id: &str) -> String {
    format!("{SCAN_ALERT_KEYWORD}[{task_id}]")
}

/// 扫描任务执行失败告警的去抖关键字（任务级槽位）：`[自动扫描失败][task_id]`。
/// 与扫描聚合告警 `[自动扫描][task_id]` 隔离，互不 refresh/resolve
fn task_fail_keyword(task_id: &str) -> String {
    format!("[自动扫描失败][{task_id}]")
}
/// 聚合告警标题全量列出不省略（ops_alert.message 为 TEXT，完整保存告警原文）
/// 默认高等危险扫描任务 id（新服务器接入的延迟全量扫描挂在此任务名下）
const DEFAULT_HIGH_TASK_ID: &str = "default-danger-scan-high";
/// 默认中等危险扫描任务 id
const DEFAULT_MEDIUM_TASK_ID: &str = "default-danger-scan-medium";
/// 默认初等危险扫描任务 id
const DEFAULT_LOW_TASK_ID: &str = "default-danger-scan-low";
/// 默认高等危险扫描时刻（本地时间 HH:MM）
const DEFAULT_HIGH_SCAN_TIME: &str = "02:00";
/// 新服务器接入后的延迟危险扫描等待时长（秒）：等待自动连接测试回写状态
const ONBOARD_SCAN_DELAY_SECS: u64 = 300;
/// 默认数据库安全巡检任务 id（固定 id 幂等创建，§8.1 改造点 3）
pub const DEFAULT_DB_SCAN_TASK_ID: &str = "default-db-security-scan";
/// 默认数据库安全巡检周期（秒）：与种子键 `opsDbScanIntervalSec` 默认值（3600）一致；
/// 调度时以 `opsDbScanIntervalSec` 每轮重读值为准（见 run_due_tasks），页面编辑保存即时生效
const DEFAULT_DB_SCAN_INTERVAL_SECS: i64 = 3600;
/// 数据库安全巡检周期可调范围（秒，`opsDbScanIntervalSec` 边界）：5 分钟 ~ 1 天
const MIN_DB_SCAN_INTERVAL_SECS: u64 = 300;
const MAX_DB_SCAN_INTERVAL_SECS: u64 = 86400;
/// 数据源巡检单条探测的结果集截断行数（账号/配置类检查行数很少，100 足够）
const DB_SCAN_MAX_ROWS: usize = 100;

/// §8.1 改造点 3 的幂等加列语句——已并入 lib.rs `run_migrations`（ensure_column 模式）
/// 存量任务行落默认值 'server'，语义不变
pub const OPS_SCAN_TASK_SCOPE_TYPE_ALTER: &str =
    "ALTER TABLE ops_scan_task ADD COLUMN scope_type VARCHAR(20) NOT NULL DEFAULT 'server'";
/// 配合加列把数据库巡检默认任务标记为数据源范围（run_migrations 中加列后执行一次，
/// 引擎按 scope_type 列判定任务范围）
pub const OPS_SCAN_TASK_DB_SCOPE_UPDATE: &str =
    "UPDATE ops_scan_task SET scope_type = 'datasource' WHERE id = 'default-db-security-scan'";

/// 默认分级危险扫描任务定义
struct DefaultTaskDef {
    id: &'static str,
    name: &'static str,
    /// 规则等级（critical / warning / info），任务规则 = 该等级的全部内置规则
    level: &'static str,
    interval_secs: i64,
    /// 每日定点执行时刻（HH:MM，本地时区；None = 按 interval_secs 周期执行）
    daily_time: Option<&'static str>,
}

/// 默认分级危险扫描任务（固定 id 幂等创建）：等级越高规则越重、周期越长——
/// 高等（critical 规则）每日定点一次，中等（warning）每 8 小时，初等（info）每 3 分钟
const DEFAULT_TASKS: [DefaultTaskDef; 3] = [
    DefaultTaskDef {
        id: DEFAULT_HIGH_TASK_ID,
        name: "默认高等危险扫描（每日 02:00）",
        level: "critical",
        interval_secs: 86400,
        daily_time: Some(DEFAULT_HIGH_SCAN_TIME),
    },
    DefaultTaskDef {
        id: DEFAULT_MEDIUM_TASK_ID,
        name: "默认中等危险扫描（每 8 小时）",
        level: "warning",
        interval_secs: 28800,
        daily_time: None,
    },
    DefaultTaskDef {
        id: DEFAULT_LOW_TASK_ID,
        name: "默认初等危险扫描（每 3 分钟）",
        level: "info",
        interval_secs: 180,
        daily_time: None,
    },
];

/// 自动扫描引擎
pub struct OpsScanEngine {
    ssh_connection_pool: Arc<SshConnectionPool>,
    ops_scan_task_mapper: Arc<dyn OpsScanTaskMapper>,
    ops_finding_mapper: Arc<dyn OpsFindingMapper>,
    ops_server_mapper: Arc<dyn OpsServerMapper>,
    system_config_mapper: Arc<dyn SystemConfigMapper>,
    ops_alert_mapper: Arc<dyn OpsAlertMapper>,
    notify_dispatcher: Arc<NotifyDispatcher>,
    /// 数据源连接池（数据库安全巡检 scan_datasource 用，§8.1）
    datasource_pool: Arc<DatasourceConnectionPool>,
    /// 数据源资产 Mapper（datasource 范围任务的目标解析）
    ops_datasource_mapper: Arc<dyn OpsDatasourceMapper>,
    /// setup 时注入，用于向前端推送扫描进度事件（ops_scan_progress）
    app_handle: StdMutex<Option<AppHandle>>,
}

impl OpsScanEngine {
    pub fn new(
        ssh_connection_pool: Arc<SshConnectionPool>,
        ops_scan_task_mapper: Arc<dyn OpsScanTaskMapper>,
        ops_finding_mapper: Arc<dyn OpsFindingMapper>,
        ops_server_mapper: Arc<dyn OpsServerMapper>,
        system_config_mapper: Arc<dyn SystemConfigMapper>,
        ops_alert_mapper: Arc<dyn OpsAlertMapper>,
        notify_dispatcher: Arc<NotifyDispatcher>,
        datasource_pool: Arc<DatasourceConnectionPool>,
        ops_datasource_mapper: Arc<dyn OpsDatasourceMapper>,
    ) -> Self {
        Self {
            ssh_connection_pool,
            ops_scan_task_mapper,
            ops_finding_mapper,
            ops_server_mapper,
            system_config_mapper,
            ops_alert_mapper,
            notify_dispatcher,
            datasource_pool,
            ops_datasource_mapper,
            app_handle: StdMutex::new(None),
        }
    }

    /// lib.rs setup 注入 AppHandle（推送扫描进度事件）
    pub fn set_app_handle(&self, app: AppHandle) {
        let mut guard = self.app_handle.lock().unwrap();
        *guard = Some(app);
    }

    /// 推送扫描进度事件（未注入 AppHandle 时静默跳过）；
    /// 规则总数 = 每台服务器的规则数 × 目标服务器数，每完成一台即累加该台规则数
    fn emit_progress(
        &self,
        task_id: &str,
        executed_rules: usize,
        total_rules: usize,
        done_servers: usize,
        total_servers: usize,
    ) {
        if let Some(app) = self.app_handle.lock().unwrap().clone() {
            let _ = app.emit(
                "ops_scan_progress",
                serde_json::json!({
                    "taskId": task_id,
                    "executedRules": executed_rules,
                    "totalRules": total_rules,
                    "doneServers": done_servers,
                    "totalServers": total_servers,
                }),
            );
        }
    }

    /// 后台运行：每轮先读调度周期 sleep，再按全局开关与任务到期情况执行
    pub async fn run(self: &Arc<Self>) {
        tracing::info!("[ops] 自动扫描引擎已启动");
        super::ops_log_bridge::emit_collect_log(
            "INFO",
            "危险扫描",
            "自动扫描引擎",
            "定时任务",
            "已启动",
        );
        // 告警槽位升级为任务级（`scan_alert_keyword`）后，旧版按服务器聚合的遗留扫描告警
        // 不会再被任何任务 refresh/resolve，这里一次性恢复；新格式含 `[task_id]` 段不受影响，
        // 无遗留时影响 0 行，幂等
        match self
            .ops_alert_mapper
            .resolve_unresolved_excluding(SCAN_ALERT_KEYWORD, &format!("{SCAN_ALERT_KEYWORD}["))
            .await
        {
            Ok(n) if n > 0 => {
                tracing::info!(count = n, "[ops] 已恢复旧格式遗留扫描聚合告警")
            }
            Ok(_) => {}
            Err(e) => tracing::warn!(error = %e, "[ops] 清理旧格式遗留扫描聚合告警失败"),
        }
        loop {
            let interval_secs = self
                .read_u64_config("opsScanIntervalSec", 60, 86400, DEFAULT_INTERVAL_SECS)
                .await;
            tokio::time::sleep(Duration::from_secs(interval_secs)).await;
            // 使用等级守卫：自动扫描仅高级运行（等级切换后下一轮生效，无需重启）
            if super::usage_level::read_usage_level(&self.system_config_mapper).await
                != crab_chatagent::UsageLevel::Advanced
            {
                continue;
            }
            if !self.read_scan_enabled().await {
                continue;
            }
            if let Err(e) = self.run_due_tasks().await {
                tracing::warn!(error = %e, "[ops] 周期扫描失败");
            }
        }
    }

    async fn read_scan_enabled(&self) -> bool {
        self.system_config_mapper
            .select_by_key("opsScanEnabled")
            .await
            .ok()
            .flatten()
            .and_then(|po| po.config_value)
            .map(|v| v.trim().eq_ignore_ascii_case("true"))
            .unwrap_or(true)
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

    /// 执行全部 enabled 且到期的任务（单任务失败只记 warn）
    async fn run_due_tasks(self: &Arc<Self>) -> Result<(), String> {
        let mut tasks = self
            .ops_scan_task_mapper
            .select_enabled()
            .await
            .map_err(|e| format!("查询扫描任务失败: {e}"))?;
        let now = chrono::Utc::now().naive_utc();
        for task in &mut tasks {
            // 数据库安全巡检默认任务的周期由 `opsDbScanIntervalSec` 控制（页面可编辑），
            // 每轮调度重读配置覆盖任务行的固定值，修改即时生效无需重启
            if task.id == DEFAULT_DB_SCAN_TASK_ID {
                task.interval_secs = self
                    .read_u64_config(
                        "opsDbScanIntervalSec",
                        MIN_DB_SCAN_INTERVAL_SECS,
                        MAX_DB_SCAN_INTERVAL_SECS,
                        DEFAULT_DB_SCAN_INTERVAL_SECS as u64,
                    )
                    .await as i64;
            }
            if !is_due(task, now) {
                continue;
            }
            if let Err(e) = self.run_task(task).await {
                tracing::warn!(task_id = %task.id, error = %e, "[ops] 扫描任务执行失败");
            }
        }
        Ok(())
    }

    /// 手动触发：按 id 执行任务（不要求 enabled）
    pub async fn run_task_now(self: &Arc<Self>, task_id: &str) -> Result<(), String> {
        let task = self
            .ops_scan_task_mapper
            .get_by_id(task_id)
            .await
            .map_err(|e| format!("查询扫描任务失败: {e}"))?
            .ok_or_else(|| "扫描任务不存在".to_string())?;
        self.run_task(&task).await
    }

    /// 新服务器接入钩子（非阻塞，内部 spawn）：先幂等创建默认的三级分级危险扫描任务，
    /// 再延迟 5 分钟对该服务器触发一次全量危险扫描（等待自动连接测试回写状态；
    /// 全局开关关闭、服务器已删除或仍离线时跳过）
    pub fn on_server_added(self: &Arc<Self>, server_id: String) {
        let engine = self.clone();
        tokio::spawn(async move {
            if let Err(e) = engine.ensure_default_tasks().await {
                tracing::warn!(error = %e, "[ops] 创建默认分级危险扫描任务失败");
            }
            tokio::time::sleep(Duration::from_secs(ONBOARD_SCAN_DELAY_SECS)).await;
            if !engine.read_scan_enabled().await {
                return;
            }
            match engine.ops_server_mapper.get_by_id(&server_id).await {
                Ok(Some(server)) if server.status != "offline" => {
                    let rule_states = engine.read_rule_states().await;
                    let rules = select_rules("", &rule_states);
                    if rules.is_empty() {
                        return;
                    }
                    let virus_fps = engine.read_virus_fingerprints().await;
                    tracing::info!(server_id = %server_id, "[ops] 新服务器接入危险扫描开始");
                    if let Err(e) = engine
                        .scan_server(&server_id, DEFAULT_HIGH_TASK_ID, &rules, &virus_fps)
                        .await
                    {
                        tracing::warn!(server_id = %server_id, error = %e, "[ops] 新服务器接入危险扫描失败");
                    }
                }
                Ok(Some(_)) => {
                    tracing::info!(server_id = %server_id, "[ops] 服务器仍离线，跳过接入危险扫描")
                }
                Ok(None) => {} // 等待期间已被删除
                Err(e) => {
                    tracing::warn!(server_id = %server_id, error = %e, "[ops] 查询接入服务器失败，跳过危险扫描")
                }
            }
        });
    }

    /// 新数据源接入钩子（非阻塞，内部 spawn）：先幂等确保默认任务存在（含数据库安全巡检
    /// 默认任务），再延迟 5 分钟对该数据源触发一次数据库安全巡检（等待自动连接测试回写
    /// 状态；全局开关关闭、数据源已删除或仍离线时跳过）。规则 = 全部有效启用的 probe=Sql
    /// 巡检规则（启停覆盖见 `opsScanRuleStates`），隐患与聚合告警归入默认巡检任务槽位
    /// `[自动扫描][default-db-security-scan]`
    pub fn on_datasource_added(self: &Arc<Self>, datasource_id: String) {
        let engine = self.clone();
        tokio::spawn(async move {
            if let Err(e) = engine.ensure_default_tasks().await {
                tracing::warn!(error = %e, "[ops] 创建默认分级危险扫描任务失败");
            }
            tokio::time::sleep(Duration::from_secs(ONBOARD_SCAN_DELAY_SECS)).await;
            if !engine.read_scan_enabled().await {
                return;
            }
            match engine.ops_datasource_mapper.get_by_id(&datasource_id).await {
                Ok(Some(ds)) if ds.status != "offline" => {
                    let cfg = match to_datasource_config(&ds) {
                        Ok(cfg) => cfg,
                        Err(e) => {
                            tracing::warn!(datasource_id = %datasource_id, error = %e, "[ops] 数据源配置无效，跳过接入安全巡检");
                            return;
                        }
                    };
                    let rule_states = engine.read_rule_states().await;
                    // 只执行 Sql 巡检规则（与 run_task 的数据源任务防御性过滤一致）
                    let rules: Vec<ScanRule> = select_rules("", &rule_states)
                        .into_iter()
                        .filter(|r| r.probe == RuleProbe::Sql)
                        .collect();
                    if rules.is_empty() {
                        return;
                    }
                    tracing::info!(datasource_id = %datasource_id, "[ops] 新数据源接入安全巡检开始");
                    if let Err(e) = engine
                        .scan_datasource(&cfg, DEFAULT_DB_SCAN_TASK_ID, &rules)
                        .await
                    {
                        tracing::warn!(datasource_id = %datasource_id, error = %e, "[ops] 新数据源接入安全巡检失败");
                    }
                }
                Ok(Some(_)) => {
                    tracing::info!(datasource_id = %datasource_id, "[ops] 数据源仍离线，跳过接入安全巡检")
                }
                Ok(None) => {} // 等待期间已被删除
                Err(e) => {
                    tracing::warn!(datasource_id = %datasource_id, error = %e, "[ops] 查询接入数据源失败，跳过安全巡检")
                }
            }
        });
    }

    /// 确保默认的三级分级危险扫描任务存在（幂等，固定 id；规则 = 对应等级的全部内置规则，
    /// 范围为全部服务器；新服务器接入与应用启动时各调用一次）。
    /// 存量任务的规则集会被刷新为当前内置库对应等级的全集——内置规则库扩充后老任务自动纳入新规则；
    /// 如需裁剪规则请用规则启停开关（`opsScanRuleStates`）或新建自定义任务，不要直接改默认任务的规则集。
    pub async fn ensure_default_tasks(&self) -> Result<(), String> {
        for def in &DEFAULT_TASKS {
            // 服务器分级任务只纳入 Shell 规则；数据库巡检规则（probe=Sql）由 DB 默认任务承载
            let rule_ids = builtin_rules()
                .iter()
                .filter(|r| r.level == def.level && r.probe == RuleProbe::Shell)
                .map(|r| r.id)
                .collect::<Vec<_>>()
                .join(",");
            let existing = self
                .ops_scan_task_mapper
                .get_by_id(def.id)
                .await
                .map_err(|e| format!("查询扫描任务失败: {e}"))?;
            if let Some(mut po) = existing {
                // 已存在：规则集落后于当前内置库时刷新，其余字段（名称/周期/启停）保留用户配置
                if po.rule_ids != rule_ids {
                    po.rule_ids = rule_ids;
                    self.ops_scan_task_mapper
                        .update(&po)
                        .await
                        .map_err(|e| format!("刷新默认危险扫描任务规则集失败: {e}"))?;
                    tracing::info!(task_id = def.id, "[ops] 已刷新默认分级危险扫描任务的规则集");
                }
                continue;
            }
            let po = OpsScanTaskPo {
                id: def.id.to_string(),
                name: def.name.to_string(),
                server_scope: "all".to_string(),
                scope_type: "server".to_string(),
                rule_ids,
                interval_secs: def.interval_secs,
                daily_time: def.daily_time.map(str::to_string),
                enabled: 1,
                last_run_at: None,
                last_status: None,
                create_time: None,
                update_time: None,
            };
            self.ops_scan_task_mapper
                .insert(&po)
                .await
                .map_err(|e| format!("创建默认危险扫描任务失败: {e}"))?;
            tracing::info!(
                task_id = def.id,
                name = def.name,
                "[ops] 已创建默认分级危险扫描任务"
            );
        }

        // §8.1 改造点 3：数据库安全巡检默认任务（固定 id 幂等创建；规则 = 全部 probe=Sql 巡检规则，
        // server_scope 复用为数据源范围 "all"；scope_type 落 'datasource'）
        let db_rule_ids = db_scan_rule_ids();
        let existing = self
            .ops_scan_task_mapper
            .get_by_id(DEFAULT_DB_SCAN_TASK_ID)
            .await
            .map_err(|e| format!("查询扫描任务失败: {e}"))?;
        if let Some(mut po) = existing {
            if po.rule_ids != db_rule_ids {
                po.rule_ids = db_rule_ids;
                self.ops_scan_task_mapper
                    .update(&po)
                    .await
                    .map_err(|e| format!("刷新默认数据库巡检任务规则集失败: {e}"))?;
                tracing::info!(
                    task_id = DEFAULT_DB_SCAN_TASK_ID,
                    "[ops] 已刷新默认数据库安全巡检任务的规则集"
                );
            }
        } else {
            let po = OpsScanTaskPo {
                id: DEFAULT_DB_SCAN_TASK_ID.to_string(),
                name: "默认数据库安全巡检（每小时）".to_string(),
                server_scope: "all".to_string(),
                scope_type: "datasource".to_string(),
                rule_ids: db_rule_ids,
                interval_secs: DEFAULT_DB_SCAN_INTERVAL_SECS,
                daily_time: None,
                enabled: 1,
                last_run_at: None,
                last_status: None,
                create_time: None,
                update_time: None,
            };
            self.ops_scan_task_mapper
                .insert(&po)
                .await
                .map_err(|e| format!("创建默认数据库安全巡检任务失败: {e}"))?;
            tracing::info!(
                task_id = DEFAULT_DB_SCAN_TASK_ID,
                "[ops] 已创建默认数据库安全巡检任务"
            );
        }
        Ok(())
    }

    /// 读取规则启停覆盖（`opsScanRuleStates`，逗号分隔 `id=0`/`id=1`）
    async fn read_rule_states(&self) -> HashMap<String, bool> {
        self.system_config_mapper
            .select_by_key(RULE_STATES_KEY)
            .await
            .ok()
            .flatten()
            .and_then(|po| po.config_value)
            .map(|v| parse_rule_states(&v))
            .unwrap_or_default()
    }

    /// 读取病毒指纹名单（`opsVirusProcFp` / `opsVirusLkmFp` / `opsVirusFilePattern`，
    /// 读取失败或未配置回退内置默认，见 `VirusFingerprints::from_config`）
    async fn read_virus_fingerprints(&self) -> VirusFingerprints {
        async fn read_value(mapper: &Arc<dyn SystemConfigMapper>, key: &str) -> Option<String> {
            mapper
                .select_by_key(key)
                .await
                .ok()
                .flatten()
                .and_then(|po| po.config_value)
        }
        VirusFingerprints::from_config(
            read_value(&self.system_config_mapper, VIRUS_PROC_FP_KEY)
                .await
                .as_deref(),
            read_value(&self.system_config_mapper, VIRUS_LKM_FP_KEY)
                .await
                .as_deref(),
            read_value(&self.system_config_mapper, VIRUS_FILE_PATTERN_KEY)
                .await
                .as_deref(),
        )
    }

    /// 启动恢复：应用在扫描中途重启时，被中断任务停留在 running 状态，
    /// 这里全部重新执行一遍（扫描幂等：隐患按指纹去重，复扫自动恢复已修复项）
    pub async fn recover_interrupted(self: &Arc<Self>) {
        let tasks = match self.ops_scan_task_mapper.select_list().await {
            Ok(list) => list,
            Err(e) => {
                tracing::warn!(error = %e, "[ops] 启动恢复查询扫描任务失败");
                return;
            }
        };
        let interrupted: Vec<_> = tasks
            .into_iter()
            .filter(|t| t.last_status.as_deref() == Some("running"))
            .collect();
        if interrupted.is_empty() {
            return;
        }
        tracing::info!(count = interrupted.len(), "[ops] 恢复被重启中断的扫描任务");
        for task in interrupted {
            tracing::info!(task_id = %task.id, name = %task.name, "[ops] 补跑被中断的扫描任务");
            if let Err(e) = self.run_task(&task).await {
                tracing::warn!(task_id = %task.id, error = %e, "[ops] 恢复扫描任务执行失败");
            }
        }
    }

    /// 执行单个任务：解析规则与目标（服务器或数据源），并发逐目标扫描，回写 last_run
    pub async fn run_task(self: &Arc<Self>, task: &OpsScanTaskPo) -> Result<(), String> {
        let rule_states = self.read_rule_states().await;
        let selected = select_rules(&task.rule_ids, &rule_states);
        let virus_fps = self.read_virus_fingerprints().await;
        // 任务范围（§8.1 改造点 3）：读 ops_scan_task.scope_type 列（默认任务由
        // OPS_SCAN_TASK_DB_SCOPE_UPDATE / ensure_default_tasks 标记为 datasource）
        let datasource_scope = task.scope_type == "datasource";
        // 防御性过滤：服务器任务只执行 Shell 规则，数据源任务只执行 Sql 规则，
        // 避免用户自定义任务混配规则时把检查项描述当 Shell 命令下发
        let rules: Vec<ScanRule> = selected
            .into_iter()
            .filter(|r| {
                r.probe
                    == if datasource_scope {
                        RuleProbe::Sql
                    } else {
                        RuleProbe::Shell
                    }
            })
            .collect();
        // 解析目标：服务器任务 → 非离线服务器 id 列表；数据源任务 → 非离线数据源的连接配置
        // （凭证保持密文，明文仅由连接池建连瞬间解密，见 datasource_pool.rs 凭证流注释）
        let mut ds_configs: HashMap<String, DatasourceConfig> = HashMap::new();
        let targets: Vec<String> = if datasource_scope {
            for cfg in self.resolve_datasource_targets(&task.server_scope).await? {
                ds_configs.insert(cfg.id.clone(), cfg);
            }
            ds_configs.keys().cloned().collect()
        } else {
            self.resolve_targets(&task.server_scope).await?
        };
        if rules.is_empty() || targets.is_empty() {
            tracing::info!(
                task_id = %task.id,
                rules = rules.len(),
                targets = targets.len(),
                "[ops] 扫描任务无规则或无目标，跳过"
            );
            let _ = self
                .ops_scan_task_mapper
                .update_last_run(&task.id, "ok")
                .await;
            return Ok(());
        }

        // 按目标平台过滤规则（服务器任务）：Linux 目标取 Linux/Any 规则，Windows 目标取
        // Windows/Any 规则。平台不匹配的规则不执行、不判定、不自动恢复；各目标规则数可能不同，
        // 因此进度与日志的「规则条数」按实际执行条数逐目标累加，不把另一个平台的规则算进来。
        // 数据源任务不涉及目标 OS（Sql 规则 platform 均为 Any），沿用同一份规则集。
        let mut plans: Vec<(String, Vec<ScanRule>)> = Vec::with_capacity(targets.len());
        for target_id in targets {
            let target_rules: Vec<ScanRule> = if datasource_scope {
                rules.clone()
            } else {
                let platform = self.server_platform(&target_id).await;
                rules_for_platform(&rules, platform)
                    .into_iter()
                    .cloned()
                    .collect()
            };
            if target_rules.is_empty() {
                tracing::info!(
                    target_id = %target_id,
                    task_id = %task.id,
                    "[ops] 目标平台无可执行规则，跳过该目标"
                );
                continue;
            }
            plans.push((target_id, target_rules));
        }
        if plans.is_empty() {
            tracing::info!(task_id = %task.id, "[ops] 全部目标均无可执行规则，跳过");
            let _ = self
                .ops_scan_task_mapper
                .update_last_run(&task.id, "ok")
                .await;
            return Ok(());
        }

        // 规则总数 = 各目标实际执行规则数之和；每完成一个目标累加该目标的规则数
        let total_targets = plans.len();
        let total_rules: usize = plans.iter().map(|(_, rules)| rules.len()).sum();
        super::ops_log_bridge::emit_collect_log(
            "INFO",
            "危险扫描",
            &task.name,
            "定时任务",
            &format!("开始扫描：{} 条规则 × {} 个目标", total_rules, total_targets),
        );
        // 标记 running：应用在扫描中途重启后，启动恢复据此识别未完成任务并补跑
        if let Err(e) = self
            .ops_scan_task_mapper
            .update_status(&task.id, "running")
            .await
        {
            tracing::warn!(task_id = %task.id, error = %e, "[ops] 标记扫描任务运行中失败");
        }
        self.emit_progress(&task.id, 0, total_rules, 0, total_targets);
        let executed_rules = Arc::new(AtomicUsize::new(0));
        let done_targets = Arc::new(AtomicUsize::new(0));
        let ds_configs = Arc::new(ds_configs);

        let semaphore = Arc::new(Semaphore::new(MAX_CONCURRENT));
        let mut handles = Vec::with_capacity(total_targets);
        for (target_id, target_rules) in plans {
            let engine = self.clone();
            let task_id = task.id.clone();
            let rules_per_target = target_rules.len();
            let rules = target_rules;
            let virus_fps = virus_fps.clone();
            let ds_configs = ds_configs.clone();
            let executed_rules = executed_rules.clone();
            let done_targets = done_targets.clone();
            let permit = semaphore.clone().acquire_owned().await.unwrap();
            handles.push(tokio::spawn(async move {
                let _permit = permit;
                // 数据源任务走 SQL 巡检路径，服务器任务走 SSH Shell 路径
                let scan_result = if datasource_scope {
                    match ds_configs.get(&target_id) {
                        Some(cfg) => engine.scan_datasource(cfg, &task_id, &rules).await,
                        None => Ok(()), // 理论不可达：targets 与 ds_configs 同源构建
                    }
                } else {
                    engine
                        .scan_server(&target_id, &task_id, &rules, &virus_fps)
                        .await
                };
                let ok = match scan_result {
                    Ok(()) => {
                        // 单目标扫描成功 → 自动恢复该目标的任务执行失败告警
                        engine.resolve_task_fail_alert(&target_id, &task_id).await;
                        true
                    }
                    Err(e) => {
                        tracing::warn!(target_id = %target_id, error = %e, "[ops] 扫描目标失败");
                        super::ops_log_bridge::emit_collect_log(
                            "WARN",
                            "危险扫描",
                            &target_id,
                            if datasource_scope { "SQL 巡检" } else { "SSH 命令" },
                            &format!("扫描失败：{e}"),
                        );
                        engine.raise_task_fail_alert(&target_id, &task_id, &e).await;
                        false
                    }
                };
                // 单目标结束（含失败）即视为该目标规则已执行完毕，推送进度
                let executed = executed_rules.fetch_add(rules_per_target, Ordering::Relaxed)
                    + rules_per_target;
                let done = done_targets.fetch_add(1, Ordering::Relaxed) + 1;
                engine.emit_progress(&task_id, executed, total_rules, done, total_targets);
                ok
            }));
        }
        let mut all_ok = true;
        for handle in handles {
            if !handle.await.unwrap_or(false) {
                all_ok = false;
            }
        }

        let status = if all_ok { "ok" } else { "partial" };
        super::ops_log_bridge::emit_collect_log(
            if all_ok { "INFO" } else { "WARN" },
            "危险扫描",
            &task.name,
            "定时任务",
            if all_ok {
                "扫描完成，全部目标成功"
            } else {
                "扫描完成，部分目标失败"
            },
        );
        if let Err(e) = self
            .ops_scan_task_mapper
            .update_last_run(&task.id, status)
            .await
        {
            tracing::warn!(task_id = %task.id, error = %e, "[ops] 回写扫描任务状态失败");
        }
        Ok(())
    }

    /// 解析目标服务器：server_scope = "all" → 全部非离线；否则逗号分隔 server_id 列表
    async fn resolve_targets(&self, server_scope: &str) -> Result<Vec<String>, String> {
        if server_scope.trim().eq_ignore_ascii_case("all") || server_scope.trim().is_empty() {
            let servers = self
                .ops_server_mapper
                .select_all()
                .await
                .map_err(|e| format!("查询服务器列表失败: {e}"))?;
            return Ok(servers
                .into_iter()
                .filter(|s| s.status != "offline")
                .map(|s| s.id)
                .collect());
        }
        let mut targets = Vec::new();
        for id in server_scope
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            match self.ops_server_mapper.get_by_id(id).await {
                Ok(Some(server)) if server.status != "offline" => targets.push(server.id),
                Ok(Some(_)) => tracing::info!(server_id = id, "[ops] 目标服务器离线，跳过扫描"),
                Ok(None) => tracing::warn!(server_id = id, "[ops] 目标服务器不存在，跳过"),
                Err(e) => tracing::warn!(server_id = id, error = %e, "[ops] 查询目标服务器失败"),
            }
        }
        Ok(targets)
    }

    /// 解析目标数据源（§8.1 改造点 3）：server_scope 复用为数据源范围——
    /// "all"/空 → 全部非离线数据源；否则逗号分隔 datasource_id 列表。
    /// 返回连接用 `DatasourceConfig`（凭证保持密文；db_type 非法的数据源记 warn 跳过）
    async fn resolve_datasource_targets(
        &self,
        server_scope: &str,
    ) -> Result<Vec<DatasourceConfig>, String> {
        let to_cfg = |ds: &OpsDatasourcePo| match to_datasource_config(ds) {
            Ok(cfg) if matches!(cfg.db_type, DbType::Doris | DbType::Oceanbase | DbType::Dameng8 | DbType::Kingbase | DbType::Oracle) => None,
            Ok(cfg) => Some(cfg),
            Err(e) => {
                tracing::warn!(datasource_id = %ds.id, error = %e, "[ops] 数据源配置无效，跳过巡检");
                None
            }
        };
        if server_scope.trim().eq_ignore_ascii_case("all") || server_scope.trim().is_empty() {
            let datasources = self
                .ops_datasource_mapper
                .select_all()
                .await
                .map_err(|e| format!("查询数据源列表失败: {e}"))?;
            return Ok(datasources
                .iter()
                .filter(|ds| ds.status != "offline")
                .filter_map(to_cfg)
                .collect());
        }
        let mut targets = Vec::new();
        for id in server_scope
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            match self.ops_datasource_mapper.get_by_id(id).await {
                Ok(Some(ds)) if ds.status != "offline" => {
                    if let Some(cfg) = to_cfg(&ds) {
                        targets.push(cfg);
                    }
                }
                Ok(Some(_)) => tracing::info!(datasource_id = id, "[ops] 目标数据源离线，跳过巡检"),
                Ok(None) => tracing::warn!(datasource_id = id, "[ops] 目标数据源不存在，跳过"),
                Err(e) => {
                    tracing::warn!(datasource_id = id, error = %e, "[ops] 查询目标数据源失败")
                }
            }
        }
        Ok(targets)
    }

    /// 目标服务器平台：`distro` 优先（连接测试回写，含 windows 判为 Windows），
    /// `distro` 为空时由 `server_is_windows` 现场探测一次；服务器查询失败或探测
    /// 往返失败一律按 Linux 处理（与 `os_probe` 的判定口径一致）
    async fn server_platform(&self, server_id: &str) -> RulePlatform {
        match self.ops_server_mapper.get_by_id(server_id).await {
            Ok(Some(po)) => {
                if self
                    .ssh_connection_pool
                    .server_is_windows(server_id, &po.distro)
                    .await
                {
                    RulePlatform::Windows
                } else {
                    RulePlatform::Linux
                }
            }
            _ => RulePlatform::Linux,
        }
    }

    /// 扫描单台服务器：一次 SSH exec（Windows 目标按行长度上限分块）执行本平台全部规则
    /// 命令，分段解析后 upsert / 自动恢复隐患；结束后把本轮全部命中（含 touch 的老项）
    /// 聚合为一条 ops_alert 告警
    async fn scan_server(
        &self,
        server_id: &str,
        task_id: &str,
        rules: &[ScanRule],
        virus_fps: &VirusFingerprints,
    ) -> Result<(), String> {
        // 目标平台按 OS 判定：只执行与本平台匹配的规则（Linux 规则是 /etc/passwd、proc/ss 类
        // 探测，Windows 规则是 PowerShell 探测）。另一个平台的规则**不执行、不判定、也不自动
        // 恢复**——否则必然失败的命令会被判成「未命中，目标正常」，同时误恢复既有隐患。
        let platform = self.server_platform(server_id).await;
        let is_windows = platform == RulePlatform::Windows;
        // 防御性过滤：服务器扫描只执行 Shell 规则（Sql 规则的 command 是检查项描述，不是命令）
        let rules: Vec<&ScanRule> = rules_for_platform(rules, platform)
            .into_iter()
            .filter(|r| r.probe == RuleProbe::Shell)
            .collect();
        if rules.is_empty() {
            tracing::info!(
                server_id,
                platform = platform.as_str(),
                "[ops] 该目标平台无可执行规则，跳过本轮扫描（不判定、不自动恢复）"
            );
            return Ok(());
        }

        // 命令拼接按目标 shell 语法分叉：
        // - Linux（sh）：`;` 分隔，标记用单引号包裹；
        // - Windows（cmd.exe /C）：`&` 分隔，标记不加引号（单引号在 cmd 中是普通字符）。
        //   Windows 另有 cmd 单行约 8191 字符上限（见 os_commands::write_file_b64 注释的实测），
        //   规则数多时按 `WINDOWS_CMD_MAX_LEN` 分块多次 exec，stdout 顺序拼接后统一分段解析。
        let segments: Vec<String> = rules
            .iter()
            .map(|rule| {
                // 名单型病毒规则的 @@VIRUS_*@@ 占位符在执行前替换为指纹名单
                let rule_command = virus_fps.substitute(rule.command);
                if is_windows {
                    format!("echo @@RULE_{}@@ & {} & ", rule.id, rule_command)
                } else {
                    format!("echo '@@RULE_{}@@'; {}; ", rule.id, rule_command)
                }
            })
            .collect();
        let batches = batch_commands(
            &segments,
            if is_windows {
                Some(WINDOWS_CMD_MAX_LEN)
            } else {
                None
            },
        );
        let mut stdout = String::new();
        for batch in &batches {
            // 不校验 exit_code：grep 无匹配等只读探测非零退出属正常
            let result = self
                .ssh_connection_pool
                .exec(server_id, batch, None)
                .await?;
            stdout.push_str(&result.stdout);
            stdout.push('\n');
        }
        let sections = split_sections(&stdout);

        let mut hits: Vec<(&str, &str, &str)> = Vec::new();
        for rule in &rules {
            let key = format!("RULE_{}", rule.id);
            let output = sections.get(&key).map(|s| s.trim()).unwrap_or("");
            let hit = !output.is_empty() && output != "0";
            // 采集日志：方式列放该规则实际执行的 Shell 命令，结果列放命中证据 / 未命中
            let rule_command = virus_fps.substitute(rule.command);
            if hit {
                let level = match rule.level {
                    "critical" => "ERROR",
                    "warning" => "WARN",
                    _ => "INFO",
                };
                super::ops_log_bridge::emit_collect_log(
                    level,
                    "危险扫描",
                    rule.title,
                    &super::ops_log_bridge::truncate(&rule_command, 300),
                    &format!("命中：{}", super::ops_log_bridge::truncate(output, 200)),
                );
                // 已人工忽略（ignored）的规则复扫命中不计入聚合告警
                if self.record_hit(server_id, task_id, rule, output).await {
                    hits.push((rule.level, rule.title, rule.desc));
                }
            } else {
                super::ops_log_bridge::emit_collect_log(
                    "INFO",
                    "危险扫描",
                    rule.title,
                    &super::ops_log_bridge::truncate(&rule_command, 300),
                    "未命中，目标正常",
                );
                // 复扫验证：不再命中且记录仍 open → 自动恢复（ignored 不动）
                if let Err(e) = self
                    .ops_finding_mapper
                    .resolve_open_by_rule(server_id, rule.id)
                    .await
                {
                    tracing::warn!(server_id, rule_id = rule.id, error = %e, "[ops] 自动恢复隐患失败");
                }
            }
        }
        self.upsert_scan_alert(server_id, task_id, &hits).await;
        // 采集日志：该服务器扫描结果汇总，命中时取最高规则等级作为日志级别
        let level = if hits.iter().any(|h| h.0 == "critical") {
            "ERROR"
        } else if hits.iter().any(|h| h.0 == "warning") {
            "WARN"
        } else {
            "INFO"
        };
        let summary = if hits.is_empty() {
            format!("扫描完成，未发现隐患（{} 条规则）", rules.len())
        } else {
            let titles = hits.iter().map(|h| h.1).collect::<Vec<_>>().join("、");
            format!("发现 {} 项隐患：{}", hits.len(), titles)
        };
        super::ops_log_bridge::emit_collect_log(level, "危险扫描", server_id, "SSH 命令", &summary);
        Ok(())
    }

    /// 巡检单个数据源（§8.1 改造点 2）：按 (rule_id, db_type) 从 `db_scan_queries` 取只读
    /// 探测，经数据源连接池执行；每条探测的命中明细拼成 `@@RULE_<id>_<key>@@` 分段，
    /// 复用 `split_sections` 解析、`record_hit` 写隐患（server_id 承载 datasource_id 语义）、
    /// `[自动扫描][task_id]` 聚合告警。单条探测执行失败（权限不足 / 方言不兼容 /
    /// 老版本无该配置项）只记 warn 并跳过该规则——既不误报命中，也不误恢复存量隐患
    async fn scan_datasource(
        &self,
        cfg: &DatasourceConfig,
        task_id: &str,
        rules: &[ScanRule],
    ) -> Result<(), String> {
        let datasource_id = cfg.id.as_str();
        if matches!(cfg.db_type, DbType::Doris | DbType::Oceanbase | DbType::Dameng8 | DbType::Kingbase | DbType::Oracle) {
            return Err(format!("{} 方言的安全巡检尚未验证", cfg.db_type));
        }
        let rules: Vec<&ScanRule> = rules.iter().filter(|r| r.probe == RuleProbe::Sql).collect();
        let mut output = String::new();
        let mut failed_rules: Vec<&str> = Vec::new();
        for rule in &rules {
            for probe in db_scan_queries::probes_for(rule.id, cfg.db_type) {
                let args: Vec<DbValue> = probe
                    .args
                    .iter()
                    .map(|a| DbValue::Text(a.to_string()))
                    .collect();
                match self
                    .datasource_pool
                    .exec_sql(cfg, probe.sql, &args, DB_SCAN_MAX_ROWS)
                    .await
                {
                    Ok(outcome) => {
                        // 命中明细写入该探测的分段；未命中写空段（保持分段结构完整）
                        output.push_str(&format!("@@RULE_{}_{}@@\n", rule.id, probe.key));
                        // 采集日志：方式列放该探测实际执行的 SQL，结果列放命中证据 / 未命中
                        match db_scan_queries::interpret(
                            rule.id,
                            cfg.db_type,
                            probe.key,
                            &outcome.rows,
                        ) {
                            Some(evidence) => {
                                output.push_str(&evidence);
                                output.push('\n');
                                let level = match rule.level {
                                    "critical" => "ERROR",
                                    "warning" => "WARN",
                                    _ => "INFO",
                                };
                                super::ops_log_bridge::emit_collect_log(
                                    level,
                                    "危险扫描",
                                    rule.title,
                                    &super::ops_log_bridge::truncate(probe.sql, 300),
                                    &format!(
                                        "命中：{}",
                                        super::ops_log_bridge::truncate(&evidence, 200)
                                    ),
                                );
                            }
                            None => {
                                super::ops_log_bridge::emit_collect_log(
                                    "INFO",
                                    "危险扫描",
                                    rule.title,
                                    &super::ops_log_bridge::truncate(probe.sql, 300),
                                    "未命中，目标正常",
                                );
                            }
                        }
                    }
                    Err(e) => {
                        tracing::warn!(
                            datasource_id,
                            rule_id = rule.id,
                            key = probe.key,
                            error = %e,
                            "[ops] 数据源巡检探测执行失败，跳过该规则"
                        );
                        super::ops_log_bridge::emit_collect_log(
                            "WARN",
                            "危险扫描",
                            rule.title,
                            &super::ops_log_bridge::truncate(probe.sql, 300),
                            &format!("探测执行失败：{e}"),
                        );
                        failed_rules.push(rule.id);
                        break;
                    }
                }
            }
        }
        let sections = split_sections(&output);

        let mut hits: Vec<(&str, &str, &str)> = Vec::new();
        for rule in &rules {
            if failed_rules.contains(&rule.id) {
                continue;
            }
            // 命中 = 该规则任一探测分段非空（库类型无此规则的探测时自然为空 → 按通过处理）
            let prefix = format!("RULE_{}_", rule.id);
            let evidence = sections
                .iter()
                .filter(|(k, v)| k.starts_with(&prefix) && !v.trim().is_empty())
                .map(|(_, v)| v.trim())
                .collect::<Vec<_>>()
                .join("\n");
            if !evidence.is_empty() {
                // 已人工忽略（ignored）的规则复扫命中不计入聚合告警
                if self
                    .record_hit(datasource_id, task_id, rule, &evidence)
                    .await
                {
                    hits.push((rule.level, rule.title, rule.desc));
                }
            } else {
                // 复扫验证：不再命中且记录仍 open → 自动恢复（ignored 不动）
                if let Err(e) = self
                    .ops_finding_mapper
                    .resolve_open_by_rule(datasource_id, rule.id)
                    .await
                {
                    tracing::warn!(datasource_id, rule_id = rule.id, error = %e, "[ops] 自动恢复隐患失败");
                }
            }
        }
        self.upsert_scan_alert(datasource_id, task_id, &hits).await;
        // 采集日志：该数据源巡检结果汇总，命中时取最高规则等级作为日志级别
        let level = if hits.iter().any(|h| h.0 == "critical") {
            "ERROR"
        } else if hits.iter().any(|h| h.0 == "warning") {
            "WARN"
        } else {
            "INFO"
        };
        let summary = if hits.is_empty() {
            format!("巡检完成，未发现隐患（{} 条规则）", rules.len())
        } else {
            let titles = hits.iter().map(|h| h.1).collect::<Vec<_>>().join("、");
            format!("发现 {} 项隐患：{}", hits.len(), titles)
        };
        super::ops_log_bridge::emit_collect_log(level, "危险扫描", datasource_id, "SQL 巡检", &summary);
        Ok(())
    }

    /// 聚合告警：本轮有命中 → 本任务已有未恢复扫描告警只刷新等级/内容，否则新插并触发通知与 AI 排查；
    /// 零命中 → 自动 resolve 本任务的告警。按任务级关键字 `[自动扫描][task_id]` 匹配，
    /// 既不动阈值告警，也不动其他扫描任务的告警
    async fn upsert_scan_alert(&self, server_id: &str, task_id: &str, hits: &[(&str, &str, &str)]) {
        let keyword = scan_alert_keyword(task_id);
        let Some((level, message)) = build_scan_alert(task_id, hits) else {
            if let Err(e) = self
                .ops_alert_mapper
                .resolve_by_server_message(server_id, &keyword)
                .await
            {
                tracing::warn!(server_id, task_id, error = %e, "[ops] 恢复扫描聚合告警失败");
            }
            return;
        };
        let refreshed = self
            .ops_alert_mapper
            .refresh_unresolved(server_id, &keyword, &level, &message)
            .await
            .unwrap_or(0);
        if refreshed > 0 {
            return;
        }
        let alert = OpsAlertPo {
            id: uuid::Uuid::new_v4().to_string(),
            server_id: server_id.to_string(),
            entity_type: "server".to_string(),
            entity_id: String::new(),
            rule_key: String::new(),
            level: level.clone(),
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
            tracing::warn!(server_id, error = %e, "[ops] 插入扫描聚合告警失败");
            return;
        }
        self.try_dispatch_alert(&alert.id, server_id, &level, "自动扫描隐患", &alert.message);
    }

    /// 单台扫描执行失败 → 插入或 touch warning 告警（任务级槽位隔离，按服务器聚合）；
    /// 成功时由 `resolve_task_fail_alert` 自动恢复
    async fn raise_task_fail_alert(&self, server_id: &str, task_id: &str, error: &str) {
        let keyword = task_fail_keyword(task_id);
        let touched = self
            .ops_alert_mapper
            .touch_unresolved(server_id, &keyword)
            .await
            .unwrap_or(0);
        if touched > 0 {
            return;
        }
        let mut detail = error.to_string();
        if detail.len() > 200 {
            detail.truncate(200);
            detail.push('…');
        }
        let alert = OpsAlertPo {
            id: uuid::Uuid::new_v4().to_string(),
            server_id: server_id.to_string(),
            entity_type: "server".to_string(),
            entity_id: String::new(),
            rule_key: String::new(),
            level: "warning".to_string(),
            message: format!("{keyword} 扫描任务执行失败：{detail}"),
            resolved: 0,
            analyze_status: "pending".to_string(),
            analysis: None,
            analyze_quest_id: None,
            create_time: None,
            update_time: None,
            resolved_at: None,
        };
        if let Err(e) = self.ops_alert_mapper.insert(&alert).await {
            tracing::warn!(server_id, task_id, error = %e, "[ops] 插入扫描任务失败告警失败");
        } else {
            self.try_dispatch_alert(
                &alert.id,
                server_id,
                "warning",
                "扫描任务执行失败",
                &alert.message,
            );
        }
    }

    /// 单台扫描执行成功 → 自动恢复该服务器的任务执行失败告警
    async fn resolve_task_fail_alert(&self, server_id: &str, task_id: &str) {
        let keyword = task_fail_keyword(task_id);
        if let Err(e) = self
            .ops_alert_mapper
            .resolve_by_server_message(server_id, &keyword)
            .await
        {
            tracing::warn!(server_id, task_id, error = %e, "[ops] 恢复扫描任务失败告警失败");
        }
    }

    /// 手动处理隐患（resolved / ignored）后的聚合告警重算：按 (server, task) 重新评估。
    /// 无剩余 open 隐患 → 立即恢复本任务聚合告警；仍有 → 用剩余 open 隐患重建消息并刷新（保持未恢复）
    pub async fn reconcile_task_alert(&self, server_id: &str, task_id: &str) {
        let open = self
            .ops_finding_mapper
            .select_open_by_task(server_id, task_id)
            .await
            .unwrap_or_default();
        let keyword = scan_alert_keyword(task_id);
        if open.is_empty() {
            if let Err(e) = self
                .ops_alert_mapper
                .resolve_by_server_message(server_id, &keyword)
                .await
            {
                tracing::warn!(server_id, task_id, error = %e, "[ops] 手动处理隐患后恢复聚合告警失败");
            }
            return;
        }
        // 重建聚合告警内容：与扫描引擎 build_scan_alert 同格式（level, title, desc）
        let hits: Vec<(&str, &str, &str)> = open
            .iter()
            .map(|f| {
                let desc = f.detail.as_deref().unwrap_or("");
                (f.level.as_str(), f.title.as_str(), desc)
            })
            .collect();
        let Some((level, message)) = build_scan_alert(task_id, &hits) else {
            return;
        };
        if let Err(e) = self
            .ops_alert_mapper
            .refresh_unresolved(server_id, &keyword, &level, &message)
            .await
        {
            tracing::warn!(server_id, task_id, error = %e, "[ops] 手动处理隐患后刷新聚合告警失败");
        }
    }

    /// 分发告警通知（与指标采集器同款：异步 spawn，不阻塞扫描）
    fn try_dispatch_alert(
        &self,
        alert_id: &str,
        server_id: &str,
        level: &str,
        title: &str,
        message: &str,
    ) {
        let dispatcher = self.notify_dispatcher.clone();
        let alert_id = alert_id.to_string();
        let server_id = server_id.to_string();
        let level = level.to_string();
        let title = title.to_string();
        let message = message.to_string();
        let triggered_at = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
        tokio::spawn(async move {
            dispatcher
                .dispatch_alert(
                    &alert_id,
                    &server_id,
                    &level,
                    &title,
                    &message,
                    &triggered_at,
                )
                .await;
        });
    }

    /// 命中规则：同 server+rule 指纹已有 open/ignored 记录只 touch last_seen，否则新增隐患
    /// （insert 内含原子防重，touch 失败或并发复扫也不会重复插入）。
    /// 返回 true = 命中应计入聚合告警（新插入或已有记录为 open）；false = 已有 ignored 记录
    /// （已人工忽略，复扫命中只刷 last_seen，不计入聚合告警）
    async fn record_hit(
        &self,
        server_id: &str,
        task_id: &str,
        rule: &ScanRule,
        output: &str,
    ) -> bool {
        let touched = self
            .ops_finding_mapper
            .touch_open_by_fingerprint(server_id, rule.id)
            .await
            .map_err(|e| {
                tracing::warn!(server_id, rule_id = rule.id, error = %e, "[ops] 隐患指纹去重查询失败");
                0
            })
            .unwrap_or(0);
        if touched > 0 {
            // 已存在 open/ignored 记录：ignored 表示人工忽略，复扫命中不再计入聚合告警
            return !self
                .ops_finding_mapper
                .exists_ignored(server_id, rule.id)
                .await
                .unwrap_or(false);
        }
        let evidence = if output.len() > MAX_EVIDENCE_LEN {
            format!("{}…(截断)", &output[..MAX_EVIDENCE_LEN])
        } else {
            output.to_string()
        };
        let po = OpsFindingPo {
            id: uuid::Uuid::new_v4().to_string(),
            server_id: server_id.to_string(),
            task_id: Some(task_id.to_string()),
            rule_id: rule.id.to_string(),
            category: rule.category.to_string(),
            level: rule.level.to_string(),
            title: rule.title.to_string(),
            detail: Some(rule.desc.to_string()),
            evidence: Some(evidence),
            status: "open".to_string(),
            first_seen: None,
            last_seen: None,
            resolved_at: None,
        };
        if let Err(e) = self.ops_finding_mapper.insert(&po).await {
            tracing::warn!(server_id, rule_id = rule.id, error = %e, "[ops] 写入隐患失败");
        }
        true
    }
}

/// 告警等级权重：critical > warning > info（未知等级按 info 计）
fn level_rank(level: &str) -> u8 {
    match level {
        "critical" => 2,
        "warning" => 1,
        _ => 0,
    }
}

/// 把本轮命中项（(level, title, desc) 列表）聚合为 (最高等级, 告警 message)；无命中返回 None。
/// 形如 "[自动扫描][task_id] 发现 N 项隐患[critical×a warning×b]：\n1. 【critical】标题\n   说明：隐患说明\n…"
/// （任务级槽位关键字见 `scan_alert_keyword`）。每项**名称 + 说明全量列出不省略**，结构化
/// 换行编号，便于智能体排查定位根因与人工阅读——ops_alert.message 为 TEXT，完整保存告警
/// 原文，供告警页、联动排查与报表使用
fn build_scan_alert(task_id: &str, hits: &[(&str, &str, &str)]) -> Option<(String, String)> {
    if hits.is_empty() {
        return None;
    }
    let mut counts = [0usize; 3]; // [info, warning, critical]
    let mut max_rank = 0u8;
    for (level, _, _) in hits {
        let rank = level_rank(level);
        counts[rank as usize] += 1;
        max_rank = max_rank.max(rank);
    }
    let level = ["info", "warning", "critical"][max_rank as usize].to_string();
    let mut summary = String::new();
    for (name, count) in [
        ("critical", counts[2]),
        ("warning", counts[1]),
        ("info", counts[0]),
    ] {
        if count > 0 {
            summary.push_str(&format!(" {name}×{count}"));
        }
    }
    // 结构化逐条列出：序号 + 级别 + 名称，下一行缩进“说明：描述”，给出排查指引
    let mut detail = String::new();
    for (i, (lv, title, desc)) in hits.iter().enumerate() {
        detail.push_str(&format!("\n{}. 【{}】{}", i + 1, lv, title));
        if !desc.trim().is_empty() {
            detail.push_str(&format!("\n   说明：{}", desc));
        }
    }
    let message = format!(
        "{} 发现 {} 项隐患[{}]：{}",
        scan_alert_keyword(task_id),
        hits.len(),
        summary.trim(),
        detail,
    );
    Some((level, message))
}

/// 任务是否到期：设置 daily_time（HH:MM，本地时区）时为每日定点任务——当天时刻已过
/// 且当天尚未执行即到期（错过定点会补跑）；否则按间隔：从未执行，或距 last_run_at ≥
/// 任务自身 interval_secs。daily_time 非法时回落到间隔逻辑
fn is_due(task: &OpsScanTaskPo, now: chrono::NaiveDateTime) -> bool {
    if let Some(daily) = task
        .daily_time
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Ok(t) = chrono::NaiveTime::parse_from_str(daily, "%H:%M") {
            let now_local = chrono::Local::now();
            if now_local.time() < t {
                return false; // 当天定点时刻未到
            }
            let Some(last_run_at) = task.last_run_at.as_deref() else {
                return true;
            };
            let Ok(last_utc) =
                chrono::NaiveDateTime::parse_from_str(last_run_at.trim(), "%Y-%m-%d %H:%M:%S")
            else {
                return true;
            };
            // last_run_at 为 UTC（CURRENT_TIMESTAMP 写入），转本地日期再比较
            let last_local_date = last_utc
                .and_utc()
                .with_timezone(&chrono::Local)
                .date_naive();
            return last_local_date < now_local.date_naive();
        }
    }
    let Some(last_run_at) = task.last_run_at.as_deref() else {
        return true;
    };
    let Ok(last) = chrono::NaiveDateTime::parse_from_str(last_run_at.trim(), "%Y-%m-%d %H:%M:%S")
    else {
        return true;
    };
    (now - last).num_seconds() >= task.interval_secs.max(60)
}

/// 按任务的 rule_ids 选择规则：生效规则 = 任务 rule_ids ∩ 有效启用规则
///（rule_ids 为空 = 全部有效启用规则；启停覆盖见 `opsScanRuleStates`，无覆盖默认 `!heavy`）
fn select_rules(rule_ids: &str, states: &HashMap<String, bool>) -> Vec<ScanRule> {
    let enabled_rules = builtin_rules().iter().filter(|r| rule_enabled(r, states));
    let ids: Vec<&str> = rule_ids
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if ids.is_empty() {
        return enabled_rules.cloned().collect();
    }
    enabled_rules
        .filter(|r| ids.contains(&r.id))
        .cloned()
        .collect()
}

/// 数据库安全巡检默认任务的规则集：全部 probe=Sql 的 db_* 巡检规则（§8.1 改造点 3）
fn db_scan_rule_ids() -> String {
    builtin_rules()
        .iter()
        .filter(|r| r.probe == RuleProbe::Sql)
        .map(|r| r.id)
        .collect::<Vec<_>>()
        .join(",")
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

/// Windows 目标 `cmd.exe /C` 单行命令长度上限
///
/// 实测超出约 8191 字符时报 `The command line is too long.`（退出码 1，见
/// `os_commands::write_file_b64` / `ops_handlers::utils::write_remote_content` 注释），
/// 这里留出余量按 7000 字符分批下发。
const WINDOWS_CMD_MAX_LEN: usize = 7000;

/// 按单批长度上限把「每规则一段」的命令段切成若干批次
///
/// `max_len = None`（Linux 目标）不切分：全部规则一次 exec 下发，保持既有行为；
/// 单段自身超过上限时仍单独成批（宁可超限也不截断命令，避免破坏命令语义）。
fn batch_commands(segments: &[String], max_len: Option<usize>) -> Vec<String> {
    let Some(max_len) = max_len else {
        return vec![segments.concat()];
    };
    let mut batches = Vec::new();
    let mut current = String::new();
    for segment in segments {
        if !current.is_empty() && current.len() + segment.len() > max_len {
            batches.push(std::mem::take(&mut current));
        }
        current.push_str(segment);
    }
    if !current.is_empty() {
        batches.push(current);
    }
    batches
}

/// 按 `@@KEY@@` 标记把输出切分为段
fn split_sections(output: &str) -> HashMap<String, String> {
    let mut sections = HashMap::new();
    let mut current_key: Option<String> = None;
    let mut current_lines: Vec<&str> = Vec::new();
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("@@") && trimmed.ends_with("@@") && trimmed.len() > 4 {
            if let Some(key) = current_key.take() {
                sections.insert(key, current_lines.join("\n"));
            }
            current_key = Some(trimmed.trim_matches('@').to_string());
            current_lines = Vec::new();
        } else if current_key.is_some() {
            current_lines.push(line);
        }
    }
    if let Some(key) = current_key {
        sections.insert(key, current_lines.join("\n"));
    }
    sections
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_batch_commands_split() {
        // 不分块（Linux）：全部段拼成一条命令，行为与改造前一致
        let segments = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        assert_eq!(batch_commands(&segments, None), vec!["abc".to_string()]);
        // 分块（Windows）：按上限切分，段本身不截断
        let chunks = batch_commands(&segments, Some(2));
        assert_eq!(
            chunks,
            vec!["ab".to_string(), "c".to_string()],
            "超限才切分，且不拆散命令段"
        );
        // 单段超限时单独成批，不与其他段混拼
        let long = vec!["aaaaaaaaaa".to_string(), "b".to_string()];
        assert_eq!(
            batch_commands(&long, Some(4)),
            vec!["aaaaaaaaaa".to_string(), "b".to_string()]
        );
        // 空输入
        assert!(batch_commands(&[], Some(10)).is_empty());
    }

    #[test]
    fn test_windows_rule_batches_fit_cmd_limit() {
        // Windows 规则按引擎的分段/分块逻辑拼接后，每批长度必须在 cmd.exe 单行上限内，
        // 且每批都只含本平台的 win_ 规则标记、不含 Linux 规则标记
        let windows = rules_for_platform(builtin_rules(), RulePlatform::Windows);
        let segments: Vec<String> = windows
            .iter()
            .filter(|r| r.probe == RuleProbe::Shell)
            .map(|rule| format!("echo @@RULE_{}@@ & {} & ", rule.id, rule.command))
            .collect();
        let batches = batch_commands(&segments, Some(WINDOWS_CMD_MAX_LEN));
        assert!(batches.len() > 1, "Windows 规则需分多批下发");
        for batch in &batches {
            assert!(batch.len() <= WINDOWS_CMD_MAX_LEN);
            assert!(!batch.contains("%"), "cmd 会展开百分号");
            assert!(batch.contains("@@RULE_win_"));
        }
        let linux = rules_for_platform(builtin_rules(), RulePlatform::Linux);
        assert!(linux.iter().all(|r| !r.id.starts_with("win_")));
    }

    #[test]
    fn test_select_rules() {
        let empty_states = HashMap::new();
        // 空串 = 全部有效启用规则（无覆盖时重规则默认禁用，排除在外）
        let all = select_rules("", &empty_states);
        assert_eq!(
            all.len(),
            builtin_rules().iter().filter(|r| !r.heavy).count()
        );
        assert!(all.iter().all(|r| !r.heavy));
        assert_eq!(select_rules("  ", &empty_states).len(), all.len());
        // 指定 id，未知 id 忽略
        let rules = select_rules(
            "sec_empty_password, not_exist , fault_oom_killer",
            &empty_states,
        );
        assert_eq!(rules.len(), 2);
        assert_eq!(rules[0].id, "sec_empty_password");
        assert_eq!(rules[1].id, "fault_oom_killer");
        assert!(select_rules("not_exist", &empty_states).is_empty());
    }

    #[test]
    fn test_select_rules_with_states() {
        let mut states = HashMap::new();
        // 禁用轻规则：任务 rule_ids 指定了也会被过滤
        states.insert("sec_empty_password".to_string(), false);
        let rules = select_rules("sec_empty_password,fault_oom_killer", &states);
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].id, "fault_oom_killer");
        // 启用重规则：空 rule_ids 时进入全量
        states.insert("heavy_large_files".to_string(), true);
        let rules = select_rules("", &states);
        assert!(rules.iter().any(|r| r.id == "heavy_large_files"));
        assert!(!rules.iter().any(|r| r.id == "sec_empty_password"));
        // 显式指定被禁用的重规则也不生效
        let mut states = HashMap::new();
        states.insert("heavy_large_files".to_string(), false);
        assert!(select_rules("heavy_large_files", &states).is_empty());
    }

    #[test]
    fn test_split_sections() {
        let output = "@@RULE_a@@\nhit line 1\nhit line 2\n@@RULE_b@@\n0\n@@RULE_c@@\n";
        let sections = split_sections(output);
        assert_eq!(
            sections.get("RULE_a").map(|s| s.as_str()),
            Some("hit line 1\nhit line 2")
        );
        assert_eq!(sections.get("RULE_b").map(|s| s.as_str()), Some("0"));
        assert_eq!(sections.get("RULE_c").map(|s| s.as_str()), Some(""));
    }

    #[test]
    fn test_default_tasks_partition_rules_by_level() {
        // 三级默认任务的等级并集恰好覆盖全部 Shell 内置规则且不重叠
        // （数据库巡检规则 probe=Sql 由默认 DB 任务承载，不进服务器分级任务）
        let shell_rules: Vec<&ScanRule> = builtin_rules()
            .iter()
            .filter(|r| r.probe == RuleProbe::Shell)
            .collect();
        let mut covered: Vec<&str> = Vec::new();
        for def in &DEFAULT_TASKS {
            assert!(["critical", "warning", "info"].contains(&def.level));
            assert!(def.interval_secs >= 60);
            for rule in shell_rules.iter().filter(|r| r.level == def.level) {
                assert!(
                    !covered.contains(&rule.id),
                    "规则 {} 被多个默认任务覆盖",
                    rule.id
                );
                covered.push(rule.id);
            }
        }
        assert_eq!(covered.len(), shell_rules.len());
        // 等级越高周期越长：初等 3 分钟 < 中等 8 小时 < 高等每日定点
        assert_eq!(DEFAULT_TASKS[0].id, DEFAULT_HIGH_TASK_ID);
        assert!(DEFAULT_TASKS[0].daily_time.is_some());
        assert!(DEFAULT_TASKS[1].daily_time.is_none() && DEFAULT_TASKS[2].daily_time.is_none());
        assert!(DEFAULT_TASKS[2].interval_secs < DEFAULT_TASKS[1].interval_secs);
        assert!(DEFAULT_TASKS[1].interval_secs < DEFAULT_TASKS[0].interval_secs);
    }

    #[test]
    fn test_default_db_scan_task() {
        // §8.1 改造点 3：默认数据库巡检任务固定 id、规则集 = 全部 probe=Sql 规则、周期 1 小时
        assert_eq!(DEFAULT_DB_SCAN_TASK_ID, "default-db-security-scan");
        assert_eq!(DEFAULT_DB_SCAN_INTERVAL_SECS, 3600);
        let ids = db_scan_rule_ids();
        let sql_rules: Vec<&ScanRule> = builtin_rules()
            .iter()
            .filter(|r| r.probe == RuleProbe::Sql)
            .collect();
        assert!(!sql_rules.is_empty());
        assert_eq!(ids.split(',').count(), sql_rules.len());
        for rule in &sql_rules {
            assert!(ids.split(',').any(|id| id == rule.id));
        }
        // 与服务器分级任务无交集：Sql 规则全部 db_ 前缀，服务器任务 rule_ids 只含 Shell 规则
        assert!(sql_rules.iter().all(|r| r.id.starts_with("db_")));
        // 幂等加列语句指向 ops_scan_task.scope_type（接线代理并入 run_migrations）
        assert!(OPS_SCAN_TASK_SCOPE_TYPE_ALTER.contains("ops_scan_task"));
        assert!(OPS_SCAN_TASK_SCOPE_TYPE_ALTER.contains("scope_type"));
        assert!(OPS_SCAN_TASK_DB_SCOPE_UPDATE.contains(DEFAULT_DB_SCAN_TASK_ID));
    }

    #[test]
    fn test_build_scan_alert() {
        // 无命中 → None（调用方据此走自动恢复）
        assert!(build_scan_alert("t1", &[]).is_none());

        // 等级取最高级；各级计数只列非零项；每项按「序号 + 级别 + 名称 + 说明」结构化列出，
        // 名称与说明全量保留；message 含任务级槽位关键字
        let hits = [
            (
                "warning",
                "存在空密码账户",
                "/etc/shadow 中存在密码字段为空的账户，可被无密码直接登录。",
            ),
            (
                "critical",
                "检测到 OOM Killer 记录",
                "内核日志存在 out of memory / oom-kill 记录，有进程被强杀。",
            ),
            (
                "info",
                "时区非东八区",
                "服务器时区未设置为东八区，影响日志时间对齐。",
            ),
        ];
        let (level, message) = build_scan_alert("default-danger-scan-high", &hits).unwrap();
        assert_eq!(level, "critical");
        assert_eq!(
            message,
            concat!(
                "[自动扫描][default-danger-scan-high] 发现 3 项隐患[critical×1 warning×1 info×1]：\n",
                "1. 【warning】存在空密码账户\n",
                "   说明：/etc/shadow 中存在密码字段为空的账户，可被无密码直接登录。\n",
                "2. 【critical】检测到 OOM Killer 记录\n",
                "   说明：内核日志存在 out of memory / oom-kill 记录，有进程被强杀。\n",
                "3. 【info】时区非东八区\n",
                "   说明：服务器时区未设置为东八区，影响日志时间对齐。",
            )
        );

        // 单一等级只列该等级计数；不同任务的槽位关键字不同（告警互不干扰的前提）
        let (level, message) = build_scan_alert(
            "default-danger-scan-medium",
            &[("warning", "a", "说明A"), ("warning", "b", "说明B")],
        )
        .unwrap();
        assert_eq!(level, "warning");
        assert_eq!(
            message,
            concat!(
                "[自动扫描][default-danger-scan-medium] 发现 2 项隐患[warning×2]：\n",
                "1. 【warning】a\n",
                "   说明：说明A\n",
                "2. 【warning】b\n",
                "   说明：说明B",
            )
        );
        assert_ne!(scan_alert_keyword("t1"), scan_alert_keyword("t2"));
    }

    #[test]
    fn test_build_scan_alert_full_text() {
        // 命中名称 + 说明全量列出不省略：10 条全部在 message 中，无 "…等 N 项" 后缀
        let titles: Vec<String> = (0..10).map(|i| format!("隐患标题{i}")).collect();
        let hits: Vec<(&str, &str, &str)> = titles
            .iter()
            .map(|t| ("info", t.as_str(), "隐患说明"))
            .collect();
        let (_, message) = build_scan_alert("t1", &hits).unwrap();
        assert!(message.contains("info×10"));
        assert!(!message.contains('…'));
        assert!(!message.contains("等 10 项"));
        for t in &titles {
            assert!(message.contains(t.as_str()));
        }
        // 每项都带级别标记与说明，说明数量 = 标题数
        assert_eq!(message.matches("【info】").count(), 10);
        assert_eq!(message.matches("说明：隐患说明").count(), 10);

        // 名称总长远超旧上限也不再截断：全部完整保留
        let long_title: String = "长".repeat(200);
        let long: Vec<(&str, &str, &str)> = (0..8)
            .map(|_| ("critical", long_title.as_str(), "隐患说明"))
            .collect();
        let (level, message) = build_scan_alert("t1", &long).unwrap();
        assert_eq!(level, "critical");
        assert_eq!(message.matches(long_title.as_str()).count(), 8);
        assert!(message.ends_with("隐患说明"));
    }

    #[test]
    fn test_level_rank() {
        assert!(level_rank("critical") > level_rank("warning"));
        assert!(level_rank("warning") > level_rank("info"));
        // 未知等级按 info 计
        assert_eq!(level_rank("unknown"), level_rank("info"));
    }

    #[test]
    fn test_is_due() {
        let mut task = OpsScanTaskPo {
            id: "t1".to_string(),
            name: "任务".to_string(),
            server_scope: "all".to_string(),
            scope_type: "server".to_string(),
            rule_ids: String::new(),
            interval_secs: 300,
            daily_time: None,
            enabled: 1,
            last_run_at: None,
            last_status: None,
            create_time: None,
            update_time: None,
        };
        let now = chrono::Utc::now().naive_utc();
        // 从未执行 → 到期
        assert!(is_due(&task, now));
        // 刚执行过 → 未到期
        task.last_run_at = Some(now.format("%Y-%m-%d %H:%M:%S").to_string());
        assert!(!is_due(&task, now));
        // 超过间隔 → 到期
        let old = now - chrono::Duration::seconds(400);
        task.last_run_at = Some(old.format("%Y-%m-%d %H:%M:%S").to_string());
        assert!(is_due(&task, now));
        // 非法时间串视为到期
        task.last_run_at = Some("bad".to_string());
        assert!(is_due(&task, now));
    }

    #[test]
    fn test_is_due_daily_time() {
        let mut task = OpsScanTaskPo {
            id: "t1".to_string(),
            name: "任务".to_string(),
            server_scope: "all".to_string(),
            scope_type: "server".to_string(),
            rule_ids: String::new(),
            interval_secs: 300,
            daily_time: Some("02:00".to_string()),
            enabled: 1,
            last_run_at: None,
            last_status: None,
            create_time: None,
            update_time: None,
        };
        let now = chrono::Utc::now().naive_utc();
        let now_local = chrono::Local::now();
        let daily_time = chrono::NaiveTime::parse_from_str("02:00", "%H:%M").unwrap();

        // 从未执行：时刻已过 → 到期；时刻未到 → 未到期
        assert_eq!(is_due(&task, now), now_local.time() >= daily_time);

        // 今天已执行过（last_run_at 为 UTC）→ 不再到期
        let today_local = now_local.date_naive();
        let today_utc_noon = today_local
            .and_hms_opt(12, 0, 0)
            .unwrap()
            .and_local_timezone(chrono::Local)
            .earliest()
            .map(|dt| dt.with_timezone(&chrono::Utc).naive_utc());
        if let Some(today_utc) = today_utc_noon {
            task.last_run_at = Some(today_utc.format("%Y-%m-%d %H:%M:%S").to_string());
            assert!(!is_due(&task, now));
        }

        // 昨天执行过且时刻已过 → 到期（补跑语义）；时刻未到 → 未到期
        let yesterday_utc = (now - chrono::Duration::days(1))
            .format("%Y-%m-%d %H:%M:%S")
            .to_string();
        task.last_run_at = Some(yesterday_utc);
        assert_eq!(is_due(&task, now), now_local.time() >= daily_time);

        // 非法 daily_time 回落到间隔逻辑（昨天执行过，间隔 300s → 到期）
        task.daily_time = Some("25:99".to_string());
        assert!(is_due(&task, now));
    }
}
