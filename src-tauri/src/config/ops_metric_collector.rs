//! 运维指标采集定时任务（服务器运维模式 §4.2）
//!
//! 周期采集（默认 60s，`system_config` 的 `opsCollectIntervalSec` 可配，每轮循环重读、
//! 修改后即时生效无需重启），
//! 对 `status != 'offline'` 的服务器并发采样（信号量上限 8），一次 SSH exec 顺序执行
//! 全部只读采样命令（`@@XXX@@` 标记分段），解析文本后写入 `ops_server_metric`。
//!
//! 阈值告警（§4.2 表）：CPU ≥90 critical、内存 ≥85 critical、磁盘 ≥85 warning；
//! 同服务器同指标已有未恢复告警时只 touch 刷 `update_time`，指标回落自动 resolve。
//! 连续 3 次采样失败 → `status = 'offline'` + critical「主机失联」告警；恢复连通自动恢复。
//! 「新插入」告警触发 OpsAlertAnalyzer 自动排查（§4.3，touch 刷新旧告警不触发）。
//!
//! 服务/容器监控：同次 SSH exec 附带采集 systemd 服务（running/failed）与
//! docker / podman 容器（`ps -a`），与 `ops_server_service` 基线对比（install_type 区分
//! direct/docker/podman）——此前 running 的对象停止或消失 → critical「已停止」；
//! 状态变为 failed → critical「状态异常」；窗口内状态频繁翻转 → warning「状态频繁变更」；
//! 恢复 running 自动 resolve 该对象的全部未恢复告警。无 systemd/容器运行时分别跳过。
//!
//! TODO(阶段 4)：采集脚本执行前需过 OpsCommandRiskJudge 风险判定（§4.2 末尾），
//! 待阶段 4 风险判定器就绪后接入，预期评级为「无风险」。

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crab_storage::{
    OpsAlertMapper, OpsAlertPo, OpsServerMapper, OpsServerMetricMapper, OpsServerMetricPo,
    OpsServerPo, OpsServerServiceMapper, OpsServerServicePo, SystemConfigMapper,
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

/// 服务状态频繁变更默认窗口（分钟）
const FLAP_WINDOW_MIN: i64 = 10;
/// 服务状态频繁变更默认次数阈值（窗口内变更次数达到即告警）
const FLAP_COUNT: u32 = 4;

/// 采样命令：一次 exec 顺序执行，@@标记@@ 分段
/// SVC/DOCKER/PODMAN 段放在 LOAD 前：无 systemd/docker/podman 的主机对应命令失败
/// 也不影响整体 exit_code（由最后的 cat /proc/loadavg 决定）
const COLLECT_COMMAND: &str = concat!(
    "echo '@@CPU@@'; top -bn1 | grep 'Cpu(s)'; ",
    "echo '@@MEM@@'; free -m; ",
    "echo '@@DISK@@'; df -h /; ",
    "echo '@@NET@@'; cat /proc/net/dev; ",
    "echo '@@SVC@@'; (systemctl list-units --type=service --state=running,failed --no-legend --no-pager --plain 2>/dev/null || echo '__NO_SYSTEMD__'); ",
    "echo '@@DOCKER@@'; (docker ps -a --format '{{.Names}}|{{.Status}}' 2>/dev/null || echo '__NO_DOCKER__'); ",
    "echo '@@PODMAN@@'; (podman ps -a --format '{{.Names}}|{{.Status}}' 2>/dev/null || echo '__NO_PODMAN__'); ",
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
    ops_server_service_mapper: Arc<dyn OpsServerServiceMapper>,
    system_config_mapper: Arc<dyn SystemConfigMapper>,
    /// 告警联动排查器（§4.3）：新插入告警时 tokio::spawn 触发，不阻塞采集循环
    ops_alert_analyzer: Arc<OpsAlertAnalyzer>,
    /// 单台连续采样失败计数
    fail_counts: Mutex<HashMap<String, u32>>,
    /// 上次网络计数（server_id -> (rx_bytes, tx_bytes, 采样时刻)），用于差值算速率
    prev_net: Mutex<HashMap<String, (u64, u64, Instant)>>,
    /// 服务状态变更时间戳（"serverId:service" -> 窗口内变更时刻），用于频繁变更（flapping）判定
    service_transitions: Mutex<HashMap<String, Vec<Instant>>>,
    /// 通知调度器（延迟注入：app_state 构造 notify_dispatcher 后回填）
    notify_dispatcher: std::sync::Mutex<Option<Arc<NotifyDispatcher>>>,
}

impl OpsMetricCollector {
    pub fn new(
        ssh_connection_pool: Arc<SshConnectionPool>,
        ops_server_mapper: Arc<dyn OpsServerMapper>,
        ops_server_metric_mapper: Arc<dyn OpsServerMetricMapper>,
        ops_alert_mapper: Arc<dyn OpsAlertMapper>,
        ops_server_service_mapper: Arc<dyn OpsServerServiceMapper>,
        system_config_mapper: Arc<dyn SystemConfigMapper>,
        ops_alert_analyzer: Arc<OpsAlertAnalyzer>,
    ) -> Self {
        Self {
            ssh_connection_pool,
            ops_server_mapper,
            ops_server_metric_mapper,
            ops_alert_mapper,
            ops_server_service_mapper,
            system_config_mapper,
            ops_alert_analyzer,
            fail_counts: Mutex::new(HashMap::new()),
            prev_net: Mutex::new(HashMap::new()),
            service_transitions: Mutex::new(HashMap::new()),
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
            let triggered_at = chrono::Utc::now()
                .format("%Y-%m-%d %H:%M:%S")
                .to_string();
            tokio::spawn(async move {
                dispatcher
                    .dispatch_alert(&alert_id, &server_id, &level, &title, &message, &triggered_at)
                    .await;
            });
        }
    }

    /// 后台运行：每轮先重读采集周期 sleep，再采集全部非离线服务器（周期修改即时生效）
    pub async fn run(self: &Arc<Self>) {
        tracing::info!("[ops] 指标采集器已启动");
        loop {
            // tokio::time::interval 创建后周期不可变，改用 sleep 循环以便每轮重读配置
            let interval_secs = self.read_interval_secs().await;
            tokio::time::sleep(Duration::from_secs(interval_secs)).await;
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

    /// 服务状态频繁变更判定配置（窗口分钟数, 窗口内变更次数阈值）
    async fn read_flap_config(&self) -> (i64, u32) {
        let window_min = self
            .read_i64_config("opsServiceFlapWindowMin", 1, 1440, FLAP_WINDOW_MIN)
            .await;
        let count = self
            .read_u32_config("opsServiceFlapCount", 2, 100, FLAP_COUNT)
            .await;
        (window_min, count)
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
        let flap_config = self.read_flap_config().await;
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
                        flap_config,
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

    /// 采集单台服务器：SSH exec → 解析 → 落库 → 阈值告警 → 服务状态监控 → 状态流转
    async fn collect_server(
        self: &Arc<Self>,
        server: &OpsServerPo,
        cpu_threshold: f64,
        memory_threshold: f64,
        disk_threshold: f64,
        retention_hours: i64,
        auto_analyze: bool,
        flap_config: (i64, u32),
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

        // 服务状态监控：与基线对比，挂掉/异常/频繁变更触发告警
        self.check_services(&server.id, &result.stdout, flap_config, auto_analyze)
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
            let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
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
                    handle_status: "pending".to_string(),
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

    /// 服务/容器状态监控：本次采样与 `ops_server_service` 基线对比
    /// - 此前 running 的服务/容器停止或消失 → critical「已停止」告警
    /// - 状态变为 failed（systemd failed / 容器 Restarting、Dead、Paused）→ critical「状态异常」告警
    /// - 窗口内状态变更次数达阈值 → warning「状态频繁变更」告警
    /// - 恢复 running 自动 resolve 该服务/容器的全部未恢复告警
    /// 来源不可用时（无 systemd / 无 docker / 无 podman）跳过对应 install_type 的基线对比；
    /// 新发现的服务/容器只入基线不告警
    async fn check_services(
        &self,
        server_id: &str,
        output: &str,
        flap_config: (i64, u32),
        auto_analyze: bool,
    ) {
        // 三类来源分别解析；某来源不可用时对应 install_type 的基线行不参与本轮对比
        let mut current: Vec<ObservedService> = Vec::new();
        let mut observed_types: std::collections::HashSet<&str> = std::collections::HashSet::new();
        if let Some(mut items) = parse_service_section(output) {
            observed_types.insert("direct");
            current.append(&mut items);
        }
        if let Some(mut items) = parse_container_section(output, "DOCKER", "__NO_DOCKER__", "docker") {
            observed_types.insert("docker");
            current.append(&mut items);
        }
        if let Some(mut items) = parse_container_section(output, "PODMAN", "__NO_PODMAN__", "podman") {
            observed_types.insert("podman");
            current.append(&mut items);
        }
        if observed_types.is_empty() {
            return;
        }
        let baseline = match self
            .ops_server_service_mapper
            .select_by_server(server_id)
            .await
        {
            Ok(rows) => rows,
            Err(e) => {
                tracing::warn!(server_id, error = %e, "[ops] 查询服务基线失败");
                return;
            }
        };
        let current_map: HashMap<(&str, &str), &ObservedService> = current
            .iter()
            .map(|item| ((item.install_type.as_str(), item.name.as_str()), item))
            .collect();

        // 1. 基线逐个对比（仅本轮观测到的 install_type）
        for svc in &baseline {
            if !observed_types.contains(svc.install_type.as_str()) {
                continue;
            }
            let keyword = baseline_keyword(&svc.install_type, &svc.name);
            match current_map.get(&(svc.install_type.as_str(), svc.name.as_str())) {
                Some(item) if item.status != svc.status => {
                    if let Err(e) = self
                        .ops_server_service_mapper
                        .update_status(&svc.id, &item.status, &item.status_text)
                        .await
                    {
                        tracing::warn!(server_id, error = %e, "[ops] 更新服务状态失败");
                    }
                    self.record_transition(server_id, &keyword, flap_config, auto_analyze)
                        .await;
                    match item.status.as_str() {
                        "failed" => {
                            self.raise_service_alert(
                                server_id,
                                &keyword,
                                "critical",
                                format!("{keyword} 状态异常：failed（此前为 {}）", svc.status),
                                auto_analyze,
                            )
                            .await;
                        }
                        "stopped" if svc.status == "running" => {
                            self.raise_service_alert(
                                server_id,
                                &keyword,
                                "critical",
                                format!("{keyword} 已停止（{}）", item.status_text),
                                auto_analyze,
                            )
                            .await;
                        }
                        "stopped" => {
                            // failed → stopped（单元 reset / 容器删除前退出）：视为恢复
                            let _ = self
                                .ops_alert_mapper
                                .resolve_by_server_message(server_id, &keyword)
                                .await;
                        }
                        // running：恢复，解除该服务/容器的停止/异常/频繁变更告警
                        _ => {
                            let _ = self
                                .ops_alert_mapper
                                .resolve_by_server_message(server_id, &keyword)
                                .await;
                        }
                    }
                }
                Some(item) => {
                    let _ = self
                        .ops_server_service_mapper
                        .touch_seen(&svc.id, &item.status_text)
                        .await;
                }
                None => match svc.status.as_str() {
                    // 此前 running，本次未观测到 → 挂掉（服务 unloaded / 容器被删除）
                    "running" => {
                        if let Err(e) = self
                            .ops_server_service_mapper
                            .update_status(&svc.id, "stopped", "已消失")
                            .await
                        {
                            tracing::warn!(server_id, error = %e, "[ops] 更新服务状态失败");
                        }
                        self.record_transition(server_id, &keyword, flap_config, auto_analyze)
                            .await;
                        self.raise_service_alert(
                            server_id,
                            &keyword,
                            "critical",
                            format!("{keyword} 已停止（此前为 running，当前已消失）"),
                            auto_analyze,
                        )
                        .await;
                    }
                    // failed 单元被卸载/reset → 视为恢复
                    "failed" => {
                        let _ = self
                            .ops_server_service_mapper
                            .update_status(&svc.id, "stopped", "已消失")
                            .await;
                        let _ = self
                            .ops_alert_mapper
                            .resolve_by_server_message(server_id, &keyword)
                            .await;
                    }
                    // stopped 保持 stopped
                    _ => {}
                },
            }
        }

        // 2. 新发现的服务/容器入基线（不告警）
        let known: std::collections::HashSet<(&str, &str)> = baseline
            .iter()
            .map(|s| (s.install_type.as_str(), s.name.as_str()))
            .collect();
        for item in &current {
            if known.contains(&(item.install_type.as_str(), item.name.as_str())) {
                continue;
            }
            let po = OpsServerServicePo {
                id: uuid::Uuid::new_v4().to_string(),
                server_id: server_id.to_string(),
                name: item.name.clone(),
                install_type: item.install_type.clone(),
                status: item.status.clone(),
                status_text: item.status_text.clone(),
                first_seen_at: None,
                last_seen_at: None,
                last_change_at: None,
                create_time: None,
                update_time: None,
            };
            if let Err(e) = self.ops_server_service_mapper.insert(&po).await {
                tracing::warn!(server_id, service = %item.name, error = %e, "[ops] 写入服务基线失败");
            }
        }
    }

    /// 记录一次服务/容器状态变更；窗口内变更次数达阈值时触发 warning「状态频繁变更」告警
    async fn record_transition(
        &self,
        server_id: &str,
        keyword: &str,
        flap_config: (i64, u32),
        auto_analyze: bool,
    ) {
        let (window_min, flap_count) = flap_config;
        let key = format!("{server_id}:{keyword}");
        let now = Instant::now();
        let count = {
            let mut map = self.service_transitions.lock().await;
            let entries = map.entry(key).or_default();
            entries.retain(|t| now.duration_since(*t) < Duration::from_secs(window_min as u64 * 60));
            entries.push(now);
            entries.len()
        };
        if (count as u32) >= flap_count {
            self.raise_service_alert(
                server_id,
                keyword,
                "warning",
                format!("{keyword} 状态频繁变更（{window_min} 分钟内变更 {count} 次）"),
                auto_analyze,
            )
            .await;
        }
    }

    /// 服务/容器告警：同关键字已有未恢复告警只 touch，否则插入（analyze_status=pending）
    /// 并触发通知与 §4.3 联动排查
    async fn raise_service_alert(
        &self,
        server_id: &str,
        keyword: &str,
        level: &str,
        message: String,
        auto_analyze: bool,
    ) {
        let touched = self
            .ops_alert_mapper
            .touch_unresolved(server_id, keyword)
            .await
            .unwrap_or(0);
        if touched > 0 {
            return;
        }
        let alert = OpsAlertPo {
            id: uuid::Uuid::new_v4().to_string(),
            server_id: server_id.to_string(),
            level: level.to_string(),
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
            tracing::warn!(server_id, keyword, error = %e, "[ops] 插入服务告警失败");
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
                handle_status: "pending".to_string(),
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

/// 一次采样观测到的服务/容器
#[derive(Debug, Clone, PartialEq)]
struct ObservedService {
    /// 服务名/容器名
    name: String,
    /// 安装类型：direct 直接安装（systemd）/ docker / podman
    install_type: String,
    /// running / failed / stopped
    status: String,
    /// 原始状态文案（active running / Up 2 hours / Exited (0) ...）
    status_text: String,
}

/// 基线告警关键字：direct → 「服务 {name}」，docker/podman → 「容器 {name}」
/// 同一对象三类告警共用，touch/resolve 按 LIKE 匹配
fn baseline_keyword(install_type: &str, name: &str) -> String {
    let label = if install_type == "direct" { "服务" } else { "容器" };
    format!("{label} {name}")
}

/// 解析 `@@SVC@@` 段：`systemctl list-units --type=service --state=running,failed`
/// 每行格式：`unit load active sub description...`
/// 返回 `None` 表示主机无 systemd（段内含 `__NO_SYSTEMD__` 标记）或段缺失
fn parse_service_section(output: &str) -> Option<Vec<ObservedService>> {
    let sections = split_sections(output);
    let svc = sections.get("SVC")?;
    if svc.contains("__NO_SYSTEMD__") {
        return None;
    }
    let mut services = Vec::new();
    for line in svc.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        // unit load active sub [description...]
        if cols.len() < 4 || !cols[0].ends_with(".service") {
            continue;
        }
        let status = if cols[2] == "failed" { "failed" } else { "running" };
        services.push(ObservedService {
            name: cols[0].to_string(),
            install_type: "direct".to_string(),
            status: status.to_string(),
            status_text: format!("{} {}", cols[2], cols[3]),
        });
    }
    Some(services)
}

/// 解析容器段（`@@DOCKER@@` / `@@PODMAN@@`）：`docker|podman ps -a --format '{{.Names}}|{{.Status}}'`
/// 每行格式：`name|Status 文案`，如 `my-app|Up 2 hours`、`old-job|Exited (0) 3 days ago`
/// 返回 `None` 表示对应容器运行时不可用（段内含 `__NO_XXX__` 标记）或段缺失
fn parse_container_section(
    output: &str,
    section_key: &str,
    marker: &str,
    install_type: &str,
) -> Option<Vec<ObservedService>> {
    let sections = split_sections(output);
    let section = sections.get(section_key)?;
    if section.contains(marker) {
        return None;
    }
    let mut containers = Vec::new();
    for line in section.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let (name, status_text) = line.split_once('|')?;
        let status_text = status_text.trim();
        // docker 状态文案：Up ... / Exited (...) / Created / Restarting / Paused / Dead
        let status = if status_text.starts_with("Up") {
            "running"
        } else if status_text.starts_with("Restarting")
            || status_text.starts_with("Dead")
            || status_text.starts_with("Paused")
        {
            "failed"
        } else {
            // Exited / Created / 其他未知状态
            "stopped"
        };
        containers.push(ObservedService {
            name: name.trim().to_string(),
            install_type: install_type.to_string(),
            status: status.to_string(),
            status_text: status_text.to_string(),
        });
    }
    Some(containers)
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

    const SAMPLE_SYSTEMCTL: &str = "\
nginx.service       loaded active running The NGINX HTTP and reverse proxy server\n\
redis-server.service loaded active running Advanced key-value store\n\
myapp.service       loaded failed failed  My application\n";

    fn observed(name: &str, install_type: &str, status: &str, status_text: &str) -> ObservedService {
        ObservedService {
            name: name.to_string(),
            install_type: install_type.to_string(),
            status: status.to_string(),
            status_text: status_text.to_string(),
        }
    }

    #[test]
    fn test_parse_service_section() {
        let output = format!("@@CPU@@\n{}\n@@SVC@@\n{}\n@@LOAD@@\n{}", SAMPLE_TOP_UBUNTU, SAMPLE_SYSTEMCTL, SAMPLE_LOADAVG);
        let services = parse_service_section(&output).unwrap();
        assert_eq!(services.len(), 3);
        assert_eq!(services[0], observed("nginx.service", "direct", "running", "active running"));
        assert_eq!(services[2], observed("myapp.service", "direct", "failed", "failed failed"));
    }

    #[test]
    fn test_parse_service_section_no_systemd() {
        let output = "@@SVC@@\n__NO_SYSTEMD__\n@@LOAD@@\n0.42";
        assert_eq!(parse_service_section(output), None);
        // 段缺失同样跳过
        assert_eq!(parse_service_section("@@CPU@@\nfoo"), None);
    }

    #[test]
    fn test_parse_service_section_empty_and_garbage() {
        // 空段（无匹配单元）→ 空列表而非 None
        let output = "@@SVC@@\n@@LOAD@@\n0.42";
        assert_eq!(parse_service_section(output), Some(vec![]));
        // 非 service 行（如 mount/socket 单元误入）被过滤
        let output = "@@SVC@@\nproc-sys-fs-binfmt_misc.automount loaded active waiting Arbitrary\n@@LOAD@@\n0.42";
        assert_eq!(parse_service_section(output), Some(vec![]));
    }

    const SAMPLE_DOCKER_PS: &str = "\
my-app|Up 2 hours\n\
old-job|Exited (0) 3 days ago\n\
flaky|Restarting (1) 5 seconds ago\n";

    #[test]
    fn test_parse_container_section() {
        let output = format!("@@DOCKER@@\n{}\n@@LOAD@@\n0.42", SAMPLE_DOCKER_PS);
        let containers =
            parse_container_section(&output, "DOCKER", "__NO_DOCKER__", "docker").unwrap();
        assert_eq!(containers.len(), 3);
        assert_eq!(containers[0], observed("my-app", "docker", "running", "Up 2 hours"));
        assert_eq!(containers[1], observed("old-job", "docker", "stopped", "Exited (0) 3 days ago"));
        assert_eq!(containers[2], observed("flaky", "docker", "failed", "Restarting (1) 5 seconds ago"));
    }

    #[test]
    fn test_parse_container_section_unavailable() {
        let output = "@@DOCKER@@\n__NO_DOCKER__\n@@PODMAN@@\n__NO_PODMAN__\n@@LOAD@@\n0.42";
        assert_eq!(parse_container_section(output, "DOCKER", "__NO_DOCKER__", "docker"), None);
        assert_eq!(parse_container_section(output, "PODMAN", "__NO_PODMAN__", "podman"), None);
        // 段缺失同样跳过
        assert_eq!(parse_container_section("@@CPU@@\nfoo", "DOCKER", "__NO_DOCKER__", "docker"), None);
    }

    #[test]
    fn test_baseline_keyword() {
        assert_eq!(baseline_keyword("direct", "nginx.service"), "服务 nginx.service");
        assert_eq!(baseline_keyword("docker", "my-app"), "容器 my-app");
        assert_eq!(baseline_keyword("podman", "my-app"), "容器 my-app");
    }
}
