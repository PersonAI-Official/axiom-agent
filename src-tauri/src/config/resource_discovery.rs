//! 中间件 / 应用自动发现
//!
//! 输入是 SSH 采集落库的「服务基线」（`ops_server_service`：systemd unit + docker/podman 容器名），
//! 输出是可纳管的资源候选；默认开启的后台任务会把**高置信度**候选自动纳管成资源，
//! 手工入口（页面「自动发现」弹窗）与自动纳管共用同一套识别与去重规则。
//!
//! 设计要点：
//! - **识别**：按服务名 token 命中类型关键字，采集器（exporter / promtail 等）一律跳过；
//!   Java 类服务只给「中」置信度，避免把任意 java 进程写成 Tomcat。
//! - **去重**：服务基线不含端口，同一主机同一类型只保留一条（direct 优先于容器）。
//! - **自动纳管**：默认只导入「高」置信度且未被跳过清单命中的候选；
//!   用户在页面上删除某条资源后写入跳过清单，避免下一轮又被自动拉回来。
//! - **可关闭**：`opsAutoDiscoverEnabled` 默认 1，置 0 即停止自动纳管（手工「自动发现」仍可用），
//!   轮询周期读 `opsAutoDiscoverIntervalSec`（默认 60s，最小 30s）。

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crab_storage::{
    OpsResourceAlertRuleMapper, OpsResourceAlertRulePo, OpsResourceMapper, OpsResourcePo,
    OpsServerMapper, OpsServerServiceMapper, SystemConfigMapper, SystemConfigPo,
};
use futures_util::StreamExt;
use std::sync::Mutex as StdMutex;
use std::time::Instant;

use tokio::time::{sleep, Duration};

use super::resource_profile;
use super::resource_topology::{ResourceTopology, TopologyNode};
use super::ssh_connection_pool::SshConnectionPool;

/// 置信度：高（可自动纳管）/ 中（只在手工弹窗里勾选）/ 低
pub const CONFIDENCE_HIGH: &str = "high";
pub const CONFIDENCE_MEDIUM: &str = "medium";

/// 已知的「采集器 / 日志搬运」类服务：名字里带这些标记的一律不是被监控实例本身
const COLLECTOR_MARKERS: &[&str] = &[
    "exporter",
    "promtail",
    "telegraf",
    "filebeat",
    "logstash",
    "fluentbit",
    "fluent-bit",
    "vector",
    "alloy",
    "node_exporter",
];

/// 服务名 token → 资源类型。命中即返回类型、置信度、依据。
///
/// token 规则：服务名按非字母数字切分，token 与关键字相等，或关键字 + 纯数字后缀
/// （`redis80` / `kafka3`）。避免 `dbus-broker` 这类名字误命中 `broker`。
const CLASSIFY_RULES: &[(&str, &[&str], &str)] = &[
    ("redis", &["redis"], CONFIDENCE_HIGH),
    ("kafka", &["kafka", "redpanda"], CONFIDENCE_HIGH),
    ("rabbitmq", &["rabbitmq"], CONFIDENCE_HIGH),
    (
        "rocketmq",
        &["rocketmq", "namesrv", "mqnamesrv", "mqbroker"],
        CONFIDENCE_HIGH,
    ),
    (
        "elasticsearch",
        &["elasticsearch", "opensearch"],
        CONFIDENCE_HIGH,
    ),
    ("zookeeper", &["zookeeper", "zk"], CONFIDENCE_HIGH),
    ("etcd", &["etcd"], CONFIDENCE_HIGH),
    ("minio", &["minio"], CONFIDENCE_HIGH),
    ("haproxy", &["haproxy"], CONFIDENCE_HIGH),
    ("mongodb", &["mongodb", "mongod", "mongo"], CONFIDENCE_HIGH),
    // 常见关系型数据库与 Web 服务器：服务名/容器名如 mysql8 / mariadb / postgres / nginx80v3
    ("mysql", &["mysql", "mariadb", "mysqld"], CONFIDENCE_HIGH),
    (
        "postgresql",
        &["postgres", "postgresql", "pgsql", "pg"],
        CONFIDENCE_HIGH,
    ),
    ("nginx", &["nginx"], CONFIDENCE_HIGH),
    // Java 进程 / 通用应用服务器：只给「中」，等人工确认
    (
        "tomcat",
        &["tomcat", "catalina", "java", "spring", "boot"],
        CONFIDENCE_MEDIUM,
    ),
];

/// 这些角色虽然名字里带关键字，但不是该中间件的主实例（端口 / 用途都不同）
fn is_role_noise(tokens: &[String]) -> bool {
    tokens.iter().any(|token| {
        matches!(
            token.as_str(),
            "sentinel" | "exporter" | "proxy" | "console" | "cli" | "benchmark" | "bench"
        )
    })
}

