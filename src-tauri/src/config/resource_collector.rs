//! 中间件 / 应用资源采集器（16-中间件采集与告警实现）
//!
//! 职责：
//! 1. 按 `ops_resource.type_code` + profile 的采集口径（collect / probe）取指标，统一落
//!    `ops_resource_metric`（键值行，不再有"每种类型一列"的固定表）；
//! 2. 每轮刷新资源状态（online / warning / offline），写采集日志（执行了什么、耗时、失败原因）；
//! 3. 按 `ops_resource_alert_rule` 判定阈值（含 for_secs 持续时长防抖），命中写 `ops_alert`
//!    （entity_type='resource'）并去重；指标回落后自动 resolve；
//! 4. 小时 / 日聚合、明细与日志过期清理（与服务器指标同一保留口径）。
//!
//! 采集通道优先级（见 15-设计 §4）：原生协议 > HTTP 接口 > SSH 只读命令 > 仅探活。
//! SSH 命令一律为内置只读模板，参数只允许端口（整数）与目录（字符白名单），
//! 防止经由资源参数注入任意命令绕过审计。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crab_storage::{
    OpsAlertMapper, OpsAlertPo, OpsResourceAlertRuleMapper, OpsResourceCollectLogMapper,
    OpsResourceCollectLogPo, OpsResourceMetricMapper, OpsResourceMetricPo, OpsResourceMapper,
    OpsResourcePo, SystemConfigMapper,
};

use super::credential_crypto;
use super::notify::dispatcher::NotifyDispatcher;
use super::resource_profile::{self, DataPlane, Profile};
use super::ssh_connection_pool::SshConnectionPool;

/// 单轮并发采集上限（避免一次性打满主机与连接池）
const MAX_CONCURRENT: usize = 4;
/// 采集日志里命令字段截断长度
const LOG_COMMAND_LIMIT: usize = 500;

/// 一条采集结果
#[derive(Debug, Clone)]
pub struct Sample {
    pub key: String,
    pub num: f64,
    pub text: Option<String>,
}

impl Sample {
    fn new(key: &str, num: f64) -> Self {
        Self {
            key: key.to_string(),
            num,
            text: None,
        }
    }
}

/// SSH 只读进程诊断命令（探活口径补充，固定模板，仅端口为整数插值）
///
/// 目的：kafka / rocketmq / tomcat / mongodb 这类拿不到协议深度指标的类型，
/// 至少能回答「进程还在不在、客户端连接有没有堆积、句柄/内存有没有异常、磁盘是否将满」。
/// 只读 /proc 与 ss，不执行任何中间件命令（避免 JVM 启动开销与版本差异）。
pub(crate) const PROCESS_DIAG_CMD: &str = r#"port=__PORT__
pid=$(ss -Hltnp 2>/dev/null | grep -F ":$port " | sed -n 's/.*pid=\([0-9][0-9]*\).*/\1/p' | head -n1)
echo "PID:${pid:-0}"
if [ -n "$pid" ]; then
  echo "RSS_KB:$(sed -n 's/^VmRSS:[[:space:]]*\([0-9][0-9]*\).*/\1/p' /proc/$pid/status 2>/dev/null | head -n1)"
  echo "THREADS:$(sed -n 's/^Threads:[[:space:]]*\([0-9][0-9]*\).*/\1/p' /proc/$pid/status 2>/dev/null | head -n1)"
  echo "FDS:$(ls /proc/$pid/fd 2>/dev/null | wc -l)"
  echo "CPU_TICKS:$(awk '{print $14+$15}' /proc/$pid/stat 2>/dev/null)"
fi
echo "CONNS:$(ss -Htn state established "( sport = :$port )" 2>/dev/null | wc -l)"
echo "LISTEN:$(ss -Hltn 2>/dev/null | grep -c -F ":$port ")"
"#;

/// 采集器内部可变状态（无持久化意义，重启即清空）
#[derive(Default)]
struct CollectorState {
    /// 连续采集失败次数（判定失联）
    fail_counts: HashMap<String, i64>,
    /// 阈值持续触发起点（key = resource_id|rule_id）
    breach_since: HashMap<String, Instant>,
    /// 累计计数器上一次原始值（算每秒速率；key = resource_id|metric_key）
    last_raw: HashMap<String, (f64, Instant)>,
    /// 已完成聚合的小时 / 日（避免重复聚合）
    last_hour: Option<String>,
    last_day: Option<String>,
    /// 上一次清理时间
    last_cleanup: Option<Instant>,
}

/// 中间件 / 应用采集器
pub struct OpsResourceCollector {
    resource_mapper: Arc<dyn OpsResourceMapper>,
    metric_mapper: Arc<dyn OpsResourceMetricMapper>,
    rule_mapper: Arc<dyn OpsResourceAlertRuleMapper>,
    log_mapper: Arc<dyn OpsResourceCollectLogMapper>,
    alert_mapper: Arc<dyn OpsAlertMapper>,
    config_mapper: Arc<dyn SystemConfigMapper>,
    ssh_pool: Arc<SshConnectionPool>,
    data_dir: PathBuf,
    http: reqwest::Client,
    semaphore: Arc<tokio::sync::Semaphore>,
    state: Mutex<CollectorState>,
    notify_dispatcher: Mutex<Option<Arc<NotifyDispatcher>>>,
}

