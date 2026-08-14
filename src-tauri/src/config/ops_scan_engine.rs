//! 自动扫描引擎（§3.2）
//!
//! 周期调度（`system_config` 的 `opsScanEnabled` 全局开关、`opsScanIntervalSec` 调度周期，
//! 默认 300s，钳制 60~86400）驱动 `ops_scan_task` 中 enabled 且到期（距 last_run_at ≥
//! 任务自身 interval_secs）的任务：
//! 生效规则 = 任务 rule_ids ∩ 有效启用规则（`opsScanRuleStates` 用户覆盖，无覆盖默认 `!heavy`）；
//! 解析目标服务器（`server_scope` = "all" 或逗号分隔 server_id 列表）→ `Semaphore::new(8)`
//! 并发逐台 → 把任务启用规则的只读命令用 `echo '@@RULE_<id>@@'` 分段拼成一次 SSH exec →
//! 按分段解析输出：输出非空且非 "0" 即命中，upsert `ops_finding`（同 server+rule 指纹
//! open/ignored 记录只 touch last_seen 去重）；规则不再命中且记录仍 open → 自动置 resolved
//!（复扫验证语义，为后续修复闭环服务）。
//!
//! 单台失败只记 warn 不影响其他服务器与调度循环；任务结束回写 last_run_at / last_status
//!（ok / partial）。`run_task_now` 供命令层手动触发（不要求任务 enabled）。
//!
//! 单台扫描结束后把本轮全部命中聚合为**一条** `ops_alert` 告警（message 以 `[自动扫描]`
//! 前缀与阈值告警区分，只 touch / resolve 自己产生的告警）：有命中 → 已有未恢复扫描告警
//! 只刷新等级与内容，否则新插（analyze_status=pending）并触发通知与 AI 排查联动；
//! 零命中 → 自动 resolve 未恢复的扫描告警。等级取命中项最高级（critical > warning > info）。

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use crab_storage::{
    OpsAlertMapper, OpsAlertPo, OpsFindingMapper, OpsFindingPo, OpsScanTaskMapper, OpsScanTaskPo,
    OpsServerMapper, SystemConfigMapper,
};
use tokio::sync::Semaphore;

use super::notify::NotifyDispatcher;
use super::ops_alert_analyzer::OpsAlertAnalyzer;
use super::ops_scan_rules::{
    builtin_rules, parse_rule_states, rule_enabled, ScanRule, RULE_STATES_KEY,
};
use super::ssh_connection_pool::SshConnectionPool;

/// 默认调度周期（秒）
const DEFAULT_INTERVAL_SECS: u64 = 300;
/// 并发扫描上限
const MAX_CONCURRENT: usize = 8;
/// 隐患证据截断长度
const MAX_EVIDENCE_LEN: usize = 2000;
/// 扫描聚合告警的去抖关键字（message 前缀，与阈值告警隔离）
const SCAN_ALERT_KEYWORD: &str = "[自动扫描]";
/// 聚合告警标题列表最多列出的条数
const MAX_ALERT_TITLES: usize = 8;
/// 聚合告警 message 长度上限（ops_alert.message 为 VARCHAR(1000)，留余量）
const MAX_ALERT_MESSAGE_LEN: usize = 950;

/// 自动扫描引擎
pub struct OpsScanEngine {
    ssh_connection_pool: Arc<SshConnectionPool>,
    ops_scan_task_mapper: Arc<dyn OpsScanTaskMapper>,
    ops_finding_mapper: Arc<dyn OpsFindingMapper>,
    ops_server_mapper: Arc<dyn OpsServerMapper>,
    system_config_mapper: Arc<dyn SystemConfigMapper>,
    ops_alert_mapper: Arc<dyn OpsAlertMapper>,
    ops_alert_analyzer: Arc<OpsAlertAnalyzer>,
    notify_dispatcher: Arc<NotifyDispatcher>,
}

impl OpsScanEngine {
    pub fn new(
        ssh_connection_pool: Arc<SshConnectionPool>,
        ops_scan_task_mapper: Arc<dyn OpsScanTaskMapper>,
        ops_finding_mapper: Arc<dyn OpsFindingMapper>,
        ops_server_mapper: Arc<dyn OpsServerMapper>,
        system_config_mapper: Arc<dyn SystemConfigMapper>,
        ops_alert_mapper: Arc<dyn OpsAlertMapper>,
        ops_alert_analyzer: Arc<OpsAlertAnalyzer>,
        notify_dispatcher: Arc<NotifyDispatcher>,
    ) -> Self {
        Self {
            ssh_connection_pool,
            ops_scan_task_mapper,
            ops_finding_mapper,
            ops_server_mapper,
            system_config_mapper,
            ops_alert_mapper,
            ops_alert_analyzer,
            notify_dispatcher,
        }
    }