fn tokens_of(name: &str) -> Vec<String> {
    name.to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|token| !token.is_empty())
        .map(str::to_string)
        .collect()
}

fn token_matches(token: &str, keyword: &str) -> bool {
    if token == keyword {
        return true;
    }
    // 关键字 + 版本/变体后缀：纯数字（redis80 / kafka3）或以数字开头的字母数字
    // （mysql8 / nginx80v3）；避免 mysqlrouter / pgbouncer 这类近似名误命中。
    let Some(rest) = token.strip_prefix(keyword) else {
        return false;
    };
    rest.chars().next().is_some_and(|c| c.is_ascii_digit())
        && rest.chars().all(|c| c.is_ascii_alphanumeric())
}

/// 服务名 → (资源类型, 置信度, 识别依据)
pub fn classify_service_name(name: &str) -> Option<(&'static str, &'static str, String)> {
    let lower = name.to_lowercase();
    if COLLECTOR_MARKERS.iter().any(|marker| lower.contains(marker)) {
        return None;
    }
    let tokens = tokens_of(name);
    if tokens.is_empty() || is_role_noise(&tokens) {
        return None;
    }
    for (type_code, keywords, confidence) in CLASSIFY_RULES {
        let hit = keywords
            .iter()
            .find(|keyword| tokens.iter().any(|token| token_matches(token, keyword)));
        if let Some(keyword) = hit {
            return Some((
                type_code,
                confidence,
                format!("服务名命中关键字：{keyword}"),
            ));
        }
    }
    None
}

/// 自动发现候选
#[derive(Debug, Clone)]
pub struct Candidate {
    pub server_id: String,
    pub server_host: String,
    pub type_code: &'static str,
    pub type_label: &'static str,
    pub name: String,
    pub address: String,
    pub install_type: String,
    pub service_record_id: String,
    pub port: u16,
    pub confidence: &'static str,
    pub reason: String,
}

/// 自动纳管结果
#[derive(Debug, Clone, Default)]
pub struct AutoDiscoverOutcome {
    pub discovered: usize,
    pub created: usize,
    pub skipped: usize,
}

/// 连接观测到的进程名 → 可采集类型。
///
/// 输入形如 `kafka_exporter :9308` / `java :8080`：端口取自监听端口。
/// 先复用服务名识别规则（`nginx :80` / `mysqld :3306` …），再补 Java / Sentinel / exporter；
/// 识别不出来的业务进程归为「主机应用（观测）」`host-app`（中置信度，只进手工弹窗，
/// 不会被自动纳管），而不是直接丢弃。
fn classify_observed_process(name: &str, port: u16) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    if lower.contains("sentinel") || port == 26379 {
        return Some("redis-sentinel");
    }
    if lower.starts_with("java") || lower.contains(" java") {
        return Some("java-app");
    }
    const EXPORTER_PORTS: &[u16] = &[
        9100, 9104, 9113, 9114, 9121, 9153, 9187, 9256, 9273, 9308, 8429, 7070, 9900, 4040,
    ];
    let exporter_name = [
        "exporter",
        "vmagent",
        "telegraf",
        "filebeat",
        "logstash",
        "prometheus",
        "metricbeat",
        "victoria",
        "alloy",
        "otel",
    ]
    .iter()
    .any(|keyword| lower.contains(keyword));
    if exporter_name || EXPORTER_PORTS.contains(&port) {
        return Some("exporter");
    }
    if let Some((type_code, _, _)) = classify_service_name(name) {
        return Some(type_code);
    }
    Some("host-app")
}

fn observed_port(name: &str) -> Option<u16> {
    let (_, port) = name.rsplit_once(':')?;
    port.trim().parse::<u16>().ok()
}