impl OpsResourceCollector {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        resource_mapper: Arc<dyn OpsResourceMapper>,
        metric_mapper: Arc<dyn OpsResourceMetricMapper>,
        rule_mapper: Arc<dyn OpsResourceAlertRuleMapper>,
        log_mapper: Arc<dyn OpsResourceCollectLogMapper>,
        alert_mapper: Arc<dyn OpsAlertMapper>,
        config_mapper: Arc<dyn SystemConfigMapper>,
        ssh_pool: Arc<SshConnectionPool>,
        data_dir: PathBuf,
    ) -> Self {
        // 中间件多为自签证书（内网 ES / MQ 管理端），与集成工具同一放行口径；
        // 内网地址不能走系统代理（代理会返回 502，把「端口不通」伪装成 HTTP 异常）
        // 探活不跟随跳转：301/302 本身就能证明服务存活；跟随 http→https 跳到本机
        // 默认端口会失败，反而把「端口正常」误判成「连不上」
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .danger_accept_invalid_certs(true)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            resource_mapper,
            metric_mapper,
            rule_mapper,
            log_mapper,
            alert_mapper,
            config_mapper,
            ssh_pool,
            data_dir,
            http,
            semaphore: Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT)),
            state: Mutex::new(CollectorState::default()),
            notify_dispatcher: Mutex::new(None),
        }
    }

    /// 注入通知调度器（app_state 构造 notify_dispatcher 后回填）
    pub fn set_notify_dispatcher(&self, dispatcher: Arc<NotifyDispatcher>) {
        if let Ok(mut guard) = self.notify_dispatcher.lock() {
            *guard = Some(dispatcher);
        }
    }

    // ───────────────────────── 配置读取 ─────────────────────────

    async fn cfg(&self, key: &str, default: &str) -> String {
        match self.config_mapper.select_by_key(key).await {
            Ok(Some(po)) => {
                let value = po.config_value.unwrap_or_default().trim().to_string();
                if value.is_empty() {
                    default.to_string()
                } else {
                    value
                }
            }
            _ => default.to_string(),
        }
    }

    async fn cfg_u64(&self, key: &str, default: u64) -> u64 {
        self.cfg(key, &default.to_string())
            .await
            .parse::<u64>()
            .unwrap_or(default)
    }

    async fn cfg_bool(&self, key: &str, default: bool) -> bool {
        self.cfg(key, if default { "true" } else { "false" })
            .await
            .to_lowercase()
            == "true"
    }

    // ───────────────────────── 主循环 ─────────────────────────

    /// 后台运行：每轮先重读采集周期 sleep，再采集全部启用资源（周期修改即时生效）
    pub async fn run(self: &Arc<Self>) {
        tracing::info!("[ops] 中间件/应用采集器已启动");
        // 启动后先等 20s，避免与应用启动阶段的其它初始化抢资源
        tokio::time::sleep(Duration::from_secs(20)).await;
        loop {
            let interval_secs = self.cfg_u64("opsResourceCollectIntervalSec", 60).await.clamp(10, 3600);
            match self.collect_all().await {
                Ok(count) => {
                    if count > 0 {
                        tracing::info!(resources = count, "[ops] 中间件/应用周期采集完成");
                    }
                    self.tick_aggregates().await;
                }
                Err(e) => tracing::warn!(error = %e, "[ops] 中间件/应用周期采集失败"),
            }
            tokio::time::sleep(Duration::from_secs(interval_secs)).await;
        }
    }

    /// 采集全部启用资源；返回本轮处理的资源数
    pub async fn collect_all(self: &Arc<Self>) -> Result<usize, String> {
        let resources = self
            .resource_mapper
            .select_enabled()
            .await
            .map_err(|e| format!("查询资源清单失败: {e}"))?;
        if resources.is_empty() {
            return Ok(0);
        }
        let total = resources.len();
        let mut handles = Vec::with_capacity(total);
        for resource in resources {
            let this = self.clone();
            let permit = self
                .semaphore
                .clone()
                .acquire_owned()
                .await
                .map_err(|e| format!("采集并发控制失败: {e}"))?;
            handles.push(tokio::spawn(async move {
                let _permit = permit;
                this.collect_one(&resource).await;
            }));
        }
        for handle in handles {
            let _ = handle.await;
        }
        Ok(total)
    }

    /// 立即采样一次并返回样本（页面「立即检测」用；不落库、不告警）
    pub async fn sample_now(&self, resource: &OpsResourcePo) -> Result<Vec<Sample>, String> {
        let profile = resource_profile::profile_for(&resource.type_code);
        self.fetch_samples(resource, profile)
            .await
            .map(|(samples, _via_ssh)| samples)
    }

    /// 采集单个资源：取指标 → 落库 → 写日志 → 刷新状态 → 判告警
    pub async fn collect_one(&self, resource: &OpsResourcePo) {
        let started = Instant::now();
        let profile = resource_profile::profile_for(&resource.type_code);
        let outcome = match self.fetch_samples(resource, profile).await {
            Ok((samples, via_ssh)) => Ok((samples, via_ssh)),
            Err(e) => Err(e),
        };
        let duration_ms = started.elapsed().as_millis() as i64;

        match outcome {
            Ok((samples, via_ssh)) => {
                // 与既有 ops_* 时间列一致：库内存 UTC（CURRENT_TIMESTAMP 口径），展示层再转本地。
                // 混用本地时间会让保留期清理 / 趋势区间查询整体偏移一个时区。
                let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
                let rows: Vec<OpsResourceMetricPo> = samples
                    .iter()
                    .map(|s| OpsResourceMetricPo {
                        id: uuid::Uuid::new_v4().to_string(),
                        resource_id: resource.id.clone(),
                        metric_key: s.key.clone(),
                        value_num: s.num,
                        value_text: s.text.clone(),
                        create_time: Some(now.clone()),
                    })
                    .collect();
                if let Err(e) = self.metric_mapper.insert_batch(&rows).await {
                    tracing::warn!(resource_id = %resource.id, error = %e, "[ops] 写资源指标失败");
                }
                self.log_collect(
                    resource,
                    "success",
                    duration_ms,
                    samples.len() as i64,
                    None,
                    &self.describe_plane(resource, profile, via_ssh),
                )
                .await;
                self.clear_fail(resource).await;
                let alerting = self.evaluate_rules(resource, &samples).await;
                let status = if alerting { "warning" } else { "online" };
                let status_text = if alerting {
                    "存在未恢复告警".to_string()
                } else if via_ssh {
                    format!("采集正常，{} 项指标（SSH 通道）", samples.len())
                } else {
                    format!("采集正常，{} 项指标", samples.len())
                };
                if let Err(e) = self
                    .resource_mapper
                    .update_status(&resource.id, status, &status_text, "collect")
                    .await
                {
                    tracing::warn!(resource_id = %resource.id, error = %e, "[ops] 刷新资源状态失败");
                }
            }
            Err(e) => {
                let offline_after = self.cfg_u64("opsResourceOfflineFailCount", 3).await.max(1);
                let fails = {
                    let mut state = self.state.lock().unwrap();
                    let counter = state.fail_counts.entry(resource.id.clone()).or_insert(0);
                    *counter += 1;
                    *counter
                };
                self.log_collect(
                    resource,
                    "failed",
                    duration_ms,
                    0,
                    Some(&e),
                    &self.describe_plane(resource, profile, false),
                )
                .await;
                let status = if fails >= offline_after as i64 {
                    "offline"
                } else if resource.status == "offline" {
                    "offline"
                } else {
                    "warning"
                };
                let text = format!("连续失败 {fails} 次：{e}");
                if let Err(err) = self
                    .resource_mapper
                    // 失败不动 last_collect_at：它表示「最近一次成功采集」
                    .update_status(&resource.id, status, &text, "none")
                    .await
                {
                    tracing::warn!(resource_id = %resource.id, error = %err, "[ops] 刷新资源状态失败");
                }
                tracing::warn!(resource_id = %resource.id, error = %e, "[ops] 资源采集失败");
            }
        }
    }

    async fn clear_fail(&self, resource: &OpsResourcePo) {
        let mut state = self.state.lock().unwrap();
        state.fail_counts.remove(&resource.id);
    }

    /// 采集日志的"执行了什么"描述（凭证已脱敏，不含命令行密码）
    fn describe_plane(
        &self,
        resource: &OpsResourcePo,
        profile: Option<&Profile>,
        via_ssh: bool,
    ) -> String {
        let plane = profile
            .map(|p| p.data_plane)
            .unwrap_or(DataPlane::Probe);
        format!(
            "{} {} {}{}",
            resource.type_code,
            plane.label(),
            resource.address,
            if via_ssh { "（SSH 通道）" } else { "" }
        )
        .chars()
        .take(LOG_COMMAND_LIMIT)
        .collect()
    }

    async fn log_collect(
        &self,
        resource: &OpsResourcePo,
        status: &str,
        duration_ms: i64,
        metrics_count: i64,
        error: Option<&str>,
        command: &str,
    ) {
        let po = OpsResourceCollectLogPo {
            id: uuid::Uuid::new_v4().to_string(),
            resource_id: resource.id.clone(),
            data_plane: resource.data_plane.clone(),
            command: Some(command.chars().take(LOG_COMMAND_LIMIT).collect()),
            status: status.to_string(),
            duration_ms,
            metrics_count,
            error: error.map(|e| e.chars().take(1000).collect()),
            create_time: None,
        };
        if let Err(e) = self.log_mapper.insert(&po).await {
            tracing::warn!(resource_id = %resource.id, error = %e, "[ops] 写采集日志失败");
        }
    }

    // ───────────────────────── 采集分派 ─────────────────────────

    /// 先直连；直连失败且资源绑定了主机时，自动改用 SSH 直连通道重试一次。
    /// 返回 `(samples, 是否走了 SSH 通道)`。
    async fn fetch_samples(
        &self,
        resource: &OpsResourcePo,
        profile: Option<&Profile>,
    ) -> Result<(Vec<Sample>, bool), String> {
        match self.fetch_direct(resource, profile).await {
            Ok(samples) => Ok((samples, false)),
            // 只有「连不上」才值得换通道重试：认证失败 / HTTP 4xx 换通道也不会变好
            Err(direct_err) if !is_connectivity_error(&direct_err) => Err(direct_err),
            Err(direct_err) => match self.fetch_via_ssh_tunnel(resource, profile).await {
                Ok(samples) => Ok((samples, true)),
                Err(tunnel_err) => {
                    Err(format!("{direct_err}；SSH 通道重试失败：{tunnel_err}"))
                }
            },
        }
    }

    /// 经 SSH 直连通道采集：远端多为 127.0.0.1 监听，先试 loopback，再试资源自身地址
    async fn fetch_via_ssh_tunnel(
        &self,
        resource: &OpsResourcePo,
        profile: Option<&Profile>,
    ) -> Result<Vec<Sample>, String> {
        if resource.server_id.trim().is_empty() {
            return Err("资源未绑定主机，无法走 SSH 通道".to_string());
        }
        let (host, port) = split_address(&resource.address, profile.map(|p| p.default_port))?;
        let Ok(port) = u16::try_from(port.clamp(1, 65535)) else {
            return Err(format!("端口非法：{port}"));
        };
        // 用户显式配置了完整探活 URL（可能是另一个端口，如 actuator 管理口）时，
        // 通道目标优先用 URL 自己的 host:port，否则再回落到资源地址/loopback
        let mut targets: Vec<(String, u16)> = Vec::new();
        if let Some(url) = resource
            .probe_url
            .as_deref()
            .map(str::trim)
            .filter(|url| url.starts_with("http://") || url.starts_with("https://"))
        {
            if let Ok((url_host, url_port)) = split_address(url, None) {
                if let Ok(url_port) = u16::try_from(url_port.clamp(1, 65535)) {
                    targets.push((url_host, url_port));
                }
            }
        }
        for target in [("127.0.0.1".to_string(), port), (host.clone(), port)] {
            if !targets.contains(&target) {
                targets.push(target);
            }
        }
        if resource
            .probe_url
            .as_deref()
            .is_some_and(|url| url.starts_with("http://") || url.starts_with("https://"))
        {
            tracing::info!(
                resource = %resource.name,
                targets = ?targets.iter().map(|(h, p)| format!("{h}:{p}")).collect::<Vec<_>>(),
                "[ops] 探活 URL 走 SSH 通道，目标按 URL 端口优先"
            );
        }
        let mut last_err = String::new();
        for (remote_host, remote_port) in targets {
            let tunnel = match self
                .ssh_pool
                .open_tunnel(&resource.server_id, &remote_host, remote_port)
                .await
            {
                Ok(tunnel) => tunnel,
                Err(e) => {
                    last_err = e;
                    continue;
                }
            };
            let mut local = resource.clone();
            local.address = tunnel.local_address();
            local.probe_url = resource
                .probe_url
                .as_deref()
                .filter(|url| !url.trim().is_empty())
                .map(|url| rewrite_url_port(url, tunnel.local_port()));
            match self.fetch_direct(&local, profile).await {
                Ok(samples) => return Ok(samples),
                Err(e) => last_err = format!("远端 {remote_host}:{remote_port} → {e}"),
            }
        }
        Err(last_err)
    }

    /// 直连采集（原逻辑，不做通道回退）
    async fn fetch_direct(
        &self,
        resource: &OpsResourcePo,
        profile: Option<&Profile>,
    ) -> Result<Vec<Sample>, String> {
        let plane = DataPlane::parse(&resource.data_plane)
            .or_else(|| profile.map(|p| p.data_plane))
            .unwrap_or(DataPlane::Probe);
        if plane == DataPlane::Query {
            return Err("该资源配置为「外部查询」口径，不由本地采集器采集".to_string());
        }
        // 探活口径：TCP +（有 probe_url 时）HTTP；主机已纳管时再补 SSH 只读健康检查
        // （只在 server_id 非空时执行，无主机配置就等价于纯探活）
        if plane == DataPlane::Probe {
            return self.probe_with_ssh_fallback(resource, profile).await;
        }
        match resource.type_code.as_str() {
            "redis" => self.collect_redis(resource).await,
            "rabbitmq" => self.collect_rabbitmq(resource).await,
            "elasticsearch" => self.collect_elasticsearch(resource).await,
            "zookeeper" => self.collect_zookeeper(resource).await,
            "etcd" => self.collect_etcd(resource).await,
            "haproxy" => self.collect_haproxy(resource).await,
            "minio" => self.collect_minio(resource).await,
            "exporter" => self.collect_exporter(resource).await,
            "redis-sentinel" => self.collect_redis_sentinel(resource).await,
            "java-app" => self.collect_java_app(resource).await,
            "generic-http" => self.collect_generic_http(resource).await,
            "app" => self.collect_app(resource).await,
            // kafka / rocketmq / tomcat / mongodb：协议深度指标需要 JMX / 驱动 / 管理端认证，
            // v1 走「探活 + SSH 只读健康检查」，已在页面按 data_plane 标注口径
            _ => self.probe_with_ssh_fallback(resource, profile).await,
        }
    }

    /// 探活 + SSH 只读健康检查（主机已纳管时补磁盘水位与服务监听）
    async fn probe_with_ssh_fallback(
        &self,
        resource: &OpsResourcePo,
        profile: Option<&Profile>,
    ) -> Result<Vec<Sample>, String> {
        let mut samples = self.probe_only(resource, profile).await?;
        if resource.server_id.trim().is_empty() {
            return Ok(samples);
        }
        // 走 SSH 通道时地址被改写成 127.0.0.1:<本地端口>，远端健康检查要用回真实端口
        let port = if split_address(&resource.address, None)
            .map(|(host, _)| host == "127.0.0.1")
            .unwrap_or(false)
        {
            profile.map(|p| p.default_port as i64).unwrap_or(0)
        } else {
            parse_port(&resource.address).unwrap_or_else(|| {
                profile.map(|p| p.default_port as i64).unwrap_or(0)
            })
        };
        let data_dir = self.param(resource, "data_dir");
        match self.ssh_health(&resource.server_id, port, data_dir.as_deref()).await {
            Ok(mut extra) => samples.append(&mut extra),
            Err(e) => {
                // SSH 失败不影响探活结论，只在日志里体现
                tracing::debug!(resource_id = %resource.id, error = %e, "[ops] SSH 健康检查失败");
            }
        }
        match self.ssh_process_stats(&resource, port).await {
            Ok(mut extra) => samples.append(&mut extra),
            Err(e) => {
                tracing::debug!(resource_id = %resource.id, error = %e, "[ops] SSH 进程诊断失败");
            }
        }
        Ok(samples)
    }

    /// 仅探活：TCP 连通性（+ HTTP 健康检查），失败即视为采集失败
    async fn probe_only(
        &self,
        resource: &OpsResourcePo,
        profile: Option<&Profile>,
    ) -> Result<Vec<Sample>, String> {
        let (host, port) = split_address(&resource.address, profile.map(|p| p.default_port))?;
        let started = Instant::now();
        let reachable = tokio::time::timeout(
            Duration::from_secs(self.cfg_u64("opsResourceCollectTimeoutSec", 10).await.clamp(3, 60)),
            tokio::net::TcpStream::connect((host.as_str(), port as u16)),
        )
        .await
        .map_err(|_| format!("TCP 连接超时（{host}:{port}）"))?
        .map_err(|e| format!("TCP 连接失败（{host}:{port}）：{e}"))?;
        let latency = started.elapsed().as_millis() as f64;
        drop(reachable);
        let mut samples = vec![
            Sample::new("probe_up", 1.0),
            Sample::new("probe_latency_ms", latency),
        ];
        if let Some(url) = resource.probe_url.as_ref().filter(|u| !u.trim().is_empty()) {
            if let Ok((up, status, http_ms)) = self.http_probe(url).await {
                samples.push(Sample::new("http_up", up));
                samples.push(Sample::new("http_status_code", status as f64));
                samples.push(Sample::new("http_latency_ms", http_ms));
            }
        }
        Ok(samples)
    }

    /// HTTP 健康探测 → (是否 2xx/3xx, 状态码, 耗时 ms)
    async fn http_probe(&self, url: &str) -> Result<(f64, i64, f64), String> {
        let started = Instant::now();
        let resp = self
            .http
            .get(url)
            .send()
            .await
            .map_err(|e| format!("HTTP 探测失败: {e}"))?;
        let status = resp.status().as_u16() as i64;
        let latency = started.elapsed().as_millis() as f64;
        let ok = (200..400).contains(&status);
        Ok((if ok { 1.0 } else { 0.0 }, status, latency))
    }

    /// SSH 只读健康检查：端口监听数 + 根分区使用率
    ///
    /// 命令为内置固定模板；`port` 已强制为整数、`dir` 只允许路径字符，杜绝命令注入。
    async fn ssh_health(
        &self,
        server_id: &str,
        port: i64,
        data_dir: Option<&str>,
    ) -> Result<Vec<Sample>, String> {
        let port = port.clamp(1, 65535);
        let dir = data_dir
            .map(sanitize_path)
            .filter(|d| !d.is_empty())
            .unwrap_or_else(|| "/".to_string());
        let command = format!(
            "ss -ltn 2>/dev/null | grep -c ':{port} ' ; df -Pk '{dir}' 2>/dev/null | tail -1"
        );
        let result = self
            .ssh_pool
            .exec(server_id, &command, None)
            .await
            .map_err(|e| format!("SSH 执行失败: {e}"))?;
        if result.exit_code != 0 {
            return Err(format!(
                "SSH 健康检查命令失败（exit={}）：{}",
                result.exit_code, result.stderr
            ));
        }
        let mut samples = Vec::new();
        let mut lines = result.stdout.lines();
        if let Some(first) = lines.next() {
            if let Ok(count) = first.trim().parse::<f64>() {
                samples.push(Sample::new("probe_up", if count > 0.0 { 1.0 } else { 0.0 }));
            }
        }
        if let Some(df_line) = result.stdout.lines().find(|l| l.contains('%')) {
            // df -P 输出：Filesystem 1024-blocks Used Available Capacity Mounted
            let fields: Vec<&str> = df_line.split_whitespace().collect();
            if let Some(pct) = fields
                .iter()
                .find(|f| f.ends_with('%'))
                .and_then(|f| f.trim_end_matches('%').parse::<f64>().ok())
            {
                samples.push(Sample::new("disk_used_pct", pct));
            }
        }
        Ok(samples)
    }

    /// SSH 只读进程诊断：客户端连接数 / 进程 CPU / 内存 / 线程 / 句柄
    ///
    /// - `client_connections`：该端口 established 连接数，客户端堆积/泄漏的最直接信号；
    /// - 进程类指标只在 `install_type = direct` 时采：容器场景 `ss` 命中的是 docker-proxy
    ///   （RSS 几十 MB），采了反而误导，容器内进程应由容器采集口径负责；
    /// - CPU 用 `/proc/<pid>/stat` 的 utime+stime 差分算百分比（USER_HZ=100）。
    async fn ssh_process_stats(
        &self,
        resource: &OpsResourcePo,
        port: i64,
    ) -> Result<Vec<Sample>, String> {
        let port = port.clamp(1, 65535);
        let command = PROCESS_DIAG_CMD.replace("__PORT__", &port.to_string());
        let result = self
            .ssh_pool
            .exec(&resource.server_id, &command, None)
            .await
            .map_err(|e| format!("SSH 执行失败: {e}"))?;
        if result.exit_code != 0 {
            return Err(format!(
                "SSH 进程诊断命令失败（exit={}）：{}",
                result.exit_code,
                result.stderr.trim()
            ));
        }
        let mut values: HashMap<&str, f64> = HashMap::new();
        for line in result.stdout.lines() {
            if let Some((key, value)) = line.split_once(':') {
                if let Ok(num) = value.trim().parse::<f64>() {
                    values.insert(key.trim(), num);
                }
            }
        }
        let mut samples = Vec::new();
        if let Some(conns) = values.get("CONNS") {
            samples.push(Sample::new("client_connections", *conns));
        }
        // 容器安装：进程口径不可信（命中的是 docker-proxy），只保留连接数
        if resource.install_type == "direct" {
            if let Some(rss_kb) = values.get("RSS_KB").filter(|v| **v > 0.0) {
                samples.push(Sample::new("process_rss_mb", rss_kb / 1024.0));
            }
            if let Some(threads) = values.get("THREADS").filter(|v| **v > 0.0) {
                samples.push(Sample::new("thread_count", *threads));
            }
            if let Some(fds) = values.get("FDS") {
                samples.push(Sample::new("open_fds", *fds));
            }
            if let Some(ticks) = values.get("CPU_TICKS") {
                let now = Instant::now();
                let key = format!("{}|proc_cpu_ticks", resource.id);
                let prev = {
                    let mut state = self.state.lock().unwrap();
                    state.last_raw.insert(key, (*ticks, now))
                };
                if let Some((prev_ticks, prev_at)) = prev {
                    let elapsed = now.duration_since(prev_at).as_secs_f64();
                    if elapsed >= 1.0 && *ticks >= prev_ticks {
                        samples.push(Sample::new(
                            "process_cpu_pct",
                            (*ticks - prev_ticks) / elapsed,
                        ));
                    }
                }
            }
        }
        Ok(samples)
    }

    fn param(&self, resource: &OpsResourcePo, key: &str) -> Option<String> {
        serde_json::from_str::<serde_json::Value>(&resource.params_json)
            .ok()
            .and_then(|v| v.get(key).and_then(|x| x.as_str()).map(str::to_string))
            .filter(|v| !v.trim().is_empty())
    }

    /// 解密连接凭证（明文只在内存中用于本次连接）
    fn credential(&self, resource: &OpsResourcePo) -> Option<String> {
        let encrypted = resource.credential.as_ref().filter(|c| !c.trim().is_empty())?;
        match credential_crypto::decrypt(&self.data_dir, encrypted) {
            Ok(plain) => Some(plain),
            Err(e) => {
                tracing::warn!(resource_id = %resource.id, error = %e, "[ops] 资源凭证解密失败");
                None
            }
        }
    }

    // ───────────────────────── Redis ─────────────────────────

    async fn collect_redis(&self, resource: &OpsResourcePo) -> Result<Vec<Sample>, String> {
        let (host, port) = split_address(&resource.address, Some(6379))?;
        let db_index = self.param(resource, "database").unwrap_or_else(|| "0".into());
        let use_tls = self.param(resource, "tls").map(|v| v == "true").unwrap_or(false);
        let credential = self.credential(resource);
        let scheme = if use_tls { "rediss" } else { "redis" };
        let url = match credential.as_deref() {
            Some(cred) if cred.contains(':') => {
                let (user, pass) = cred.split_once(':').unwrap();
                format!("{scheme}://{user}:{pass}@{host}:{port}/{db_index}")
            }
            Some(pass) => format!("{scheme}://:{pass}@{host}:{port}/{db_index}"),
            None => format!("{scheme}://{host}:{port}/{db_index}"),
        };
        let client = redis::Client::open(url).map_err(|e| format!("构造 Redis 连接失败: {e}"))?;
        let mut conn = client
            .get_multiplexed_async_connection()
            .await
            .map_err(|e| format!("Redis 连接失败: {e}"))?;
        let info: String = redis::cmd("INFO")
            .query_async(&mut conn)
            .await
            .map_err(|e| format!("Redis INFO 执行失败: {e}"))?;
        let map = parse_info(&info);
        let mut samples = vec![Sample::new("probe_up", 1.0)];
        let used = num(&map, "used_memory");
        let maxmemory = num(&map, "maxmemory");
        let system_memory = num(&map, "total_system_memory");
        let limit = if maxmemory > 0.0 { maxmemory } else { system_memory };
        if used > 0.0 && limit > 0.0 {
            samples.push(Sample::new("used_memory_pct", used / limit * 100.0));
        }
        if let Some(v) = opt_num(&map, "connected_clients") {
            samples.push(Sample::new("connected_clients", v));
        }
        let hits = opt_num(&map, "keyspace_hits").unwrap_or(0.0);
        let misses = opt_num(&map, "keyspace_misses").unwrap_or(0.0);
        if hits + misses > 0.0 {
            samples.push(Sample::new("hit_rate_pct", hits / (hits + misses) * 100.0));
        }
        if let Some(v) = opt_num(&map, "instantaneous_ops_per_sec") {
            samples.push(Sample::new("ops_per_sec", v));
        }
        if let Some(raw) = opt_num(&map, "evicted_keys") {
            if let Some(rate) = self.rate(&resource.id, "evicted_keys", raw) {
                samples.push(Sample::new("evicted_per_sec", rate));
            }
        }
        if let Some(v) = opt_num(&map, "rejected_connections") {
            samples.push(Sample::new("rejected_connections", v));
        }
        if let Some(v) = opt_num(&map, "blocked_clients") {
            samples.push(Sample::new("blocked_clients", v));
        }
        if let Some(saved_at) = opt_num(&map, "rdb_last_save_time") {
            let now = chrono::Utc::now().timestamp() as f64;
            samples.push(Sample::new("rdb_last_save_age_sec", (now - saved_at).max(0.0)));
        }
        if let Some(v) = opt_num(&map, "mem_fragmentation_ratio") {
            samples.push(Sample::new("fragmentation_ratio", v));
        }
        Ok(samples)
    }

    // ───────────────────────── RabbitMQ ─────────────────────────

    async fn collect_rabbitmq(&self, resource: &OpsResourcePo) -> Result<Vec<Sample>, String> {
        let base = self.base_url(resource, 15672);
        let credential = self.credential(resource);
        let url = format!("{base}/api/overview");
        let body = self.http_get_json(&url, credential.as_deref()).await?;
        let mut samples = vec![Sample::new("probe_up", 1.0)];
        let queue_totals = body.get("queue_totals");
        push_json(
            &mut samples,
            queue_totals,
            &["/messages_ready"],
            "queues_ready_messages",
        );
        push_json(
            &mut samples,
            queue_totals,
            &["/messages_unacknowledged"],
            "messages_unacked",
        );
        push_json(
            &mut samples,
            body.get("message_stats").and_then(|v| v.get("publish_details")),
            &["/rate"],
            "publish_per_sec",
        );
        push_json(
            &mut samples,
            body.get("message_stats").and_then(|v| v.get("deliver_get_details")),
            &["/rate"],
            "deliver_per_sec",
        );
        push_json(&mut samples, body.get("object_totals"), &["/consumers"], "consumers");
        push_json(&mut samples, body.get("object_totals"), &["/connections"], "connections");
        if let Some(partitions) = body.get("partitions").and_then(|v| v.as_array()) {
            samples.push(Sample::new("partitions", partitions.len() as f64));
        }
        let mem_used = body.get("mem_used").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let mem_limit = body
            .get("mem_limit")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        if mem_limit > 0.0 {
            samples.push(Sample::new("memory_used_pct", mem_used / mem_limit * 100.0));
        }
        Ok(samples)
    }

    // ───────────────────────── Elasticsearch ─────────────────────────

    async fn collect_elasticsearch(&self, resource: &OpsResourcePo) -> Result<Vec<Sample>, String> {
        let base = self.base_url(resource, 9200);
        let credential = self.credential(resource);
        let health = self
            .http_get_json(&format!("{base}/_cluster/health"), credential.as_deref())
            .await?;
        let mut samples = vec![Sample::new("probe_up", 1.0)];
        let status = health
            .get("status")
            .and_then(|v| v.as_str())
            .unwrap_or("red");
        let code = match status {
            "green" => 0.0,
            "yellow" => 1.0,
            _ => 2.0,
        };
        samples.push(Sample::new("cluster_status_code", code));
        if let Some(v) = health.get("unassigned_shards").and_then(|v| v.as_f64()) {
            samples.push(Sample::new("unassigned_shards", v));
        }
        if let Some(v) = health.get("relocating_shards").and_then(|v| v.as_f64()) {
            samples.push(Sample::new("relocating_shards", v));
        }
        if let Some(v) = health
            .get("active_shards_percent_as_number")
            .and_then(|v| v.as_f64())
        {
            samples.push(Sample::new("active_shards_percent", v));
        }
        // 节点统计：堆使用率、磁盘水位、查询/写入速率、平均查询耗时
        let stats = self
            .http_get_json(
                &format!("{base}/_nodes/stats/jvm,fs,indices"),
                credential.as_deref(),
            )
            .await?;
        if let Some(nodes) = stats.get("nodes").and_then(|v| v.as_object()) {
            let mut heap_used = 0.0;
            let mut heap_max = 0.0;
            let mut disk_total = 0.0;
            let mut disk_available = 0.0;
            let mut query_total = 0.0;
            let mut query_time = 0.0;
            let mut index_total = 0.0;
            for node in nodes.values() {
                heap_used += node
                    .pointer("/jvm/mem/heap_used_in_bytes")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);
                heap_max += node
                    .pointer("/jvm/mem/heap_max_in_bytes")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);
                disk_total += node
                    .pointer("/fs/total/total_in_bytes")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);
                disk_available += node
                    .pointer("/fs/total/available_in_bytes")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);
                query_total += node
                    .pointer("/indices/search/query_total")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);
                query_time += node
                    .pointer("/indices/search/query_time_in_millis")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);
                index_total += node
                    .pointer("/indices/indexing/index_total")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);
            }
            if heap_max > 0.0 {
                samples.push(Sample::new("jvm_heap_used_pct", heap_used / heap_max * 100.0));
            }
            if disk_total > 0.0 {
                samples.push(Sample::new(
                    "disk_used_pct",
                    (disk_total - disk_available) / disk_total * 100.0,
                ));
            }
            if let Some(rate) = self.rate(&resource.id, "es_query_total", query_total) {
                samples.push(Sample::new("search_rate_per_sec", rate));
            }
            if let Some(rate) = self.rate(&resource.id, "es_index_total", index_total) {
                samples.push(Sample::new("indexing_rate_per_sec", rate));
            }
            if query_total > 0.0 {
                samples.push(Sample::new("search_latency_ms", query_time / query_total));
            }
        }
        Ok(samples)
    }

    // ───────────────────────── ZooKeeper ─────────────────────────

    async fn collect_zookeeper(&self, resource: &OpsResourcePo) -> Result<Vec<Sample>, String> {
        let (host, port) = split_address(&resource.address, Some(2181))?;
        let timeout_secs = self.cfg_u64("opsResourceCollectTimeoutSec", 10).await.clamp(3, 60);
        let raw = tokio::time::timeout(
            Duration::from_secs(timeout_secs),
            zk_four_letter(&host, port as u16, "mntr"),
        )
        .await
        .map_err(|_| format!("ZooKeeper mntr 超时（{host}:{port}）"))??;
        let map: HashMap<String, String> = raw
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
            .collect();
        let mut samples = vec![Sample::new("probe_up", 1.0)];
        for (zk_key, metric_key) in [
            ("zk_avg_latency", "avg_latency_ms"),
            ("zk_max_latency", "max_latency_ms"),
            ("zk_outstanding_requests", "outstanding_requests"),
            ("zk_znode_count", "znode_count"),
            ("zk_watch_count", "watch_count"),
            ("zk_num_alive_connections", "connections"),
            ("zk_open_file_descriptor_count", "open_file_count"),
        ] {
            if let Some(v) = map.get(zk_key).and_then(|v| v.parse::<f64>().ok()) {
                samples.push(Sample::new(metric_key, v));
            }
        }
        if let Some(state) = map.get("zk_server_state") {
            samples.push(Sample::new(
                "leader_count",
                if state == "leader" { 1.0 } else { 0.0 },
            ));
        }
        Ok(samples)
    }

    // ───────────────────────── etcd ─────────────────────────

    async fn collect_etcd(&self, resource: &OpsResourcePo) -> Result<Vec<Sample>, String> {
        let base = self.base_url(resource, 2379);
        let credential = self.credential(resource);
        let mut samples = Vec::new();
        // /metrics 在部分部署被关闭，失败时回退 /health 仅给可达性
        match self
            .http_get_text(&format!("{base}/metrics"), credential.as_deref())
            .await
        {
            Ok(text) => {
                samples.push(Sample::new("probe_up", 1.0));
                if let Some(v) = prom_value(&text, "etcd_server_has_leader", None) {
                    samples.push(Sample::new("has_leader", v));
                }
                if let Some(v) = prom_value(&text, "etcd_mvcc_db_total_size_in_bytes", None) {
                    samples.push(Sample::new("db_size_bytes", v));
                }
                if let (Some(used), Some(quota)) = (
                    prom_value(&text, "etcd_mvcc_db_total_size_in_bytes", None),
                    prom_value(&text, "etcd_server_quota_backend_bytes", None),
                ) {
                    if quota > 0.0 {
                        samples.push(Sample::new("quota_backend_used_pct", used / quota * 100.0));
                    }
                }
                if let Some(v) = prom_value(&text, "etcd_server_proposals_failed_total", None) {
                    samples.push(Sample::new("proposal_fail_total", v));
                }
                if let Some(v) = prom_value(
                    &text,
                    "etcd_disk_wal_fsync_duration_seconds",
                    Some("0.99"),
                ) {
                    samples.push(Sample::new("wal_fsync_duration_p99_ms", v * 1000.0));
                }
                if let Some(v) = prom_value(
                    &text,
                    "etcd_disk_backend_commit_duration_seconds",
                    Some("0.99"),
                ) {
                    samples.push(Sample::new("backend_commit_duration_p99_ms", v * 1000.0));
                }
                if let Some(raw) = prom_value(&text, "grpc_server_started_total", None) {
                    if let Some(rate) = self.rate(&resource.id, "etcd_grpc_started", raw) {
                        samples.push(Sample::new("grpc_requests_per_sec", rate));
                    }
                }
                if let Some(v) = prom_value(&text, "etcd_server_term", None) {
                    samples.push(Sample::new("raft_term", v));
                }
            }
            Err(_) => {
                self.http_probe(&format!("{base}/health")).await?;
                samples.push(Sample::new("probe_up", 1.0));
            }
        }
        Ok(samples)
    }

    // ───────────────────────── MinIO ─────────────────────────

    async fn collect_minio(&self, resource: &OpsResourcePo) -> Result<Vec<Sample>, String> {
        let base = self.base_url(resource, 9000);
        let credential = self.credential(resource);
        let mut samples = vec![Sample::new("probe_up", 1.0)];
        // 集群健康接口（无需认证）
        if let Ok((up, _, latency)) = self.http_probe(&format!("{base}/minio/health/cluster")).await
        {
            samples.push(Sample::new("http_up", up));
            if up > 0.0 {
                samples.push(Sample::new("http_latency_ms", latency));
            }
        }
        // 指标接口需要 Bearer token（MinIO 的 metrics 授权），未配则只做探活
        let Some(token) = credential else {
            return Ok(samples);
        };
        let text = self
            .http_get_text_with_bearer(&format!("{base}/minio/v2/metrics/cluster"), &token)
            .await?;
        let capacity_total = prom_value(&text, "minio_cluster_capacity_usable_total_bytes", None);
        let capacity_free = prom_value(&text, "minio_cluster_capacity_usable_free_bytes", None);
        if let (Some(total), Some(free)) = (capacity_total, capacity_free) {
            if total > 0.0 {
                samples.push(Sample::new(
                    "capacity_used_pct",
                    (total - free) / total * 100.0,
                ));
            }
        }
        // MinIO 2025 版把 cluster_disk_offline 改名 cluster_drive_offline，两个名字都试
        let offline_drives = prom_value(&text, "minio_cluster_drive_offline_total", None)
            .or_else(|| prom_value(&text, "minio_cluster_disk_offline_total", None));
        if let Some(v) = offline_drives {
            samples.push(Sample::new("drives_offline", v));
        }
        if let Some(v) = prom_value(&text, "minio_cluster_nodes_online_total", None) {
            samples.push(Sample::new("nodes_online", v));
        }
        // 对象级 heal 指标在 /minio/v2/metrics/bucket，集群端点只有「修复中的磁盘数」
        if let Some(v) = prom_value(&text, "minio_cluster_health_erasure_set_healing_drives", None) {
            samples.push(Sample::new("healing_drives", v));
        }
        Ok(samples)
    }

    // ───────────────────────── HAProxy ─────────────────────────

    async fn collect_haproxy(&self, resource: &OpsResourcePo) -> Result<Vec<Sample>, String> {
        let base = self.base_url(resource, 8404);
        let credential = self.credential(resource);
        let path = self
            .param(resource, "stats_path")
            .unwrap_or_else(|| "/stats;csv".to_string());
        let http = self
            .http_get_text(&format!("{base}{path}"), credential.as_deref())
            .await;
        match http {
            Ok(text) => parse_haproxy_stats(&text),
            Err(http_err) => {
                // stats 页多为 `listen stats` 绑内网/本机，很多实例只开 unix socket：
                // 直连与 SSH 隧道都拿不到时，走远端命令 `show stat`（socket / 容器）
                if resource.server_id.trim().is_empty() {
                    return Err(http_err);
                }
                match self.ssh_haproxy_stats(&resource.server_id).await {
                    Ok(text) => parse_haproxy_stats(&text)
                        .map_err(|e| format!("{http_err}；SSH 命令取 stats 成功但解析失败：{e}")),
                    Err(ssh_err) => Err(format!("{http_err}；SSH 命令取 stats 失败：{ssh_err}")),
                }
            }
        }
    }

    /// SSH 远端命令取 HAProxy stats CSV
    ///
    /// 端口只绑本机 / 只开 unix socket / 容器内运行时，HTTP 与端口转发都拿不到，
    /// 只能在远端执行 `show stat`。命令为内置固定模板（不拼接任何用户输入），
    /// 依次尝试常见 socket 路径（socat / nc -U）与容器内执行。
    async fn ssh_haproxy_stats(&self, server_id: &str) -> Result<String, String> {
        let result = self
            .ssh_pool
            .exec(server_id, HAPROXY_REMOTE_STATS_CMD, None)
            .await
            .map_err(|e| e.to_string())?;
        if result.exit_code == 0 && result.stdout.contains("pxname") {
            return Ok(result.stdout);
        }
        let stderr = result.stderr.trim();
        Err(if stderr.is_empty() {
            format!("命令退出码 {}，无 stats 输出", result.exit_code)
        } else {
            stderr.chars().take(300).collect::<String>()
        })
    }

    // ───────────────────────── 通用 HTTP / 应用 ─────────────────────────


    // ───────────────────────── 监控组件 / Sentinel / Java 应用 ─────────────────────────

    /// Prometheus exporter 健康采集：只看端点是否正常，不落业务指标
    async fn collect_exporter(&self, resource: &OpsResourcePo) -> Result<Vec<Sample>, String> {
        let url = self.probe_url(resource, "/metrics");
        let started = Instant::now();
        let resp = self
            .http
            .get(&url)
            .timeout(Duration::from_secs(10))
            .send()
            .await
            .map_err(|e| format!("抓取 {url} 失败: {e}"))?;
        let status = resp.status().as_u16() as i64;
        let body = resp
            .text()
            .await
            .map_err(|e| format!("读取 {url} 响应失败: {e}"))?;
        let latency = started.elapsed().as_millis() as f64;
        let bytes = body.len() as f64;
        // 至少有一条「指标 值」样本，且不是错误页/空页面
        let samples_total = body
            .lines()
            .filter(|line| {
                let line = line.trim();
                !line.is_empty() && !line.starts_with('#') && line.contains(' ')
            })
            .count() as f64;
        let ok = (200..400).contains(&status) && samples_total > 0.0;
        Ok(vec![
            Sample::new("exporter_up", if ok { 1.0 } else { 0.0 }),
            Sample::new("http_status_code", status as f64),
            Sample::new("scrape_latency_ms", latency),
            Sample::new("scrape_bytes", bytes),
            Sample::new("samples_total", samples_total),
            Sample::new("probe_up", 1.0),
        ])
    }

    /// Redis Sentinel：INFO + SENTINEL MASTERS / REPLICAS，统计主库与下线状态
    async fn collect_redis_sentinel(&self, resource: &OpsResourcePo) -> Result<Vec<Sample>, String> {
        let (host, port) = split_address(&resource.address, Some(26379))?;
        let use_tls = self.param(resource, "tls").map(|v| v == "true").unwrap_or(false);
        let credential = self.credential(resource);
        let scheme = if use_tls { "rediss" } else { "redis" };
        let url = match credential.as_deref() {
            Some(cred) if cred.contains(':') => {
                let (user, pass) = cred.split_once(':').unwrap();
                format!("{scheme}://{user}:{pass}@{host}:{port}/0")
            }
            Some(pass) => format!("{scheme}://:{pass}@{host}:{port}/0"),
            None => format!("{scheme}://{host}:{port}/0"),
        };
        let client = redis::Client::open(url).map_err(|e| format!("构造 Sentinel 连接失败: {e}"))?;
        let mut conn = client
            .get_multiplexed_async_connection()
            .await
            .map_err(|e| format!("Sentinel 连接失败: {e}"))?;
        let masters: redis::Value = redis::cmd("SENTINEL")
            .arg("MASTERS")
            .query_async(&mut conn)
            .await
            .map_err(|e| format!("SENTINEL MASTERS 执行失败: {e}"))?;
        let master_list = redis_array(&masters);
        let mut s_down = 0.0;
        let mut o_down = 0.0;
        let mut replicas = 0.0;
        for master in &master_list {
            let pairs = redis_pairs(master);
            let name = pairs
                .iter()
                .find(|(k, _)| k == "name")
                .map(|(_, v)| v.clone())
                .unwrap_or_default();
            let flags = pairs
                .iter()
                .find(|(k, _)| k == "flags")
                .map(|(_, v)| v.clone())
                .unwrap_or_default();
            if flags.contains("s_down") {
                s_down += 1.0;
            }
            if flags.contains("o_down") {
                o_down += 1.0;
            }
            if !name.is_empty() {
                if let Ok(value) = redis::cmd("SENTINEL")
                    .arg("REPLICAS")
                    .arg(&name)
                    .query_async::<redis::Value>(&mut conn)
                    .await
                {
                    replicas += redis_array(&value).len() as f64;
                }
            }
        }
        Ok(vec![
            Sample::new("sentinel_masters", master_list.len() as f64),
            Sample::new("sentinel_replicas", replicas),
            Sample::new("sentinel_s_down", s_down),
            Sample::new("sentinel_o_down", o_down),
            Sample::new("probe_up", 1.0),
        ])
    }

    /// Java 应用：依次尝试 actuator/prometheus、actuator/health、/metrics、/
    /// Java 应用的探活地址（按优先级）：
    /// 1. 用户配置的探活 URL（完整 `http(s)://` 地址，或与地址拼起来的路径）；
    /// 2. `params.actuator_path` 前缀（默认 `/actuator`）；
    /// 3. actuator/prometheus、actuator/health、/metrics、/ 兜底。
    fn java_probe_urls(&self, resource: &OpsResourcePo) -> Vec<String> {
        let base = self.base_url(resource, 8080);
        java_probe_urls_for(
            &base,
            resource.probe_url.as_deref(),
            self.param(resource, "actuator_path").as_deref(),
        )
    }

    async fn collect_java_app(&self, resource: &OpsResourcePo) -> Result<Vec<Sample>, String> {
        let urls = self.java_probe_urls(resource);
        let mut last_error = String::new();
        // 端口上的 HTTP 响应（哪怕是 404）：说明进程存活，只是没开 actuator
        let mut last_http: Option<(i64, f64)> = None;
        for url in urls {
            let started = Instant::now();
            let resp = match self.http.get(&url).timeout(Duration::from_secs(8)).send().await {
                Ok(resp) => resp,
                Err(e) => {
                    last_error = format!("{url} 请求失败: {e}");
                    continue;
                }
            };
            let status = resp.status().as_u16() as i64;
            if !(200..400).contains(&status) {
                last_http = Some((status, started.elapsed().as_millis() as f64));
                last_error = format!("{url} 返回 {status}");
                continue;
            }
            let body = resp.text().await.unwrap_or_default();
            let latency = started.elapsed().as_millis() as f64;
            let mut samples = vec![
                Sample::new("java_up", 1.0),
                Sample::new("http_status_code", status as f64),
                Sample::new("http_latency_ms", latency),
                Sample::new("probe_up", 1.0),
            ];
            if url.ends_with("/prometheus") {
                if let Some(pct) = parse_prometheus_heap_pct(&body) {
                    samples.push(Sample::new("jvm_heap_pct", pct));
                }
                if let Some(count) = parse_prometheus_metric_sum(&body, "jvm_gc_pause_seconds_count") {
                    samples.push(Sample::new("jvm_gc_count", count));
                }
            }
            return Ok(samples);
        }
        // 所有候选路径都是 4xx/5xx 但拿到了 HTTP 响应：应用存活、端口正常，
        // 没有 actuator 就只给存活/状态码/耗时三项（避免整条资源长期红点）
        if let Some((status, latency)) = last_http {
            return Ok(vec![
                Sample::new("java_up", 1.0),
                Sample::new("http_status_code", status as f64),
                Sample::new("http_latency_ms", latency),
                Sample::new("probe_up", 1.0),
            ]);
        }
        Err(format!(
            "Java 应用端口可达，但未发现可采集端点（已尝试探活 URL、actuator/prometheus、actuator/health、/metrics、/）：{last_error}"
        ))
    }

    async fn collect_generic_http(&self, resource: &OpsResourcePo) -> Result<Vec<Sample>, String> {
        let url = self.probe_url(resource, "/");
        let (up, status, latency) = self.http_probe(&url).await?;
        let mut samples = vec![
            Sample::new("http_up", up),
            Sample::new("http_status_code", status as f64),
            Sample::new("http_latency_ms", latency),
        ];
        samples.push(Sample::new("probe_up", up));
        Ok(samples)
    }

    /// 应用：自身健康探测 + 成员实例状态聚合
    async fn collect_app(&self, resource: &OpsResourcePo) -> Result<Vec<Sample>, String> {
        let members = self
            .resource_mapper
            .select_by_app(&resource.id)
            .await
            .map_err(|e| format!("查询应用成员失败: {e}"))?;
        let mut samples = Vec::new();
        if let Some(url) = resource.probe_url.as_ref().filter(|u| !u.trim().is_empty()) {
            let (up, status, latency) = self.http_probe(url).await?;
            samples.push(Sample::new("http_up", up));
            samples.push(Sample::new("http_status_code", status as f64));
            samples.push(Sample::new("http_latency_ms", latency));
        }
        let offline = members.iter().filter(|m| m.status == "offline").count() as f64;
        let warning = members.iter().filter(|m| m.status == "warning").count() as f64;
        samples.push(Sample::new("members_total", members.len() as f64));
        samples.push(Sample::new("members_offline", offline));
        samples.push(Sample::new("members_warning", warning));
        if members.is_empty() && samples.len() <= 1 {
            return Err("应用未绑定任何实例，且未配置健康检查地址".to_string());
        }
        samples.push(Sample::new("probe_up", 1.0));
        Ok(samples)
    }

    fn base_url(&self, resource: &OpsResourcePo, default_port: u16) -> String {
        if resource.address.starts_with("http://") || resource.address.starts_with("https://") {
            return resource.address.trim_end_matches('/').to_string();
        }
        let use_tls = self.param(resource, "use_tls").map(|v| v == "true").unwrap_or(false);
        let scheme = if use_tls { "https" } else { "http" };
        let address = if resource.address.contains(':') || resource.address.contains('/') {
            resource.address.trim_end_matches('/').to_string()
        } else {
            format!("{}:{}", resource.address, default_port)
        };
        format!("{scheme}://{address}")
    }

    fn probe_url(&self, resource: &OpsResourcePo, default_path: &str) -> String {
        if let Some(url) = resource.probe_url.as_ref().filter(|u| !u.trim().is_empty()) {
            if url.starts_with("http") {
                return url.clone();
            }
            let base = self.base_url(resource, 80);
            return format!("{base}{url}");
        }
        let path = self
            .param(resource, "path")
            .unwrap_or_else(|| default_path.to_string());
        format!("{}{}", self.base_url(resource, 80), path)
    }

    // ───────────────────────── HTTP 辅助 ─────────────────────────

    fn with_auth(
        &self,
        builder: reqwest::RequestBuilder,
        credential: Option<&str>,
    ) -> reqwest::RequestBuilder {
        match credential {
            Some(cred) if cred.contains(':') => {
                let (user, pass) = cred.split_once(':').unwrap();
                builder.basic_auth(user, Some(pass))
            }
            Some(token) => builder.bearer_auth(token),
            None => builder,
        }
    }

    async fn http_get_json(
        &self,
        url: &str,
        credential: Option<&str>,
    ) -> Result<serde_json::Value, String> {
        let resp = self
            .with_auth(self.http.get(url), credential)
            .send()
            .await
            .map_err(|e| format!("HTTP 请求失败（{url}）：{e}"))?;
        if !resp.status().is_success() {
            return Err(format!(
                "HTTP 返回异常（{url}）：{}",
                resp.status().as_u16()
            ));
        }
        resp.json::<serde_json::Value>()
            .await
            .map_err(|e| format!("解析 JSON 失败（{url}）：{e}"))
    }

    async fn http_get_text(&self, url: &str, credential: Option<&str>) -> Result<String, String> {
        let resp = self
            .with_auth(self.http.get(url), credential)
            .send()
            .await
            .map_err(|e| format!("HTTP 请求失败（{url}）：{e}"))?;
        if !resp.status().is_success() {
            return Err(format!(
                "HTTP 返回异常（{url}）：{}",
                resp.status().as_u16()
            ));
        }
        resp.text().await.map_err(|e| format!("读取响应失败（{url}）：{e}"))
    }

    async fn http_get_text_with_bearer(&self, url: &str, token: &str) -> Result<String, String> {
        let resp = self
            .http
            .get(url)
            .bearer_auth(token)
            .send()
            .await
            .map_err(|e| format!("HTTP 请求失败（{url}）：{e}"))?;
        if !resp.status().is_success() {
            return Err(format!(
                "HTTP 返回异常（{url}）：{}",
                resp.status().as_u16()
            ));
        }
        resp.text().await.map_err(|e| format!("读取响应失败（{url}）：{e}"))
    }

    // ───────────────────────── 速率计算 ─────────────────────────

    /// 累计计数器 → 每秒速率；首次采样返回 None（不下发该指标，避免首轮出现 0 假值）
    fn rate(&self, resource_id: &str, metric_key: &str, raw: f64) -> Option<f64> {
        let key = format!("{resource_id}|{metric_key}");
        let now = Instant::now();
        let mut state = self.state.lock().unwrap();
        let result = state.last_raw.get(&key).and_then(|(prev, at)| {
            if raw < *prev {
                return None; // 计数器重置（实例重启）
            }
            let elapsed = now.duration_since(*at).as_secs_f64();
            if elapsed < 1.0 {
                return None;
            }
            Some((raw - *prev) / elapsed)
        });
        state.last_raw.insert(key, (raw, now));
        result
    }

    // ───────────────────────── 告警判定 ─────────────────────────

    /// 按规则判定；返回是否存在未恢复告警
    async fn evaluate_rules(&self, resource: &OpsResourcePo, samples: &[Sample]) -> bool {
        if !self.cfg_bool("opsResourceAlertEnabled", true).await {
            return false;
        }
        let rules = match self.rule_mapper.select_by_resource(&resource.id).await {
            Ok(rules) => rules,
            Err(e) => {
                tracing::warn!(resource_id = %resource.id, error = %e, "[ops] 查询告警规则失败");
                return false;
            }
        };
        if rules.is_empty() {
            return false;
        }
        let values: HashMap<&str, f64> = samples.iter().map(|s| (s.key.as_str(), s.num)).collect();
        let profile = resource_profile::profile_for(&resource.type_code);
        let mut alerting = false;
        let now = Instant::now();
        for rule in rules {
            if rule.enabled == 0 {
                continue;
            }
            let Some(&value) = values.get(rule.metric_key.as_str()) else {
                continue;
            };
            let level = match_threshold(&rule, value);
            let state_key = format!("{}|{}", resource.id, rule.id);
            let sustained = {
                let mut state = self.state.lock().unwrap();
                match level {
                    Some(_) => {
                        let since = *state.breach_since.entry(state_key.clone()).or_insert(now);
                        now.duration_since(since).as_secs() >= rule.for_secs.max(0) as u64
                    }
                    None => {
                        state.breach_since.remove(&state_key);
                        false
                    }
                }
            };
            let Some(level) = level else {
                // 指标回落：恢复该规则此前产生的告警
                if let Err(e) = self
                    .alert_mapper
                    .resolve_by_entity_rule("resource", &resource.id, &rule.key())
                    .await
                {
                    tracing::warn!(resource_id = %resource.id, error = %e, "[ops] 恢复资源告警失败");
                }
                continue;
            };
            if !sustained {
                continue;
            }
            alerting = true;
            let def = profile.and_then(|p| p.metric(&rule.metric_key));
            let label = def.map(|d| d.label).unwrap_or(rule.metric_key.as_str());
            let unit = def.map(|d| d.unit).unwrap_or("");
            let threshold = if level == "critical" {
                rule.critical.unwrap_or(0.0)
            } else {
                rule.warning.unwrap_or(0.0)
            };
            let message = format!(
                "「{}」{} {} {}，{}阈值 {} {}",
                resource.name,
                label,
                format_num(value, def.map(|d| d.precision).unwrap_or(1)),
                unit,
                if level == "critical" { "超过严重" } else { "超过警告" },
                format_num(threshold, def.map(|d| d.precision).unwrap_or(1)),
                unit
            );
            match self
                .alert_mapper
                .refresh_unresolved_by_entity("resource", &resource.id, &rule.key(), &level, &message)
                .await
            {
                Ok(affected) if affected > 0 => {}
                Ok(_) => {
                    let alert = OpsAlertPo {
                        id: uuid::Uuid::new_v4().to_string(),
                        server_id: resource.id.clone(),
                        entity_type: "resource".to_string(),
                        entity_id: resource.id.clone(),
                        rule_key: rule.key(),
                        level: level.clone(),
                        message: message.clone(),
                        resolved: 0,
                        analyze_status: "pending".to_string(),
                        analysis: None,
                        analyze_quest_id: None,
                        create_time: None,
                        update_time: None,
                        resolved_at: None,
                    };
                    if let Err(e) = self.alert_mapper.insert(&alert).await {
                        tracing::warn!(resource_id = %resource.id, error = %e, "[ops] 写入资源告警失败");
                    } else {
                        self.dispatch_alert(&alert.id, resource, &level, &message);
                    }
                }
                Err(e) => {
                    tracing::warn!(resource_id = %resource.id, error = %e, "[ops] 刷新资源告警失败");
                }
            }
        }
        alerting
    }

    fn dispatch_alert(&self, alert_id: &str, resource: &OpsResourcePo, level: &str, message: &str) {
        let dispatcher = {
            let guard = self.notify_dispatcher.lock().unwrap();
            guard.clone()
        };
        let Some(dispatcher) = dispatcher else {
            return;
        };
        let alert_id = alert_id.to_string();
        let server_id = resource.id.clone();
        let level = level.to_string();
        let title = format!("中间件告警：{}", resource.name);
        let message = message.to_string();
        let triggered_at = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
        tokio::spawn(async move {
            dispatcher
                .dispatch_alert(&alert_id, &server_id, &level, &title, &message, &triggered_at)
                .await;
        });
    }

    // ───────────────────────── 聚合与清理 ─────────────────────────

    /// 小时/日聚合与过期清理（按自然小时/日推进，重复调用幂等）
    async fn tick_aggregates(&self) {
        // 聚合边界必须与明细 create_time 同一时区（UTC），否则小时桶对不上
        let now = chrono::Utc::now();
        let current_hour = now.format("%Y-%m-%d %H:00:00").to_string();
        let yesterday = (now - chrono::Duration::days(1))
            .format("%Y-%m-%d")
            .to_string();
        let previous_hour = (now - chrono::Duration::hours(1))
            .format("%Y-%m-%d %H:00:00")
            .to_string();

        let need_hour = {
            let state = self.state.lock().unwrap();
            state.last_hour.as_deref() != Some(current_hour.as_str())
        };
        if need_hour {
            if let Err(e) = self.metric_mapper.aggregate_hour(&previous_hour).await {
                tracing::warn!(hour = %previous_hour, error = %e, "[ops] 资源指标小时聚合失败");
            }
            let mut state = self.state.lock().unwrap();
            state.last_hour = Some(current_hour);
        }

        let need_day = now.format("%H").to_string() == "00" && {
            let state = self.state.lock().unwrap();
            state.last_day.as_deref() != Some(yesterday.as_str())
        };
        if need_day {
            if let Err(e) = self.metric_mapper.aggregate_day(&yesterday).await {
                tracing::warn!(day = %yesterday, error = %e, "[ops] 资源指标日聚合失败");
            }
            let mut state = self.state.lock().unwrap();
            state.last_day = Some(yesterday);
        }

        let need_cleanup = {
            let state = self.state.lock().unwrap();
            state
                .last_cleanup
                .map(|at| at.elapsed() >= Duration::from_secs(3600))
                .unwrap_or(true)
        };
        if need_cleanup {
            let retention_hours = self.cfg_u64("opsResourceMetricRetentionHours", 24).await.max(1);
            let log_days = self.cfg_u64("opsResourceCollectLogRetentionDays", 7).await.max(1);
            if let Err(e) = self.metric_mapper.cleanup_detail(retention_hours as i64).await {
                tracing::warn!(error = %e, "[ops] 清理资源指标明细失败");
            }
            if let Err(e) = self.metric_mapper.cleanup_collect_logs(log_days as i64).await {
                tracing::warn!(error = %e, "[ops] 清理采集日志失败");
            }
            if let Err(e) = self.metric_mapper.cleanup_aggregates(30, 365).await {
                tracing::warn!(error = %e, "[ops] 清理资源指标聚合失败");
            }
            let mut state = self.state.lock().unwrap();
            state.last_cleanup = Some(Instant::now());
        }
    }
}

