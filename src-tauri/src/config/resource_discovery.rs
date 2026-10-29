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
    // FRP 服务端：frps / frp-server / 容器名 frp；frpc 由 is_role_noise 后的 token
    // 规则天然排除（frp 后面跟 c 不是数字后缀）
    ("frps", &["frps", "frp", "frp-server"], CONFIDENCE_HIGH),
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
/// 识别不出来的业务进程归为「业务应用（观测）」`host-app`（中置信度，只进手工弹窗，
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

// ─────────────────── docker / docker-compose 部署的应用 ───────────────────
//
// 服务基线只记录「容器名 + 状态」，拿不到端口，业务应用（尤其 compose 部署的
// Java 服务）因此永远识别不成候选。这里单独跑一次只读 `docker inspect`，拿到
// 镜像 / 启动命令 / 端口映射 / 容器 IP，再生成「应用」类候选（中置信度，手工勾选）：
// - 有宿主机端口映射：地址用 «主机:发布端口»（SSH 直连通道可校验）；
// - 只暴露在容器网络：地址用 «容器 IP:首个暴露端口»（跳板机可直达容器网段）。

/// 单机容器清单（固定模板，无任何外部拼接）：`name|state|image|entrypoint|cmd|ports|ips|exposed`
const DOCKER_APP_SCAN_CMD: &str = r#"PATH=/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin; export PATH
docker ps -q 2>/dev/null | xargs -r docker inspect --format '{{.Name}}|{{.State.Status}}|{{.Config.Image}}|{{join .Config.Entrypoint " "}}|{{join .Config.Cmd " "}}|{{range $p, $c := .NetworkSettings.Ports}}{{$p}}={{if $c}}{{with index $c 0}}{{.HostIp}}:{{.HostPort}}{{end}}{{end}};{{end}}|{{range .NetworkSettings.Networks}}{{.IPAddress}};{{end}}|{{range $p, $c := .Config.ExposedPorts}}{{$p}};{{end}}' 2>/dev/null || true
"#;

/// 容器端口映射：`container_port` 是容器内端口，`host_port` 为宿主机发布端口（未发布为空），
/// `host_ip` 为发布绑定的地址（0.0.0.0 / 127.0.0.1 / :: …）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockerPort {
    pub container_port: u16,
    pub host_port: Option<u16>,
    pub host_ip: String,
}

/// 一个运行中的 docker 容器（compose 部署同样适用）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockerApp {
    pub name: String,
    pub image: String,
    /// entrypoint + cmd 合并文本（识别 Java / frp 隧道客户端用）
    pub command: String,
    pub ports: Vec<DockerPort>,
    /// 容器在 bridge 网络里的 IPv4（多网络取第一个），无则空
    pub container_ip: String,
    /// 镜像声明（EXPOSE）的端口，未发布到宿主机时用于推测监听端口
    pub exposed_ports: Vec<u16>,
    /// 镜像 / 启动命令里出现 java 标记 → 按 Java 应用候选处理
    pub java: bool,
}

/// 解析 `docker inspect` 输出（见 [`DOCKER_APP_SCAN_CMD`]）：只保留 running 容器，
/// 解析失败的行走 debug 日志丢弃，不影响其它容器。
pub fn parse_docker_apps(output: &str) -> Vec<DockerApp> {
    let mut apps = Vec::new();
    for line in output.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let cols: Vec<&str> = line.split('|').collect();
        if cols.len() < 8 {
            tracing::debug!(line = %line, "[ops] 自动发现：docker inspect 行无法解析");
            continue;
        }
        if cols[1].trim() != "running" {
            continue;
        }
        let name = cols[0].trim().trim_start_matches('/').to_string();
        if name.is_empty() {
            continue;
        }
        let image = cols[2].trim().to_string();
        let entry = cols[3].trim();
        let cmd = cols[4].trim();
        let mut ports: Vec<DockerPort> = Vec::new();
        for item in cols[5].split(';') {
            let Some((proto, published)) = item.split_once('=') else {
                continue;
            };
            let Some(container_port) = parse_port_proto(proto) else {
                continue;
            };
            // published 形如 `0.0.0.0:8081` / `:::8081`（IPv6 通配）/ `127.0.0.1:8082`
            let (host_ip, host_port) = match published.rsplit_once(':') {
                Some((ip, port)) => (ip.trim().to_string(), port.trim().parse::<u16>().ok()),
                None => (String::new(), None),
            };
            ports.push(DockerPort {
                container_port,
                host_port,
                host_ip,
            });
        }
        let container_ip = cols[6]
            .split(';')
            .map(str::trim)
            .find(|ip| !ip.is_empty() && ip.parse::<std::net::Ipv4Addr>().is_ok())
            .unwrap_or("")
            .to_string();
        let mut exposed_ports: Vec<u16> = cols[7].split(';').filter_map(parse_port_proto).collect();
        exposed_ports.sort_unstable();
        exposed_ports.dedup();
        let command = format!("{entry} {cmd}").trim().to_string();
        let probe = format!("{image} {command}").to_lowercase();
        let java = probe.contains("java") || probe.contains("jdk") || probe.contains("jre");
        apps.push(DockerApp {
            name,
            image,
            command,
            ports,
            container_ip,
            exposed_ports,
            java,
        });
    }
    apps
}

