//! 运维指标采集定时任务（服务器运维模式 §4.2）
//!
//! tokio interval 周期采集（默认 60s，`system_config` 的 `opsCollectIntervalSec` 可配），
//! 对 `status != 'offline'` 的服务器并发采样（信号量上限 8），一次 SSH exec 顺序执行
//! 全部只读采样命令（`@@XXX@@` 标记分段），解析文本后写入 `ops_server_metric`。
//!
//! 阈值告警（§4.2 表）：CPU ≥90 critical、内存 ≥85 critical、磁盘 ≥85 warning；
//! 同服务器同指标已有未恢复告警时只 touch 刷 `update_time`，指标回落自动 resolve。
//! 连续 3 次采样失败 → `status = 'offline'` + critical「主机失联」告警；恢复连通自动恢复。
//! 「新插入」告警触发 OpsAlertAnalyzer 自动排查（§4.3，touch 刷新旧告警不触发）。
//!
//! TODO(阶段 4)：采集脚本执行前需过 OpsCommandRiskJudge 风险判定（§4.2 末尾），
//! 待阶段 4 风险判定器就绪后接入，预期评级为「无风险」。

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crab_storage::{
    OpsAlertMapper, OpsAlertPo, OpsServerMapper, OpsServerMetricMapper, OpsServerMetricPo,
    OpsServerPo, SystemConfigMapper,
};
use tokio::sync::{Mutex, Semaphore};

use super::notify::NotifyDispatcher;
use super::ops_alert_analyzer::OpsAlertAnalyzer;
use super::ssh_connection_pool::SshConnectionPool;

/// 默认采集间隔（秒）
const DEFAULT_INTERVAL_SECS: u64 = 60;
/// 并发采样上限
const MAX_CONCURRENT: usize = 8;
/// 连续失败多少次置离线
const MAX_FAIL_COUNT: u32 = 3;

/// CPU 告警阈值 %
const CPU_THRESHOLD: f64 = 90.0;
/// 内存告警阈值 %
const MEMORY_THRESHOLD: f64 = 85.0;
/// 磁盘告警阈值 %
const DISK_THRESHOLD: f64 = 85.0;

/// 采样命令：一次 exec 顺序执行，@@标记@@ 分段
const COLLECT_COMMAND: &str = concat!(
    "echo '@@CPU@@'; top -bn1 | grep 'Cpu(s)'; ",
    "echo '@@MEM@@'; free -m; ",
    "echo '@@DISK@@'; df -h /; ",
    "echo '@@NET@@'; cat /proc/net/dev; ",
    "echo '@@LOAD@@'; cat /proc/loadavg",
);

/// 一次采样的解析结果
#[derive(Debug, Clone, PartialEq)]
pub struct MetricSample {
    pub cpu: f64,
    pub memory: f64,
    pub disk: f64,
    pub net_in: f64,
    pub net_out: f64,
    pub load_avg: String,
}

/// 手动刷新单台/全部的结果
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsRefreshResult {
    pub server_id: String,
    pub ok: bool,
    pub error: Option<String>,
}

/// 运维指标采集器
pub struct OpsMetricCollector {
    ssh_connection_pool: Arc<SshConnectionPool>,
    ops_server_mapper: Arc<dyn OpsServerMapper>,
    ops_server_metric_mapper: Arc<dyn OpsServerMetricMapper>,
    ops_alert_mapper: Arc<dyn OpsAlertMapper>,
    system_config_mapper: Arc<dyn SystemConfigMapper>,
    /// 告警联动排查器（§4.3）：新插入告警时 tokio::spawn 触发，不阻塞采集循环
    ops_alert_analyzer: Arc<OpsAlertAnalyzer>,
    /// 单台连续采样失败计数
    fail_counts: Mutex<HashMap<String, u32>>,
    /// 上次网络计数（server_id -> (rx_bytes, tx_bytes, 采样时刻)），用于差值算速率
    prev_net: Mutex<HashMap<String, (u64, u64, Instant)>>,
    /// 通知调度器（延迟注入：app_state 构造 notify_dispatcher 后回填）
    notify_dispatcher: std::sync::Mutex<Option<Arc<NotifyDispatcher>>>,
}

