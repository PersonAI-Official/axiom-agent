//! 超阈值告警联动智能体排查处理（服务器运维模式 §4.3）
//!
//! 后台轮询驱动：`run` 按 `opsAnalyzePollIntervalSec`（默认 5 分钟，可配即时生效）扫描一次 analyze_status='pending' 的告警（写入不再即时触发，
//! touch 刷新旧告警天然不触发），有则先逐条防抖（同服务器同指标防抖窗口内已有排查记录 → skipped，默认 2 小时），
//! 再按服务器分组：同一台服务器的多条未处理告警**合并为一个分析处理 quest** 排查，
//! 整份结论回写组内每条告警；不同服务器组并发下发，由并发信号量 opsAnalyzeConcurrency 限流
//! 并发组数，一轮全部结束后下一轮才顺延。
//! 单组（同服务器）流程：置 analyzing → 按文档模板组装多告警排查处理消息 → `run_ops_agent_quest_full`
//! 驱动运维智能体（operator='agent-auto'）→ 轮询 quest 运行结束（超时置 failed）
//! → 取最后一条 agent 文本消息作为整份结论回写组内每条告警 `ops_alert.analysis`（analyze_status=done）。
//! 排查成功（done，已回写智能体最终回答）后即时触发告警分析报告引擎为组内每条告警生成一份报告
//! （正文=最终回答，见 ops_alert_report）；failed / skipped（未产出最终回答）不生成报告。
//! 一个服务器组只产生一个会话（组内多条告警合并）；单条告警也复用同一组流程。
//!
//! 修复能力：`opsAlertAutoHandle=true` 时允许在 `opsAlertAutoFixScope` 场景范围内执行
//! 修复性命令——agent-auto 会话无人值守（超过执行等级限制的由 `should_reject_in_auto_flow`
//! 直接拒绝并写 blocked 审计，不进人工确认流；限制值随开关状态分别读
//! `opsAlertFixRejectLevel`（缺省 high）/ `opsAlertAnalyzeRejectLevel`（缺省 medium），
//! 配置值为允许自动执行的最高等级），
//! 且仅能操作告警所属服务器（会话 server_ids 白名单，`commands/ops/mod.rs`）；
//! `false` 时只读排查，变更类操作不执行。失联告警与正常告警走同一排查路线
//! （可能已恢复连通，且失联根因排查依赖恢复后的日志/指标，不再强制只读）。
//!
//! 数据源告警（§5.3b）：`ops_alert.server_id` 能匹配 `ops_datasource` 的即数据源告警
//! （message 前缀「数据源 {name}」），按 datasource_id 分组合并为一个 quest 排查；
//! 从 `ops_datasource_metric` 取近 30 分钟指标序列注入上下文（「数据源失联」告警同路线，不再强制只读）；
//! 自动修复开关读独立的 `opsDbAutoHandle`（缺省/非 true 视为关闭，数据库修复默认仅分析），
//! 自动修复范围提示词读 `opsDbAutoFixScope`（空值回退 DEFAULT_DB_AUTO_FIX_SCOPE 场景清单）；
//! 会话绑定 `datasource_ids` 白名单（server_ids 绑空串），数据源写工具由
//! `should_reject_in_db_auto_flow`（限制值随 opsDbAutoHandle 状态分别读 `opsDbFixRejectLevel`（缺省
//! high）/ `opsDbAnalyzeRejectLevel`（缺省 medium），超过限制直接拒绝）拦截（db_handler 侧实现）；
//! 报告单独落 `ops_report(type='db_alert')`（与服务器 type='alert' 分开）。
//!
//! 应用启动恢复：`recover_on_startup` 扫描 pending/analyzing 告警，
//! analyzing 补录「排查被应用重启中断」置 failed（pending 由轮询循环拾取，不再即时重跑）。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use crab_storage::{
    EventRecordMapper, EventRecordPo, OpsAlertMapper, OpsAlertPo, OpsDatasourceMetricPo,
    OpsDatasourcePo, OpsResourceAlertRulePo, OpsResourceCollectLogPo, OpsResourceMetricPo,
    OpsResourcePo, OpsServerMapper, OpsServerMetricMapper, OpsServerMetricPo, OpsServerPo,
    SystemConfigMapper,
};
use futures_util::future::join_all;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::{Mutex, Semaphore};

use super::app_state::AppState;
use super::chat_agent_registry::ChatAgentRegistry;
use super::handler_context::ops_handlers::shared::{
    REJECT_LEVEL_DB_FIX_KEY, REJECT_LEVEL_FIX_KEY,
};
use super::ops_alert_report::{
    OpsAlertReportEngine, DEFAULT_AUTO_FIX_SCOPE, DEFAULT_DB_AUTO_FIX_SCOPE, TYPE_DB_ALERT,
};
use super::ops_command_risk_judge::{
    LEVEL_CRITICAL, LEVEL_HIGH, LEVEL_LOW, LEVEL_MEDIUM, LEVEL_SAFE,
};
use crate::commands::chat::stream_chat::get_config_value;
use crate::commands::ops::run_ops_agent_quest_full;

/// 单会话排查超时（秒，仅分析模式）
const ANALYZE_TIMEOUT_SECS: u64 = 1800;
/// 单会话排查处理超时（秒，自动处理模式：修复命令耗时更长）
const AUTO_HANDLE_TIMEOUT_SECS: u64 = 3600;
/// 待排查告警轮询默认间隔（秒）：`opsAnalyzePollIntervalSec` 可配（60–3600），每轮重读即时生效
const POLL_INTERVAL_SECS: i64 = 300;
/// 排查消息携带的指标序列条数（最近 30 分钟）
const METRIC_SERIES_LIMIT: usize = 6;
/// 失联告警指标关键字
pub const LOST_KEYWORD: &str = "主机失联";
/// 数据源失联告警关键字（§5.3b，message 前缀「数据源 {name}」）
pub const DB_LOST_KEYWORD: &str = "数据源失联";
/// 已知指标告警关键字（message 前缀 / 防抖 LIKE 匹配键）
const KNOWN_KEYWORDS: [&str; 20] = [
    "CPU 使用率",
    "内存使用率",
    "磁盘使用率",
    "线程数占比",
    "网络下载速率",
    "网络上传速率",
    "磁盘读取速率",
    "磁盘写入速率",
    LOST_KEYWORD,
    // 数据源告警关键字（db_metric_collector 写入，message 前缀「数据源 {name}」）
    DB_LOST_KEYWORD,
    "连接使用率",
    "SQL 执行线程",
    "慢查询数",
    "慢查询率",
    "死锁",
    "复制中断",
    "主从延迟",
    "事务回滚率",
    "连接错误数",
    "缓存命中率过低",
];

/// 告警联动排查器
pub struct OpsAlertAnalyzer {
    ops_alert_mapper: Arc<dyn OpsAlertMapper>,
    ops_server_mapper: Arc<dyn OpsServerMapper>,
    ops_server_metric_mapper: Arc<dyn OpsServerMetricMapper>,
    event_record_mapper: Arc<dyn EventRecordMapper>,
    system_config_mapper: Arc<dyn SystemConfigMapper>,
    chat_stop_flags: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    chat_agent_registry: Arc<ChatAgentRegistry>,
    /// 同服务器同指标防抖窗口（分钟，每轮轮询重读 opsAnalyzeDebounceMin，修改即时生效）
    debounce_minutes: AtomicI64,
    /// 并发信号量与当前许可上限（每轮轮询重读 opsAnalyzeConcurrency，变更时在轮次间隙重建，修改即时生效）
    semaphore: StdMutex<(usize, Arc<Semaphore>)>,
    /// setup 时注入，驱动运维智能体需要 AppHandle
    app_handle: StdMutex<Option<AppHandle>>,
    /// setup 时注入：排查完成（终态）即时触发告警分析报告刷新（当日累计）
    ops_alert_report_engine: StdMutex<Option<Arc<OpsAlertReportEngine>>>,
}

impl OpsAlertAnalyzer {
    pub fn new(
        ops_alert_mapper: Arc<dyn OpsAlertMapper>,
        ops_server_mapper: Arc<dyn OpsServerMapper>,
        ops_server_metric_mapper: Arc<dyn OpsServerMetricMapper>,
        event_record_mapper: Arc<dyn EventRecordMapper>,
        system_config_mapper: Arc<dyn SystemConfigMapper>,
        chat_stop_flags: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
        chat_agent_registry: Arc<ChatAgentRegistry>,
        max_concurrent: usize,
        debounce_minutes: i64,
    ) -> Self {
        Self {
            ops_alert_mapper,
            ops_server_mapper,
            ops_server_metric_mapper,
            event_record_mapper,
            system_config_mapper,
            chat_stop_flags,
            chat_agent_registry,
            debounce_minutes: AtomicI64::new(debounce_minutes),
            semaphore: StdMutex::new((
                max_concurrent.max(1),
                Arc::new(Semaphore::new(max_concurrent.max(1))),
            )),
            app_handle: StdMutex::new(None),
            ops_alert_report_engine: StdMutex::new(None),
        }
    }

    /// lib.rs setup 注入 AppHandle（驱动运维智能体 / AGUI 事件推送）
    pub fn set_app_handle(&self, app: AppHandle) {
        let mut guard = self.app_handle.lock().unwrap();
        *guard = Some(app);
    }

    /// lib.rs setup 注入告警分析报告引擎（每条排查完成即时刷新当日报告）
    pub fn set_report_engine(&self, engine: Arc<OpsAlertReportEngine>) {
        let mut guard = self.ops_alert_report_engine.lock().unwrap();
        *guard = Some(engine);
    }

    fn app_handle(&self) -> Option<AppHandle> {
        self.app_handle.lock().unwrap().clone()
    }

    /// 排查成功（done，已回写智能体最终回答）即时触发告警分析报告引擎为这条告警生成报告。
    /// `is_datasource` 为 true 时落 `ops_report(type='db_alert')`（§5.3b，与服务器告警报告分开）。
    /// 后台执行不阻塞排查队列。
    fn trigger_report(&self, alert_id: &str, is_datasource: bool) {
        let engine = self.ops_alert_report_engine.lock().unwrap().clone();
        if let Some(engine) = engine {
            let alert_id = alert_id.to_string();
            tauri::async_runtime::spawn(async move {
                let result = if is_datasource {
                    engine
                        .generate_for_alert_typed(&alert_id, TYPE_DB_ALERT)
                        .await
                } else {
                    engine.generate_for_alert(&alert_id).await
                };
                match result {
                    Ok(Some(po)) => {
                        tracing::info!(report_id = %po.id, "[ops] 告警排查成功，已生成告警分析报告")
                    }
                    Ok(None) => {
                        tracing::debug!(alert_id, "[ops] 告警排查成功但无最终回答，未生成报告")
                    }
                    Err(e) => {
                        tracing::warn!(alert_id, error = %e, "[ops] 告警排查成功触发报告生成失败")
                    }
                }
            });
        }
    }