/// `8080/tcp` → 8080
fn parse_port_proto(text: &str) -> Option<u16> {
    text.split_once('/')
        .map(|(port, _)| port)
        .unwrap_or(text)
        .trim()
        .parse::<u16>()
        .ok()
}

/// 容器候选的采集地址：优先宿主机发布端口，其次容器网络 IP + 首个暴露端口
fn docker_app_endpoint(app: &DockerApp, server_host: &str) -> Option<(String, u16)> {
    // 只绑回环的发布端口：地址必须用 127.0.0.1，SSH 直连通道才跳得过去
    let published = app
        .ports
        .iter()
        .filter_map(|p| p.host_port.map(|port| (p, port)))
        .min_by_key(|(_, port)| *port);
    if let Some((bind, host_port)) = published {
        let loopback = matches!(
            bind.host_ip.trim(),
            "127.0.0.1" | "::1" | "[::1]"
        );
        if loopback {
            return Some(("127.0.0.1".to_string(), host_port));
        }
        if !server_host.trim().is_empty() {
            return Some((server_host.to_string(), host_port));
        }
    }
    let container_port = app
        .exposed_ports
        .first()
        .copied()
        .or_else(|| app.ports.first().map(|p| p.container_port))?;
    if app.container_ip.is_empty() {
        return None;
    }
    Some((app.container_ip.clone(), container_port))
}

/// 容器在 frp 体系里的角色：frpc 只转发不监听，frps 是真正的中转入口
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrpRole {
    None,
    Client,
    Server,
}

/// 按镜像名 / 启动命令 / 容器名判断 frp 角色（`frps`、`frp-server` → 服务端；
/// `frpc`、`frp-client` → 客户端）
pub fn frp_role(app: &DockerApp) -> FrpRole {
    let probe = format!("{} {} {}", app.name, app.image, app.command).to_lowercase();
    if probe.contains("frps") || probe.contains("frp-server") || probe.contains("frp_server") {
        return FrpRole::Server;
    }
    if probe.contains("frpc") || probe.contains("frp-client") || probe.contains("frp_client") {
        return FrpRole::Client;
    }
    FrpRole::None
}