    /// 后台运行：每轮先读调度周期 sleep，再按全局开关与任务到期情况执行
    pub async fn run(self: &Arc<Self>) {
        tracing::info!("[ops] 自动扫描引擎已启动");
        loop {
            let interval_secs = self
                .read_u64_config("opsScanIntervalSec", 60, 86400, DEFAULT_INTERVAL_SECS)
                .await;
            tokio::time::sleep(Duration::from_secs(interval_secs)).await;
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
        let tasks = self
            .ops_scan_task_mapper
            .select_enabled()
            .await
            .map_err(|e| format!("查询扫描任务失败: {e}"))?;
        let now = chrono::Utc::now().naive_utc();
        for task in tasks {
            if !is_due(&task, now) {
                continue;
            }
            if let Err(e) = self.run_task(&task).await {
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

    /// 执行单个任务：解析规则与目标服务器，并发逐台扫描，回写 last_run
    pub async fn run_task(self: &Arc<Self>, task: &OpsScanTaskPo) -> Result<(), String> {
        let rule_states = self.read_rule_states().await;
        let rules = select_rules(&task.rule_ids, &rule_states);
        let targets = self.resolve_targets(&task.server_scope).await?;
        if rules.is_empty() || targets.is_empty() {
            tracing::info!(
                task_id = %task.id,
                rules = rules.len(),
                targets = targets.len(),
                "[ops] 扫描任务无规则或无目标，跳过"
            );
            let _ = self.ops_scan_task_mapper.update_last_run(&task.id, "ok").await;
            return Ok(());
        }

        let semaphore = Arc::new(Semaphore::new(MAX_CONCURRENT));
        let mut handles = Vec::with_capacity(targets.len());
        for server_id in targets {
            let engine = self.clone();
            let task_id = task.id.clone();
            let rules = rules.clone();
            let permit = semaphore.clone().acquire_owned().await.unwrap();
            handles.push(tokio::spawn(async move {
                let _permit = permit;
                if let Err(e) = engine.scan_server(&server_id, &task_id, &rules).await {
                    tracing::warn!(server_id = %server_id, error = %e, "[ops] 扫描服务器失败");
                    return false;
                }
                true
            }));
        }
        let mut all_ok = true;
        for handle in handles {
            if !handle.await.unwrap_or(false) {
                all_ok = false;
            }
        }

        let status = if all_ok { "ok" } else { "partial" };
        if let Err(e) = self.ops_scan_task_mapper.update_last_run(&task.id, status).await {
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
        for id in server_scope.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            match self.ops_server_mapper.get_by_id(id).await {
                Ok(Some(server)) if server.status != "offline" => targets.push(server.id),
                Ok(Some(_)) => tracing::info!(server_id = id, "[ops] 目标服务器离线，跳过扫描"),
                Ok(None) => tracing::warn!(server_id = id, "[ops] 目标服务器不存在，跳过"),
                Err(e) => tracing::warn!(server_id = id, error = %e, "[ops] 查询目标服务器失败"),
            }
        }
        Ok(targets)
    }

    /// 扫描单台服务器：一次 SSH exec 执行全部规则命令，分段解析后 upsert / 自动恢复隐患；
    /// 结束后把本轮全部命中（含 touch 的老项）聚合为一条 ops_alert 告警
    async fn scan_server(
        &self,
        server_id: &str,
        task_id: &str,
        rules: &[ScanRule],
    ) -> Result<(), String> {
        let mut command = String::new();
        for rule in rules {
            command.push_str(&format!("echo '@@RULE_{}@@'; {}; ", rule.id, rule.command));
        }
        // 不校验 exit_code：grep 无匹配等只读探测非零退出属正常
        let result = self.ssh_connection_pool.exec(server_id, &command, None).await?;
        let sections = split_sections(&result.stdout);

        let mut hits: Vec<(&str, &str)> = Vec::new();
        for rule in rules {
            let key = format!("RULE_{}", rule.id);
            let output = sections.get(&key).map(|s| s.trim()).unwrap_or("");
            let hit = !output.is_empty() && output != "0";
            if hit {
                hits.push((rule.level, rule.title));
                self.record_hit(server_id, task_id, rule, output).await;
            } else {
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
        self.upsert_scan_alert(server_id, &hits).await;
        Ok(())
    }

    /// 聚合告警：本轮有命中 → 已有未恢复扫描告警只刷新等级/内容，否则新插并触发通知与 AI 排查；
    /// 零命中 → 自动 resolve。按 `[自动扫描]` 前缀匹配，绝不动阈值告警
    async fn upsert_scan_alert(&self, server_id: &str, hits: &[(&str, &str)]) {
        let Some((level, message)) = build_scan_alert(hits) else {
            if let Err(e) = self
                .ops_alert_mapper
                .resolve_by_server_message(server_id, SCAN_ALERT_KEYWORD)
                .await
            {
                tracing::warn!(server_id, error = %e, "[ops] 恢复扫描聚合告警失败");
            }
            return;
        };
        let refreshed = self
            .ops_alert_mapper
            .refresh_unresolved(server_id, SCAN_ALERT_KEYWORD, &level, &message)
            .await
            .unwrap_or(0);
        if refreshed > 0 {
            return;
        }
        let alert = OpsAlertPo {
            id: uuid::Uuid::new_v4().to_string(),
            server_id: server_id.to_string(),
            level: level.clone(),
            message,
            resolved: 0,
            analyze_status: "pending".to_string(),
            handle_status: "pending".to_string(),
            analysis: None,
            create_time: None,
            update_time: None,
            resolved_at: None,
        };
        if let Err(e) = self.ops_alert_mapper.insert(&alert).await {
            tracing::warn!(server_id, error = %e, "[ops] 插入扫描聚合告警失败");
            return;
        }
        self.try_dispatch_alert(&alert.id, server_id, &level, "自动扫描隐患", &alert.message);
        let analyzer = self.ops_alert_analyzer.clone();
        let alert_id = alert.id.clone();
        tokio::spawn(async move {
            analyzer.on_alert_created(alert_id).await;
        });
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
        let triggered_at = chrono::Utc::now()
            .format("%Y-%m-%d %H:%M:%S")
            .to_string();
        tokio::spawn(async move {
            dispatcher
                .dispatch_alert(&alert_id, &server_id, &level, &title, &message, &triggered_at)
                .await;
        });
    }

    /// 命中规则：同 server+rule 指纹已有 open/ignored 记录只 touch last_seen，否则新增隐患
    async fn record_hit(&self, server_id: &str, task_id: &str, rule: &ScanRule, output: &str) {
        let touched = self
            .ops_finding_mapper
            .touch_open_by_fingerprint(server_id, rule.id)
            .await
            .unwrap_or(0);
        if touched > 0 {
            return;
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

/// 把本轮命中项（(level, title) 列表）聚合为 (最高等级, 告警 message)；无命中返回 None。
/// 形如 "[自动扫描] 发现 N 项隐患[critical×a warning×b]：标题1；标题2；…"，
/// 标题最多列 MAX_ALERT_TITLES 条，超出补 "…等 N 项"；总长截断到 MAX_ALERT_MESSAGE_LEN
fn build_scan_alert(hits: &[(&str, &str)]) -> Option<(String, String)> {
    if hits.is_empty() {
        return None;
    }
    let mut counts = [0usize; 3]; // [info, warning, critical]
    let mut max_rank = 0u8;
    for (level, _) in hits {
        let rank = level_rank(level);
        counts[rank as usize] += 1;
        max_rank = max_rank.max(rank);
    }
    let level = ["info", "warning", "critical"][max_rank as usize].to_string();
    let mut summary = String::new();
    for (name, count) in [("critical", counts[2]), ("warning", counts[1]), ("info", counts[0])] {
        if count > 0 {
            summary.push_str(&format!(" {name}×{count}"));
        }
    }
    let titles: Vec<&str> = hits.iter().take(MAX_ALERT_TITLES).map(|(_, t)| *t).collect();
    let mut message = format!(
        "{SCAN_ALERT_KEYWORD} 发现 {} 项隐患[{}]：{}",
        hits.len(),
        summary.trim(),
        titles.join("；")
    );
    if hits.len() > MAX_ALERT_TITLES {
        message.push_str(&format!("；…等 {} 项", hits.len()));
    }
    if message.chars().count() > MAX_ALERT_MESSAGE_LEN {
        message = message.chars().take(MAX_ALERT_MESSAGE_LEN).collect::<String>();
        message.push('…');
    }
    Some((level, message))
}

/// 任务是否到期：从未执行，或距 last_run_at ≥ 任务自身 interval_secs
fn is_due(task: &OpsScanTaskPo, now: chrono::NaiveDateTime) -> bool {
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
    let enabled_rules = builtin_rules()
        .iter()
        .filter(|r| rule_enabled(r, states));
    let ids: Vec<&str> = rule_ids.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
    if ids.is_empty() {
        return enabled_rules.cloned().collect();
    }
    enabled_rules
        .filter(|r| ids.contains(&r.id))
        .cloned()
        .collect()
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
    fn test_select_rules() {
        let empty_states = HashMap::new();
        // 空串 = 全部有效启用规则（无覆盖时重规则默认禁用，排除在外）
        let all = select_rules("", &empty_states);
        assert_eq!(all.len(), builtin_rules().iter().filter(|r| !r.heavy).count());
        assert!(all.iter().all(|r| !r.heavy));
        assert_eq!(select_rules("  ", &empty_states).len(), all.len());
        // 指定 id，未知 id 忽略
        let rules = select_rules("sec_empty_password, not_exist , fault_oom_killer", &empty_states);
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
        assert!(!rules.iter().any(|r| r.id == "heavy_pkg_integrity"));
        // 显式指定被禁用的重规则也不生效
        let mut states = HashMap::new();
        states.insert("heavy_large_files".to_string(), false);
        assert!(select_rules("heavy_large_files", &states).is_empty());
    }

    #[test]
    fn test_split_sections() {
        let output = "@@RULE_a@@\nhit line 1\nhit line 2\n@@RULE_b@@\n0\n@@RULE_c@@\n";
        let sections = split_sections(output);
        assert_eq!(sections.get("RULE_a").map(|s| s.as_str()), Some("hit line 1\nhit line 2"));
        assert_eq!(sections.get("RULE_b").map(|s| s.as_str()), Some("0"));
        assert_eq!(sections.get("RULE_c").map(|s| s.as_str()), Some(""));
    }

    #[test]
    fn test_build_scan_alert() {
        // 无命中 → None（调用方据此走自动恢复）
        assert!(build_scan_alert(&[]).is_none());

        // 等级取最高级；各级计数只列非零项；标题按序拼接
        let hits = [
            ("warning", "存在空密码账户"),
            ("critical", "检测到 OOM Killer 记录"),
            ("info", "时区非东八区"),
        ];
        let (level, message) = build_scan_alert(&hits).unwrap();
        assert_eq!(level, "critical");
        assert_eq!(
            message,
            "[自动扫描] 发现 3 项隐患[critical×1 warning×1 info×1]：存在空密码账户；检测到 OOM Killer 记录；时区非东八区"
        );

        // 单一等级只列该等级计数
        let (level, message) = build_scan_alert(&[("warning", "a"), ("warning", "b")]).unwrap();
        assert_eq!(level, "warning");
        assert_eq!(message, "[自动扫描] 发现 2 项隐患[warning×2]：a；b");
    }

    #[test]
    fn test_build_scan_alert_truncation() {
        // 标题最多列 8 条，超出补 "…等 N 项"
        let hits: Vec<(&str, &str)> =
            (0..10).map(|i| ("info", if i % 2 == 0 { "甲" } else { "乙" })).collect();
        let (_, message) = build_scan_alert(&hits).unwrap();
        assert!(message.contains("info×10"));
        assert!(message.ends_with("；…等 10 项"));
        assert_eq!(message.matches('；').count(), 8);

        // 超长标题列表整体截断到上限以内
        let long_title: String = "长".repeat(200);
        let long: Vec<(&str, &str)> = (0..8).map(|_| ("critical", long_title.as_str())).collect();
        let (level, message) = build_scan_alert(&long).unwrap();
        assert_eq!(level, "critical");
        assert!(message.chars().count() <= MAX_ALERT_MESSAGE_LEN + 1);
        assert!(message.ends_with('…'));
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
            rule_ids: String::new(),
            interval_secs: 300,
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
}