    /// 判定告警组目标是否为数据源（§5.3b：`ops_alert.server_id` 能匹配
    /// `ops_datasource` 的即数据源告警）；AppHandle 未注入或查询失败时按服务器告警处理
    async fn classify_datasource(&self, target_id: &str) -> Option<OpsDatasourcePo> {
        let app = self.app_handle()?;
        let state = app.state::<AppState>();
        state
            .ops_datasource_mapper
            .get_by_id(target_id)
            .await
            .ok()
            .flatten()
    }

    /// 资源告警（中间件 / 应用）识别：以 entity_type='resource' 为准，entity_id 取资源 id
    async fn classify_resource(&self, group: &[OpsAlertPo]) -> Option<OpsResourcePo> {
        let alert = group.first()?;
        if alert.entity_type != "resource" {
            return None;
        }
        let entity_id = if alert.entity_id.trim().is_empty() {
            alert.server_id.clone()
        } else {
            alert.entity_id.clone()
        };
        if entity_id.trim().is_empty() {
            return None;
        }
        let app = self.app_handle()?;
        let state = app.state::<AppState>();
        state
            .ops_resource_mapper
            .get_by_id(&entity_id)
            .await
            .ok()
            .flatten()
    }

    /// 后台轮询循环：按 `opsAnalyzePollIntervalSec`（默认 5 分钟，每轮重读即时生效）扫描
    /// pending 告警，有则串行逐条排查
    /// （一轮未跑完下一轮自然顺延——循环体本身在 await 排查，不会并行重叠）
    pub async fn run(self: &Arc<Self>) {
        loop {
            // 使用等级守卫：告警联动排查仅高级运行（等级切换后下一轮生效，无需重启）
            if self.usage_level_advanced().await {
                self.poll_pending().await;
            }
            let poll_secs = self
                .read_i64_config("opsAnalyzePollIntervalSec", 60, 3600, POLL_INTERVAL_SECS)
                .await;
            tokio::time::sleep(Duration::from_secs(poll_secs as u64)).await;
        }
    }

    /// 当前使用等级是否为高级（告警联动排查仅高级运行）
    async fn usage_level_advanced(&self) -> bool {
        super::usage_level::read_usage_level(&self.system_config_mapper).await
            == crab_chatagent::UsageLevel::Advanced
    }

    /// 每轮轮询开始前重读防抖窗口与并发上限（opsAnalyzeDebounceMin / opsAnalyzeConcurrency），
    /// 页面编辑保存后即时生效、无需重启；信号量重建发生在轮次间隙（上一轮 join_all 已归还全部许可）
    async fn refresh_runtime_config(&self) {
        let debounce = self
            .read_i64_config(
                "opsAnalyzeDebounceMin",
                1,
                10080,
                self.debounce_minutes.load(Ordering::Relaxed),
            )
            .await;
        self.debounce_minutes.store(debounce, Ordering::Relaxed);
        let current = self.semaphore.lock().unwrap().0 as i64;
        let max_concurrent = self
            .read_i64_config("opsAnalyzeConcurrency", 1, 50, current)
            .await
            .max(1) as usize;
        let mut guard = self.semaphore.lock().unwrap();
        if guard.0 != max_concurrent {
            *guard = (max_concurrent, Arc::new(Semaphore::new(max_concurrent)));
        }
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

    /// 扫描 analyze_status='pending' 的告警（按触发时间正序），先逐条防抖
    /// （同服务器同指标防抖窗口内已有排查记录 → skipped），再按服务器分组：
    /// 同一台服务器的多条告警**合并为一个分析处理 quest** 排查（整份结论回写组内每条告警）；
    /// 不同服务器组并发下发，由并发信号量（opsAnalyzeConcurrency）限流并发组数，
    /// 全部结束后下一轮才顺延
    async fn poll_pending(self: &Arc<Self>) {
        let smart_analysis_enabled = self
            .system_config_mapper
            .select_by_key("opsAlertSmartAnalysis")
            .await
            .ok()
            .flatten()
            .and_then(|po| po.config_value)
            .map(|value| value.trim().eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        if !smart_analysis_enabled {
            tracing::debug!("[ops] 智能分析开关关闭，跳过告警智能体分析");
            return;
        }
        self.refresh_runtime_config().await;
        let alerts = match self.ops_alert_mapper.select_pending().await {
            Ok(list) => list,
            Err(e) => {
                tracing::warn!(error = %e, "[ops] 轮询扫描 pending 告警失败");
                return;
            }
        };
        if alerts.is_empty() {
            return;
        }

        // 逐条防抖：同服务器同指标防抖窗口内已有排查记录 → skipped（未执行智能体、无结论、不生成报告）
        let mut todo: Vec<OpsAlertPo> = Vec::with_capacity(alerts.len());
        for alert in alerts {
            let keyword = extract_keyword(&alert.message).to_string();
            let recent = self
                .ops_alert_mapper
                .count_recent_by_message(&alert.server_id, &keyword, self.debounce_minutes.load(Ordering::Relaxed))
                .await
                .unwrap_or(0);
            if debounce_should_skip(recent) {
                tracing::info!(alert_id = %alert.id, keyword, recent, "[ops] 防抖跳过自动排查");
                let _ = self
                    .ops_alert_mapper
                    .update_analyze(&alert.id, "skipped", None)
                    .await;
            } else {
                todo.push(alert);
            }
        }
        if todo.is_empty() {
            return;
        }
        tracing::info!(count = todo.len(), "[ops] 轮询扫描到待排查告警");

        // 按服务器分组：同一台服务器的多条未处理告警合并为一个 quest
        let mut groups: HashMap<String, Vec<OpsAlertPo>> = HashMap::new();
        for alert in todo {
            groups
                .entry(alert.server_id.clone())
                .or_default()
                .push(alert);
        }
        // 不同服务器组并发下发，由 process_group 内信号量限流并发组数；join_all 等本轮全部结束
        let futures: Vec<_> = groups
            .into_iter()
            .map(|(server_id, group)| {
                let analyzer = self.clone();
                async move {
                    analyzer.process_group(server_id, group).await;
                }
            })
            .collect();
        join_all(futures).await;
    }

    /// 一组（同服务器/同数据源）多条未处理告警合并为一个分析处理 quest 排查：
    /// 全部置 analyzing → 排队（信号量限流并发组数）→ 合并排查 → 整份结论回写组内每条告警
    async fn process_group(self: &Arc<Self>, server_id: String, group: Vec<OpsAlertPo>) {
        // §5.3b：server_id 能匹配 ops_datasource 的即数据源告警，走数据源排查分支
        let datasource = self.classify_datasource(&server_id).await;
        // 中间件/应用告警（entity_type='resource'）：走资源排查分支，避免当成"查不到的服务器"
        let resource = self.classify_resource(&group).await;
        for alert in &group {
            if let Err(e) = self
                .ops_alert_mapper
                .update_analyze(&alert.id, "analyzing", None)
                .await
            {
                tracing::warn!(alert_id = %alert.id, error = %e, "[ops] 置告警 analyzing 失败");
            }
        }

        let analyzer = self.clone();
        let semaphore = analyzer.semaphore.lock().unwrap().1.clone();
        let permit = semaphore.acquire_owned().await;
        let permit = match permit {
            Ok(p) => p,
            Err(_) => return,
        };
        let result = analyzer
            .do_analyze_group(&group, datasource.as_ref(), resource.as_ref())
            .await;
        drop(permit);

        let (status, analysis) = match result {
            Ok(text) => ("done", Some(text)),
            Err(e) => ("failed", Some(e)),
        };
        let is_datasource = datasource.is_some();
        // 整份结论回写组内每条告警（各告警共享）
        for alert in &group {
            if let Err(e) = self
                .ops_alert_mapper
                .update_analyze(&alert.id, status, analysis.clone())
                .await
            {
                tracing::warn!(alert_id = %alert.id, error = %e, "[ops] 回写排查结论失败");
                continue;
            }
            if let Some(app) = self.app_handle() {
                if let Err(e) = app.emit(
                    "ops_alert_analyzed",
                    serde_json::json!({"alertId": alert.id, "analyzeStatus": status}),
                ) {
                    tracing::warn!(alert_id = %alert.id, error = %e, "[ops] 排查完成事件推送失败");
                }
            }
            // 仅排查成功（done，已回写智能体最终回答）即时触发为该条告警生成报告
            if status == "done" {
                self.trigger_report(&alert.id, is_datasource);
            }
        }
    }

    /// 应用启动恢复（§4.3）：analyzing 补录「排查被应用重启中断」置 failed；
    /// pending 告警由轮询循环（run）拾取，这里不再即时重跑
    pub async fn recover_on_startup(self: &Arc<Self>) {
        let alerts = match self.ops_alert_mapper.select_analyzing().await {
            Ok(list) => list,
            Err(e) => {
                tracing::warn!(error = %e, "[ops] 启动恢复扫描告警失败");
                return;
            }
        };
        let interrupted: Vec<_> = alerts
            .into_iter()
            .filter(|a| a.analyze_status == "analyzing")
            .collect();
        if interrupted.is_empty() {
            return;
        }
        tracing::info!(
            count = interrupted.len(),
            "[ops] 启动恢复扫描到被中断排查的告警"
        );
        for alert in interrupted {
            let _ = self
                .ops_alert_mapper
                .update_analyze(
                    &alert.id,
                    "failed",
                    Some("排查被应用重启中断，可重新触发".to_string()),
                )
                .await;
        }
        // 被中断排查无最终回答，不生成报告
    }

    /// 重新触发排查失败的告警（告警详情抽屉「重新触发」按钮，典型场景：排查被应用重启中断）。
    /// 原排查 quest 仍在且有短期记忆 → 重建上下文续跑（发送「继续」，见 resume_group_quest）；
    /// 否则（旧数据无 quest 关联 / 记忆已清空）按单条告警重走完整排查流程（新建 quest）
    pub async fn retry_analyze(self: &Arc<Self>, alert_id: &str) -> Result<(), String> {
        let alert = self
            .ops_alert_mapper
            .get_by_id(alert_id)
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "告警不存在".to_string())?;
        if alert.analyze_status != "failed" {
            return Err("仅排查失败的告警可重新触发".to_string());
        }
        let app = self
            .app_handle()
            .ok_or_else(|| "AppHandle 未注入，无法驱动运维智能体".to_string())?;

        // 可续跑判定：原 quest 会话存在且有短期记忆（重启后内存上下文丢失，靠记忆重建）
        let quest_id = alert.analyze_quest_id.clone().filter(|s| !s.is_empty());
        let resumable = match &quest_id {
            Some(qid) => {
                let state = app.state::<AppState>();
                let session_exists = matches!(
                    state.ops_chat_session_mapper.get_by_id(qid).await,
                    Ok(Some(_))
                );
                let has_memory = state
                    .short_term_memory_mapper
                    .select_by_quest_id(qid, 1)
                    .await
                    .map(|v| !v.is_empty())
                    .unwrap_or(false);
                session_exists && has_memory
            }
            None => false,
        };

        if resumable {
            let quest_id = quest_id.unwrap();
            // 同 quest 的组内失败告警一并续跑（合并排查会话的结论整份回写组内每条告警）
            let mut group = self
                .ops_alert_mapper
                .select_by_analyze_quest(&quest_id)
                .await
                .unwrap_or_default();
            group.retain(|a| a.analyze_status == "failed");
            if group.is_empty() {
                group.push(alert.clone());
            }
            for a in &group {
                let _ = self
                    .ops_alert_mapper
                    .update_analyze(&a.id, "analyzing", None)
                    .await;
            }
            let analyzer = self.clone();
            tauri::async_runtime::spawn(async move {
                analyzer.resume_group_quest(group, quest_id).await;
            });
        } else {
            // 无原 quest 可续跑：按单条告警重走合并排查流程（重新构建排查上下文，新 quest）
            let analyzer = self.clone();
            tauri::async_runtime::spawn(async move {
                analyzer.process_group(alert.server_id.clone(), vec![alert]).await;
            });
        }
        Ok(())
    }

    /// 续跑被中断的排查 quest：在原会话重建上下文并发送「继续」→ 等待运行结束 →
    /// 取最后一条 agent 文本作为整份结论回写组内每条告警（与 process_group 终态处理一致）
    async fn resume_group_quest(self: &Arc<Self>, group: Vec<OpsAlertPo>, quest_id: String) {
        let Some(app) = self.app_handle() else {
            return;
        };
        let state = app.state::<AppState>();
        let result = match crate::commands::ops::resume_ops_agent_quest(
            app.clone(),
            state.inner(),
            &quest_id,
            "agent-auto",
            "继续",
        )
        .await
        {
            Ok(()) => {
                // 续跑可能含修复动作，沿用自动处理的较长超时
                if !self.wait_quest_finished(&quest_id, AUTO_HANDLE_TIMEOUT_SECS).await {
                    self.stop_quest(&quest_id).await;
                    Err(format!(
                        "排查超时（{} 分钟），已终止",
                        AUTO_HANDLE_TIMEOUT_SECS / 60
                    ))
                } else {
                    match self.event_record_mapper.select_by_quest_id(&quest_id, 500).await {
                        Ok(events) => extract_last_assistant_text(&events)
                            .ok_or_else(|| "排查会话未产出文本结论".to_string()),
                        Err(e) => Err(format!("查询排查会话事件失败: {e}")),
                    }
                }
            }
            Err(e) => Err(e),
        };
        let (status, analysis) = match result {
            Ok(text) => ("done", Some(text)),
            Err(e) => ("failed", Some(e)),
        };
        let is_datasource = self.classify_datasource(&group[0].server_id).await.is_some();
        // 整份结论回写组内每条告警（各告警共享）
        for alert in &group {
            if let Err(e) = self
                .ops_alert_mapper
                .update_analyze(&alert.id, status, analysis.clone())
                .await
            {
                tracing::warn!(alert_id = %alert.id, error = %e, "[ops] 续跑回写排查结论失败");
                continue;
            }
            if let Err(e) = app.emit(
                "ops_alert_analyzed",
                serde_json::json!({"alertId": alert.id, "analyzeStatus": status}),
            ) {
                tracing::warn!(alert_id = %alert.id, error = %e, "[ops] 排查完成事件推送失败");
            }
            // 仅排查成功（done，已回写智能体最终回答）即时触发为该条告警生成报告
            if status == "done" {
                self.trigger_report(&alert.id, is_datasource);
            }
        }
    }

    /// 合并排查一组（同服务器/同数据源）告警：组装多告警排查消息 → 驱动一个运维智能体 quest →
    /// 取最后一条文本作为整份结论（由 process_group 回写组内每条告警共享）
    async fn do_analyze_group(
        &self,
        group: &[OpsAlertPo],
        datasource: Option<&OpsDatasourcePo>,
        resource: Option<&OpsResourcePo>,
    ) -> Result<String, String> {
        // §5.3b 数据源告警分支
        if let Some(ds) = datasource {
            return self.do_analyze_db_group(group, ds).await;
        }
        // 中间件 / 应用告警分支（15-设计 §5）
        if let Some(resource) = resource {
            return self.do_analyze_resource_group(group, resource).await;
        }
        let server_id = &group[0].server_id;
        let server = self
            .ops_server_mapper
            .get_by_id(server_id)
            .await
            .map_err(|e| format!("查询服务器失败: {e}"))?;
        let server_name = server
            .as_ref()
            .map(|s| s.name.clone())
            .unwrap_or_else(|| server_id.clone());

        // 失联告警与正常告警同路线：照常取近 30 分钟指标序列（失联窗口可能留有缺口，
        // 恰是推断失联根因的线索；已恢复连通时数据完整）
        let end = chrono::Utc::now();
        let start = end - chrono::Duration::minutes(30);
        let mut metrics = self
            .ops_server_metric_mapper
            .select_by_server_time_range(
                server_id,
                &start.format("%Y-%m-%d %H:%M:%S").to_string(),
                &end.format("%Y-%m-%d %H:%M:%S").to_string(),
            )
            .await
            .map_err(|e| format!("查询指标序列失败: {e}"))?;
        if metrics.len() > METRIC_SERIES_LIMIT {
            metrics = metrics.split_off(metrics.len() - METRIC_SERIES_LIMIT);
        }

        // opsAlertAutoHandle=false 时仅只读排查（缺省 / 其他值均视为自动处理）；
        // opsAlertAutoFixScope 注入允许自动修复的场景范围（空值回退默认文案）
        let auto_handle = get_config_value(&self.system_config_mapper, "opsAlertAutoHandle")
            .await
            .map(|v| v.trim() != "false")
            .unwrap_or(true);
        let auto_fix_scope = get_config_value(&self.system_config_mapper, "opsAlertAutoFixScope")
            .await
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| DEFAULT_AUTO_FIX_SCOPE.to_string());

        // 执行等级限制提示词与运行时拦截同读 opsAlertFixRejectLevel（缺省 high，非法值回退）；
        // 未开启自动修复时该条款不输出，传入占位值即可
        let reject_level = if auto_handle {
            read_reject_level(&self.system_config_mapper, REJECT_LEVEL_FIX_KEY, LEVEL_HIGH).await
        } else {
            LEVEL_HIGH.to_string()
        };
        let content = build_group_analysis_content(
            group,
            server.as_ref(),
            &metrics,
            auto_handle,
            &auto_fix_scope,
            &reject_level,
        );
        let title = build_group_title(&server_name, group);
        let quest_id = uuid::Uuid::new_v4().to_string();
        // 绑定排查会话 quest id：排查被应用重启中断后「重新触发」据此续跑原会话
        for alert in group {
            let _ = self
                .ops_alert_mapper
                .update_analyze_quest(&alert.id, &quest_id)
                .await;
        }

        let app = self
            .app_handle()
            .ok_or_else(|| "AppHandle 未注入，无法驱动运维智能体".to_string())?;
        let state = app.state::<AppState>();
        run_ops_agent_quest_full(
            app.clone(),
            state.inner(),
            quest_id.clone(),
            title,
            content,
            "agent-auto",
            server_id.clone(),
            "",
        )
        .await?;

        let timeout_secs = if auto_handle {
            AUTO_HANDLE_TIMEOUT_SECS
        } else {
            ANALYZE_TIMEOUT_SECS
        };
        if !self.wait_quest_finished(&quest_id, timeout_secs).await {
            self.stop_quest(&quest_id).await;
            return Err(format!("排查超时（{} 分钟），已终止", timeout_secs / 60));
        }

        let events = self
            .event_record_mapper
            .select_by_quest_id(&quest_id, 500)
            .await
            .map_err(|e| format!("查询排查会话事件失败: {e}"))?;
        extract_last_assistant_text(&events).ok_or_else(|| "排查会话未产出文本结论".to_string())
    }