/// 容器清单 → 应用类候选（已识别为中间件的容器交给服务基线候选，避免重复）
pub fn docker_app_candidates(
    servers: &[OpsServerPoLite],
    services: &HashMap<String, Vec<ServiceRow>>,
    apps: &HashMap<String, Vec<DockerApp>>,
) -> Vec<Candidate> {
    let mut items = Vec::new();
    for server in servers {
        let Some(list) = apps.get(&server.id) else {
            continue;
        };
        for app in list {
            // frpc 隧道客户端只是把内网服务转发出去，本身不是可采集的资源；
            // frps 服务端是真正的中转入口，要继续识别（按 frps 类型出候选）
            if frp_role(app) == FrpRole::Client {
                continue;
            }
            let Some((address_host, port)) = docker_app_endpoint(app, &server.host) else {
                continue;
            };
            // 容器名能识别成中间件（mysql8 / nginx80v3 / postgres …）时，用容器真实
            // 发布端口生成高置信度候选，覆盖服务基线里按「默认端口」猜出来的地址
            let (type_code, confidence) = if frp_role(app) == FrpRole::Server {
                ("frps", CONFIDENCE_HIGH)
            } else {
                match classify_service_name(&app.name) {
                    Some((known, _, _))
                        if resource_profile::profile_for(known)
                            .is_some_and(|p| p.kind != "app") =>
                    {
                        (known, CONFIDENCE_HIGH)
                    }
                    _ => (
                        if app.java { "java-app" } else { "host-app" },
                        CONFIDENCE_MEDIUM,
                    ),
                }
            };
            let Some(profile) = resource_profile::profile_for(type_code) else {
                continue;
            };
            let published = app.ports.iter().any(|p| p.host_port.is_some());
            let service_record_id = services
                .get(&server.id)
                .and_then(|rows| {
                    rows.iter()
                        .find(|row| row.install_type != "direct" && row.name == app.name)
                })
                .map(|row| row.service_record_id.clone())
                .unwrap_or_default();
            items.push(Candidate {
                server_id: server.id.clone(),
                server_host: server.host.clone(),
                type_code,
                type_label: profile.label,
                name: app.name.clone(),
                address: format!("{address_host}:{port}"),
                install_type: "docker".to_string(),
                service_record_id,
                port,
                confidence,
                reason: if published {
                    format!(
                        "容器部署：docker 容器 {}（镜像 {}）发布端口 {}",
                        app.name, app.image, port
                    )
                } else {
                    format!(
                        "容器部署：docker 容器 {}（镜像 {}）仅容器网络监听 {}:{}",
                        app.name, app.image, address_host, port
                    )
                },
            });
        }
    }
    items.sort_by(|a, b| {
        a.server_id
            .cmp(&b.server_id)
            .then_with(|| a.type_code.cmp(b.type_code))
            .then_with(|| a.name.cmp(&b.name))
    });
    items
}

