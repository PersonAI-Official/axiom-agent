//! 依赖关系自动发现（图库 DEPENDS_ON 边的自动写入方）
//!
//! 背景（用户决策）：依赖关系必须自动推断，不能靠几十台机器上逐个手点。人工登记只作为
//! 兜底，自动发现负责把「运行期真实调用关系」补进图库。
//!
//! 判据（只读、可解释、不猜）：
//! - 在每台已纳管主机上采 `ss -Hltnp` + `ss -Htnp state established`（无 ss 时回退 netstat）；
//! - 监听表给出「哪个 pid 监听哪个端口」，端口若命中本机某资源 ⇒ 该 pid 就是该资源的进程；
//! - 同一 pid 的 established 连接，对端地址:端口若命中另一条已纳管资源 ⇒
//!   `资源A -[:DEPENDS_ON]-> 资源B`（A 的连接打向 B，B 故障 A 受影响）。
//!
//! 稳定性（避免网络抖动造成边来回跳）：
//! - 连续 2 轮观测到同一对才落边；
//! - 自动边连续 3 轮未再观测到才删除；
//! - 只写 `origin=auto` 的边，人工边既不会被覆盖也不会被删；
//! - 图库打开失败时整块跳过，不影响采集与页面。

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use crab_storage::{
    OpsResourceMapper, OpsResourcePo, OpsServerMapper, OpsServerPo, SystemConfigMapper,
};
use futures_util::{stream, StreamExt};
use tokio::time::sleep;

use super::resource_topology::{ResourceTopology, ORIGIN_AUTO};
use super::ssh_connection_pool::SshConnectionPool;

/// 开关（1 = 自动发现依赖，0 = 关闭；默认开启）
const KEY_ENABLED: &str = "opsAutoDependencyEnabled";
/// 轮询周期（秒，默认 300；最小 60，避免把几十台主机扫成负担）
const KEY_INTERVAL: &str = "opsAutoDependencyIntervalSec";

/// 连续观测多少轮才落边 / 连续缺失多少轮才删边
const CONFIRM_ROUNDS: u64 = 2;
const EXPIRE_ROUNDS: u64 = 3;
/// 每轮并发扫描的主机数（SSH 会话池复用一个连接，4 路足够）
const SCAN_CONCURRENCY: usize = 4;

/// 单机扫描命令：固定模板，无任何外部拼接
pub(crate) const DEPENDENCY_SCAN_CMD: &str = r#"PATH=/usr/sbin:/sbin:/usr/bin:/bin; export PATH
echo '##LISTEN'
ss -Hltnp 2>/dev/null || netstat -tlnp 2>/dev/null
echo '##ESTAB'
ss -Htnp state established 2>/dev/null || netstat -tnp 2>/dev/null
"#;

/// 网络端点（对端地址 + 端口）
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Endpoint {
    pub host: String,
    pub port: i64,
}

/// 监听项：本机某端口 + 进程 pid
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ListenEntry {
    pub port: i64,
    pub pid: Option<u32>,
    /// `ss -p` 里的进程名（判断「这是哪个应用」用；netstat 没有）
    pub comm: Option<String>,
}

/// 已建立连接：本端端口 + 对端 + 本端进程 pid
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ConnEntry {
    pub local_port: i64,
    pub peer: Endpoint,
    pub pid: Option<u32>,
    pub comm: Option<String>,
}

/// 一轮扫描的产出
#[derive(Debug, Default)]
pub struct DependencyInferOutcome {
    /// 扫到的主机数 / 失败主机数
    pub servers: usize,
    pub failed: usize,
    /// 本轮观测到的资源对（未确认）
    pub observed: usize,
    /// 新落库的自动边 / 清理掉的自动边
    pub added: usize,
    pub removed: usize,
    /// 本轮看到的主机应用数 / 应用→中间件边数
    pub apps: usize,
    pub app_edges: usize,
}

pub struct ResourceDependencyInfer {
    topology: Option<Arc<ResourceTopology>>,
    ssh_pool: Arc<SshConnectionPool>,
    server_mapper: Arc<dyn OpsServerMapper>,
    resource_mapper: Arc<dyn OpsResourceMapper>,
    config_mapper: Arc<dyn SystemConfigMapper>,
}