// ───────────────────────── 工具函数 ─────────────────────────

fn match_threshold(rule: &crab_storage::OpsResourceAlertRulePo, value: f64) -> Option<String> {
    let cmp = |threshold: Option<f64>| -> bool {
        let Some(threshold) = threshold else {
            return false;
        };
        match rule.op.as_str() {
            "gte" => value >= threshold,
            "gt" => value > threshold,
            "lte" => value <= threshold,
            "lt" => value < threshold,
            "eq" => (value - threshold).abs() < f64::EPSILON,
            "ne" => (value - threshold).abs() >= f64::EPSILON,
            _ => value >= threshold,
        }
    };
    if cmp(rule.critical) {
        Some("critical".to_string())
    } else if cmp(rule.warning) {
        Some("warning".to_string())
    } else {
        None
    }
}

fn format_num(value: f64, precision: u8) -> String {
    let precision = precision.min(4) as usize;
    let text = format!("{value:.precision$}");
    // 去掉无意义的尾随 0（80.00 → 80）
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        text
    }
}

/// 拆分 `host:port`（支持 URL 形式），缺端口时用默认端口
/// Java 应用探活地址（纯函数，便于单测）：
/// 用户配置的探活 URL 优先（完整 http(s) 地址，或与 base 拼起来的路径），
/// 其次 `actuator_path` 前缀（默认 /actuator），最后固定兜底路径。
fn java_probe_urls_for(base: &str, configured: Option<&str>, actuator_path: Option<&str>) -> Vec<String> {
    let mut urls: Vec<String> = Vec::new();
    let mut push = |url: String| {
        let url = url.trim().to_string();
        if !url.is_empty() && !urls.contains(&url) {
            urls.push(url);
        }
    };
    if let Some(configured) = configured.map(str::trim).filter(|url| !url.is_empty()) {
        if configured.starts_with("http://") || configured.starts_with("https://") {
            push(configured.to_string());
        } else {
            let path = if configured.starts_with('/') {
                configured.to_string()
            } else {
                format!("/{configured}")
            };
            push(format!("{base}{path}"));
        }
    }
    if let Some(prefix) = actuator_path
        .map(|value| value.trim().trim_matches('/').to_string())
        .filter(|value| !value.is_empty())
    {
        push(format!("{base}/{prefix}/health"));
        push(format!("{base}/{prefix}/prometheus"));
    }
    for path in ["/actuator/prometheus", "/actuator/health", "/metrics", "/"] {
        push(format!("{base}{path}"));
    }
    urls
}