    /// 数据源告警合并排查（§5.3b）：组装数据源排查消息（注入近 30 分钟数据源指标，
    /// 失联告警与正常告警同路线）→ 驱动一个运维智能体 quest（会话绑定 datasource_ids
    /// 白名单，server_ids 绑空串）→ 取最后一条文本作为整份结论
    async fn do_analyze_db_group(
        &self,
        group: &[OpsAlertPo],
        ds: &OpsDatasourcePo,
    ) -> Result<String, String> {
        let app = self
            .app_handle()
            .ok_or_else(|| "AppHandle 未注入，无法驱动运维智能体".to_string())?;
        let state = app.state::<AppState>();

        // 失联告警与正常告警同路线：照常取近 30 分钟数据源指标序列（失联窗口缺口
        // 恰是推断失联根因的线索；已恢复连通时数据完整）
        let end = chrono::Utc::now();
        let start = end - chrono::Duration::minutes(30);
        let mut metrics = state
            .ops_datasource_metric_mapper
            .select_by_datasource_time_range(
                &ds.id,
                &start.format("%Y-%m-%d %H:%M:%S").to_string(),
                &end.format("%Y-%m-%d %H:%M:%S").to_string(),
            )
            .await
            .map_err(|e| format!("查询数据源指标序列失败: {e}"))?;
        if metrics.len() > METRIC_SERIES_LIMIT {
            metrics = metrics.split_off(metrics.len() - METRIC_SERIES_LIMIT);
        }

        // 自动修复开关读独立的 opsDbAutoHandle（缺省/非 true 视为关闭，数据库修复默认仅分析）；
        // 数据源自动修复范围提示词读 opsDbAutoFixScope（空值回退 DEFAULT_DB_AUTO_FIX_SCOPE 场景清单）
        let auto_handle = get_config_value(&self.system_config_mapper, "opsDbAutoHandle")
            .await
            .map(|v| v.trim() == "true")
            .unwrap_or(false);
        let auto_fix_scope = get_config_value(&self.system_config_mapper, "opsDbAutoFixScope")
            .await
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| DEFAULT_DB_AUTO_FIX_SCOPE.to_string());

        // 执行等级限制提示词与运行时拦截同读 opsDbFixRejectLevel（缺省 high，非法值回退）；
        // 未开启自动修复时该条款不输出，传入占位值即可
        let reject_level = if auto_handle {
            read_reject_level(&self.system_config_mapper, REJECT_LEVEL_DB_FIX_KEY, LEVEL_HIGH)
                .await
        } else {
            LEVEL_HIGH.to_string()
        };
        let content = build_db_group_analysis_content(
            group,
            ds,
            &metrics,
            auto_handle,
            &auto_fix_scope,
            &reject_level,
        );
        let title = build_db_group_title(ds, group);
        let quest_id = uuid::Uuid::new_v4().to_string();
        // 绑定排查会话 quest id：排查被应用重启中断后「重新触发」据此续跑原会话
        for alert in group {
            let _ = self
                .ops_alert_mapper
                .update_analyze_quest(&alert.id, &quest_id)
                .await;
        }

        // 会话仅绑定数据源白名单（server_ids 空串 → 服务器工具全部不可操作）
        run_ops_agent_quest_full(
            app.clone(),
            state.inner(),
            quest_id.clone(),
            title,
            content,
            "agent-auto",
            String::new(),
            &ds.id,
        )
        .await?;

        let timeout_secs = if auto_handle {
            AUTO_HANDLE_TIMEOUT_SECS
        } else {
            ANALYZE_TIMEOUT_SECS
        };
        if !self.wait_quest_finished(&quest_id, timeout_secs).await {
            self.stop_quest(&quest_id).await;
            return Err(format!("排查超时（{} 分钟），已终止", timeout_secs / 60));
        }