impl ResourceDependencyInfer {
    pub fn new(
        server_mapper: Arc<dyn OpsServerMapper>,
        resource_mapper: Arc<dyn OpsResourceMapper>,
        config_mapper: Arc<dyn SystemConfigMapper>,
        topology: Option<Arc<ResourceTopology>>,
        ssh_pool: Arc<SshConnectionPool>,
    ) -> Self {
        Self {
            topology,
            ssh_pool,
            server_mapper,
            resource_mapper,
            config_mapper,
        }
    }

    /// 后台循环：等采集/发现热身，再按周期自动推断
    pub async fn run(self: Arc<Self>) {
        sleep(Duration::from_secs(90)).await;
        let mut observed_streak: HashMap<(String, String), u64> = HashMap::new();
        let mut miss_streak: HashMap<(String, String), u64> = HashMap::new();
        let mut app_streak: HashMap<(String, String), u64> = HashMap::new();
        let mut app_miss: HashMap<(String, String), u64> = HashMap::new();
        let mut app_seen: HashMap<String, u64> = HashMap::new();
        let mut first = true;
        loop {
            let interval = self.read_interval_secs().await;
            if !first {
                sleep(Duration::from_secs(interval)).await;
            }
            first = false;
            if !self.enabled().await {
                continue;
            }
            match self
                .scan_once(
                    &mut observed_streak,
                    &mut miss_streak,
                    &mut app_streak,
                    &mut app_miss,
                    &mut app_seen,
                )
                .await
            {
                Ok(outcome) if outcome.added > 0 || outcome.removed > 0 => tracing::info!(
                    servers = outcome.servers,
                    failed = outcome.failed,
                    observed = outcome.observed,
                    added = outcome.added,
                    removed = outcome.removed,
                    apps = outcome.apps,
                    app_edges = outcome.app_edges,
                    "[ops] 依赖自动发现：已更新图库边"
                ),
                // 每轮一条 info：让运维能确认「自动发现是否在跑、扫了几台、看到几对」
                Ok(outcome) => tracing::info!(
                    servers = outcome.servers,
                    failed = outcome.failed,
                    observed = outcome.observed,
                    added = outcome.added,
                    removed = outcome.removed,
                    apps = outcome.apps,
                    app_edges = outcome.app_edges,
                    "[ops] 依赖自动发现：一轮完成"
                ),
                Err(e) => tracing::warn!(error = %e, "[ops] 依赖自动发现失败"),
            }
        }
    }