/// 服务基线 → 候选：识别 + 同主机同类型去重（direct > docker > podman，高置信度优先）
pub fn build_candidates(
    servers: &[OpsServerPoLite],
    services: &HashMap<String, Vec<ServiceRow>>,
) -> Vec<Candidate> {
    let mut best: HashMap<(String, &'static str), Candidate> = HashMap::new();
    for server in servers {
        let Some(rows) = services.get(&server.id) else {
            continue;
        };
        for row in rows {
            let Some((type_code, confidence, reason)) = classify_service_name(&row.name) else {
                continue;
            };
            let Some(profile) = resource_profile::profile_for(type_code) else {
                continue;
            };
            let candidate = Candidate {
                server_id: server.id.clone(),
                server_host: server.host.clone(),
                type_code,
                type_label: profile.label,
                name: row.name.clone(),
                address: if server.host.is_empty() {
                    String::new()
                } else {
                    format!("{}:{}", server.host, profile.default_port)
                },
                install_type: row.install_type.clone(),
                service_record_id: row.service_record_id.clone(),
                port: profile.default_port,
                confidence,
                reason,
            };
            let key = (server.id.clone(), type_code);
            match best.get(&key) {
                Some(current) if candidate_rank(&candidate) >= candidate_rank(current) => {}
                _ => {
                    best.insert(key, candidate);
                }
            }
        }
    }
    let mut items: Vec<Candidate> = best.into_values().collect();
    items.sort_by(|a, b| {
        a.server_id
            .cmp(&b.server_id)
            .then_with(|| a.type_code.cmp(b.type_code))
            .then_with(|| a.name.cmp(&b.name))
    });
    items
}

fn candidate_rank(candidate: &Candidate) -> (u8, u8) {
    let install_rank = match candidate.install_type.as_str() {
        "direct" => 0,
        "docker" => 1,
        "podman" => 2,
        _ => 3,
    };
    let confidence_rank = if candidate.confidence == CONFIDENCE_HIGH { 0 } else { 1 };
    (install_rank, confidence_rank)
}

/// 轻量主机信息（避免为了发现把整张 `ops_server` 行都搬来搬去）
#[derive(Debug, Clone)]
pub struct OpsServerPoLite {
    pub id: String,
    pub host: String,
}

/// 轻量服务基线行
#[derive(Debug, Clone)]
pub struct ServiceRow {
    pub service_record_id: String,
    pub name: String,
    pub install_type: String,
}

// ─────────────────────────── 自动纳管 ───────────────────────────

const KEY_ENABLED: &str = "opsAutoDiscoverEnabled";
const KEY_INTERVAL: &str = "opsAutoDiscoverIntervalSec";
const KEY_SKIPPED: &str = "opsAutoDiscoverSkipped";

/// 自动发现任务：周期把服务基线里的高置信度候选纳管为资源
pub struct ResourceAutoDiscover {
    server_mapper: Arc<dyn OpsServerMapper>,
    service_mapper: Arc<dyn OpsServerServiceMapper>,
    resource_mapper: Arc<dyn OpsResourceMapper>,
    rule_mapper: Arc<dyn OpsResourceAlertRuleMapper>,
    config_mapper: Arc<dyn SystemConfigMapper>,
    topology: Option<Arc<ResourceTopology>>,
    ssh_pool: Arc<SshConnectionPool>,
    /// 候选端口可达性缓存：key = server_id|port，value = (是否可达, 检查时间)
    /// 端口探不通的候选不自动纳管（避免页面挂一片红），10 分钟内不重复探测
    port_cache: StdMutex<HashMap<String, (bool, Instant)>>,
}

impl ResourceAutoDiscover {
    pub fn new(
        server_mapper: Arc<dyn OpsServerMapper>,
        service_mapper: Arc<dyn OpsServerServiceMapper>,
        resource_mapper: Arc<dyn OpsResourceMapper>,
        rule_mapper: Arc<dyn OpsResourceAlertRuleMapper>,
        config_mapper: Arc<dyn SystemConfigMapper>,
        topology: Option<Arc<ResourceTopology>>,
        ssh_pool: Arc<SshConnectionPool>,
    ) -> Self {
        Self {
            server_mapper,
            service_mapper,
            resource_mapper,
            rule_mapper,
            config_mapper,
            topology,
            ssh_pool,
            port_cache: StdMutex::new(HashMap::new()),
        }
    }

    /// 后台循环：启动即跑一轮（服务基线是持久化的，重启后能立刻补纳管），
    /// 之后按配置周期重跑；开关关掉时只休眠不扫描。
    pub async fn run(self: Arc<Self>) {
        // 启动后等一轮服务基线与 SSH 会话热身，避免首轮把几十个候选一次性打满
        sleep(Duration::from_secs(10)).await;
        let mut first = true;
        loop {
            let interval = self.read_interval_secs().await;
            if !first {
                sleep(Duration::from_secs(interval)).await;
            }
            first = false;
            if !self.enabled().await {
                sleep(Duration::from_secs(interval)).await;
                continue;
            }
            match self.run_once().await {
                Ok(outcome) if outcome.created > 0 => tracing::info!(
                    discovered = outcome.discovered,
                    created = outcome.created,
                    "[ops] 自动发现：已自动纳管高置信度中间件"
                ),
                Ok(_) => {}
                Err(e) => tracing::warn!(error = %e, "[ops] 自动发现失败"),
            }
        }
    }

    /// 跑一轮：识别候选 → 过滤（置信度 / 已纳管 / 跳过清单）→ 建资源 + 种规则 + 图节点
    pub async fn run_once(&self) -> Result<AutoDiscoverOutcome, String> {
        let candidates = self.candidates().await?;
        let skipped = self.read_skipped().await;
        let mut outcome = AutoDiscoverOutcome {
            discovered: candidates.len(),
            ..Default::default()
        };
        let mut pending: Vec<Candidate> = Vec::new();
        for candidate in candidates {
            if candidate.confidence != CONFIDENCE_HIGH {
                continue;
            }
            if skipped.contains(&skip_key(&candidate.server_id, candidate.type_code, &candidate.name)) {
                outcome.skipped += 1;
                continue;
            }
            pending.push(candidate);
        }
        // 可达性判断含 TCP 连接与 SSH 通道尝试，逐个串行会让首轮拖到几分钟：
        // 限并发 4 探测，结果与候选一一对应
        let probed: Vec<(Candidate, bool, String)> = futures_util::stream::iter(pending)
            .map(|candidate| async move {
                let (reachable, reason) = self.candidate_reachable_reason(&candidate).await;
                (candidate, reachable, reason)
            })
            .buffer_unordered(4)
            .collect()
            .await;
        for (candidate, reachable, reason) in probed {
            // 端口探不通（直连 + SSH 通道都到不了）就不自动纳管：
            // 这类实例多半是端口没监听/只开了别的管理面，纳管进来只会长期红点
            if !reachable {
                outcome.skipped += 1;
                tracing::debug!(
                    server_id = %candidate.server_id,
                    address = %candidate.address,
                    reason = %reason,
                    "[ops] 自动发现跳过：端口不可达"
                );
                continue;
            }
            match self.create_resource(&candidate).await {
                Ok(true) => outcome.created += 1,
                Ok(false) => outcome.skipped += 1,
                Err(e) => {
                    outcome.skipped += 1;
                    tracing::warn!(
                        server_id = %candidate.server_id,
                        name = %candidate.name,
                        error = %e,
                        "[ops] 自动纳管资源失败"
                    );
                }
            }
        }
        Ok(outcome)
    }

    /// 全量候选 + 是否已纳管（手工弹窗用；自动纳管只看未纳管的）
    pub async fn candidates_all(&self) -> Result<Vec<(Candidate, bool)>, String> {
        let servers = self
            .server_mapper
            .select_all()
            .await
            .map_err(|e| format!("查询主机清单失败：{e}"))?;
        let lite: Vec<OpsServerPoLite> = servers
            .into_iter()
            .map(|s| OpsServerPoLite {
                id: s.id,
                host: s.host,
            })
            .collect();
        let mut services: HashMap<String, Vec<ServiceRow>> = HashMap::new();
        for server in &lite {
            let rows = self
                .service_mapper
                .select_by_server(&server.id)
                .await
                .map_err(|e| format!("查询服务基线失败：{e}"))?;
            let rows: Vec<ServiceRow> = rows
                .into_iter()
                .map(|row| ServiceRow {
                    service_record_id: row.id,
                    name: row.name,
                    install_type: row.install_type,
                })
                .collect();
            if !rows.is_empty() {
                services.insert(server.id.clone(), rows);
            }
        }
        // 已纳管的主机 + 类型：服务基线没有端口，同主机同类型视为同一实例
        let mut managed: HashMap<String, Vec<String>> = HashMap::new();
        for server in &lite {
            if let Ok(rows) = self.resource_mapper.select_by_server(&server.id).await {
                managed.insert(
                    server.id.clone(),
                    rows.into_iter().map(|row| row.type_code).collect(),
                );
            }
        }
        let mut items = build_candidates(&lite, &services);
        let mut observed: Vec<Candidate> = Vec::new();
        // 依赖推断已经观测到的主机监听进程：识别得出的（Sentinel / Java / exporter）
        // 也进入候选，探活成功后自动纳管，不再只停留在「未纳管」列表里
        if let Some(graph) = self.topology.as_ref() {
            if let Ok(apps) = graph.list_apps() {
                tracing::debug!(apps = apps.len(), "[ops] 自动发现：读取设备观测节点");
                let hosts: HashMap<&str, &str> = lite
                    .iter()
                    .map(|server| (server.id.as_str(), server.host.as_str()))
                    .collect();
                let mut seen: HashSet<(String, &'static str, u16)> = items
                    .iter()
                    .map(|item| (item.server_id.clone(), item.type_code, item.port))
                    .collect();
                for app in apps {
                    let Some(port) = observed_port(&app.name) else {
                        tracing::debug!(name = %app.name, "[ops] 观测节点：无端口，跳过");
                        continue;
                    };
                    let Some(type_code) = classify_observed_process(&app.name, port) else {
                        tracing::debug!(name = %app.name, port, "[ops] 观测节点：无法识别类型，跳过");
                        continue;
                    };
                    let Some(profile) = resource_profile::profile_for(type_code) else {
                        continue;
                    };
                    if !seen.insert((app.server_id.clone(), type_code, port)) {
                        continue;
                    }
                    let host = hosts.get(app.server_id.as_str()).copied().unwrap_or("");
                    let is_generic_app = type_code == "host-app";
                    observed.push(Candidate {
                        server_id: app.server_id.clone(),
                        server_host: host.to_string(),
                        type_code,
                        type_label: profile.label,
                        name: app.name.clone(),
                        address: if host.is_empty() {
                            String::new()
                        } else {
                            format!("{host}:{port}")
                        },
                        install_type: "direct".to_string(),
                        service_record_id: String::new(),
                        port,
                        // 未知业务进程只给「中」置信度：只出现在手工弹窗，人工确认后再纳管
                        confidence: if is_generic_app {
                            CONFIDENCE_MEDIUM
                        } else {
                            CONFIDENCE_HIGH
                        },
                        reason: if is_generic_app {
                            "连接观测：业务进程与已纳管资源存在调用关系".to_string()
                        } else {
                            "连接观测：监听进程命中可采集类型".to_string()
                        },
                    });
                }
            }
        }
        if !observed.is_empty() {
            observed.extend(items);
            items = observed;
        }
        Ok(items
            .into_iter()
            .map(|item| {
                let is_managed = managed
                    .get(&item.server_id)
                    .is_some_and(|types| types.iter().any(|t| t == item.type_code));
                (item, is_managed)
            })
            .collect())
    }

    /// 未纳管的候选（自动纳管用）
    pub async fn candidates(&self) -> Result<Vec<Candidate>, String> {
        let mut items = Vec::new();
        for (candidate, managed) in self.candidates_all().await? {
            if !managed {
                items.push(candidate);
            }
        }
        Ok(items)
    }

    /// 候选端口是否可达：直连 TCP / HAProxy 远端统计 / SSH 直连通道（校验远端监听）
    async fn candidate_reachable(&self, candidate: &Candidate) -> bool {
        self.candidate_reachable_reason(candidate).await.0
    }

    /// 同上，同时返回不可达原因（纳管日志里带上，便于用户判断为什么没被自动纳管）
    async fn candidate_reachable_reason(&self, candidate: &Candidate) -> (bool, String) {
        if candidate.address.trim().is_empty() {
            return (false, "地址为空".to_string());
        }
        let key = format!("{}|{}", candidate.server_id, candidate.port);
        {
            let cache = self.port_cache.lock().unwrap();
            if let Some((ok, at)) = cache.get(&key) {
                // 可达结果缓存 10 分钟；不可达只缓存 90 秒——启动期 SSH 连接池在热身，
                // 一次瞬时失败不应该让候选整整 10 分钟都进不来
                let ttl = if *ok { 600 } else { 90 };
                if at.elapsed() < Duration::from_secs(ttl) {
                    return (*ok, "缓存结果".to_string());
                }
            }
        }
        // 兜底超时：SSH 通道探测（channel_open_direct_tcpip）在会话异常时可能永不返回，
        // 没有超时会让整轮自动发现卡死、后面所有候选都轮不到探测
        let result = match tokio::time::timeout(
            Duration::from_secs(15),
            self.probe_candidate(candidate),
        )
        .await
        {
            Ok(result) => result,
            Err(_) => (false, "探测超时（直连与 SSH 通道均无响应）".to_string()),
        };
        if !result.0 {
            // 只在实际探测（缓存未命中）时记一次原因，避免每轮 60 秒重复刷同一批日志
            tracing::info!(
                server_id = %candidate.server_id,
                name = %candidate.name,
                type_code = %candidate.type_code,
                address = %candidate.address,
                reason = %result.1,
                "[ops] 自动发现跳过：端口不可达（不自动纳管）"
            );
        }
        self.port_cache
            .lock()
            .unwrap()
            .insert(key, (result.0, Instant::now()));
        result
    }

    async fn probe_candidate(&self, candidate: &Candidate) -> (bool, String) {
        let Ok((host, port)) = super::resource_collector::split_address(
            &candidate.address,
            Some(candidate.port),
        ) else {
            return (false, "地址无法解析".to_string());
        };
        let Ok(port) = u16::try_from(port.clamp(1, 65535)) else {
            return (false, "端口非法".to_string());
        };
        let mut reasons: Vec<String> = Vec::new();
        // 1) 直连
        if tokio::time::timeout(
            Duration::from_secs(3),
            tokio::net::TcpStream::connect((host.as_str(), port)),
        )
        .await
        .is_ok_and(|r| r.is_ok())
        {
            return (true, String::new());
        }
        reasons.push(format!("直连 {host}:{port} 失败"));
        if candidate.server_id.trim().is_empty() {
            return (false, reasons.join("；"));
        }
        // 2) HAProxy 特例：stats 通常只在 unix socket / 容器内，端口永远连不通；
        //    用同一段远端 `show stat` 脚本验证「能采到」才纳管
        if candidate.type_code == "haproxy" {
            if let Ok(result) = self
                .ssh_pool
                .exec(
                    &candidate.server_id,
                    super::resource_collector::HAPROXY_REMOTE_STATS_CMD,
                    None,
                )
                .await
            {
                if result.exit_code == 0 && result.stdout.contains("pxname") {
                    return (true, String::new());
                }
                reasons.push("HAProxy 远端 show stat 无输出".to_string());
            } else if let Err(e) = self
                .ssh_pool
                .exec(
                    &candidate.server_id,
                    "true",
                    None,
                )
                .await
            {
                reasons.push(format!("SSH 执行失败：{e}"));
            }
        }
        // 3) SSH 直连通道（远端 loopback 监听也能验证）；启动期会话可能在热身，
        //    同一次探测重试一轮，避免瞬时失败把可达实例判死
        for attempt in 0..2 {
            if attempt > 0 {
                sleep(Duration::from_millis(500)).await;
            }
            for remote_host in ["127.0.0.1", host.as_str()] {
                match self
                    .ssh_pool
                    .open_tunnel(&candidate.server_id, remote_host, port)
                    .await
                {
                    Ok(_) => return (true, String::new()),
                    Err(e) => reasons.push(e),
                }
            }
        }
        // 原因去重，避免两轮重试把同一句话刷两遍
        let mut seen: Vec<String> = Vec::new();
        for reason in reasons {
            if !seen.contains(&reason) {
                seen.push(reason);
            }
        }
        (false, seen.join("；"))
    }

    async fn create_resource(&self, candidate: &Candidate) -> Result<bool, String> {
        let profile = resource_profile::profile_for(candidate.type_code)
            .ok_or_else(|| format!("未注册的资源类型：{}", candidate.type_code))?;
        if self
            .resource_mapper
            .name_exists(
                profile.kind,
                profile.type_code,
                &candidate.name,
                &candidate.server_id,
                None,
            )
            .await
            .map_err(|e| format!("校验同名资源失败：{e}"))?
        {
            return Ok(false);
        }
        let resource = OpsResourcePo {
            id: uuid::Uuid::new_v4().to_string(),
            kind: profile.kind.to_string(),
            type_code: profile.type_code.to_string(),
            name: candidate.name.clone(),
            server_id: candidate.server_id.clone(),
            app_id: String::new(),
            data_plane: profile.data_plane.as_str().to_string(),
            address: candidate.address.clone(),
            credential: None,
            install_type: if candidate.install_type.trim().is_empty() {
                "direct".to_string()
            } else {
                candidate.install_type.clone()
            },
            service_record_id: candidate.service_record_id.clone(),
            probe_url: None,
            params_json: "{}".to_string(),
            status: "unknown".to_string(),
            status_text: String::new(),
            enabled: 1,
            tags: "auto-discovered".to_string(),
            group_name: String::new(),
            notify_channel_ids: String::new(),
            last_probe_at: None,
            last_collect_at: None,
            create_time: None,
            update_time: None,
        };
        self.resource_mapper
            .insert(&resource)
            .await
            .map_err(|e| format!("写入资源失败：{e}"))?;
        seed_rules(&self.rule_mapper, &resource).await?;
        if let Some(graph) = self.topology.as_ref() {
            let _ = graph.upsert_node(&TopologyNode {
                id: resource.id.clone(),
                name: resource.name.clone(),
                kind: resource.kind.clone(),
                type_code: resource.type_code.clone(),
                status: resource.status.clone(),
            });
        }
        Ok(true)
    }

    async fn enabled(&self) -> bool {
        self.read_u64_config(KEY_ENABLED, 0, 1, 1).await == 1
    }

    async fn read_interval_secs(&self) -> u64 {
        self.read_u64_config(KEY_INTERVAL, 30, 86_400, 60).await
    }

    async fn read_u64_config(&self, key: &str, min: u64, max: u64, default: u64) -> u64 {
        self.config_mapper
            .select_by_key(key)
            .await
            .ok()
            .flatten()
            .and_then(|po| po.config_value)
            .and_then(|value| value.trim().parse::<u64>().ok())
            .filter(|value| (min..=max).contains(value))
            .unwrap_or(default)
    }

    async fn read_skipped(&self) -> Vec<String> {
        self.config_mapper
            .select_by_key(KEY_SKIPPED)
            .await
            .ok()
            .flatten()
            .and_then(|po| po.config_value)
            .map(|value| {
                value
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// 用户删除某条资源后记入跳过清单，避免下一轮又自动纳管回来
    pub async fn remember_deleted(&self, resource: &OpsResourcePo) {
        if resource.server_id.trim().is_empty() {
            return;
        }
        let key = skip_key(&resource.server_id, &resource.type_code, &resource.name);
        let mut skipped = self.read_skipped().await;
        if skipped.contains(&key) {
            return;
        }
        skipped.push(key);
        let (id, create_time) = match self.config_mapper.select_by_key(KEY_SKIPPED).await {
            Ok(Some(po)) => (po.id, po.create_time),
            _ => (uuid::Uuid::new_v4().to_string(), None),
        };
        let po = SystemConfigPo {
            id,
            config_key: KEY_SKIPPED.to_string(),
            config_value: Some(skipped.join("\n")),
            config_desc: Some("自动发现跳过清单（每行 server_id|type_code|name：用户手动删除过的资源）".to_string()),
            create_time,
            update_time: None,
        };
        let exists = self
            .config_mapper
            .select_by_key(KEY_SKIPPED)
            .await
            .ok()
            .flatten()
            .is_some();
        let result = if exists {
            self.config_mapper.update(&po).await
        } else {
            self.config_mapper.insert(&po).await
        };
        if let Err(e) = result {
            tracing::warn!(error = %e, "[ops] 写入自动发现跳过清单失败");
        }
    }
}

fn skip_key(server_id: &str, type_code: &str, name: &str) -> String {
    format!("{server_id}|{type_code}|{name}")
}

/// 按 profile 阈值给资源种告警规则（与手工导入一致）
pub async fn seed_rules(
    rule_mapper: &Arc<dyn OpsResourceAlertRuleMapper>,
    resource: &OpsResourcePo,
) -> Result<(), String> {
    let Some(profile) = resource_profile::profile_for(&resource.type_code) else {
        return Ok(());
    };
    for def in profile.metrics {
        if !def.has_threshold() {
            continue;
        }
        let rule = OpsResourceAlertRulePo {
            id: uuid::Uuid::new_v4().to_string(),
            resource_id: resource.id.clone(),
            metric_key: def.key.to_string(),
            op: if def.higher_is_worse { "gte" } else { "lte" }.to_string(),
            warning: if def.warning.is_nan() {
                None
            } else {
                Some(def.warning)
            },
            critical: if def.critical.is_nan() {
                None
            } else {
                Some(def.critical)
            },
            for_secs: 60,
            enabled: 1,
            notify_channel_ids: resource.notify_channel_ids.clone(),
            create_time: None,
            update_time: None,
        };
        rule_mapper
            .insert_ignore(&rule)
            .await
            .map_err(|e| format!("种告警规则失败：{e}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_known_services() {
        assert_eq!(classify_service_name("redis-server").unwrap().0, "redis");
        assert_eq!(classify_service_name("kafka").unwrap().0, "kafka");
        assert_eq!(
            classify_service_name("rocketmq-namesrv").unwrap().0,
            "rocketmq"
        );
        assert_eq!(
            classify_service_name("mqnamesrv.service").unwrap().0,
            "rocketmq"
        );
        assert_eq!(
            classify_service_name("elasticsearch.service").unwrap().0,
            "elasticsearch"
        );
        assert_eq!(classify_service_name("haproxy.service").unwrap().0, "haproxy");
        assert_eq!(classify_service_name("minio").unwrap().0, "minio");
        assert_eq!(classify_service_name("zookeeper").unwrap().0, "zookeeper");
        assert_eq!(classify_service_name("redis80").unwrap().0, "redis");
        // 常见数据库 / Web 服务器：版本后缀与容器名变体
        assert_eq!(classify_service_name("mysql8").unwrap().0, "mysql");
        assert_eq!(classify_service_name("mariadb").unwrap().0, "mysql");
        assert_eq!(classify_service_name("mysqld.service").unwrap().0, "mysql");
        assert_eq!(classify_service_name("postgres").unwrap().0, "postgresql");
        assert_eq!(
            classify_service_name("postgresql.service").unwrap().0,
            "postgresql"
        );
        assert_eq!(classify_service_name("nginx80v3").unwrap().0, "nginx");
        assert_eq!(classify_service_name("nginx.service").unwrap().0, "nginx");
    }

    #[test]
    fn classify_skips_collectors_and_role_noise() {
        for name in [
            "redis-exporter",
            "elasticsearch-exporter-elasticsearch_exporter-1",
            "haproxy_exporter.service",
            "node_exporter.service",
            "promtail.service",
            "redis-sentinel",
        ] {
            assert!(
                classify_service_name(name).is_none(),
                "{name} 不应被识别为中间件"
            );
        }
    }

    #[test]
    fn classify_keyword_needs_token_boundary() {
        // broker 不再作为裸关键字命中系统服务
        assert!(classify_service_name("dbus-broker.service").is_none());
        assert!(classify_service_name("dbus.service").is_none());
        assert!(classify_service_name("systemd-journald.service").is_none());
        // 近似名（关键字后不是数字后缀）不能误命中
        assert!(classify_service_name("mysqlrouter").is_none());
        assert!(classify_service_name("pgbouncer").is_none());
        assert!(classify_service_name("nginxproxy").is_none());
    }

    #[test]
    fn observed_processes_classify_middleware_apps_and_generic() {
        // 连接观测的进程名复用服务名规则
        assert_eq!(classify_observed_process("nginx :80", 80), Some("nginx"));
        assert_eq!(classify_observed_process("mysqld :3306", 3306), Some("mysql"));
        assert_eq!(classify_observed_process("java :8080", 8080), Some("java-app"));
        assert_eq!(
            classify_observed_process("redis-sentinel :26379", 26379),
            Some("redis-sentinel")
        );
        assert_eq!(
            classify_observed_process("node_exporter :9100", 9100),
            Some("exporter")
        );
        // 未知业务进程 → 主机应用（观测），中置信度手工导入
        assert_eq!(
            classify_observed_process("person-ai-index1 :8081", 8081),
            Some("host-app")
        );
    }

    #[test]
    fn classify_java_is_medium_confidence() {
        let (type_code, confidence, _) = classify_service_name("java-order-svc").unwrap();
        assert_eq!(type_code, "tomcat");
        assert_eq!(confidence, CONFIDENCE_MEDIUM);
        assert_eq!(classify_service_name("catalina").unwrap().0, "tomcat");
    }

    fn server(id: &str, host: &str) -> OpsServerPoLite {
        OpsServerPoLite {
            id: id.to_string(),
            host: host.to_string(),
        }
    }

    fn row(id: &str, name: &str, install_type: &str) -> ServiceRow {
        ServiceRow {
            service_record_id: id.to_string(),
            name: name.to_string(),
            install_type: install_type.to_string(),
        }
    }

    #[test]
    fn candidates_dedupe_same_host_same_type_prefer_direct() {
        let servers = vec![server("srv-1", "10.0.0.1")];
        let mut services = HashMap::new();
        services.insert(
            "srv-1".to_string(),
            vec![
                row("svc-a", "elasticsearch.service", "direct"),
                row("svc-b", "elasticsearch", "docker"),
                row("svc-c", "redis", "docker"),
                row("svc-d", "redis-sentinel", "docker"),
                row("svc-e", "dbus-broker.service", "direct"),
            ],
        );
        let items = build_candidates(&servers, &services);
        assert_eq!(items.len(), 2, "同一主机同类型应去重：{items:?}");
        let es = items.iter().find(|item| item.type_code == "elasticsearch").unwrap();
        assert_eq!(es.install_type, "direct");
        assert_eq!(es.address, "10.0.0.1:9200");
        let redis = items.iter().find(|item| item.type_code == "redis").unwrap();
        assert_eq!(redis.name, "redis");
        assert_eq!(redis.port, 6379);
        assert!(items.iter().all(|item| item.type_code != "rocketmq"));
    }

    #[test]
    fn candidates_empty_host_keeps_empty_address() {
        let servers = vec![server("srv-2", "")];
        let mut services = HashMap::new();
        services.insert("srv-2".to_string(), vec![row("svc-a", "kafka", "docker")]);
        let items = build_candidates(&servers, &services);
        assert_eq!(items.len(), 1);
        assert!(items[0].address.is_empty());
    }

    /// 线上常见组合：docker 容器 mysql8 / postgres / nginx80v3 必须能识别出候选
    /// （此前的识别规则里没有这三类，导致服务基线有数据但「自动发现」候选 0 条）。
    #[test]
    fn candidates_detect_common_databases_and_web_servers() {
        let servers = vec![server("srv-3", "10.0.0.30")];
        let mut services = HashMap::new();
        services.insert(
            "srv-3".to_string(),
            vec![
                row("svc-1", "mysql8", "docker"),
                row("svc-2", "postgres", "docker"),
                row("svc-3", "nginx80v3", "docker"),
                row("svc-4", "person-ai-index1", "docker"),
                row("svc-5", "sshd.service", "direct"),
            ],
        );
        let items = build_candidates(&servers, &services);
        assert_eq!(items.len(), 3, "应识别 mysql / postgresql / nginx：{items:?}");
        let mysql = items.iter().find(|item| item.type_code == "mysql").unwrap();
        assert_eq!(mysql.address, "10.0.0.30:3306");
        let pg = items.iter().find(|item| item.type_code == "postgresql").unwrap();
        assert_eq!(pg.address, "10.0.0.30:5432");
        let nginx = items.iter().find(|item| item.type_code == "nginx").unwrap();
        assert_eq!(nginx.address, "10.0.0.30:80");
        assert!(items.iter().all(|item| item.confidence == CONFIDENCE_HIGH));
    }

    #[test]
    fn skip_key_format_is_stable() {
        assert_eq!(skip_key("srv-1", "redis", "redis"), "srv-1|redis|redis");
    }
}