impl OpsMetricCollector {
    pub fn new(
        ssh_connection_pool: Arc<SshConnectionPool>,
        ops_server_mapper: Arc<dyn OpsServerMapper>,
        ops_server_metric_mapper: Arc<dyn OpsServerMetricMapper>,
        ops_alert_mapper: Arc<dyn OpsAlertMapper>,
        system_config_mapper: Arc<dyn SystemConfigMapper>,
        ops_alert_analyzer: Arc<OpsAlertAnalyzer>,
    ) -> Self {
        Self {
            ssh_connection_pool,
            ops_server_mapper,
            ops_server_metric_mapper,
            ops_alert_mapper,
            system_config_mapper,
            ops_alert_analyzer,
            fail_counts: Mutex::new(HashMap::new()),
            prev_net: Mutex::new(HashMap::new()),
            notify_dispatcher: std::sync::Mutex::new(None),
        }
    }

    /// 注入通知调度器（app_state 构造 notify_dispatcher 后回填）
    pub fn set_notify_dispatcher(&self, dispatcher: Arc<NotifyDispatcher>) {
        let mut guard = self.notify_dispatcher.lock().unwrap();
        *guard = Some(dispatcher);
    }

    /// 尝试分发告警通知（如果已注入调度器）
    fn try_dispatch_alert(
        &self,
        alert_id: &str,
        server_id: &str,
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
            let server_id = server_id.to_string();
            let level = level.to_string();
            let title = title.to_string();
            let message = message.to_string();
            let triggered_at = chrono::Local::now()
                .format("%Y-%m-%d %H:%M:%S")
                .to_string();
            tokio::spawn(async move {
                dispatcher
                    .dispatch_alert(&alert_id, &server_id, &level, &title, &message, &triggered_at)
                    .await;
            });
        }
    }

    /// 后台运行：周期采集全部非离线服务器
    pub async fn run(self: &Arc<Self>) {
        let interval_secs = self.read_interval_secs().await;
        tracing::info!(interval_secs, "[ops] 指标采集器已启动");
        let mut interval = tokio::time::interval(Duration::from_secs(interval_secs));
        loop {
            interval.tick().await;
            match self.collect_all().await {
                Ok(()) => tracing::info!("[ops] 周期采集完成"),
                Err(e) => tracing::warn!(error = %e, "[ops] 周期采集失败"),
            }
        }
    }

    async fn read_interval_secs(&self) -> u64 {
        self.read_u64_config("opsCollectIntervalSec", 10, 3600, DEFAULT_INTERVAL_SECS)
            .await
    }

    async fn read_thresholds(&self) -> (f64, f64, f64, u32, i64) {
        let cpu = self.read_f64_config("opsAlertCpuThreshold", 0.0, 100.0, CPU_THRESHOLD).await;
        let memory = self.read_f64_config("opsAlertMemoryThreshold", 0.0, 100.0, MEMORY_THRESHOLD).await;
        let disk = self.read_f64_config("opsAlertDiskThreshold", 0.0, 100.0, DISK_THRESHOLD).await;
        let fail_count = self.read_u32_config("opsAlertOfflineFailCount", 1, 100, MAX_FAIL_COUNT).await;
        let retention_hours = self.read_i64_config("opsMetricRetentionHours", 1, 8760, 24).await;
        (cpu, memory, disk, fail_count, retention_hours)
    }

    async fn read_auto_analyze_enabled(&self) -> bool {
        self.system_config_mapper
            .select_by_key("opsInspectionAutoAlert")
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

    /// 采集全部非离线服务器（信号量限流 8 并发）；
    /// 有未恢复「主机失联」告警的离线服务器也一并探测，恢复连通即可自动转 online
    pub async fn collect_all(self: &Arc<Self>) -> Result<(), String> {
        let servers = self
            .ops_server_mapper
            .select_all()
            .await
            .map_err(|e| format!("查询服务器列表失败: {e}"))?;
        let lost_server_ids: Vec<String> = self
            .ops_alert_mapper
            .select_unresolved(None)
            .await
            .unwrap_or_default()
            .into_iter()
            .filter(|a| a.message.contains("主机失联"))
            .map(|a| a.server_id)
            .collect();
        let targets: Vec<OpsServerPo> = servers
            .into_iter()
            .filter(|s| s.status != "offline" || lost_server_ids.contains(&s.id))
            .collect();
        self.collect_targets(targets).await;
        Ok(())
    }

    /// 手动刷新：指定服务器或全部（含 offline，用于人工触发重连）
    pub async fn refresh(self: &Arc<Self>, id: Option<String>) -> Result<Vec<OpsRefreshResult>, String> {
        let targets = match id {
            Some(sid) => vec![self
                .ops_server_mapper
                .get_by_id(&sid)
                .await
                .map_err(|e| format!("查询服务器失败: {e}"))?
                .ok_or_else(|| "服务器不存在".to_string())?],
            None => self
                .ops_server_mapper
                .select_all()
                .await
                .map_err(|e| format!("查询服务器列表失败: {e}"))?,
        };
        let ids: Vec<String> = targets.iter().map(|s| s.id.clone()).collect();
        self.collect_targets(targets).await;

        let fail_counts = self.fail_counts.lock().await;
        let results = ids
            .into_iter()
            .map(|sid| {
                let fails = fail_counts.get(&sid).copied().unwrap_or(0);
                OpsRefreshResult {
                    ok: fails == 0,
                    server_id: sid,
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

    async fn collect_targets(self: &Arc<Self>, targets: Vec<OpsServerPo>) {
        let (cpu_threshold, memory_threshold, disk_threshold, max_fail_count, retention_hours) =
            self.read_thresholds().await;
        let auto_analyze = self.read_auto_analyze_enabled().await;
        let semaphore = Arc::new(Semaphore::new(MAX_CONCURRENT));
        let mut handles = Vec::with_capacity(targets.len());
        for server in targets {
            let collector = self.clone();
            let permit = semaphore.clone().acquire_owned().await.unwrap();
            handles.push(tokio::spawn(async move {
                let _permit = permit;
                if let Err(e) = collector
                    .collect_server(
                        &server,
                        cpu_threshold,
                        memory_threshold,
                        disk_threshold,
                        retention_hours,
                        auto_analyze,
                    )
                    .await
                {
                    tracing::warn!(server_id = %server.id, error = %e, "[ops] 采样失败");
                    collector
                        .on_collect_failure(&server.id, max_fail_count, auto_analyze)
                        .await;
                }
            }));
        }
        for handle in handles {
            let _ = handle.await;
        }
    }

    /// 采集单台服务器：SSH exec → 解析 → 落库 → 阈值告警 → 状态流转
    async fn collect_server(
        self: &Arc<Self>,
        server: &OpsServerPo,
        cpu_threshold: f64,
        memory_threshold: f64,
        disk_threshold: f64,
        retention_hours: i64,
        auto_analyze: bool,
    ) -> Result<(), String> {
        let result = self
            .ssh_connection_pool
            .exec(&server.id, COLLECT_COMMAND, None)
            .await?;
        if result.exit_code != 0 {
            return Err(format!("采样命令执行失败 (exit={}): {}", result.exit_code, result.stderr));
        }
        let mut sample = parse_collect_output(&result.stdout)
            .ok_or_else(|| "采样输出解析失败".to_string())?;

        // 网络速率：与上次计数差值 / 距上次采样的实际秒数（首次采样记 0）
        let (rx_bytes, tx_bytes) = sum_net_dev(&result.stdout);
        {
            let mut prev = self.prev_net.lock().await;
            let now = Instant::now();
            if let Some((prev_rx, prev_tx, prev_at)) =
                prev.insert(server.id.clone(), (rx_bytes, tx_bytes, now))
            {
                let elapsed = prev_at.elapsed().as_secs_f64().max(1.0);
                sample.net_in = rx_bytes.saturating_sub(prev_rx) as f64 / 1024.0 / elapsed;
                sample.net_out = tx_bytes.saturating_sub(prev_tx) as f64 / 1024.0 / elapsed;
            }
        }

        // 落库 + 过期清理
        let po = OpsServerMetricPo {
            id: uuid::Uuid::new_v4().to_string(),
            server_id: server.id.clone(),
            cpu: sample.cpu,
            memory: sample.memory,
            disk: sample.disk,
            net_in: sample.net_in,
            net_out: sample.net_out,
            load_avg: sample.load_avg,
            create_time: None,
        };
        self.ops_server_metric_mapper
            .insert(&po)
            .await
            .map_err(|e| format!("写入指标失败: {e}"))?;
        let _ = self
            .ops_server_metric_mapper
            .delete_expired(retention_hours)
            .await;

        // 连通恢复：清失败计数 + 恢复失联告警
        {
            let mut fail_counts = self.fail_counts.lock().await;
            fail_counts.remove(&server.id);
        }
        let _ = self
            .ops_alert_mapper
            .resolve_by_server_message(&server.id, "主机失联")
            .await;

        // 阈值告警
        self.check_threshold(
            &server.id,
            "CPU 使用率",
            sample.cpu,
            cpu_threshold,
            "critical",
            auto_analyze,
        )
        .await;
        self.check_threshold(
            &server.id,
            "内存使用率",
            sample.memory,
            memory_threshold,
            "critical",
            auto_analyze,
        )
        .await;
        self.check_threshold(
            &server.id,
            "磁盘使用率",
            sample.disk,
            disk_threshold,
            "warning",
            auto_analyze,
        )
        .await;

        // 状态流转：有未恢复告警 → warning，无 → online
        let has_unresolved = self
            .ops_alert_mapper
            .select_unresolved(Some(&server.id))
            .await
            .map(|alerts| !alerts.is_empty())
            .unwrap_or(false);
        let status = if has_unresolved { "warning" } else { "online" };
        if server.status != status {
            let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
            if let Err(e) = self
                .ops_server_mapper
                .update_status(&server.id, status, Some(now))
                .await
            {
                tracing::warn!(server_id = %server.id, error = %e, "[ops] 更新服务器状态失败");
            }
        }
        Ok(())
    }

    /// 阈值检查：超阈值 → 未恢复告警已存在只 touch，否则插入（analyze_status=pending）；
    /// 回落至阈值以下 → 自动恢复
    async fn check_threshold(
        &self,
        server_id: &str,
        keyword: &str,
        value: f64,
        threshold: f64,
        level: &str,
        auto_analyze: bool,
    ) {
        if value >= threshold {
            let touched = self
                .ops_alert_mapper
                .touch_unresolved(server_id, keyword)
                .await
                .unwrap_or(0);
            if touched == 0 {
                let alert = OpsAlertPo {
                    id: uuid::Uuid::new_v4().to_string(),
                    server_id: server_id.to_string(),
                    level: level.to_string(),
                    message: format!("{keyword} {}% 超过阈值 {}%", value.round() as i64, threshold as i64),
                    resolved: 0,
                    analyze_status: "pending".to_string(),
                    analysis: None,
                    create_time: None,
                    update_time: None,
                    resolved_at: None,
                };
                if let Err(e) = self.ops_alert_mapper.insert(&alert).await {
                    tracing::warn!(server_id, error = %e, "[ops] 插入告警失败");
                } else {
                    self.try_dispatch_alert(&alert.id, server_id, level, keyword, &alert.message);
                    if auto_analyze {
                        let analyzer = self.ops_alert_analyzer.clone();
                        let alert_id = alert.id.clone();
                        tokio::spawn(async move {
                            analyzer.on_alert_created(alert_id).await;
                        });
                    }
                }
            }
        } else if let Err(e) = self
            .ops_alert_mapper
            .resolve_by_server_message(server_id, keyword)
            .await
        {
            tracing::warn!(server_id, error = %e, "[ops] 恢复告警失败");
        }
    }

    /// 采样失败：连续 max_fail_count 次 → 置离线 + critical 失联告警（已有未恢复失联告警只 touch）
    async fn on_collect_failure(
        self: &Arc<Self>,
        server_id: &str,
        max_fail_count: u32,
        auto_analyze: bool,
    ) {
        let count = {
            let mut fail_counts = self.fail_counts.lock().await;
            let count = fail_counts.entry(server_id.to_string()).or_insert(0);
            *count += 1;
            *count
        };
        if count < max_fail_count {
            return;
        }
        if let Err(e) = self
            .ops_server_mapper
            .update_status(server_id, "offline", None)
            .await
        {
            tracing::warn!(server_id, error = %e, "[ops] 置服务器离线失败");
        }
        let lost_message = format!("主机失联，健康检查连续失败 {} 次", max_fail_count);
        let touched = self
            .ops_alert_mapper
            .touch_unresolved(server_id, "主机失联")
            .await
            .unwrap_or(0);
        if touched == 0 {
            let alert = OpsAlertPo {
                id: uuid::Uuid::new_v4().to_string(),
                server_id: server_id.to_string(),
                level: "critical".to_string(),
                message: lost_message,
                resolved: 0,
                analyze_status: "pending".to_string(),
                analysis: None,
                create_time: None,
                update_time: None,
                resolved_at: None,
            };
            if let Err(e) = self.ops_alert_mapper.insert(&alert).await {
                tracing::warn!(server_id, error = %e, "[ops] 插入失联告警失败");
            } else {
                self.try_dispatch_alert(&alert.id, server_id, "critical", "主机失联", &alert.message);
                if auto_analyze {
                    let analyzer = self.ops_alert_analyzer.clone();
                    let alert_id = alert.id.clone();
                    tokio::spawn(async move {
                        analyzer.on_alert_created(alert_id).await;
                    });
                }
            }
        }
    }
}

/// 解析合并采样输出：按 `@@XXX@@` 标记分段，各段分别解析
fn parse_collect_output(output: &str) -> Option<MetricSample> {
    let sections = split_sections(output);
    let cpu = sections.get("CPU").and_then(|s| parse_cpu(s))?;
    let memory = sections.get("MEM").and_then(|s| parse_memory(s))?;
    let disk = sections.get("DISK").and_then(|s| parse_disk(s))?;
    let load_avg = sections
        .get("LOAD")
        .map(|s| parse_loadavg(s))
        .unwrap_or_default();
    Some(MetricSample {
        cpu,
        memory,
        disk,
        net_in: 0.0,
        net_out: 0.0,
        load_avg,
    })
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

/// 解析 `top -bn1 | grep "Cpu(s)"`：取 id（空闲）算使用率
/// 样例：`%Cpu(s):  3.2 us,  1.0 sy,  0.0 ni, 95.5 id,  0.3 wa,  0.0 hi,  0.0 si,  0.0 st`
fn parse_cpu(output: &str) -> Option<f64> {
    let line = output
        .lines()
        .find(|l| l.contains("Cpu(s)") || l.contains("Cpu:"))?;
    let idle = line
        .split(',')
        .map(str::trim)
        .find_map(|part| part.strip_suffix(" id").and_then(|v| v.trim().parse::<f64>().ok()))?;
    Some((100.0 - idle).clamp(0.0, 100.0))
}

/// 解析 `free -m`：Mem 行 used/total
/// 样例：`Mem:           7839        4200        1500         300        2139        3000`
fn parse_memory(output: &str) -> Option<f64> {
    let line = output.lines().find(|l| l.trim_start().starts_with("Mem:"))?;
    let cols: Vec<&str> = line.split_whitespace().collect();
    let total: f64 = cols.get(1)?.parse().ok()?;
    let used: f64 = cols.get(2)?.parse().ok()?;
    if total <= 0.0 {
        return None;
    }
    Some((used / total * 100.0).clamp(0.0, 100.0))
}

/// 解析 `df -h /`：根分区 Use% 列
/// 样例：`/dev/sda1        50G   44G  3.5G  93% /`
fn parse_disk(output: &str) -> Option<f64> {
    for line in output.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() >= 5 && cols.last() == Some(&"/") {
            return cols[cols.len() - 2]
                .trim_end_matches('%')
                .parse::<f64>()
                .ok();
        }
    }
    None
}

/// 汇总 `/proc/net/dev` 全部接口（排除 lo）的收/发字节数
fn sum_net_dev(output: &str) -> (u64, u64) {
    let sections = split_sections(output);
    let net = match sections.get("NET") {
        Some(s) => s.clone(),
        None => output.to_string(),
    };
    let mut rx_total = 0u64;
    let mut tx_total = 0u64;
    for line in net.lines() {
        let Some((iface, rest)) = line.split_once(':') else {
            continue;
        };
        if iface.trim() == "lo" {
            continue;
        }
        let cols: Vec<&str> = rest.split_whitespace().collect();
        if cols.len() >= 9 {
            rx_total += cols[0].parse::<u64>().unwrap_or(0);
            tx_total += cols[8].parse::<u64>().unwrap_or(0);
        }
    }
    (rx_total, tx_total)
}

/// 解析 `/proc/loadavg` 前三个值
/// 样例：`0.42 0.58 0.71 1/234 5678` → `0.42, 0.58, 0.71`
fn parse_loadavg(output: &str) -> String {
    let cols: Vec<&str> = output.split_whitespace().collect();
    cols.iter()
        .take(3)
        .copied()
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_TOP_UBUNTU: &str = "%Cpu(s):  4.5 us,  2.0 sy,  0.0 ni, 92.5 id,  0.8 wa,  0.0 hi,  0.2 si,  0.0 st\n";
    const SAMPLE_TOP_CENTOS7: &str = "%Cpu(s):  6.0 us,  3.0 sy,  0.0 ni, 89.0 id,  1.5 wa,  0.0 hi,  0.5 si,  0.0 st\n";

    const SAMPLE_FREE: &str = "              total        used        free      shared  buff/cache   available\n\
         Mem:           7839        6633         150         300        1055         700\n\
         Swap:          2047         100        1947\n";

    const SAMPLE_DF: &str = "Filesystem      Size  Used Avail Use% Mounted on\n\
         /dev/sda1        50G   44G  3.5G  88% /\n";

    const SAMPLE_NET_DEV: &str = "Inter-|   Receive                                                |  Transmit\n \
         face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed\n\
         lo: 104857600   102400    0    0    0     0          0         0 104857600   102400    0    0    0     0       0          0\n\
         eth0: 2097152000   2048000    0    0    0     0          0         0 1048576000   1024000    0    0    0     0       0          0\n\
         eth1: 104857600   102400    0    0    0     0          0         0 52428800   51200    0    0    0     0       0          0\n";

    const SAMPLE_LOADAVG: &str = "0.42 0.58 0.71 1/234 5678\n";

    fn sample_full_output() -> String {
        format!(
            "@@CPU@@\n{}\n@@MEM@@\n{}\n@@DISK@@\n{}\n@@NET@@\n{}\n@@LOAD@@\n{}",
            SAMPLE_TOP_UBUNTU, SAMPLE_FREE, SAMPLE_DF, SAMPLE_NET_DEV, SAMPLE_LOADAVG
        )
    }

    #[test]
    fn test_parse_cpu() {
        let cpu = parse_cpu(SAMPLE_TOP_UBUNTU).unwrap();
        assert!((cpu - 7.5).abs() < 0.01);
        let cpu = parse_cpu(SAMPLE_TOP_CENTOS7).unwrap();
        assert!((cpu - 11.0).abs() < 0.01);
        assert_eq!(parse_cpu("no cpu line"), None);
    }

    #[test]
    fn test_parse_memory() {
        let mem = parse_memory(SAMPLE_FREE).unwrap();
        let expected = 6633.0 / 7839.0 * 100.0;
        assert!((mem - expected).abs() < 0.01);
        assert_eq!(parse_memory("Mem: 0 0 0"), None);
        assert_eq!(parse_memory("garbage"), None);
    }

    #[test]
    fn test_parse_disk() {
        assert_eq!(parse_disk(SAMPLE_DF), Some(88.0));
        // 长设备名换行的 df 输出（首行无挂载点）不匹配，返回 None
        let wrapped = "Filesystem                       Size  Used Avail Use% Mounted on\n\
             /dev/mapper/ubuntu--vg-root\n\
                                     50G   44G  3.5G  88% /\n";
        assert_eq!(parse_disk(wrapped), Some(88.0));
        assert_eq!(parse_disk("Filesystem Size Used Avail Use% Mounted on\n"), None);
    }

    #[test]
    fn test_parse_loadavg() {
        assert_eq!(parse_loadavg(SAMPLE_LOADAVG), "0.42, 0.58, 0.71");
        assert_eq!(parse_loadavg(""), "");
    }

    #[test]
    fn test_split_sections() {
        let sections = split_sections(&sample_full_output());
        assert!(sections.get("CPU").unwrap().contains("92.5 id"));
        assert!(sections.get("MEM").unwrap().contains("Mem:"));
        assert!(sections.get("DISK").unwrap().contains("/dev/sda1"));
        assert!(sections.get("NET").unwrap().contains("eth0"));
        assert!(sections.get("LOAD").unwrap().contains("0.42"));
    }

    #[test]
    fn test_parse_collect_output() {
        let sample = parse_collect_output(&sample_full_output()).unwrap();
        assert!((sample.cpu - 7.5).abs() < 0.01);
        assert!((sample.memory - 6633.0 / 7839.0 * 100.0).abs() < 0.01);
        assert_eq!(sample.disk, 88.0);
        assert_eq!(sample.load_avg, "0.42, 0.58, 0.71");
    }

    #[test]
    fn test_parse_collect_output_missing_section() {
        let output = "@@CPU@@\n%Cpu(s):  4.5 us, 92.5 id\n@@MEM@@\nMem: 100 50 50\n";
        assert_eq!(parse_collect_output(output), None);
    }

    #[test]
    fn test_sum_net_dev() {
        let (rx, tx) = sum_net_dev(SAMPLE_NET_DEV);
        // eth0 + eth1（lo 排除）
        assert_eq!(rx, 2097152000 + 104857600);
        assert_eq!(tx, 1048576000 + 52428800);
        // 空输出
        assert_eq!(sum_net_dev(""), (0, 0));
    }
}