    /// 跑一轮：主机扫描 → 解析 → 解析资源对 → 稳定确认后写图库
    pub async fn scan_once(
        &self,
        observed_streak: &mut HashMap<(String, String), u64>,
        miss_streak: &mut HashMap<(String, String), u64>,
        app_streak: &mut HashMap<(String, String), u64>,
        app_miss: &mut HashMap<(String, String), u64>,
        app_seen: &mut HashMap<String, u64>,
    ) -> Result<DependencyInferOutcome, String> {
        let Some(graph) = self.topology.clone() else {
            return Ok(DependencyInferOutcome::default());
        };
        let servers = self
            .server_mapper
            .select_all()
            .await
            .map_err(|e| format!("查询主机清单失败：{e}"))?;
        let resources = self
            .resource_mapper
            .select_all_for_graph()
            .await
            .map_err(|e| format!("查询资源清单失败：{e}"))?;

        // 图里的「整体关系」：先补齐服务器节点，以及资源 → 服务器 的部署边
        for server in &servers {
            if let Err(e) = graph.upsert_server_node(
                &server.id,
                &server.name,
                &server.host,
                &server.status,
            ) {
                tracing::debug!(server = %server.name, error = %e, "[ops] 依赖自动发现：服务器节点写入失败");
            }
        }
        // 已删除服务器的节点 / 主机应用 / 部署边：删除入口已即时清理，这里每轮兜底
        // （覆盖旧版本残留、删除时图库不可用、进程中断等漏清场景）
        let server_ids: HashSet<String> = servers.iter().map(|server| server.id.clone()).collect();
        match graph.prune_servers(&server_ids) {
            Ok(0) => {}
            Ok(removed) => tracing::info!(
                removed,
                "[ops] 依赖自动发现：清理已删除服务器的图数据"
            ),
            Err(e) => tracing::warn!(error = %e, "[ops] 依赖自动发现：清理已删除服务器的图数据失败"),
        }
        for resource in &resources {
            if resource.server_id.trim().is_empty() {
                continue;
            }
            let _ = graph.add_runs_on(&resource.id, &resource.server_id, "resource");
        }

        let index = ResourceIndex::build(&servers, &resources);
        let targets: Vec<OpsServerPo> = servers
            .into_iter()
            .filter(|s| matches!(s.status.as_str(), "online" | "warning"))
            .collect();
        let mut outcome = DependencyInferOutcome {
            servers: targets.len(),
            ..Default::default()
        };

        let scans = stream::iter(targets)
            .map(|server| {
                let pool = self.ssh_pool.clone();
                async move {
                    let result = pool.exec(&server.id, DEPENDENCY_SCAN_CMD, None).await;
                    (server, result)
                }
            })
            .buffer_unordered(SCAN_CONCURRENCY)
            .collect::<Vec<_>>()
            .await;

        let mut observed: HashSet<(String, String)> = HashSet::new();
        let mut app_observed: HashSet<(String, String)> = HashSet::new();
        let mut seen_apps: HashSet<String> = HashSet::new();
        let mut healthy_servers: HashSet<String> = HashSet::new();
        for (server, result) in scans {
            let result = match result {
                Ok(result) if result.exit_code == 0 => result,
                Ok(result) => {
                    outcome.failed += 1;
                    tracing::debug!(
                        server = %server.name,
                        exit = result.exit_code,
                        stderr = %result.stderr.trim(),
                        "[ops] 依赖自动发现：主机扫描失败"
                    );
                    continue;
                }
                Err(e) => {
                    outcome.failed += 1;
                    tracing::debug!(
                        server = %server.name,
                        error = %e,
                        "[ops] 依赖自动发现：SSH 扫描失败"
                    );
                    continue;
                }
            };
            healthy_servers.insert(server.id.clone());
            let (listens, conns) = parse_scan(&result.stdout);
            tracing::debug!(
                server = %server.name,
                bytes = result.stdout.len(),
                listens = listens.len(),
                conns = conns.len(),
                conns_with_pid = conns.iter().filter(|c| c.pid.is_some()).count(),
                listen_with_pid = listens.iter().filter(|l| l.pid.is_some()).count(),
                "[ops] 依赖自动发现：解析结果"
            );
            let mut pid_ports: HashMap<u32, Vec<i64>> = HashMap::new();
            let mut pid_comm: HashMap<u32, String> = HashMap::new();
            for listen in listens {
                if let Some(pid) = listen.pid {
                    pid_ports.entry(pid).or_default().push(listen.port);
                    if let Some(comm) = listen.comm {
                        pid_comm.entry(pid).or_insert(comm);
                    }
                }
            }
            for conn in conns {
                let Some(pid) = conn.pid else { continue };
                let Some(ports) = pid_ports.get(&pid) else {
                    continue;
                };
                let Some(target) = index.resolve_peer(&server.id, &conn.peer) else {
                    continue;
                };
                let comm = pid_comm
                    .get(&pid)
                    .cloned()
                    .or(conn.comm.clone())
                    .unwrap_or_else(|| format!("pid-{pid}"));
                for port in ports {
                    match index.resource_on_server_port(&server.id, *port) {
                        Some(source) => {
                            if source == target {
                                continue;
                            }
                            observed.insert((source.to_string(), target.to_string()));
                        }
                        None => {
                            // 不是已纳管资源的进程：把「主机应用」本身建成节点，
                            // 这样图里能看到「哪个应用跑在哪台服务器、依赖哪个中间件」
                            let rid = format!("hostapp:{}:{}", server.id, port);
                            if let Err(e) = graph.upsert_app_node(
                                &rid,
                                &format!("{comm} :{port}"),
                                "host-app",
                                &server.id,
                            ) {
                                tracing::debug!(app = %rid, error = %e, "[ops] 依赖自动发现：应用节点写入失败");
                                continue;
                            }
                            let _ = graph.add_runs_on(&rid, &server.id, "app");
                            seen_apps.insert(rid.clone());
                            app_observed.insert((rid, target.to_string()));
                        }
                    }
                }
            }
        }
        outcome.observed = observed.len();

        // 1) 观测累计到阈值后落边（人工边已存在时 add 返回 false，不覆盖来源）
        for pair in &observed {
            let streak = observed_streak.entry(pair.clone()).or_insert(0);
            *streak += 1;
            if *streak < CONFIRM_ROUNDS {
                continue;
            }
            if graph
                .add_edge_with_origin(&pair.0, &pair.1, ORIGIN_AUTO)
                .unwrap_or(false)
            {
                outcome.added += 1;
                tracing::info!(
                    from = %pair.0,
                    to = %pair.1,
                    "[ops] 依赖自动发现：新增依赖边"
                );
            }
            miss_streak.remove(pair);
        }

        // 2) 自动边失联清理（人工边永不在这里处理）
        let existing = graph.list_edges().unwrap_or_default();
        for edge in existing.iter().filter(|e| e.origin == ORIGIN_AUTO) {
            let pair = (edge.from.clone(), edge.to.clone());
            if observed.contains(&pair) {
                continue;
            }
            let miss = miss_streak.entry(pair.clone()).or_insert(0);
            *miss += 1;
            if *miss < EXPIRE_ROUNDS {
                continue;
            }
            if graph
                .remove_edge_by_origin(&edge.from, &edge.to, ORIGIN_AUTO)
                .is_ok()
            {
                outcome.removed += 1;
                tracing::info!(
                    from = %edge.from,
                    to = %edge.to,
                    "[ops] 依赖自动发现：清理已失效的依赖边"
                );
            }
            miss_streak.remove(&pair);
            observed_streak.remove(&pair);
        }

        // 3) 主机应用 → 中间件：应用节点本轮已建好，这里只做边的稳定确认
        for pair in &app_observed {
            let streak = app_streak.entry(pair.clone()).or_insert(0);
            *streak += 1;
            if *streak < CONFIRM_ROUNDS {
                continue;
            }
            if graph
                .add_app_edge(&pair.0, &pair.1, ORIGIN_AUTO)
                .unwrap_or(false)
            {
                outcome.app_edges += 1;
                tracing::info!(
                    app = %pair.0,
                    to = %pair.1,
                    "[ops] 依赖自动发现：新增应用依赖边"
                );
            }
            app_miss.remove(pair);
        }
        for edge in graph.list_app_edges().unwrap_or_default() {
            let pair = (edge.from.clone(), edge.to.clone());
            if app_observed.contains(&pair) {
                continue;
            }
            let miss = app_miss.entry(pair.clone()).or_insert(0);
            *miss += 1;
            if *miss < EXPIRE_ROUNDS {
                continue;
            }
            let _ = graph.remove_app_edge(&edge.from, &edge.to, ORIGIN_AUTO);
            app_miss.remove(&pair);
            app_streak.remove(&pair);
        }

        // 4) 消失的主机应用节点清理（只看本轮扫描成功的主机；连续 3 轮没看到才删）
        for app in graph.list_apps().unwrap_or_default() {
            let server_healthy = healthy_servers.contains(&app.server_id);
            if seen_apps.contains(&app.id) {
                app_seen.remove(&app.id);
                continue;
            }
            if !server_healthy {
                continue;
            }
            let miss = app_seen.entry(app.id.clone()).or_insert(0);
            *miss += 1;
            if *miss >= EXPIRE_ROUNDS {
                let _ = graph.delete_app_node(&app.id);
                app_seen.remove(&app.id);
            }
        }
        outcome.apps = seen_apps.len();

        Ok(outcome)
    }