        let events = self
            .event_record_mapper
            .select_by_quest_id(&quest_id, 500)
            .await
            .map_err(|e| format!("查询排查会话事件失败: {e}"))?;
        extract_last_assistant_text(&events).ok_or_else(|| "排查会话未产出文本结论".to_string())
    }

    /// 中间件 / 应用告警合并排查（15-设计 §5）
    ///
    /// 与数据源分支同一骨架：取指标 / 规则 / 采集日志 → 组装排查消息 → 驱动运维智能体 →
    /// 取最后一条文本作为整份结论。会话绑定该资源的承载主机（server_ids），
    /// 使主机只读命令可用；未绑定主机时 server_ids 为空串（工具侧不可操作主机）。
    async fn do_analyze_resource_group(
        &self,
        group: &[OpsAlertPo],
        resource: &OpsResourcePo,
    ) -> Result<String, String> {
        let app = self
            .app_handle()
            .ok_or_else(|| "AppHandle 未注入，无法驱动运维智能体".to_string())?;
        let state = app.state::<AppState>();

        let latest = state
            .ops_resource_metric_mapper
            .latest_by_resource(&resource.id)
            .await
            .map_err(|e| format!("查询资源指标失败: {e}"))?;
        let rules = state
            .ops_resource_alert_rule_mapper
            .select_by_resource(&resource.id)
            .await
            .unwrap_or_default();
        let logs = state
            .ops_resource_collect_log_mapper
            .select_by_resource(&resource.id, 10)
            .await
            .unwrap_or_default();

        let auto_handle = get_config_value(&self.system_config_mapper, "opsAlertAutoHandle")
            .await
            .map(|v| v.trim() != "false")
            .unwrap_or(true);
        let auto_fix_scope = get_config_value(&self.system_config_mapper, "opsAlertAutoFixScope")
            .await
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| DEFAULT_AUTO_FIX_SCOPE.to_string());
        let reject_level = if auto_handle {
            read_reject_level(&self.system_config_mapper, REJECT_LEVEL_FIX_KEY, LEVEL_HIGH).await
        } else {
            LEVEL_HIGH.to_string()
        };

        let content = build_resource_analysis_content(
            group,
            resource,
            &latest,
            &rules,
            &logs,
            auto_handle,
            &auto_fix_scope,
            &reject_level,
        );
        let type_label = crate::config::resource_profile::profile_for(&resource.type_code)
            .map(|p| p.label.to_string())
            .unwrap_or_else(|| resource.type_code.clone());
        let title = format!("{}排查：{}", type_label, resource.name);
        let quest_id = uuid::Uuid::new_v4().to_string();
        for alert in group {
            let _ = self
                .ops_alert_mapper
                .update_analyze_quest(&alert.id, &quest_id)
                .await;
        }
        run_ops_agent_quest_full(
            app.clone(),
            state.inner(),
            quest_id.clone(),
            title,
            content,
            "agent-auto",
            resource.server_id.clone(),
            "",
        )
        .await?;

        let timeout_secs = if auto_handle {
            AUTO_HANDLE_TIMEOUT_SECS
        } else {
            ANALYZE_TIMEOUT_SECS
        };
        if !self.wait_quest_finished(&quest_id, timeout_secs).await {
            self.stop_quest(&quest_id).await;
            return Err(format!("排查超时（{} 分钟），已终止", timeout_secs / 60));
        }
        let events = self
            .event_record_mapper
            .select_by_quest_id(&quest_id, 500)
            .await
            .map_err(|e| format!("查询排查会话事件失败: {e}"))?;
        extract_last_assistant_text(&events).ok_or_else(|| "排查会话未产出文本结论".to_string())
    }

    /// 轮询 quest 运行结束（stop_flag 移除 + registry 不再运行），超时返回 false
    async fn wait_quest_finished(&self, quest_id: &str, timeout_secs: u64) -> bool {
        for _ in 0..timeout_secs {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let running = {
                let flags = self.chat_stop_flags.lock().await;
                flags.contains_key(quest_id)
            } || self.chat_agent_registry.is_running(quest_id).await;
            if !running {
                return true;
            }
        }
        false
    }

    async fn stop_quest(&self, quest_id: &str) {
        let flag = {
            let flags = self.chat_stop_flags.lock().await;
            flags.get(quest_id).cloned()
        };
        if let Some(flag) = flag {
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

/// 从告警文案提取指标关键字（防抖 LIKE 匹配键），未知类型回退整条文案；
/// 服务/容器告警文案形如「服务 {name} ……」「容器 {name} ……」，提取「服务 {name}」/「容器 {name}」作为关键字
/// （pub(crate)：定时告警分析处理报表 ops_alert_report 复用）
pub(crate) fn extract_keyword(message: &str) -> &str {
    for keyword in KNOWN_KEYWORDS {
        if message.contains(keyword) {
            return keyword;
        }
    }
    if let Some(rest) = message
        .strip_prefix("服务 ")
        .or_else(|| message.strip_prefix("容器 "))
    {
        if let Some(end) = rest.find(char::is_whitespace) {
            return &message[..message.len() - rest.len() + end];
        }
    }
    message.trim()
}

/// 防抖判定：count_recent_by_message 含本次告警，>1 说明防抖窗口内已有排查记录
fn debounce_should_skip(recent_count: i64) -> bool {
    recent_count > 1
}

/// 排查会话标题：失联走独立文案，服务告警走「{keyword}告警」，速率类走「突增」，
/// 其余「[自动排查] {server} {指标}超阈值」
fn build_quest_title(server_name: &str, keyword: &str) -> String {
    if keyword == LOST_KEYWORD {
        format!("[自动排查] {server_name} 主机失联")
    } else if keyword.starts_with("服务 ") || keyword.starts_with("容器 ") {
        format!("[自动排查] {server_name} {keyword}告警")
    } else if keyword.ends_with("速率") {
        format!("[自动排查] {server_name} {keyword}突增")
    } else {
        format!("[自动排查] {server_name} {keyword}超阈值")
    }
}

/// 合并排查会话标题：单条告警沿用 build_quest_title（按类型区分）；
/// 多条告警合并为「{N} 条告警待处理」会话
fn build_group_title(server_name: &str, group: &[OpsAlertPo]) -> String {
    if group.len() > 1 {
        return format!("[自动排查] {server_name} {} 条告警待处理", group.len());
    }
    build_quest_title(server_name, extract_keyword(&group[0].message))
}

/// 库内时间均为 UTC（SQLite CURRENT_TIMESTAMP / Utc::now），展示给智能体前转本地时区
///（实现见共享模块 [`crate::config::time_format::local_time`]）
use crate::config::time_format::local_time;

/// 指标序列行用「YYYY-MM-DD HH:MM」短格式（已转本地时区）
fn short_time(create_time: Option<&str>) -> String {
    let s = local_time(create_time);
    if s.len() > 16 {
        s[..16].to_string()
    } else {
        s
    }
}

fn format_metric_line(metric: &OpsServerMetricPo) -> String {
    format!(
        "{}  cpu={:.0}%  mem={:.0}%  disk={:.0}%  load={}",
        short_time(metric.create_time.as_deref()),
        metric.cpu,
        metric.memory,
        metric.disk,
        metric.load_avg,
    )
}

// ─── 数据源告警排查（§5.3b）────────────────────────────────────

/// 数据源指标序列行：连接使用率 / 执行线程 / QPS / 慢查询 / 死锁 / 延迟
fn format_db_metric_line(metric: &OpsDatasourceMetricPo) -> String {
    format!(
        "{}  conn={}/{} ({:.0}%)  threads_running={}  qps={:.1}  slow={}  deadlocks={}  latency={:.0}ms",
        short_time(metric.create_time.as_deref()),
        metric.active_conns,
        metric.max_conns,
        metric.conn_used_pct,
        metric.threads_running,
        metric.qps,
        metric.slow_queries,
        metric.deadlocks,
        metric.latency_ms,
    )
}

/// 数据源排查会话标题：失联走独立文案，其余「数据源 {name} {关键字}」
fn build_db_quest_title(ds_name: &str, keyword: &str) -> String {
    if keyword == DB_LOST_KEYWORD {
        format!("[自动排查] {ds_name} 数据源失联")
    } else {
        format!("[自动排查] 数据源 {ds_name} {keyword}")
    }
}

/// 数据源合并排查会话标题：单条告警沿用 build_db_quest_title；
/// 多条告警合并为「{N} 条告警待处理」会话
fn build_db_group_title(ds: &OpsDatasourcePo, group: &[OpsAlertPo]) -> String {
    if group.len() > 1 {
        return format!("[自动排查] 数据源 {} {} 条告警待处理", ds.name, group.len());
    }
    build_db_quest_title(&ds.name, extract_keyword(&group[0].message))
}

/// 数据源资产行（名称 / 类型 / 地址 / 库名，绝不包含凭证）
fn db_datasource_line(ds: &OpsDatasourcePo) -> String {
    format!(
        "- 数据源：{}（{}，{}:{}/{}）",
        ds.name, ds.db_type, ds.host, ds.port, ds.database
    )
}

/// 读取无人值守流程执行等级限制配置（非法值回退缺省），
/// 配置值为允许自动执行的最高等级（与 shared::auto_flow_level_reached 同语义）
async fn read_reject_level(
    mapper: &Arc<dyn SystemConfigMapper>,
    key: &str,
    default: &str,
) -> String {
    get_config_value(mapper, key)
        .await
        .map(|v| v.trim().to_ascii_lowercase())
        .filter(|v| {
            matches!(
                v.as_str(),
                LEVEL_SAFE | LEVEL_LOW | LEVEL_MEDIUM | LEVEL_HIGH | LEVEL_CRITICAL
            )
        })
        .unwrap_or_else(|| default.to_string())
}

/// 风险等级中文标签（「排查与处理要求」条款文案用）
fn level_label(level: &str) -> &'static str {
    match level {
        LEVEL_SAFE => "无风险",
        LEVEL_LOW => "低",
        LEVEL_MEDIUM => "中",
        LEVEL_HIGH => "高",
        _ => "非常危险",
    }
}

/// 「排查与处理要求」执行等级限制条款：随当前生效阈值动态生成。
/// 阈值 critical = 不做限制、全部允许自动执行；其余等级 = 超过该等级直接拒绝
fn reject_level_requirement(reject_level: &str) -> String {
    if reject_level == LEVEL_CRITICAL {
        "4. 执行等级限制为非常危险（critical），即不做限制：所有等级（含非常危险）操作均可自动执行\n"
            .to_string()
    } else {
        format!(
            "4. 风险等级超过{}（{}）的操作会被直接拒绝执行，此时请在结论中给出手动处理建议\n",
            level_label(reject_level),
            reject_level
        )
    }
}

/// §5.3b 数据源排查要求文案（只读段）：只读工具白名单 + 三段式输出；
/// auto_handle=true 时允许在 auto_fix_scope（opsDbAutoFixScope）场景范围内执行修复性操作
fn db_requirements_section(
    ds_name: &str,
    auto_handle: bool,
    auto_fix_scope: &str,
    multi: bool,
    reject_level: &str,
) -> String {
    if auto_handle {
        let coverage = if multi {
            "7. 输出一份完整结论，须覆盖上面每一条告警（原因分析 / 关键证据 / 处理动作与结果 / 修复验证方式与结果）"
        } else {
            "7. 输出三部分：① 原因分析（最可能的原因与推断依据）② 关键证据（查询结果摘要）③ 处理动作与结果（若有自动修复项，逐项说明验证方式与验证结果）"
        };
        let reject_clause = reject_level_requirement(reject_level);
        format!(
            "\n## 排查与处理要求\n\
             1. 先分析告警原因，再在范围内尝试修复（可执行修复性操作）\n\
             2. 自动修复仅限以下场景范围，范围外的问题或故障只需分析原因并给出建议：\n\
             {auto_fix_scope}\n\
             3. 只能查询和操作本告警所属数据源（{ds_name}），其他数据源与服务器对你不可见也不可操作\n\
             {reject_clause}\
             5. 若执行了自动修复操作，修复完成后必须验证修复是否生效（如重新查询指标、检查会话/连接状态、复现原告警触发条件）；验证未通过时需说明原因并给出后续建议\n\
             6. 全程自动化处理，无人工参与：不得向用户提问或等待确认，信息不足时基于现有数据给出最可能结论\n\
             {coverage}\n\
             8. 10 分钟内给出结论\n",
        )
    } else {
        let coverage = if multi {
            "2. 输出一份完整结论，须覆盖上面每一条告警（原因分析 / 关键证据 / 处理建议）"
        } else {
            "2. 输出三部分：① 原因分析（最可能的原因与推断依据）② 关键证据（查询结果摘要）③ 处理建议"
        };
        format!(
            "\n## 排查要求\n\
             1. 只允许使用只读工具排查（queryDatasourceMetrics / listSessions / querySlowSql / queryDeadlocks / listTables / describeTable / execSql 仅 SELECT）\n\
             {coverage}\n\
             3. 变更类操作（execSql 非 SELECT / killSession / setMaxConnections 等）一律不执行，只在建议中给出，由用户手动发起\n\
             4. 全程自动化处理，无人工参与：不得向用户提问或等待确认，信息不足时基于现有数据给出最可能结论\n\
             5. 5 分钟内给出结论\n",
        )
    }
}

/// 按 §5.3b 模板组装单条数据源告警排查消息；失联告警与正常告警同模板
/// （含指标序列段与修复范围条款，失联根因排查依赖恢复后的指标与审计，不再强制只读）
fn build_db_analysis_content(
    alert: &OpsAlertPo,
    ds: &OpsDatasourcePo,
    metrics: &[OpsDatasourceMetricPo],
    auto_handle: bool,
    auto_fix_scope: &str,
    reject_level: &str,
) -> String {
    let mut content = format!(
        "[自动排查] 数据源 {}({}) 触发告警，请排查原因。\n\n\
         ## 告警信息\n\
         - 级别：{}\n\
         - 内容：{}\n\
         - 首次触发：{}\n\
         {}\n",
        ds.name,
        alert.server_id,
        alert.level,
        alert.message,
        local_time(alert.create_time.as_deref()),
        db_datasource_line(ds),
    );

    content.push_str("\n## 最近 30 分钟指标序列\n");
    if metrics.is_empty() {
        content.push_str("（近 30 分钟无采样数据）\n");
    } else {
        for metric in metrics {
            content.push_str(&format_db_metric_line(metric));
            content.push('\n');
        }
    }
    content.push_str(&db_requirements_section(
        &ds.name,
        auto_handle,
        auto_fix_scope,
        false,
        reject_level,
    ));
    content
}

/// 组装一组（同数据源）多条告警的合并排查消息；单条复用 build_db_analysis_content，
/// 多条列出告警清单 + 指标序列 + 排查要求（整份结论，回写组内每条告警共享）
/// 中间件 / 应用排查消息（15-设计 §5）：资源画像 + 告警 + 指标 + 采集自证 + 处置手册
fn build_resource_analysis_content(
    group: &[OpsAlertPo],
    resource: &OpsResourcePo,
    latest: &[OpsResourceMetricPo],
    rules: &[OpsResourceAlertRulePo],
    logs: &[OpsResourceCollectLogPo],
    auto_handle: bool,
    auto_fix_scope: &str,
    reject_level: &str,
) -> String {
    let profile = crate::config::resource_profile::profile_for(&resource.type_code);
    let type_label = profile
        .map(|p| p.label.to_string())
        .unwrap_or_else(|| resource.type_code.clone());
    let data_plane_label = crate::config::resource_profile::DataPlane::parse(&resource.data_plane)
        .map(|p| p.label().to_string())
        .unwrap_or_else(|| resource.data_plane.clone());
    let status_label = crate::config::resource_profile::status_label(&resource.status);

    let mut content = format!(
        "[自动排查] 中间件/应用 {}（{}）触发 {} 条告警，请逐条排查原因。\n\n",
        resource.name,
        type_label,
        group.len()
    );
    content.push_str("## 资源画像\n");
    content.push_str(&format!("- 资源 ID：{}\n", resource.id));
    content.push_str(&format!("- 类型：{}（{}）\n", type_label, resource.type_code));
    content.push_str(&format!("- 连接地址：{}\n", resource.address));
    if !resource.server_id.is_empty() {
        content.push_str(&format!("- 承载主机 ID：{}\n", resource.server_id));
    } else {
        content.push_str("- 承载主机：未绑定（主机命令不可用，只能依据指标推断）\n");
    }
    content.push_str(&format!("- 采集口径：{}\n", data_plane_label));
    content.push_str(&format!("- 当前状态：{}（{}）\n", status_label, resource.status_text));
    if !resource.group_name.is_empty() {
        content.push_str(&format!("- 分组：{}\n", resource.group_name));
    }

    content.push_str("\n## 告警列表\n");
    for (i, alert) in group.iter().enumerate() {
        content.push_str(&format!(
            "- 告警 {}：级别：{}；内容：{}；首次触发：{}\n",
            i + 1,
            alert.level,
            alert.message,
            local_time(alert.create_time.as_deref()),
        ));
    }

    content.push_str("\n## 当前指标（最近一次采集）\n");
    if latest.is_empty() {
        content.push_str("（无指标数据：检查采集口径与采集日志）\n");
    } else {
        for metric in latest {
            let def = profile.and_then(|p| p.metric(&metric.metric_key));
            let label = def
                .map(|d| d.label.to_string())
                .unwrap_or_else(|| metric.metric_key.clone());
            let unit = def.map(|d| d.unit.to_string()).unwrap_or_default();
            let rule = rules.iter().find(|r| r.metric_key == metric.metric_key);
            let threshold_text = match rule {
                Some(rule) => format!(
                    "（阈值：warning {} / critical {}）",
                    rule.warning
                        .map(|v| format!("{v}"))
                        .unwrap_or_else(|| "—".to_string()),
                    rule.critical
                        .map(|v| format!("{v}"))
                        .unwrap_or_else(|| "—".to_string()),
                ),
                None => "（未设阈值）".to_string(),
            };
            content.push_str(&format!(
                "- {}：{}{}{}\n",
                label, metric.value_num, unit, threshold_text
            ));
        }
    }

    content.push_str("\n## 采集自证（最近采集日志）\n");
    if logs.is_empty() {
        content.push_str("（无采集日志）\n");
    } else {
        for log in logs {
            content.push_str(&format!(
                "- {} {} 耗时 {}ms 指标 {} 项{}：执行 `{}`\n",
                local_time(log.create_time.as_deref()),
                log.status,
                log.duration_ms,
                log.metrics_count,
                log.error
                    .as_deref()
                    .filter(|e| !e.trim().is_empty())
                    .map(|e| format!("（{e}）"))
                    .unwrap_or_default(),
                log.command.as_deref().unwrap_or(""),
            ));
        }
    }

    if let Some(profile) = profile {
        if !profile.runbook.is_empty() {
            content.push_str("\n## 该类型常见处置（参考，不替代实际排查）\n");
            for (i, item) in profile.runbook.iter().enumerate() {
                content.push_str(&format!("{}. {}\n", i + 1, item));
            }
        }
    }

    content.push_str("\n## 排查要求\n");
    content.push_str(
        "1. 先给一句结论（哪项指标异常、最可能原因），再列依据；\n         2. 依据必须引用上面的具体指标值 / 告警内容，不要泛泛而谈；\n         3. 给出可执行的修复步骤，优先只读命令（服务状态、日志、连接数），\
         涉及写操作必须说明影响面与回滚方式；\n\
         4. 若采集失败或指标缺失，先判断是采集中断还是资源本身故障；\n",
    );
    if auto_handle {
        content.push_str(&format!(
            "5. 允许在「{}」场景范围内自动执行修复命令，超出范围只给建议；\n             6. 自动执行受执行等级限制（拒绝等级：{}），超过限制的命令会被拒绝。\n",
            auto_fix_scope, reject_level
        ));
    } else {
        content.push_str("5. 当前为只读排查：只给分析结论与建议命令，不要执行任何修改性操作。\n");
    }
    content
}

fn build_db_group_analysis_content(
    group: &[OpsAlertPo],
    ds: &OpsDatasourcePo,
    metrics: &[OpsDatasourceMetricPo],
    auto_handle: bool,
    auto_fix_scope: &str,
    reject_level: &str,
) -> String {
    if group.len() == 1 {
        return build_db_analysis_content(
            &group[0],
            ds,
            metrics,
            auto_handle,
            auto_fix_scope,
            reject_level,
        );
    }

    let mut content = format!(
        "[自动排查] 数据源 {}({}) 触发 {} 条告警，请逐条排查每条告警的原因。\n\n\
         ## 告警列表\n",
        ds.name,
        ds.id,
        group.len(),
    );
    for (i, alert) in group.iter().enumerate() {
        content.push_str(&format!(
            "- 告警 {}：级别：{}；内容：{}；首次触发：{}\n",
            i + 1,
            alert.level,
            alert.message,
            local_time(alert.create_time.as_deref()),
        ));
    }
    content.push('\n');
    content.push_str(&db_datasource_line(ds));

    content.push_str("\n## 最近 30 分钟指标序列\n");
    if metrics.is_empty() {
        content.push_str("（近 30 分钟无采样数据）\n");
    } else {
        for metric in metrics {
            content.push_str(&format_db_metric_line(metric));
            content.push('\n');
        }
    }
    content.push_str(&db_requirements_section(
        &ds.name,
        auto_handle,
        auto_fix_scope,
        true,
        reject_level,
    ));
    content
}

/// 按 §4.3 模板组装排查消息；失联告警与正常告警同模板（含指标序列段与修复范围条款，
/// 失联根因排查依赖恢复后的日志与指标，不再强制只读）。
/// auto_handle=true 时要求条款允许在 auto_fix_scope 场景范围内执行修复性命令
fn build_analysis_content(
    alert: &OpsAlertPo,
    server: Option<&OpsServerPo>,
    metrics: &[OpsServerMetricPo],
    auto_handle: bool,
    auto_fix_scope: &str,
    reject_level: &str,
) -> String {
    let server_name = server
        .map(|s| s.name.as_str())
        .unwrap_or(alert.server_id.as_str());
    let host_line = match server {
        Some(s) => format!(
            "- 主机：{}（{}:{}，{}，标签：{}）",
            s.name, s.host, s.port, s.distro, s.tags
        ),
        None => format!("- 主机：{}（服务器记录不存在）", alert.server_id),
    };

    let mut content = format!(
        "[自动排查] 服务器 {}({}) 触发告警，请排查原因。\n\n\
         ## 告警信息\n\
         - 级别：{}\n\
         - 内容：{}\n\
         - 首次触发：{}\n\
         {}\n",
        server_name,
        alert.server_id,
        alert.level,
        alert.message,
        local_time(alert.create_time.as_deref()),
        host_line,
    );

    content.push_str("\n## 最近 30 分钟指标序列（每 5 分钟一条）\n");
    if metrics.is_empty() {
        content.push_str("（近 30 分钟无采样数据）\n");
    } else {
        for metric in metrics {
            content.push_str(&format_metric_line(metric));
            content.push('\n');
        }
    }
    if auto_handle {
        let reject_clause = reject_level_requirement(reject_level);
        content.push_str(&format!(
            "\n## 排查与处理要求\n\
             1. 先分析告警原因，再在范围内尝试修复（可执行修复性命令）\n\
             2. 自动修复仅限以下场景范围，范围外的问题或故障只需分析原因并给出建议：\n\
             {auto_fix_scope}\n\
             3. 只能查询和操作本告警所属服务器（{server_name}），其他服务器对你不可见也不可操作\n\
             {reject_clause}\
             5. 若执行了自动修复操作，修复完成后必须验证修复是否生效（如重新查询指标、检查服务/进程状态、复现原告警触发条件）；验证未通过时需说明原因并给出后续建议\n\
             6. 全程自动化处理，无人工参与：不得向用户提问或等待确认，信息不足时基于现有数据给出最可能结论\n\
             7. 输出三部分：① 原因分析（最可能的原因与推断依据）② 关键证据（命令输出摘要）③ 处理动作与结果（若有自动修复项，逐项说明验证方式与验证结果）\n\
             8. 10 分钟内给出结论\n",
        ));
    } else {
        content.push_str(
            "\n## 排查要求\n\
             1. 只允许使用只读工具与只读命令排查（queryMetrics / remoteQueryLogs / remoteReadFile / remoteRunCommand 只读命令）\n\
             2. 输出三部分：① 原因分析（最可能的原因与推断依据）② 关键证据（命令输出摘要）③ 处理建议\n\
             3. 变更类操作一律不执行，只在建议中给出，由用户手动发起\n\
             4. 全程自动化处理，无人工参与：不得向用户提问或等待确认，信息不足时基于现有数据给出最可能结论\n\
             5. 5 分钟内给出结论\n",
        );
    }
    content
}

/// 组装一组（同服务器）多条告警的合并排查消息；单条复用 build_analysis_content（含失联专属要求），
/// 多条列出告警清单 + 指标序列 + 排查要求（整份结论，回写组内每条告警共享）
fn build_group_analysis_content(
    group: &[OpsAlertPo],
    server: Option<&OpsServerPo>,
    metrics: &[OpsServerMetricPo],
    auto_handle: bool,
    auto_fix_scope: &str,
    reject_level: &str,
) -> String {
    if group.len() == 1 {
        return build_analysis_content(
            &group[0],
            server,
            metrics,
            auto_handle,
            auto_fix_scope,
            reject_level,
        );
    }

    let server_id = &group[0].server_id;
    let server_name = server
        .map(|s| s.name.as_str())
        .unwrap_or(server_id.as_str());
    let host_line = match server {
        Some(s) => format!(
            "- 主机：{}（{}:{}，{}，标签：{}）",
            s.name, s.host, s.port, s.distro, s.tags
        ),
        None => format!("- 主机：{}（服务器记录不存在）", server_id),
    };

    let mut content = format!(
        "[自动排查] 服务器 {}({}) 触发 {} 条告警，请逐条排查每条告警的原因。\n\n\
         ## 告警列表\n",
        server_name,
        server_id,
        group.len(),
    );
    for (i, alert) in group.iter().enumerate() {
        content.push_str(&format!(
            "- 告警 {}：级别：{}；内容：{}；首次触发：{}\n",
            i + 1,
            alert.level,
            alert.message,
            local_time(alert.create_time.as_deref()),
        ));
    }
    content.push('\n');
    content.push_str(&host_line);

    content.push_str("\n## 最近 30 分钟指标序列（每 5 分钟一条）\n");
    if metrics.is_empty() {
        content.push_str("（近 30 分钟无采样数据）\n");
    } else {
        for metric in metrics {
            content.push_str(&format_metric_line(metric));
            content.push('\n');
        }
    }

    if auto_handle {
        let reject_clause = reject_level_requirement(reject_level);
        content.push_str(&format!(
            "\n## 排查与处理要求\n\
             1. 先分析每条告警的原因，再在范围内尝试修复（可执行修复性命令）\n\
             2. 自动修复仅限以下场景范围，范围外的问题或故障只需分析原因并给出建议：\n\
             {auto_fix_scope}\n\
             3. 只能查询和操作本告警所属服务器（{server_name}），其他服务器对你不可见也不可操作\n\
             {reject_clause}\
             5. 若执行了自动修复操作，修复完成后必须验证修复是否生效（如重新查询指标、检查服务/进程状态、复现原告警触发条件）；验证未通过时需说明原因并给出后续建议\n\
             6. 全程自动化处理，无人工参与：不得向用户提问或等待确认，信息不足时基于现有数据给出最可能结论\n\
             7. 输出一份完整结论，须覆盖上面每一条告警（原因分析 / 关键证据 / 处理动作与结果 / 修复验证方式与结果）\n\
             8. 10 分钟内给出结论\n",
        ));
    } else {
        content.push_str(
            "\n## 排查要求\n\
             1. 只允许使用只读工具与只读命令排查（queryMetrics / remoteQueryLogs / remoteReadFile / remoteRunCommand 只读命令）\n\
             2. 输出一份完整结论，须覆盖上面每一条告警（原因分析 / 关键证据 / 处理建议）\n\
             3. 变更类操作一律不执行，只在建议中给出，由用户手动发起\n\
             4. 全程自动化处理，无人工参与：不得向用户提问或等待确认，信息不足时基于现有数据给出最可能结论\n\
             5. 5 分钟内给出结论\n",
        );
    }
    content
}

/// 从 quest 事件记录（create_time DESC）提取最后一条主智能体文本消息的完整内容
/// （pub(crate)：定时告警分析处理报表 ops_alert_report 复用）
pub(crate) fn extract_last_assistant_text(events: &[EventRecordPo]) -> Option<String> {
    let mut target_message_id: Option<String> = None;
    let mut chunks: Vec<String> = Vec::new();
    for record in events {
        let Some(payload) = record.payload.as_ref() else {
            continue;
        };
        let Ok(event) = serde_json::from_str::<serde_json::Value>(payload) else {
            continue;
        };
        if event.get("subAgent").is_some() {
            continue;
        }
        let event_type = event.get("type").and_then(|t| t.as_str()).unwrap_or("");
        if !matches!(event_type, "TEXT_MESSAGE_CONTENT" | "TEXT_MESSAGE_END") {
            continue;
        }
        let message_id = event
            .get("messageId")
            .and_then(|m| m.as_str())
            .unwrap_or("")
            .to_string();
        match &target_message_id {
            None => target_message_id = Some(message_id),
            Some(id) if *id != message_id => break,
            _ => {}
        }
        if event_type == "TEXT_MESSAGE_CONTENT" {
            if let Some(text) = event.get("content").and_then(|c| c.as_str()) {
                chunks.push(text.to_string());
            }
        }
    }
    chunks.reverse();
    let text = chunks.concat();
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alert_po(message: &str) -> OpsAlertPo {
        OpsAlertPo {
            id: "a1".to_string(),
            server_id: "srv-1".to_string(),
            entity_type: "server".to_string(),
            entity_id: String::new(),
            rule_key: String::new(),
            level: "critical".to_string(),
            message: message.to_string(),
            resolved: 0,
            analyze_status: "pending".to_string(),
            analysis: None,
            analyze_quest_id: None,
            create_time: Some("2026-07-29 10:30:00".to_string()),
            update_time: None,
            resolved_at: None,
        }
    }

    fn server_po() -> OpsServerPo {
        OpsServerPo {
            id: "srv-1".to_string(),
            name: "prod-web-01".to_string(),
            host: "10.0.0.1".to_string(),
            port: 22,
            username: "root".to_string(),
            auth_type: "password".to_string(),
            credential: None,
            distro: "Ubuntu 22.04".to_string(),
            tags: "web,prod".to_string(),
            location: String::new(),
            status: "warning".to_string(),
            last_connected_at: None,
            create_time: None,
            update_time: None,
            notify_channel_ids: String::new(),
            group_id: String::new(),
            // 已废弃：两列仅为兼容保留（外部源不参与采集），测试替身写中性空值
            metric_source: String::new(),
            metric_instance: String::new(),
        }
    }

    fn metric_po(time: &str, cpu: f64, memory: f64, disk: f64) -> OpsServerMetricPo {
        OpsServerMetricPo {
            physical_memory_mb: 0.0,
            disks_json: "[]".into(),
            id: uuid::Uuid::new_v4().to_string(),
            server_id: "srv-1".to_string(),
            cpu,
            memory,
            disk,
            net_in: 0.0,
            net_out: 0.0,
            disk_read: 0.0,
            disk_write: 0.0,
            net_latency: 0.0,
            net_loss: 0.0,
            load_avg: "0.42, 0.58, 0.71".to_string(),
            uptime_seconds: 0,
            cpu_cores: 0,
            memory_total_mb: 0.0,
            disk_total_mb: 0.0,
            connections: 0,
            tcp_time_wait: 0,
            max_conns: 0,
            thread_count: 0,
            max_threads: 0,
            max_bandwidth: 0.0,
            source: "ssh".to_string(),
            create_time: Some(time.to_string()),
        }
    }

    #[test]
    fn test_extract_keyword() {
        assert_eq!(extract_keyword("CPU 使用率 96% 超过阈值 90%"), "CPU 使用率");
        assert_eq!(extract_keyword("内存使用率 91% 超过阈值 85%"), "内存使用率");
        assert_eq!(extract_keyword("磁盘使用率 88% 超过阈值 85%"), "磁盘使用率");
        assert_eq!(
            extract_keyword("线程数占比 87% 超过阈值 85%（当前线程总数 4123，内核线程上限 254936）"),
            "线程数占比"
        );
        assert_eq!(
            extract_keyword("网络下载速率 12345 KB/s 突增（基线 2469 KB/s，涨幅阈值 300%）"),
            "网络下载速率"
        );
        assert_eq!(
            extract_keyword("磁盘写入速率 20480 KB/s 突增（基线 4096 KB/s，涨幅阈值 300%）"),
            "磁盘写入速率"
        );
        assert_eq!(
            extract_keyword("主机失联，健康检查连续失败 3 次"),
            LOST_KEYWORD
        );
        assert_eq!(
            extract_keyword("服务 nginx.service 已停止（此前为 running，当前进程已消失）"),
            "服务 nginx.service"
        );
        assert_eq!(extract_keyword("  未知告警类型 "), "未知告警类型");
    }

    #[test]
    fn test_debounce_should_skip() {
        // count 含本次告警：仅自己 1 条 → 不跳过；已有历史记录（>1）→ 跳过
        assert!(!debounce_should_skip(1));
        assert!(!debounce_should_skip(0));
        assert!(debounce_should_skip(2));
        assert!(debounce_should_skip(5));
    }

    #[test]
    fn test_build_quest_title() {
        assert_eq!(
            build_quest_title("prod-web-01", "CPU 使用率"),
            "[自动排查] prod-web-01 CPU 使用率超阈值"
        );
        assert_eq!(
            build_quest_title("prod-web-01", LOST_KEYWORD),
            "[自动排查] prod-web-01 主机失联"
        );
        assert_eq!(
            build_quest_title("prod-web-01", "服务 nginx.service"),
            "[自动排查] prod-web-01 服务 nginx.service告警"
        );
        assert_eq!(
            build_quest_title("prod-web-01", "网络下载速率"),
            "[自动排查] prod-web-01 网络下载速率突增"
        );
    }

    #[test]
    fn test_build_group_title() {
        // 单条告警沿用 build_quest_title 的按类型标题
        let single = vec![alert_po("CPU 使用率 96% 超过阈值 90%")];
        assert_eq!(
            build_group_title("prod-web-01", &single),
            "[自动排查] prod-web-01 CPU 使用率超阈值"
        );
        // 多条告警合并为一个「N 条告警待处理」会话
        let multi = vec![
            alert_po("CPU 使用率 96% 超过阈值 90%"),
            alert_po("内存使用率 91% 超过阈值 85%"),
        ];
        assert_eq!(
            build_group_title("prod-web-01", &multi),
            "[自动排查] prod-web-01 2 条告警待处理"
        );
    }

    #[test]
    fn test_build_group_analysis_content_single() {
        let group = vec![alert_po("CPU 使用率 96% 超过阈值 90%")];
        let metrics = vec![metric_po("2026-07-29 10:00:00", 70.0, 60.0, 50.0)];
        let content = build_group_analysis_content(
            &group,
            Some(&server_po()),
            &metrics,
            false,
            DEFAULT_AUTO_FIX_SCOPE,
            LEVEL_HIGH,
        );
        // 单条复用 build_analysis_content：不出现告警列表，走单告警模板
        assert!(content.starts_with("[自动排查] 服务器 prod-web-01(srv-1) 触发告警"));
        assert!(!content.contains("## 告警列表"));
        assert!(content.contains("## 最近 30 分钟指标序列（每 5 分钟一条）"));
        assert!(content.contains("## 排查要求"));
        assert!(content.contains("5. 5 分钟内给出结论"));
    }

    #[test]
    fn test_build_group_analysis_content_multi() {
        let group = vec![
            alert_po("CPU 使用率 96% 超过阈值 90%"),
            alert_po("内存使用率 91% 超过阈值 85%"),
        ];
        let metrics = vec![metric_po("2026-07-29 10:00:00", 70.0, 60.0, 50.0)];
        let content = build_group_analysis_content(
            &group,
            Some(&server_po()),
            &metrics,
            false,
            DEFAULT_AUTO_FIX_SCOPE,
            LEVEL_HIGH,
        );
        assert!(content.starts_with("[自动排查] 服务器 prod-web-01(srv-1) 触发 2 条告警"));
        assert!(content.contains("## 告警列表"));
        let expect_time = local_time(Some("2026-07-29 10:30:00"));
        assert!(content.contains(&format!("- 告警 1：级别：critical；内容：CPU 使用率 96% 超过阈值 90%；首次触发：{expect_time}")));
        assert!(content.contains(&format!("- 告警 2：级别：critical；内容：内存使用率 91% 超过阈值 85%；首次触发：{expect_time}")));
        assert!(
            content.contains("- 主机：prod-web-01（10.0.0.1:22，Ubuntu 22.04，标签：web,prod）")
        );
        assert!(content.contains("## 最近 30 分钟指标序列（每 5 分钟一条）"));
        assert!(content.contains("2. 输出一份完整结论，须覆盖上面每一条告警"));
        assert!(content.contains("5. 5 分钟内给出结论"));
        assert!(!content.contains("可执行修复性命令"));
    }

    #[test]
    fn test_build_group_analysis_content_multi_auto_handle() {
        let group = vec![
            alert_po("磁盘使用率 88% 超过阈值 85%"),
            alert_po("内存使用率 91% 超过阈值 85%"),
        ];
        let content = build_group_analysis_content(
            &group,
            Some(&server_po()),
            &[],
            true,
            DEFAULT_AUTO_FIX_SCOPE,
            LEVEL_HIGH,
        );
        assert!(content.contains("## 排查与处理要求"));
        assert!(content.contains("可执行修复性命令"));
        assert!(content.contains("自动修复仅限以下场景范围"));
        assert!(content.contains("只能查询和操作本告警所属服务器（prod-web-01）"));
        assert!(content.contains("5. 若执行了自动修复操作，修复完成后必须验证修复是否生效"));
        assert!(content.contains("7. 输出一份完整结论，须覆盖上面每一条告警（原因分析 / 关键证据 / 处理动作与结果 / 修复验证方式与结果）"));
        assert!(content.contains("8. 10 分钟内给出结论"));
        assert!(!content.contains("只允许使用只读工具"));
    }

    #[test]
    fn test_build_analysis_content_with_metrics() {
        let metrics = vec![
            metric_po("2026-07-29 10:00:00", 70.0, 60.0, 50.0),
            metric_po("2026-07-29 10:05:00", 96.0, 62.0, 51.0),
        ];
        let content = build_analysis_content(
            &alert_po("CPU 使用率 96% 超过阈值 90%"),
            Some(&server_po()),
            &metrics,
            false,
            DEFAULT_AUTO_FIX_SCOPE,
            LEVEL_HIGH,
        );
        assert!(content.starts_with("[自动排查] 服务器 prod-web-01(srv-1) 触发告警"));
        assert!(content.contains("- 级别：critical"));
        assert!(content.contains("- 内容：CPU 使用率 96% 超过阈值 90%"));
        assert!(content.contains(&format!("- 首次触发：{}", local_time(Some("2026-07-29 10:30:00")))));
        assert!(
            content.contains("- 主机：prod-web-01（10.0.0.1:22，Ubuntu 22.04，标签：web,prod）")
        );
        assert!(content.contains("## 最近 30 分钟指标序列（每 5 分钟一条）"));
        assert!(
            content.contains(&format!("{}  cpu=70%  mem=60%  disk=50%  load=0.42, 0.58, 0.71", short_time(Some("2026-07-29 10:00:00"))))
        );
        assert!(
            content.contains(&format!("{}  cpu=96%  mem=62%  disk=51%  load=0.42, 0.58, 0.71", short_time(Some("2026-07-29 10:05:00"))))
        );
        assert!(content.contains("4. 全程自动化处理，无人工参与"));
        assert!(content.contains("5. 5 分钟内给出结论"));
    }

    #[test]
    fn test_build_analysis_content_auto_handle() {
        let content = build_analysis_content(
            &alert_po("磁盘使用率 88% 超过阈值 85%"),
            Some(&server_po()),
            &[],
            true,
            DEFAULT_AUTO_FIX_SCOPE,
            LEVEL_HIGH,
        );
        assert!(content.contains("## 排查与处理要求"));
        assert!(content.contains("可执行修复性命令"));
        assert!(content.contains("自动修复仅限以下场景范围"));
        assert!(content.contains("磁盘空间不足：自动清理过期日志、临时文件、回收站或缓存目录，必要时对增长过快的日志执行 logrotate 强制轮转或压缩归档。"));
        assert!(content.contains("CPU/内存资源耗尽：自动杀掉消耗 CPU/内存最高的进程"));
        assert!(content.contains("证书即将过期：自动执行证书续期并重载依赖该证书的服务。"));
        assert!(content.contains("只能查询和操作本告警所属服务器（prod-web-01）"));
        // 缺省阈值 high：超过高（仅非常危险）直接拒绝
        assert!(content.contains("4. 风险等级超过高（high）的操作会被直接拒绝执行，此时请在结论中给出手动处理建议"));
        assert!(content.contains("5. 若执行了自动修复操作，修复完成后必须验证修复是否生效"));
        assert!(content.contains("③ 处理动作与结果（若有自动修复项，逐项说明验证方式与验证结果）"));
        assert!(content.contains("8. 10 分钟内给出结论"));
        assert!(!content.contains("只允许使用只读工具"));
    }

    #[test]
    fn test_build_analysis_content_reject_level_critical_allows_all() {
        // 阈值 critical = 不做限制：提示词不再声称非常危险会被拒绝
        let content = build_analysis_content(
            &alert_po("磁盘使用率 88% 超过阈值 85%"),
            Some(&server_po()),
            &[],
            true,
            DEFAULT_AUTO_FIX_SCOPE,
            LEVEL_CRITICAL,
        );
        assert!(content.contains(
            "4. 执行等级限制为非常危险（critical），即不做限制：所有等级（含非常危险）操作均可自动执行"
        ));
        assert!(!content.contains("会被直接拒绝执行"));
    }

    #[test]
    fn test_build_analysis_content_lost_same_as_normal() {
        // 失联告警与正常告警同路线：含指标序列段与常规排查要求，不再强制只读连通性推断
        let content = build_analysis_content(
            &alert_po("主机失联，健康检查连续失败 3 次"),
            Some(&server_po()),
            &[],
            false,
            DEFAULT_AUTO_FIX_SCOPE,
            LEVEL_HIGH,
        );
        assert!(content.contains("## 最近 30 分钟指标序列（每 5 分钟一条）"));
        assert!(content.contains("## 排查要求"));
        assert!(!content.contains("验证连通性（预期失败）"));

        // auto_handle=true 时失联告警同样注入自动修复范围提示词
        let content = build_analysis_content(
            &alert_po("主机失联，健康检查连续失败 3 次"),
            Some(&server_po()),
            &[],
            true,
            DEFAULT_AUTO_FIX_SCOPE,
            LEVEL_HIGH,
        );
        assert!(content.contains("## 排查与处理要求"));
        assert!(content.contains("自动修复仅限以下场景范围"));
    }

    #[test]
    fn test_build_analysis_content_no_metrics_and_no_server() {
        let content = build_analysis_content(
            &alert_po("磁盘使用率 88% 超过阈值 85%"),
            None,
            &[],
            false,
            DEFAULT_AUTO_FIX_SCOPE,
            LEVEL_HIGH,
        );
        assert!(content.contains("（近 30 分钟无采样数据）"));
        assert!(content.contains("- 主机：srv-1（服务器记录不存在）"));
    }

    fn event_po(seq: i64, payload: &str) -> EventRecordPo {
        EventRecordPo {
            id: uuid::Uuid::new_v4().to_string(),
            event_type: "TEXT".to_string(),
            agent_type: "main".to_string(),
            conversation_id: Some("conv-1".to_string()),
            agent_phase: None,
            visibility: None,
            payload: Some(payload.to_string()),
            sequence_no: seq,
            quest_id: Some("q1".to_string()),
            create_time: None,
        }
    }

    #[test]
    fn test_extract_last_assistant_text() {
        // create_time DESC（最新在前）：最后一条消息 m2 分两段，前面是旧消息 m1
        let events = vec![
            event_po(5, r#"{"type":"TEXT_MESSAGE_END","messageId":"m2"}"#),
            event_po(
                4,
                r#"{"type":"TEXT_MESSAGE_CONTENT","messageId":"m2","content":"建议重启服务"}"#,
            ),
            event_po(
                3,
                r#"{"type":"TEXT_MESSAGE_CONTENT","messageId":"m2","content":"原因：内存泄漏；"}"#,
            ),
            event_po(
                2,
                r#"{"type":"TEXT_MESSAGE_CONTENT","messageId":"m1","content":"旧消息"}"#,
            ),
            event_po(
                1,
                r#"{"type":"TEXT_MESSAGE_CONTENT","messageId":"m1","content":"更旧"}"#,
            ),
        ];
        assert_eq!(
            extract_last_assistant_text(&events).as_deref(),
            Some("原因：内存泄漏；建议重启服务")
        );
    }

    #[test]
    fn test_extract_last_assistant_text_skips_sub_agent() {
        let events = vec![
            event_po(
                3,
                r#"{"type":"TEXT_MESSAGE_CONTENT","messageId":"sub","content":"子智能体","subAgent":{"id":"s1"}}"#,
            ),
            event_po(
                2,
                r#"{"type":"TEXT_MESSAGE_CONTENT","messageId":"m1","content":"主智能体结论"}"#,
            ),
        ];
        assert_eq!(
            extract_last_assistant_text(&events).as_deref(),
            Some("主智能体结论")
        );
    }

    #[test]
    fn test_extract_last_assistant_text_empty() {
        assert_eq!(extract_last_assistant_text(&[]), None);
        let events = vec![event_po(1, r#"{"type":"RUN_STARTED"}"#)];
        assert_eq!(extract_last_assistant_text(&events), None);
    }

    // ─── 数据源告警排查（§5.3b）────────────────────────────────────

    fn datasource_po() -> OpsDatasourcePo {
        OpsDatasourcePo {
            id: "ds-1".to_string(),
            name: "prod-mysql-01".to_string(),
            db_type: "mysql".to_string(),
            host: "10.0.0.20".to_string(),
            port: 3306,
            database: "appdb".to_string(),
            username: "root".to_string(),
            auth_type: "password".to_string(),
            credential_encrypted: None,
            ssl_mode: "disabled".to_string(),
            driver_params: "{}".to_string(),
            tags: String::new(),
            location: String::new(),
            status: "warning".to_string(),
            last_connected_at: None,
            group_id: String::new(),
            create_time: None,
            update_time: None,
        }
    }

    fn db_alert_po(message: &str) -> OpsAlertPo {
        let mut alert = alert_po(message);
        alert.server_id = "ds-1".to_string();
        alert.entity_type = "datasource".to_string();
        alert
    }

    fn db_metric_po(time: &str) -> OpsDatasourceMetricPo {
        OpsDatasourceMetricPo {
            id: uuid::Uuid::new_v4().to_string(),
            datasource_id: "ds-1".to_string(),
            connected: 1,
            latency_ms: 12.0,
            active_conns: 80,
            max_conns: 100,
            conn_used_pct: 80.0,
            max_used_conns: 90,
            threads_running: 12,
            threads_connected: 80,
            threads_created: 0,
            sleep_conns: 68,
            aborted_conns: 0,
            long_running_queries: 0,
            long_running_txs: 0,
            qps: 120.5,
            qps_select: 100.0,
            qps_insert: 10.0,
            qps_update: 8.0,
            qps_delete: 2.0,
            qps_commit: 0.5,
            tps: 20.0,
            slow_queries: 3,
            slow_query_rate: 2.5,
            select_scan: 0,
            full_join_scan: 0,
            tmp_disk_tables: 0,
            sort_merge_passes: 0,
            row_lock_waits: 0,
            row_lock_wait_us: 0.0,
            table_lock_waits: 0,
            deadlocks: 0,
            blocking_sessions: 0,
            buffer_pool_hit_ratio: 99.0,
            buffer_pool_used_pct: 70.0,
            dirty_page_pct: 1.0,
            repl_io_running: -1,
            repl_sql_running: -1,
            repl_lag_sec: -1,
            relay_log_pending: 0,
            data_size_mb: 1024.0,
            index_size_mb: 256.0,
            data_free_mb: 10.0,
            log_size_mb: 512.0,
            connection_errors: 0,
            rollback_rate: 0.0,
            open_tables: 128,
            extra_json: None,
            create_time: Some(time.to_string()),
        }
    }

    #[test]
    fn test_extract_keyword_datasource() {
        assert_eq!(
            extract_keyword("数据源 prod-mysql-01：连接使用率 95.0% 超过阈值 90%"),
            "连接使用率"
        );
        assert_eq!(
            extract_keyword("数据源 prod-mysql-01：SQL 执行线程 30.0 个 超过阈值 20 个"),
            "SQL 执行线程"
        );
        assert_eq!(
            extract_keyword("数据源 prod-mysql-01：数据源失联，健康检查连续失败 3 次"),
            DB_LOST_KEYWORD
        );
        assert_eq!(
            extract_keyword("数据源 prod-mysql-01：窗口内死锁 2 次"),
            "死锁"
        );
    }

    #[test]
    fn test_build_db_group_title() {
        let single = vec![db_alert_po(
            "数据源 prod-mysql-01：连接使用率 95.0% 超过阈值 90%",
        )];
        assert_eq!(
            build_db_group_title(&datasource_po(), &single),
            "[自动排查] 数据源 prod-mysql-01 连接使用率"
        );
        let lost = vec![db_alert_po(
            "数据源 prod-mysql-01：数据源失联，健康检查连续失败 3 次",
        )];
        assert_eq!(
            build_db_group_title(&datasource_po(), &lost),
            "[自动排查] prod-mysql-01 数据源失联"
        );
        let multi = vec![
            db_alert_po("数据源 prod-mysql-01：连接使用率 95.0% 超过阈值 90%"),
            db_alert_po("数据源 prod-mysql-01：窗口内死锁 2 次"),
        ];
        assert_eq!(
            build_db_group_title(&datasource_po(), &multi),
            "[自动排查] 数据源 prod-mysql-01 2 条告警待处理"
        );
    }

    #[test]
    fn test_build_db_group_analysis_content_single() {
        let group = vec![db_alert_po(
            "数据源 prod-mysql-01：连接使用率 95.0% 超过阈值 90%",
        )];
        let metrics = vec![db_metric_po("2026-07-29 10:00:00")];
        let content = build_db_group_analysis_content(
            &group,
            &datasource_po(),
            &metrics,
            false,
            DEFAULT_DB_AUTO_FIX_SCOPE,
            LEVEL_HIGH,
        );
        assert!(content.starts_with("[自动排查] 数据源 prod-mysql-01(ds-1) 触发告警"));
        assert!(!content.contains("## 告警列表"));
        assert!(content.contains("- 数据源：prod-mysql-01（mysql，10.0.0.20:3306/appdb）"));
        assert!(content.contains("## 最近 30 分钟指标序列"));
        assert!(content.contains(&format!("{}  conn=80/100 (80%)  threads_running=12  qps=120.5  slow=3  deadlocks=0  latency=12ms", short_time(Some("2026-07-29 10:00:00")))));
        assert!(content.contains("execSql 仅 SELECT"));
        assert!(content.contains("killSession / setMaxConnections 等）一律不执行"));
        assert!(content.contains("5. 5 分钟内给出结论"));
    }

    #[test]
    fn test_build_db_group_analysis_content_multi_auto_handle() {
        let group = vec![
            db_alert_po("数据源 prod-mysql-01：连接使用率 95.0% 超过阈值 90%"),
            db_alert_po("数据源 prod-mysql-01：窗口内死锁 2 次"),
        ];
        let content = build_db_group_analysis_content(
            &group,
            &datasource_po(),
            &[],
            true,
            DEFAULT_DB_AUTO_FIX_SCOPE,
            LEVEL_HIGH,
        );
        assert!(content.starts_with("[自动排查] 数据源 prod-mysql-01(ds-1) 触发 2 条告警"));
        assert!(content.contains("## 告警列表"));
        assert!(content.contains("## 排查与处理要求"));
        assert!(content.contains("自动修复仅限以下场景范围"));
        assert!(content.contains("连接数耗尽：自动终止（killSession）"));
        assert!(content.contains("只能查询和操作本告警所属数据源（prod-mysql-01）"));
        assert!(content.contains("4. 风险等级超过高（high）的操作会被直接拒绝执行，此时请在结论中给出手动处理建议"));
        assert!(content.contains("5. 若执行了自动修复操作，修复完成后必须验证修复是否生效"));
        assert!(content.contains("7. 输出一份完整结论，须覆盖上面每一条告警（原因分析 / 关键证据 / 处理动作与结果 / 修复验证方式与结果）"));
        assert!(content.contains("8. 10 分钟内给出结论"));
        assert!(!content.contains("只允许使用只读工具"));
    }

    #[test]
    fn test_build_db_group_analysis_content_lost_same_as_normal() {
        // 「数据源失联」告警与正常告警同路线：含指标序列段与常规排查要求，不再强制只读
        let group = vec![db_alert_po(
            "数据源 prod-mysql-01：数据源失联，健康检查连续失败 3 次",
        )];
        let content = build_db_group_analysis_content(
            &group,
            &datasource_po(),
            &[],
            false,
            DEFAULT_DB_AUTO_FIX_SCOPE,
            LEVEL_HIGH,
        );
        assert!(content.contains("## 最近 30 分钟指标序列"));
        assert!(content.contains("## 排查要求"));
        assert!(!content.contains("验证连通性（预期失败）"));

        // 多条合并且含失联 → 同样走正常模板（告警列表 + 指标序列 + 排查要求）
        let multi = vec![
            db_alert_po("数据源 prod-mysql-01：数据源失联，健康检查连续失败 3 次"),
            db_alert_po("数据源 prod-mysql-01：连接使用率 95.0% 超过阈值 90%"),
        ];
        let content = build_db_group_analysis_content(
            &multi,
            &datasource_po(),
            &[],
            false,
            DEFAULT_DB_AUTO_FIX_SCOPE,
            LEVEL_HIGH,
        );
        assert!(content.contains("## 告警列表"));
        assert!(content.contains("## 最近 30 分钟指标序列"));
        assert!(content.contains("2. 输出一份完整结论，须覆盖上面每一条告警"));
        assert!(!content.contains("验证连通性（预期失败）"));

        // auto_handle=true 时失联告警同样注入自动修复范围提示词
        let content = build_db_group_analysis_content(
            &group,
            &datasource_po(),
            &[],
            true,
            DEFAULT_DB_AUTO_FIX_SCOPE,
            LEVEL_HIGH,
        );
        assert!(content.contains("## 排查与处理要求"));
        assert!(content.contains("自动修复仅限以下场景范围"));
    }
}