/// 判断采集失败是否属于「网络连不上」（决定要不要换 SSH 通道重试）
fn is_connectivity_error(err: &str) -> bool {
    const MARKERS: &[&str] = &[
        "error sending request",
        "TCP 连接失败",
        "TCP 连接超时",
        "连接失败",
        "连接超时",
        "Connection refused",
        "Connection reset",
        "No route to host",
        "timed out",
        "timeout",
        "EHOSTUNREACH",
        "ENETUNREACH",
    ];
    MARKERS.iter().any(|marker| err.contains(marker))
}

/// SSH 远端取 HAProxy stats CSV 的命令模板（内置固定脚本，不拼接用户输入）
///
/// 供采集器与自动发现的可达性判断共用：能取到 `pxname` 表头即视为可采集。
pub(crate) const HAPROXY_REMOTE_STATS_CMD: &str = r#"
emit_unix() {
  if command -v socat >/dev/null 2>&1; then
    echo "show stat" | socat - UNIX-CONNECT:"$1" 2>/dev/null
  elif command -v nc >/dev/null 2>&1; then
    echo "show stat" | nc -U "$1" 2>/dev/null
  else
    return 1
  fi
}

emit_tcp() {
  h=${1%:*}; p=${1##*:}
  [ "$h" = "$1" ] && h=127.0.0.1
  if command -v socat >/dev/null 2>&1; then
    echo "show stat" | socat - TCP:"$h":"$p" 2>/dev/null
  elif command -v nc >/dev/null 2>&1; then
    echo "show stat" | nc -w 2 "$h" "$p" 2>/dev/null
  else
    return 1
  fi
}

try_endpoint() {
  ep=$1
  case "$ep" in
    /*) [ -S "$ep" ] && emit_unix "$ep" ;;
    *:*|*@*) ep=$(printf '%s' "$ep" | sed 's/^ipv4@//;s/^ipv6@//'); emit_tcp "$ep" ;;
    *) return 1 ;;
  esac
}

# 1) 常见默认 socket 路径
for s in /var/run/haproxy.sock /var/run/haproxy/admin.sock /run/haproxy.sock /run/haproxy/admin.sock /var/run/haproxy/haproxy.sock /tmp/haproxy.sock; do
  out=$(try_endpoint "$s") && [ -n "$out" ] && { printf '%s\n' "$out"; exit 0; }
done

# 2) 从配置里找 `stats socket`（支持 unix 路径与 ipv4@host:port / :port 形式）
for cfg in /etc/haproxy/haproxy.cfg /usr/local/etc/haproxy/haproxy.cfg /etc/haproxy/haproxy.conf; do
  [ -f "$cfg" ] || continue
  grep -E '^[[:space:]]*stats[[:space:]]+socket' "$cfg" 2>/dev/null | while read -r _ _ ep _; do
    printf '%s\n' "$ep"
  done
done > /tmp/.axiom_haproxy_eps 2>/dev/null
if [ -s /tmp/.axiom_haproxy_eps ]; then
  while read -r ep; do
    out=$(try_endpoint "$ep") && [ -n "$out" ] && { printf '%s\n' "$out"; rm -f /tmp/.axiom_haproxy_eps; exit 0; }
  done < /tmp/.axiom_haproxy_eps
  rm -f /tmp/.axiom_haproxy_eps
fi

# 3) 容器内运行：找 haproxy 容器，在容器内用常见路径
if command -v docker >/dev/null 2>&1; then
  for c in $(docker ps --format '{{.Names}}' 2>/dev/null); do
    case "$c" in
      *haproxy*|*lb*)
        out=$(docker exec "$c" sh -c 'for s in /var/run/haproxy.sock /var/run/haproxy/admin.sock /run/haproxy.sock /run/haproxy/admin.sock /var/run/haproxy/haproxy.sock /tmp/haproxy.sock; do [ -S "$s" ] || continue; if command -v socat >/dev/null 2>&1; then echo "show stat" | socat - UNIX-CONNECT:"$s" 2>/dev/null; elif command -v nc >/dev/null 2>&1; then echo "show stat" | nc -U "$s" 2>/dev/null; fi; exit 0; done; exit 1' 2>/dev/null)
        [ -n "$out" ] && { printf '%s\n' "$out"; exit 0; }
        ;;
    esac
  done
fi

echo "未找到可用的 HAProxy stats 端点：请确认已配置 \"stats socket /var/run/haproxy.sock\" 或 http stats 监听（可参考本类型处置手册）" >&2
exit 1
"#;

/// 把 URL 的 host:port 改写成 `127.0.0.1:<port>`（SSH 通道本地端口），保留 path/query/userinfo
fn rewrite_url_port(raw: &str, local_port: u16) -> String {
    match url::Url::parse(raw.trim()) {
        Ok(mut parsed) => {
            let _ = parsed.set_host(Some("127.0.0.1"));
            let _ = parsed.set_port(Some(local_port));
            parsed.to_string()
        }
        Err(_) => format!("http://127.0.0.1:{local_port}"),
    }
}

pub fn split_address(address: &str, default_port: Option<u16>) -> Result<(String, i64), String> {
    let raw = address.trim();
    if raw.is_empty() {
        return Err("资源地址为空".to_string());
    }
    let without_scheme = raw
        .trim_start_matches("http://")
        .trim_start_matches("https://")
        .trim_start_matches("redis://")
        .trim_start_matches("rediss://")
        .split('/')
        .next()
        .unwrap_or(raw);
    // 去掉可能的凭据段
    let host_port = without_scheme.rsplit('@').next().unwrap_or(without_scheme);
    match host_port.rsplit_once(':') {
        Some((host, port)) if !host.is_empty() => {
            let port = port
                .parse::<i64>()
                .map_err(|_| format!("端口不是数字：{address}"))?;
            if !(1..=65535).contains(&port) {
                return Err(format!("端口超出范围：{address}"));
            }
            Ok((host.to_string(), port))
        }
        _ => match default_port {
            Some(port) => Ok((host_port.to_string(), port as i64)),
            None => Err(format!("地址缺少端口：{address}")),
        },
    }
}

fn parse_port(address: &str) -> Option<i64> {
    split_address(address, None).ok().map(|(_, port)| port)
}

/// 解析 HAProxy stats CSV（`/stats;csv` 与 unix socket `show stat` 输出同格式）
fn parse_haproxy_stats(text: &str) -> Result<Vec<Sample>, String> {
    let mut lines = text.lines();
    let Some(header) = lines.next() else {
        return Err("HAProxy stats 返回为空".to_string());
    };
    let cols: Vec<&str> = header
        .trim_start_matches('#')
        .split(',')
        .map(str::trim)
        .collect();
    let idx = |name: &str| cols.iter().position(|c| *c == name);
    let mut sessions = 0.0;
    let mut qps = 0.0;
    let mut hrsp_5xx = 0.0;
    let mut req_tot = 0.0;
    let mut rtime_sum = 0.0;
    let mut rtime_count = 0.0;
    let mut queue = 0.0;
    let mut px_with_servers: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut backend_status: Vec<(String, String)> = Vec::new();
    for line in lines {
        let fields: Vec<&str> = line.split(',').map(str::trim).collect();
        let get = |name: &str| -> Option<&str> { idx(name).and_then(|i| fields.get(i).copied()) };
        let svname = get("svname").unwrap_or("");
        let pxname = get("pxname").unwrap_or("");
        if pxname == "stats" {
            continue;
        }
        if svname == "BACKEND" {
            backend_status.push((pxname.to_string(), get("status").unwrap_or("").to_string()));
            if let Some(rtime) = get("rtime").and_then(|v| v.parse::<f64>().ok()) {
                if rtime >= 0.0 {
                    rtime_sum += rtime;
                    rtime_count += 1.0;
                }
            }
            continue;
        }
        if svname == "FRONTEND" {
            sessions += get("scur").and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
            qps += get("req_rate").and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
            hrsp_5xx += get("hrsp_5xx").and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
            req_tot += get("req_tot").and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
            queue += get("qcur").and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
            continue;
        }
        if !pxname.is_empty() {
            px_with_servers.insert(pxname.to_string());
        }
    }
    let mut backends_up = 0.0;
    let mut backends_down = 0.0;
    for (pxname, status) in backend_status {
        if !px_with_servers.contains(&pxname) {
            continue;
        }
        match status.as_str() {
            "UP" => backends_up += 1.0,
            "DOWN" => backends_down += 1.0,
            _ => {}
        }
    }
    let mut samples = vec![
        Sample::new("probe_up", 1.0),
        Sample::new("backend_up_count", backends_up),
        Sample::new("backend_down_count", backends_down),
        Sample::new("current_sessions", sessions),
        Sample::new("qps", qps),
        Sample::new("queue_size", queue),
    ];
    if req_tot > 0.0 {
        samples.push(Sample::new("http_5xx_rate_pct", hrsp_5xx / req_tot * 100.0));
    }
    if rtime_count > 0.0 {
        samples.push(Sample::new("response_time_ms", rtime_sum / rtime_count));
    }
    Ok(samples)
}

/// 目录白名单（防止 SSH 命令注入）：仅允许字母数字与 `/_.-`
fn sanitize_path(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '.' | '-'))
        .take(200)
        .collect()
}


fn redis_string(value: &redis::Value) -> Option<String> {
    match value {
        redis::Value::BulkString(bytes) => Some(String::from_utf8_lossy(bytes).to_string()),
        redis::Value::SimpleString(text) => Some(text.clone()),
        redis::Value::Int(number) => Some(number.to_string()),
        redis::Value::Double(number) => Some(number.to_string()),
        redis::Value::Boolean(flag) => Some(flag.to_string()),
        _ => None,
    }
}

fn redis_array(value: &redis::Value) -> Vec<&redis::Value> {
    match value {
        redis::Value::Array(items) | redis::Value::Set(items) => items.iter().collect(),
        _ => Vec::new(),
    }
}

/// RESP2/RESP3 的 map 都展开成键值对（RESP2 是扁平数组）
fn redis_pairs(value: &redis::Value) -> Vec<(String, String)> {
    match value {
        redis::Value::Map(entries) => entries
            .iter()
            .filter_map(|(key, val)| Some((redis_string(key)?, redis_string(val)?)))
            .collect(),
        redis::Value::Array(items) => items
            .chunks(2)
            .filter_map(|pair| match pair {
                [key, val] => Some((redis_string(key)?, redis_string(val)?)),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// 解析 Prometheus 文本里的单条样本值（最后一个空格后的数字）
fn prometheus_line_value(line: &str) -> Option<f64> {
    line.rsplit_once(' ')?.1.trim().parse::<f64>().ok()
}

/// 指名指标的样本值求和（忽略 label 维度）
fn parse_prometheus_metric_sum(text: &str, metric: &str) -> Option<f64> {
    let prefix_brace = format!("{metric}{{");
    let prefix_space = format!("{metric} ");
    let mut found = false;
    let mut sum = 0.0;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        if line.starts_with(&prefix_brace) || line.starts_with(&prefix_space) {
            if let Some(value) = prometheus_line_value(line) {
                found = true;
                sum += value;
            }
        }
    }
    found.then_some(sum)
}

/// JVM 堆使用率（%）：jvm_memory_used_bytes{area="heap"} / jvm_memory_max_bytes{area="heap"}
fn parse_prometheus_heap_pct(text: &str) -> Option<f64> {
    let mut used = 0.0;
    let mut max = 0.0;
    let mut used_found = false;
    let mut max_found = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') || !line.contains("area=\"heap\"") {
            continue;
        }
        if line.starts_with("jvm_memory_used_bytes{") {
            if let Some(value) = prometheus_line_value(line) {
                used += value;
                used_found = true;
            }
        } else if line.starts_with("jvm_memory_max_bytes{") {
            if let Some(value) = prometheus_line_value(line) {
                max += value;
                max_found = true;
            }
        }
    }
    if used_found && max_found && max > 0.0 {
        Some(used / max * 100.0)
    } else {
        None
    }
}

fn parse_info(text: &str) -> HashMap<String, String> {
    text.lines()
        .filter(|line| !line.starts_with('#') && line.contains(':'))
        .filter_map(|line| line.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect()
}

fn num(map: &HashMap<String, String>, key: &str) -> f64 {
    opt_num(map, key).unwrap_or(0.0)
}

fn opt_num(map: &HashMap<String, String>, key: &str) -> Option<f64> {
    map.get(key).and_then(|v| v.parse::<f64>().ok())
}

/// 从 JSON 中按路径取数值（不存在则跳过）
fn push_json(
    samples: &mut Vec<Sample>,
    value: Option<&serde_json::Value>,
    path: &[&str],
    key: &str,
) {
    let mut current = value;
    for segment in path {
        let Some(next) = current.and_then(|v| v.get(segment.trim_start_matches('/'))) else {
            return;
        };
        current = Some(next);
    }
    if let Some(num) = current.and_then(|v| v.as_f64()) {
        samples.push(Sample::new(key, num));
    }
}

/// 从 Prometheus 文本格式取值：`name{...} value` 或 `name value`
fn prom_value(text: &str, name: &str, quantile: Option<&str>) -> Option<f64> {
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (head, value) = line.rsplit_once(char::is_whitespace)?;
        if !head.starts_with(name) {
            continue;
        }
        if let Some(quantile) = quantile {
            if !head.contains(&format!("quantile=\"{quantile}\"")) {
                continue;
            }
        } else if head.starts_with(&format!("{name}{{")) {
            // 带标签的多序列（未指定 quantile 时取第一条，通常为总量或 sum 序列）
        }
        if let Ok(parsed) = value.trim().parse::<f64>() {
            return Some(parsed);
        }
    }
    None
}

/// ZooKeeper 四字命令（mntr / ruok）
async fn zk_four_letter(host: &str, port: u16, cmd: &str) -> Result<String, String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::TcpStream::connect((host, port))
        .await
        .map_err(|e| format!("ZooKeeper 连接失败（{host}:{port}）：{e}"))?;
    stream
        .write_all(cmd.as_bytes())
        .await
        .map_err(|e| format!("ZooKeeper 命令发送失败: {e}"))?;
    let mut buf = Vec::with_capacity(4096);
    stream
        .read_to_end(&mut buf)
        .await
        .map_err(|e| format!("ZooKeeper 响应读取失败: {e}"))?;
    let text = String::from_utf8_lossy(&buf).to_string();
    if text.trim().is_empty() {
        return Err("ZooKeeper 四字命令无响应（确认 4lw.commands.whitelist 已配置）".to_string());
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn java_probe_urls_prefer_configured_url_then_actuator_path() {
        let base = "http://10.0.0.5:8080";
        // 完整 URL 优先，并按顺序保留兜底
        let urls = java_probe_urls_for(base, Some("http://10.0.0.5:8080/actuator/health"), None);
        assert_eq!(urls[0], "http://10.0.0.5:8080/actuator/health");
        assert_eq!(urls.len(), 4, "配置地址与兜底重复时去重：{urls:?}");

        // 只填路径时与地址拼接，重复的兜底路径会去重
        let urls = java_probe_urls_for(base, Some("/actuator/health"), None);
        assert_eq!(urls[0], "http://10.0.0.5:8080/actuator/health");
        assert_eq!(
            urls.iter().filter(|u| *u == "http://10.0.0.5:8080/actuator/health").count(),
            1
        );
        // 没写前导斜杠也能拼对
        let urls = java_probe_urls_for(base, Some("health"), None);
        assert_eq!(urls[0], "http://10.0.0.5:8080/health");

        // actuator_path 前缀在兜底前插入
        let urls = java_probe_urls_for(base, None, Some("manage"));
        assert_eq!(urls[0], "http://10.0.0.5:8080/manage/health");
        assert_eq!(urls[1], "http://10.0.0.5:8080/manage/prometheus");
        assert_eq!(urls[2], "http://10.0.0.5:8080/actuator/prometheus");

        // 什么都不配就是默认 actuator 顺序
        let urls = java_probe_urls_for(base, None, None);
        assert_eq!(
            urls,
            vec![
                "http://10.0.0.5:8080/actuator/prometheus",
                "http://10.0.0.5:8080/actuator/health",
                "http://10.0.0.5:8080/metrics",
                "http://10.0.0.5:8080/",
            ]
        );
    }

    #[test]
    fn split_address_handles_forms() {
        assert_eq!(
            split_address("10.0.0.5:6379", None).unwrap(),
            ("10.0.0.5".to_string(), 6379)
        );
        assert_eq!(
            split_address("http://10.0.0.5:9200/_cluster/health", None).unwrap(),
            ("10.0.0.5".to_string(), 9200)
        );
        assert_eq!(
            split_address("redis://user:pass@10.0.0.5:6379/0", None).unwrap(),
            ("10.0.0.5".to_string(), 6379)
        );
        assert_eq!(
            split_address("10.0.0.5", Some(6379)).unwrap(),
            ("10.0.0.5".to_string(), 6379)
        );
        assert!(split_address("", None).is_err());
        assert!(split_address("10.0.0.5:99999", None).is_err());
        assert!(split_address("10.0.0.5:abc", None).is_err());
    }

    #[test]
    fn sanitize_path_rejects_injection() {
        // 只保留字母数字与 / . _ -，注入字符（; 空格 括号 反引号 等）全部剥掉；
        // 路径随后仍以单引号包裹拼进 df 命令，剥字符是第二层防御。
        let sanitized = sanitize_path("/data/kafka; rm -rf /");
        assert!(!sanitized.contains(';'), "不得保留分号: {sanitized}");
        assert!(!sanitized.contains(' '), "不得保留空格: {sanitized}");
        assert_eq!(sanitized, "/data/kafkarm-rf/");
        assert_eq!(sanitize_path("/data/minio"), "/data/minio");
        assert_eq!(sanitize_path("$(reboot)"), "reboot");
    }

    #[test]
    fn prom_value_parses_text_and_quantile() {
        let text = "# HELP x\n\
                    etcd_server_has_leader 1\n\
                    etcd_mvcc_db_total_size_in_bytes 1.024e+09\n\
                    etcd_disk_wal_fsync_duration_seconds{quantile=\"0.99\"} 0.0123\n\
                    etcd_disk_wal_fsync_duration_seconds{quantile=\"0.5\"} 0.001\n";
        assert_eq!(prom_value(text, "etcd_server_has_leader", None), Some(1.0));
        assert_eq!(
            prom_value(text, "etcd_disk_wal_fsync_duration_seconds", Some("0.99")),
            Some(0.0123)
        );
        assert_eq!(prom_value(text, "missing_metric", None), None);
    }

    #[test]
    fn info_parsing_and_numbers() {
        let map = parse_info("# Server\r\nredis_version:7.2.0\r\nused_memory:1048576\r\nmaxmemory:0\r\n");
        assert_eq!(num(&map, "used_memory"), 1048576.0);
        assert_eq!(num(&map, "maxmemory"), 0.0);
        assert_eq!(opt_num(&map, "missing"), None);
    }

    #[test]
    fn thresholds_follow_rule_op() {
        use crab_storage::OpsResourceAlertRulePo;
        let rule = OpsResourceAlertRulePo {
            id: "r".into(),
            resource_id: "x".into(),
            metric_key: "used_memory_pct".into(),
            op: "gte".into(),
            warning: Some(80.0),
            critical: Some(90.0),
            for_secs: 0,
            enabled: 1,
            notify_channel_ids: String::new(),
            create_time: None,
            update_time: None,
        };
        assert_eq!(match_threshold(&rule, 95.0), Some("critical".to_string()));
        assert_eq!(match_threshold(&rule, 85.0), Some("warning".to_string()));
        assert_eq!(match_threshold(&rule, 10.0), None);

        let lower_is_worse = OpsResourceAlertRulePo {
            op: "lte".into(),
            warning: Some(99.0),
            critical: Some(95.0),
            ..rule.clone()
        };
        assert_eq!(
            match_threshold(&lower_is_worse, 90.0),
            Some("critical".to_string())
        );
        assert_eq!(
            match_threshold(&lower_is_worse, 98.0),
            Some("warning".to_string())
        );
        assert_eq!(match_threshold(&lower_is_worse, 100.0), None);
    }

    #[test]
    fn connectivity_errors_trigger_tunnel_retry() {
        assert!(is_connectivity_error(
            "HTTP 请求失败（http://10.1.1.1:9200/x）：error sending request for url"
        ));
        assert!(is_connectivity_error("TCP 连接失败（10.1.1.1:9092）：Connection refused"));
        assert!(is_connectivity_error("TCP 连接超时（10.1.1.1:6379）"));
        // 认证 / 业务错误不该白开通道
        assert!(!is_connectivity_error("Redis INFO 执行失败: NOAUTH: Authentication required."));
        assert!(!is_connectivity_error("HTTP 返回异常（http://h:9200/x）：401"));
        // ZooKeeper 连接被拒属于网络层，仍应换通道重试
        assert!(is_connectivity_error(
            "ZooKeeper 连接失败（h:2181）：Connection refused (os error 61)"
        ));
    }

    #[test]
    fn rewrite_url_port_keeps_path_and_userinfo() {
        assert_eq!(
            rewrite_url_port("http://10.1.1.1:9200/_cluster/health?level=indices", 45123),
            "http://127.0.0.1:45123/_cluster/health?level=indices"
        );
        assert_eq!(
            rewrite_url_port("http://admin:secret@es.internal:9200/stats", 45123),
            "http://admin:secret@127.0.0.1:45123/stats"
        );
        assert_eq!(
            rewrite_url_port("https://10.0.0.8:8443", 45123),
            "https://127.0.0.1:45123/"
        );
        assert_eq!(rewrite_url_port("not a url", 45123), "http://127.0.0.1:45123");
    }

    #[test]
    fn number_formatting_trims_zeros() {
        assert_eq!(format_num(80.0, 1), "80");
        assert_eq!(format_num(80.25, 2), "80.25");
        assert_eq!(format_num(0.123456, 3), "0.123");
    }

/// 真实中间件联调测试（默认忽略；本地 docker 起容器后按需运行）
///
/// 目的：协议采集代码（Redis/RabbitMQ/ZooKeeper/etcd/HTTP）必须对着**真实服务**验证一次，
/// 单测只能覆盖解析函数的 happy path，无法证明握手、鉴权、报文格式在真实版本上成立。
///
/// 运行方式（示例）：
/// ```text
/// docker run -d --rm --name axiom-live-redis -p 16379:6379 redis:7-alpine \
///     redis-server --requirepass testpass
/// AXIOM_LIVE_REDIS=127.0.0.1:16379 AXIOM_LIVE_REDIS_PASSWORD=testpass \
///     cargo test -p axiom-agent-desktop --lib live_middleware -- --ignored --nocapture
/// ```
#[cfg(test)]
mod live_tests {
    use super::*;
    use crate::config::ssh_connection_pool::SshConnectionPool;
    use crab_storage::{
        OpsAlertMapperImpl, OpsResourceAlertRuleMapperImpl, OpsResourceCollectLogMapperImpl,
        OpsResourceMapperImpl, OpsResourceMetricMapperImpl, OpsServerMapperImpl,
        SystemConfigMapperImpl,
    };
    use std::sync::Arc;

    const SCHEMA: &str = "
        CREATE TABLE system_config (
            id TEXT PRIMARY KEY, config_key TEXT NOT NULL UNIQUE, config_value TEXT,
            config_desc TEXT, create_time TEXT, update_time TEXT
        );
        CREATE TABLE ops_datasource (
            id TEXT PRIMARY KEY, name TEXT, db_type TEXT, host TEXT, port INTEGER,
            database TEXT, credential_encrypted TEXT, status TEXT, tags TEXT,
            last_connected_at TEXT, create_time TEXT, update_time TEXT
        );
        CREATE TABLE ops_alert (
            id TEXT PRIMARY KEY, server_id TEXT, level TEXT, message TEXT,
            resolved INTEGER NOT NULL DEFAULT 0, resolved_at TEXT,
            create_time TEXT, update_time TEXT,
            entity_type TEXT, entity_id TEXT, rule_key TEXT
        );
    ";

    async fn collector() -> (OpsResourceCollector, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("axiom-live-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Arc::new(crab_storage::DbPool::open_plain(dir.join("live.db")).unwrap());
        let sql = format!(
            "{SCHEMA}{}",
            include_str!("../../../migrations/V1_1_8_20261023__ops_resource.sql")
        );
        db.query(move |conn| {
            conn.execute_batch(&sql)
                .map_err(|e| crab_storage::StorageError::Other(e.to_string()))
        })
        .await
        .unwrap();
        let data_dir = dir.join("data");
        std::fs::create_dir_all(&data_dir).unwrap();

        let resource_mapper: Arc<dyn OpsResourceMapper> =
            Arc::new(OpsResourceMapperImpl::new(db.clone()));
        let metric_mapper: Arc<dyn OpsResourceMetricMapper> =
            Arc::new(OpsResourceMetricMapperImpl::new(db.clone()));
        let rule_mapper: Arc<dyn OpsResourceAlertRuleMapper> =
            Arc::new(OpsResourceAlertRuleMapperImpl::new(db.clone()));
        let log_mapper: Arc<dyn OpsResourceCollectLogMapper> =
            Arc::new(OpsResourceCollectLogMapperImpl::new(db.clone()));
        let alert_mapper: Arc<dyn OpsAlertMapper> = Arc::new(OpsAlertMapperImpl::new(db.clone()));
        let config_mapper: Arc<dyn SystemConfigMapper> =
            Arc::new(SystemConfigMapperImpl::new(db.clone()));
        let ssh_pool = Arc::new(SshConnectionPool::new(
            Arc::new(OpsServerMapperImpl::new(db.clone())),
            data_dir.join("known_hosts"),
            data_dir.clone(),
        ));
        let collector = OpsResourceCollector::new(
            resource_mapper,
            metric_mapper,
            rule_mapper,
            log_mapper,
            alert_mapper,
            config_mapper,
            ssh_pool,
            data_dir.clone(),
        );
        (collector, dir)
    }

    fn resource(type_code: &str, address: &str, data_plane: &str, data_dir: &std::path::Path, secret: Option<&str>) -> OpsResourcePo {
        OpsResourcePo {
            id: uuid::Uuid::new_v4().to_string(),
            kind: "middleware".to_string(),
            type_code: type_code.to_string(),
            name: format!("live-{type_code}"),
            server_id: String::new(),
            app_id: String::new(),
            data_plane: data_plane.to_string(),
            address: address.to_string(),
            credential: secret.map(|plain| credential_crypto::encrypt(data_dir, plain).unwrap()),
            install_type: "docker".to_string(),
            service_record_id: String::new(),
            probe_url: None,
            params_json: "{}".to_string(),
            status: "unknown".to_string(),
            status_text: String::new(),
            enabled: 1,
            tags: String::new(),
            group_name: String::new(),
            notify_channel_ids: String::new(),
            last_probe_at: None,
            last_collect_at: None,
            create_time: None,
            update_time: None,
        }
    }

    fn env(key: &str) -> Option<String> {
        std::env::var(key).ok().filter(|v| !v.trim().is_empty())
    }

    /// 打印采集结果并校验：每个指标 key 必须在 profile 里有定义，否则页面渲染出原始键名
    fn assert_samples(type_code: &str, address: &str, samples: &[Sample]) {
        assert!(
            !samples.is_empty(),
            "{type_code} 未返回任何指标（{address}）"
        );
        for sample in samples {
            println!("[{type_code}] {:<28} {}", sample.key, sample.num);
        }
        let profile = resource_profile::profile_for(type_code).expect("profile 缺失");
        for sample in samples {
            // probe_up 是探活兜底键：既有口径允许 profile 不收录（页面只作辅助展示）
            if sample.key == "probe_up" {
                continue;
            }
            assert!(
                profile.metric(&sample.key).is_some(),
                "{type_code} 采集出未定义指标 {}（profile 未收录，页面无法展示）",
                sample.key
            );
        }
    }

    async fn assert_live(type_code: &str, env_addr: &str, env_secret: &str) {
        let Some(address) = env(env_addr) else {
            eprintln!("跳过 {type_code}：未设置 {env_addr}");
            return;
        };
        let secret = env(env_secret);
        let (collector, dir) = collector().await;
        let po = resource(type_code, &address, "collect", &dir.join("data"), secret.as_deref());
        let samples = collector
            .sample_now(&po)
            .await
            .unwrap_or_else(|e| panic!("{type_code} 真实采集失败（{address}）: {e}"));
        assert_samples(type_code, &address, &samples);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 带 probe_url 的探活实测：TCP 探活之外还要拿到 HTTP 健康探测三项
    async fn assert_live_http(type_code: &str, env_addr: &str, env_url: &str, env_secret: &str) {
        let Some(address) = env(env_addr) else {
            eprintln!("跳过 {type_code}：未设置 {env_addr}");
            return;
        };
        let Some(probe_url) = env(env_url) else {
            eprintln!("跳过 {type_code}：未设置 {env_url}");
            return;
        };
        let (collector, dir) = collector().await;
        let mut po = resource(
            type_code,
            &address,
            "collect",
            &dir.join("data"),
            env(env_secret).as_deref(),
        );
        po.probe_url = Some(probe_url);
        let samples = collector
            .sample_now(&po)
            .await
            .unwrap_or_else(|e| panic!("{type_code} 真实采集失败（{address}）: {e}"));
        assert_samples(type_code, &address, &samples);
        assert!(
            samples.iter().any(|s| s.key == "http_up"),
            "{type_code} 配置 probe_url 后未采集到 http_up"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    #[ignore = "需要真实 Redis：AXIOM_LIVE_REDIS=host:port（+ _PASSWORD）"]
    async fn live_middleware_redis() {
        assert_live("redis", "AXIOM_LIVE_REDIS", "AXIOM_LIVE_REDIS_PASSWORD").await;
    }

    #[tokio::test]
    #[ignore = "需要真实 RabbitMQ 管理端：AXIOM_LIVE_RABBITMQ=host:15672（+ _USER/_PASSWORD）"]
    async fn live_middleware_rabbitmq() {
        let Some(address) = env("AXIOM_LIVE_RABBITMQ") else {
            eprintln!("跳过 rabbitmq：未设置 AXIOM_LIVE_RABBITMQ");
            return;
        };
        let user = env("AXIOM_LIVE_RABBITMQ_USER").unwrap_or_else(|| "guest".to_string());
        let password = env("AXIOM_LIVE_RABBITMQ_PASSWORD").unwrap_or_else(|| "guest".to_string());
        let (collector, dir) = collector().await;
        // 凭证约定：user:pass → Basic Auth；纯 token → Bearer（见 with_auth）
        let po = resource(
            "rabbitmq",
            &address,
            "collect",
            &dir.join("data"),
            Some(&format!("{user}:{password}")),
        );
        let samples = collector
            .sample_now(&po)
            .await
            .unwrap_or_else(|e| panic!("rabbitmq 真实采集失败（{address}）: {e}"));
        assert!(!samples.is_empty());
        for sample in &samples {
            println!("[rabbitmq] {:<28} {}", sample.key, sample.num);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    #[ignore = "需要真实 ZooKeeper：AXIOM_LIVE_ZOOKEEPER=host:2181"]
    async fn live_middleware_zookeeper() {
        assert_live("zookeeper", "AXIOM_LIVE_ZOOKEEPER", "AXIOM_LIVE_ZOOKEEPER_PASSWORD").await;
    }

    #[tokio::test]
    #[ignore = "需要真实 etcd：AXIOM_LIVE_ETCD=host:2379"]
    async fn live_middleware_etcd() {
        assert_live("etcd", "AXIOM_LIVE_ETCD", "AXIOM_LIVE_ETCD_PASSWORD").await;
    }

    #[tokio::test]
    #[ignore = "需要真实 Elasticsearch：AXIOM_LIVE_ELASTICSEARCH=host:9200"]
    async fn live_middleware_elasticsearch() {
        assert_live(
            "elasticsearch",
            "AXIOM_LIVE_ELASTICSEARCH",
            "AXIOM_LIVE_ELASTICSEARCH_PASSWORD",
        )
        .await;
    }

    #[tokio::test]
    #[ignore = "需要真实 HTTP 端点：AXIOM_LIVE_HTTP=http://host:port/health"]
    async fn live_middleware_generic_http() {
        let Some(address) = env("AXIOM_LIVE_HTTP") else {
            eprintln!("跳过 generic-http：未设置 AXIOM_LIVE_HTTP");
            return;
        };
        let (collector, dir) = collector().await;
        let po = resource("generic-http", &address, "collect", &dir.join("data"), None);
        let samples = collector
            .sample_now(&po)
            .await
            .unwrap_or_else(|e| panic!("generic-http 真实采集失败（{address}）: {e}"));
        assert!(samples.iter().any(|s| s.key == "http_status_code"));
        for sample in &samples {
            println!("[generic-http] {:<24} {}", sample.key, sample.num);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ───────────── 仅「探活 / 探活 + SSH 补充」口径的中间件 ─────────────

    /// Kafka 无内置协议采集：`fetch_samples` 对 kafka 走 `probe_with_ssh_fallback`
    /// （TCP 探活 + 可选 probe_url；未绑主机 server_id 时没有 SSH 指标）。
    #[tokio::test]
    #[ignore = "需要真实 Kafka：AXIOM_LIVE_KAFKA=host:9092（+ 可选 _PASSWORD）"]
    async fn live_middleware_kafka() {
        assert_live("kafka", "AXIOM_LIVE_KAFKA", "AXIOM_LIVE_KAFKA_PASSWORD").await;
    }

    /// RocketMQ 同样走 `probe_with_ssh_fallback`：校验 NameServer 端口探活口径。
    #[tokio::test]
    #[ignore = "需要真实 RocketMQ NameServer：AXIOM_LIVE_ROCKETMQ=host:9876"]
    async fn live_middleware_rocketmq() {
        assert_live("rocketmq", "AXIOM_LIVE_ROCKETMQ", "AXIOM_LIVE_ROCKETMQ_PASSWORD").await;
    }

    /// Tomcat 走探活，配置 probe_url 后应额外产出 http_up / http_status_code / http_latency_ms。
    #[tokio::test]
    #[ignore = "需要真实 Tomcat：AXIOM_LIVE_TOMCAT=host:8080 + AXIOM_LIVE_TOMCAT_URL=http://host:8080/"]
    async fn live_middleware_tomcat() {
        assert_live_http(
            "tomcat",
            "AXIOM_LIVE_TOMCAT",
            "AXIOM_LIVE_TOMCAT_URL",
            "AXIOM_LIVE_TOMCAT_PASSWORD",
        )
        .await;
    }

    /// MongoDB 走 TCP 探活（带 root 认证不影响端口可达性结论）。
    #[tokio::test]
    #[ignore = "需要真实 MongoDB：AXIOM_LIVE_MONGODB=host:27017（+ 可选 _PASSWORD）"]
    async fn live_middleware_mongodb() {
        assert_live("mongodb", "AXIOM_LIVE_MONGODB", "AXIOM_LIVE_MONGODB_PASSWORD").await;
    }

    /// MinIO：健康端点无需认证；凭证（Bearer metrics token）配了才取深度指标。
    #[tokio::test]
    #[ignore = "需要真实 MinIO：AXIOM_LIVE_MINIO=host:9000（+ _TOKEN 取深度指标）"]
    async fn live_middleware_minio() {
        assert_live("minio", "AXIOM_LIVE_MINIO", "AXIOM_LIVE_MINIO_TOKEN").await;
    }

    /// HAProxy：stats 页 CSV（默认 /stats;csv，可用 params_json.stats_path 覆盖）。
    #[tokio::test]
    #[ignore = "需要真实 HAProxy stats 页：AXIOM_LIVE_HAPROXY=host:8404（+ 可选 _PASSWORD 走 Basic Auth）"]
    async fn live_middleware_haproxy() {
        assert_live("haproxy", "AXIOM_LIVE_HAPROXY", "AXIOM_LIVE_HAPROXY_PASSWORD").await;
    }
}
}