    async fn enabled(&self) -> bool {
        self.read_u64_config(KEY_ENABLED, 0, 1, 1).await == 1
    }

    async fn read_interval_secs(&self) -> u64 {
        self.read_u64_config(KEY_INTERVAL, 60, 86_400, 300).await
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
}

/// 资源/主机索引：把「地址:端口」映射成资源 id
struct ResourceIndex {
    /// (server_id, 端口) → 资源 id（同机资源用端口定位，最稳）
    by_server_port: HashMap<(String, i64), String>,
    /// (主机地址, 端口) → 资源 id（跨机直连对端解析）
    by_host_port: HashMap<(String, i64), String>,
    /// 主机地址 → server_id（对端是另一台已纳管主机时，按该机端口定位）
    host_to_server: HashMap<String, String>,
}

impl ResourceIndex {
    fn build(servers: &[OpsServerPo], resources: &[OpsResourcePo]) -> Self {
        let mut by_server_port = HashMap::new();
        let mut by_host_port = HashMap::new();
        let mut host_to_server = HashMap::new();
        for server in servers {
            let host = normalize_host(&server.host);
            if !host.is_empty() {
                host_to_server.insert(host, server.id.clone());
            }
        }
        for resource in resources {
            let Some((host, port)) = split_host_port(&resource.address) else {
                continue;
            };
            let host = normalize_host(&host);
            if !host.is_empty() {
                by_host_port
                    .entry((host, port))
                    .or_insert_with(|| resource.id.clone());
            }
            if !resource.server_id.trim().is_empty() {
                by_server_port
                    .entry((resource.server_id.clone(), port))
                    .or_insert_with(|| resource.id.clone());
            }
        }
        Self {
            by_server_port,
            by_host_port,
            host_to_server,
        }
    }