/// 容器真实端口映射得到的候选优先于服务基线按「默认端口」猜出来的候选：
/// 同主机同类型（中间件）只保留容器推导的那条；应用类候选是额外增量，直接并入
fn merge_docker_candidates(base: Vec<Candidate>, docker: Vec<Candidate>) -> Vec<Candidate> {
    let keys: HashSet<(String, String)> = docker
        .iter()
        .map(|item| (item.server_id.clone(), item.type_code.to_string()))
        .collect();
    let mut items: Vec<Candidate> = base
        .into_iter()
        .filter(|item| !keys.contains(&(item.server_id.clone(), item.type_code.to_string())))
        .collect();
    items.extend(docker);
    items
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

    /// 只读扫一遍 docker 容器（含 docker-compose 部署）；无 docker / 无权限 / 超时都
    /// 只记 debug 日志并返回空，不打断服务基线识别
    async fn docker_apps(&self, servers: &[OpsServerPoLite]) -> HashMap<String, Vec<DockerApp>> {
        let mut out: HashMap<String, Vec<DockerApp>> = HashMap::new();
        for server in servers {
            let result = tokio::time::timeout(
                Duration::from_secs(10),
                self.ssh_pool.exec(&server.id, DOCKER_APP_SCAN_CMD, None),
            )
            .await;
            match result {
                Ok(Ok(exec)) if exec.exit_code == 0 => {
                    let apps = parse_docker_apps(&exec.stdout);
                    tracing::info!(
                        server = %server.host,
                        apps = apps.len(),
                        "[ops] 自动发现：docker 容器应用候选"
                    );
                    if !apps.is_empty() {
                        out.insert(server.id.clone(), apps);
                    }
                }
                Ok(Ok(exec)) => tracing::debug!(
                    server = %server.host,
                    exit = exec.exit_code,
                    stderr = %exec.stderr.trim(),
                    "[ops] 自动发现：docker 命令不可用，跳过容器应用"
                ),
                Ok(Err(e)) => tracing::debug!(
                    server = %server.host,
                    error = %e,
                    "[ops] 自动发现：docker 扫描失败，跳过容器应用"
                ),
                Err(_) => tracing::debug!(
                    server = %server.host,
                    "[ops] 自动发现：docker 扫描超时，跳过容器应用"
                ),
            }
        }
        out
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
        // 已纳管的主机 + 类型：服务基线没有端口，同主机同类型视为同一实例；
        // 应用类（kind=app）按 (类型, 名称) 判断，避免一台主机纳管了 A 应用就把 B 应用也标成已纳管
        let mut managed: HashMap<String, Vec<String>> = HashMap::new();
        let mut managed_apps: HashMap<String, Vec<(String, String)>> = HashMap::new();
        for server in &lite {
            if let Ok(rows) = self.resource_mapper.select_by_server(&server.id).await {
                let mut types = Vec::new();
                let mut apps = Vec::new();
                for row in rows {
                    if resource_profile::profile_for(&row.type_code)
                        .is_some_and(|p| p.kind == "app")
                    {
                        apps.push((row.type_code, row.name));
                    } else {
                        types.push(row.type_code);
                    }
                }
                managed.insert(server.id.clone(), types);
                managed_apps.insert(server.id.clone(), apps);
            }
        }
        let mut items = build_candidates(&lite, &services);
        // docker / docker-compose 部署的业务容器：应用类候选（中置信度，只进手工弹窗）
        let docker_apps = self.docker_apps(&lite).await;
        items = merge_docker_candidates(
            items,
            docker_app_candidates(&lite, &services, &docker_apps),
        );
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
                let is_app = resource_profile::profile_for(item.type_code)
                    .is_some_and(|p| p.kind == "app");
                let is_managed = if is_app {
                    managed_apps.get(&item.server_id).is_some_and(|apps| {
                        apps.iter()
                            .any(|(type_code, name)| type_code == item.type_code && name == &item.name)
                    })
                } else {
                    managed
                        .get(&item.server_id)
                        .is_some_and(|types| types.iter().any(|t| t == item.type_code))
                };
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
        // FRP 服务端；frpc 客户端不能被当成 frps
        assert_eq!(classify_service_name("frps").unwrap().0, "frps");
        assert_eq!(classify_service_name("frps.service").unwrap().0, "frps");
        assert!(classify_service_name("frpc").is_none());
        assert_eq!(classify_service_name("frp-server").unwrap().0, "frps");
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
        // 未知业务进程 → 业务应用（观测），中置信度手工导入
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

    /// docker inspect 输出：Java/compose 容器带发布端口、内部容器只有暴露端口、
    /// 非 running 容器必须被丢弃
    #[test]
    fn parse_docker_apps_extracts_ports_java_and_skips_stopped() {
        let output = concat!(
            "/person-ai-index1|running|eclipse-temurin:17-jre|/bin/sh -c|java -jar /app/app.jar|8080/tcp=0.0.0.0:8081;8080/tcp=:::8081;|172.17.0.5;|8080/tcp;9090/tcp;|\n",
            "/person-ai-index2|running|mycorp/index2:1.2|/entrypoint.sh||8080/tcp=127.0.0.1:8082;|172.20.0.3;|8080/tcp;|\n",
            "/mineru-stcp-visitor|running|python:3.11|python|main.py||172.17.0.6;|8000/tcp;|\n",
            "/old-job|exited|busybox|sh|||172.17.0.7;|80/tcp;|\n",
        );
        let apps = parse_docker_apps(output);
        assert_eq!(apps.len(), 3, "非 running 容器应被丢弃：{apps:?}");
        let index1 = &apps[0];
        assert_eq!(index1.name, "person-ai-index1");
        assert!(index1.java, "镜像/启动命令含 java 应标记为 Java 应用");
        assert!(index1.command.contains("java"), "{}", index1.command);
        assert_eq!(index1.container_ip, "172.17.0.5");
        assert_eq!(index1.exposed_ports, vec![8080, 9090]);
        assert_eq!(
            index1.ports,
            vec![
                DockerPort {
                    container_port: 8080,
                    host_port: Some(8081),
                    host_ip: "0.0.0.0".to_string()
                },
                DockerPort {
                    container_port: 8080,
                    host_port: Some(8081),
                    host_ip: "::".to_string()
                }
            ]
        );
        let index2 = &apps[1];
        assert!(!index2.java);
        let mineru = &apps[2];
        assert_eq!(mineru.exposed_ports, vec![8000]);
        assert!(mineru.ports.is_empty());
    }

    #[test]
    fn parse_docker_apps_tolerates_empty_and_broken_output() {
        assert!(parse_docker_apps("").is_empty());
        // docker 无权限 / 未安装时命令输出只有错误信息或空行
        assert!(parse_docker_apps("\n\n__NO_DOCKER__\n").is_empty());
        // 列数不对的行丢弃，不影响后面的合法行
        let output = "garbage line\n/ok-app|running|busybox|sh|||80/tcp=0.0.0.0:9000;|172.17.0.8;|80/tcp;\n";
        let apps = parse_docker_apps(output);
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].name, "ok-app");
    }

    /// docker / compose 部署的应用：有发布端口用「主机:端口」，只有容器网络用
    /// 「容器 IP:暴露端口」；已识别为中间件（mysql8）的容器不能重复出候选
    #[test]
    fn docker_app_candidates_use_published_port_then_container_network() {
        let servers = vec![server("srv-4", "162.14.101.154")];
        let mut services = HashMap::new();
        services.insert(
            "srv-4".to_string(),
            vec![
                row("svc-11", "person-ai-index1", "docker"),
                row("svc-12", "mineru-stcp-visitor", "docker"),
                row("svc-13", "mysql8", "docker"),
            ],
        );
        let mut apps = HashMap::new();
        apps.insert(
            "srv-4".to_string(),
            parse_docker_apps(concat!(
                "/person-ai-index1|running|eclipse-temurin:17-jre|java|-jar app.jar|8080/tcp=0.0.0.0:8081;|172.17.0.5;|8080/tcp;|\n",
                "/mineru-stcp-visitor|running|python:3.11|python|main.py||172.17.0.6;|8000/tcp;|\n",
                "/mysql8|running|mysql:8|mysqld||3306/tcp=0.0.0.0:3306;|172.17.0.2;|3306/tcp;|\n",
            )),
        );
        let items = docker_app_candidates(&servers, &services, &apps);
        assert_eq!(items.len(), 3, "中间件 + 两个应用容器都应有候选：{items:?}");
        let index1 = items
            .iter()
            .find(|item| item.name == "person-ai-index1")
            .unwrap();
        assert_eq!(index1.type_code, "java-app");
        assert_eq!(index1.address, "162.14.101.154:8081");
        assert_eq!(index1.install_type, "docker");
        assert_eq!(index1.service_record_id, "svc-11", "应回链服务基线行");
        assert_eq!(index1.confidence, CONFIDENCE_MEDIUM, "容器应用只做手工导入");
        assert!(index1.reason.contains("发布端口 8081"), "{}", index1.reason);

        let mineru = items
            .iter()
            .find(|item| item.name == "mineru-stcp-visitor")
            .unwrap();
        assert_eq!(mineru.type_code, "host-app");
        assert_eq!(mineru.address, "172.17.0.6:8000");
        assert!(mineru.reason.contains("仅容器网络"), "{}", mineru.reason);

        let mysql = items.iter().find(|item| item.type_code == "mysql").unwrap();
        assert_eq!(mysql.address, "162.14.101.154:3306");
        assert_eq!(mysql.confidence, CONFIDENCE_HIGH, "容器端口映射的中间件应可自动纳管");
    }

    /// 容器推导的中间件候选覆盖基线默认端口候选（mysql 实际发布在 3346），应用候选保留
    #[test]
    fn merge_docker_candidates_overrides_default_port_guess() {
        let servers = vec![server("srv-6", "162.14.101.154")];
        let mut services = HashMap::new();
        services.insert(
            "srv-6".to_string(),
            vec![
                row("svc-21", "mysql8", "docker"),
                row("svc-22", "person-ai-index1", "docker"),
            ],
        );
        let baseline = build_candidates(&servers, &services);
        assert_eq!(baseline.len(), 1, "基线只能按默认端口猜出 mysql：{baseline:?}");
        assert_eq!(baseline[0].address, "162.14.101.154:3306");

        let mut apps = HashMap::new();
        apps.insert(
            "srv-6".to_string(),
            parse_docker_apps(concat!(
                "/mysql8|running|mysql:8.0.26|mysqld||3306/tcp=0.0.0.0:3346;|172.17.0.2;|3306/tcp;33060/tcp;|\n",
                "/person-ai-index1|running|person-ai-index-java-node-runtime|java|-jar app.jar|8080/tcp=0.0.0.0:6545;|172.17.0.3;|8080/tcp;|\n",
            )),
        );
        let items = merge_docker_candidates(
            baseline,
            docker_app_candidates(&servers, &services, &apps),
        );
        let mysql = items.iter().find(|item| item.type_code == "mysql").unwrap();
        assert_eq!(mysql.address, "162.14.101.154:3346", "应使用容器真实发布端口");
        assert_eq!(mysql.confidence, CONFIDENCE_HIGH);
        assert_eq!(
            items.iter().filter(|item| item.type_code == "mysql").count(),
            1,
            "同一主机同类型不能重复"
        );
        let app = items.iter().find(|item| item.name == "person-ai-index1").unwrap();
        assert_eq!(app.type_code, "java-app");
        assert_eq!(app.address, "162.14.101.154:6545");
    }

    /// frp 隧道客户端（frpc）只做转发，不应被当成业务应用候选
    #[test]
    fn docker_app_candidates_skip_frp_tunnel_containers() {
        let servers = vec![server("srv-7", "10.0.0.7")];
        let mut apps = HashMap::new();
        apps.insert(
            "srv-7".to_string(),
            parse_docker_apps(
                "/mineru-stcp-visitor|running|nginx:1.23.1|/usr/local/bin/frpc|-c /etc/frp/mineru/frpc-visitor.toml||172.17.0.4;|80/tcp;|\n",
            ),
        );
        assert!(docker_app_candidates(&servers, &HashMap::new(), &apps).is_empty());
    }

    /// 只绑 127.0.0.1 的发布端口：候选地址必须是 127.0.0.1，否则 SSH 通道跳不过去
    #[test]
    fn docker_app_endpoint_uses_loopback_for_loopback_binding() {
        let apps = parse_docker_apps(
            "/app|running|eclipse-temurin:17|java|-jar app.jar|8080/tcp=127.0.0.1:18081;|172.17.0.4;|8080/tcp;|\n",
        );
        let (host, port) = docker_app_endpoint(&apps[0], "162.14.101.154").unwrap();
        assert_eq!(host, "127.0.0.1");
        assert_eq!(port, 18081);
    }

    /// frps 服务端要能识别：名字/镜像/命令任一含 frps 即按 frps 出高置信度候选，
    /// frpc 客户端仍然跳过
    #[test]
    fn docker_app_candidates_detect_frps_server() {
        let servers = vec![server("srv-8", "10.0.0.8")];
        let mut services = HashMap::new();
        services.insert("srv-8".to_string(), vec![row("svc-31", "frp", "docker")]);
        let mut apps = HashMap::new();
        apps.insert(
            "srv-8".to_string(),
            parse_docker_apps(concat!(
                "/frp|running|snowdreamtech/frps:latest|/usr/bin/frps|-c /etc/frp/frps.ini|7000/tcp=0.0.0.0:7000;|172.17.0.10;|7000/tcp;7500/tcp;8080/tcp;|\n",
                "/frpc-client|running|snowdreamtech/frpc:latest|/usr/bin/frpc|-c /etc/frp/frpc.ini||172.17.0.11;|\n",
            )),
        );
        let apps_by_server = &apps;
        let items = docker_app_candidates(&servers, &services, apps_by_server);
        assert_eq!(items.len(), 1, "只有 frps 应成为候选：{items:?}");
        let frps = &items[0];
        assert_eq!(frps.type_code, "frps");
        assert_eq!(frps.type_label, "FRP 服务端");
        assert_eq!(frps.address, "10.0.0.8:7000");
        assert_eq!(frps.confidence, CONFIDENCE_HIGH);
        assert_eq!(frps.service_record_id, "svc-31");
        assert!(frps.reason.contains("发布端口 7000"), "{}", frps.reason);

        let app = &parse_docker_apps(
            "/frp|running|snowdreamtech/frps:latest|/usr/bin/frps|-c /etc/frp/frps.ini||172.17.0.10;|7000/tcp;|\n",
        )[0];
        assert_eq!(frp_role(app), FrpRole::Server);
    }

    #[test]
    fn docker_app_candidates_skip_container_without_any_endpoint() {
        let servers = vec![server("srv-5", "10.0.0.50")];
        let mut apps = HashMap::new();
        apps.insert(
            "srv-5".to_string(),
            parse_docker_apps(
                "/no-port-app|running|busybox|sh||||172.17.0.9;|\n",
            ),
        );
        assert!(docker_app_candidates(&servers, &HashMap::new(), &apps).is_empty());
    }
}