    fn resource_on_server_port(&self, server_id: &str, port: i64) -> Option<&str> {
        self.by_server_port
            .get(&(server_id.to_string(), port))
            .map(String::as_str)
    }

    /// 解析对端地址:端口对应的资源；本机回环或同主机直接按端口命中
    fn resolve_peer(&self, server_id: &str, peer: &Endpoint) -> Option<&str> {
        let host = normalize_host(&peer.host);
        let loopback = matches!(host.as_str(), "127.0.0.1" | "::1" | "localhost" | "");
        if loopback {
            return self.resource_on_server_port(server_id, peer.port);
        }
        if let Some(target_server) = self.host_to_server.get(&host) {
            return self.resource_on_server_port(target_server, peer.port);
        }
        self.by_host_port
            .get(&(host, peer.port))
            .map(String::as_str)
    }
}

/// 解析 ss / netstat 混合输出（按 `##LISTEN` / `##ESTAB` 分段）
pub(crate) fn parse_scan(text: &str) -> (Vec<ListenEntry>, Vec<ConnEntry>) {
    let mut listens = Vec::new();
    let mut conns = Vec::new();
    let mut section = "";
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with("##") {
            section = if line.contains("LISTEN") {
                "listen"
            } else if line.contains("ESTAB") {
                "estab"
            } else {
                ""
            };
            continue;
        }
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 4 {
            continue;
        }
        let is_netstat = fields[0].starts_with("tcp") || fields[0].starts_with("udp");
        // ss 的两副面孔：
        // - 多状态/监听输出带 State 列：local=3, peer=4
        // - `state established` + -H 单状态过滤时常**省掉 State 列**：local=2, peer=3
        let compact_ss = fields[0].chars().all(|c| c.is_ascii_digit())
            && fields[1].chars().all(|c| c.is_ascii_digit());
        let (local_idx, peer_idx) = if compact_ss { (2, 3) } else { (3, 4) };
        if fields.len() <= peer_idx {
            continue;
        }
        let Some((_, local_port)) = split_host_port(fields[local_idx]) else {
            continue;
        };
        let process_token = fields[fields.len() - 1];
        let pid = parse_pid(process_token);
        let comm = parse_comm(process_token);
        if section == "listen" {
            // netstat 的监听行状态在第 6 列；ss 已是 LISTEN
            if is_netstat && fields.get(5).map(|s| *s != "LISTEN").unwrap_or(true) {
                continue;
            }
            listens.push(ListenEntry {
                port: local_port,
                pid,
                comm,
            });
        } else if section == "estab" {
            if is_netstat {
                let state = fields.get(5).copied().unwrap_or("");
                if !state.starts_with("ESTAB") {
                    continue;
                }
            } else if !compact_ss && fields[0] != "ESTAB" {
                continue;
            }
            let Some(peer) = split_host_port(fields[peer_idx]).map(|(host, port)| Endpoint { host, port })
            else {
                continue;
            };
            conns.push(ConnEntry {
                local_port,
                peer,
                pid,
                comm,
            });
        }
    }
    (listens, conns)
}

/// 解析 `host:port` / `[::1]:6379` / `*:22`（也用于 ss 的 local/peer 列）
pub(crate) fn split_host_port(raw: &str) -> Option<(String, i64)> {
    let token = raw.trim();
    if token.is_empty() {
        return None;
    }
    let (host, port) = token.rsplit_once(':')?;
    if port.is_empty() || !port.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let port = port.parse::<i64>().ok()?;
    if !(1..=65535).contains(&port) {
        return None;
    }
    Some((host.to_string(), port))
}

/// 解析进程 pid：ss 的 `users:(("java",pid=1234,fd=88))` 或 netstat 的 `1234/java`
/// 从 `users:(("nginx",pid=123,fd=4))` 里取进程名；netstat 的 `123/nginx` 取斜杠后
pub(crate) fn parse_comm(token: &str) -> Option<String> {
    if token.contains("users:((") {
        let start = token.find("users:((\"")? + "users:((\"".len();
        let rest = &token[start..];
        let end = rest.find('"')?;
        let comm = rest[..end].trim();
        if comm.is_empty() {
            return None;
        }
        return Some(comm.to_string());
    }
    if token.contains('/') {
        let comm = token.split('/').nth(1)?.trim();
        if comm.is_empty() {
            return None;
        }
        return Some(comm.to_string());
    }
    None
}

fn parse_pid(token: &str) -> Option<u32> {
    if let Some(idx) = token.find("pid=") {
        let digits: String = token[idx + 4..]
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        return digits.parse().ok();
    }
    if token.contains('/') {
        let head = token.split('/').next()?;
        if head.chars().all(|c| c.is_ascii_digit()) {
            return head.parse().ok();
        }
    }
    None
}

pub(crate) fn normalize_host(raw: &str) -> String {
    let host = raw
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    if host == "0.0.0.0" || host == "*" || host == "::" {
        return String::new();
    }
    host
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ss_output() {
        let stdout = "##LISTEN\n\
LISTEN 0 128 127.0.0.1:6379 0.0.0.0:* users:((\"redis-server\",pid=912,fd=6))\n\
LISTEN 0 128 0.0.0.0:9092 0.0.0.0:* users:((\"java\",pid=1234,fd=90))\n\
##ESTAB\n\
ESTAB 0 0 10.0.0.5:51234 10.0.0.7:9092 users:((\"java\",pid=1234,fd=88))\n\
ESTAB 0 0 10.0.0.5:41234 10.0.0.8:6379 users:((\"java\",pid=1234,fd=91))\n";
        let (listens, conns) = parse_scan(stdout);
        assert_eq!(listens.len(), 2);
        assert_eq!(listens[0].port, 6379);
        assert_eq!(listens[0].pid, Some(912));
        assert_eq!(conns.len(), 2);
        assert_eq!(conns[0].local_port, 51234);
        assert_eq!(conns[0].peer.host, "10.0.0.7");
        assert_eq!(conns[0].peer.port, 9092);
        assert_eq!(conns[0].pid, Some(1234));
    }

    #[test]
    fn parses_ss_established_without_state_column() {
        // 实测：`ss -Htnp state established` 在部分 iproute2 版本会省掉 State 列
        let stdout = "##LISTEN\n\
LISTEN 0 128 10.106.251.189:6379 0.0.0.0:* users:((\"redis-server\",pid=2554,fd=6))\n\
##ESTAB\n\
0 0 10.106.251.189:36556 10.106.251.87:6379 users:((\"redis-server\",pid=2554,fd=10))\n\
0 0 10.106.251.189:50377 10.106.251.87:6379 users:((\"redis-sentinel\",pid=2562,fd=7))\n";
        let (listens, conns) = parse_scan(stdout);
        assert_eq!(listens.len(), 1);
        assert_eq!(listens[0].port, 6379);
        assert_eq!(conns.len(), 2);
        assert_eq!(conns[0].local_port, 36556);
        assert_eq!(conns[0].peer.host, "10.106.251.87");
        assert_eq!(conns[0].peer.port, 6379);
        assert_eq!(conns[0].pid, Some(2554));
    }

    #[test]
    fn parses_process_comm() {
        assert_eq!(
            parse_comm("users:((\"java\",pid=1234,fd=88))"),
            Some("java".to_string())
        );
        assert_eq!(
            parse_comm("users:((\"nginx\",pid=1,fd=6),(\"nginx\",pid=2,fd=6))"),
            Some("nginx".to_string())
        );
        assert_eq!(parse_comm("1234/java"), Some("java".to_string()));
        assert_eq!(parse_comm("-"), None);
    }

    #[test]
    fn parses_netstat_output() {
        let stdout = "##LISTEN\n\
tcp 0 0 0.0.0.0:8080 0.0.0.0:* LISTEN 4321/java\n\
tcp6 0 0 :::9092 :::* LISTEN 5678/java\n\
##ESTAB\n\
tcp 0 0 10.0.0.5:40001 10.0.0.9:9092 ESTABLISHED 4321/java\n\
tcp 0 0 10.0.0.5:40002 10.0.0.9:3306 ESTABLISHED -\n\
tcp 0 0 10.0.0.5:40003 10.0.0.9:5672 TIME_WAIT -\n";
        let (listens, conns) = parse_scan(stdout);
        assert_eq!(listens.len(), 2);
        assert_eq!(listens[1].port, 9092);
        assert_eq!(listens[1].pid, Some(5678));
        // TIME_WAIT 不算运行期依赖；无 pid 的行保留但对端解析不影响（pid 为 None 会被跳过）
        assert_eq!(conns.len(), 2);
        assert_eq!(conns[0].peer.port, 9092);
        assert_eq!(conns[1].pid, None);
    }

    fn server_po(id: &str, host: &str) -> OpsServerPo {
        OpsServerPo {
            id: id.to_string(),
            name: id.to_string(),
            host: host.to_string(),
            port: 22,
            username: "root".to_string(),
            auth_type: "password".to_string(),
            credential: None,
            distro: String::new(),
            tags: String::new(),
            location: String::new(),
            status: "online".to_string(),
            last_connected_at: None,
            create_time: None,
            update_time: None,
            notify_channel_ids: String::new(),
            group_id: String::new(),
            metric_source: "ssh".to_string(),
            metric_instance: String::new(),
        }
    }

    fn resource_po(id: &str, server_id: &str, address: &str) -> OpsResourcePo {
        OpsResourcePo {
            id: id.to_string(),
            kind: "middleware".to_string(),
            type_code: "generic".to_string(),
            name: id.to_string(),
            server_id: server_id.to_string(),
            app_id: String::new(),
            data_plane: "probe".to_string(),
            address: address.to_string(),
            credential: None,
            install_type: "direct".to_string(),
            service_record_id: String::new(),
            probe_url: None,
            params_json: "{}".to_string(),
            status: "online".to_string(),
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

    #[test]
    fn resolves_peers_by_server_and_host() {
        let servers = vec![server_po("srv-app", "10.0.0.5"), server_po("srv-mw", "10.0.0.7")];
        let resources = vec![
            resource_po("res-tomcat", "srv-app", "10.0.0.5:8080"),
            resource_po("res-kafka", "srv-mw", "10.0.0.7:9092"),
        ];
        let index = ResourceIndex::build(&servers, &resources);
        assert_eq!(index.resource_on_server_port("srv-app", 8080), Some("res-tomcat"));
        assert_eq!(
            index.resolve_peer(
                "srv-app",
                &Endpoint {
                    host: "10.0.0.7".into(),
                    port: 9092
                }
            ),
            Some("res-kafka")
        );
        // 回环地址按同机端口解析
        assert_eq!(
            index.resolve_peer(
                "srv-mw",
                &Endpoint {
                    host: "127.0.0.1".into(),
                    port: 9092
                }
            ),
            Some("res-kafka")
        );
    }
}