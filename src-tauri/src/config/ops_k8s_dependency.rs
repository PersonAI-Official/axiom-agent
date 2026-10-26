//! K8s 业务负载 → 中间件 的依赖自动发现（图库 `:Workload` 节点 + DEPENDS_ON 边）
//!
//! 背景：主机层的连接观测（resource_dependency_infer）看不到 pod 网络命名空间里的
//! 进程，所以「业务应用 → 中间件」这类关系在 K8s 环境里永远扫不到。用户要求把图节点
//! 扩到 Service/Workload，并且不要人工逐条点。
//!
//! 判据（静态、可解释、只读）：
//! - 在候选控制节点上 `kubectl get pods -A -o json` / `get cm -A -o json`；
//! - 从 pod 的环境变量、容器 args、ConfigMap 内容里提取 `地址:端口` 引用
//!   （`REDIS_URL=10.106.251.17:6379`、`SW_STORAGE_ES_CLUSTER_NODES=10.55.1.95:9200`）；
//! - 引用能命中某条已纳管资源的 `地址:端口` ⇒ `工作负载 -[:DEPENDS_ON]-> 资源`；
//! - 只有主机地址没有端口的（`REDIS_HOST=10.106.251.17`）按变量名给默认端口再匹配。
//!
//! 稳定性：连续 2 轮看到才落边、连续 3 轮看不到才删边；工作负载节点消失 3 轮后清理。
//! 只处理 `origin=k8s` 的边，人工边与主机连接观测边都不受影响。

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use crab_storage::{OpsResourceMapper, OpsServerMapper, SystemConfigMapper};
use futures_util::{stream, StreamExt};
use serde_json::Value;
use tokio::time::sleep;

use super::resource_dependency_infer::{normalize_host, split_host_port};
use super::resource_topology::{ResourceTopology, ORIGIN_K8S};
use super::ssh_connection_pool::SshConnectionPool;

/// 开关（1 = 自动推断 K8s 依赖，0 = 关闭；默认开启）
const KEY_ENABLED: &str = "opsK8sDependencyEnabled";
/// 轮询周期（秒，默认 600；最小 60）
const KEY_INTERVAL: &str = "opsK8sDependencyIntervalSec";

/// K8s 引用是配置声明证据（不是瞬时网络连接），首轮即落边；缺失仍要连续 3 轮才删
const CONFIRM_ROUNDS: u64 = 1;
const EXPIRE_ROUNDS: u64 = 3;
/// 重新探测集群控制节点的周期（秒）
const CLUSTER_REFRESH_SECS: u64 = 1800;
/// 并发拉取集群对象数
const FETCH_CONCURRENCY: usize = 4;

/// 控制节点探测：找到可用的 kubeconfig 与集群 uid（同一集群多控制节点会去重）
pub(crate) const CLUSTER_PROBE_CMD: &str = r#"PATH=/usr/local/bin:/usr/bin:/bin; export PATH
for kc in /etc/kubernetes/admin.conf /root/.kube/config "$HOME/.kube/config"; do
  [ -r "$kc" ] || continue
  uid=$(kubectl --kubeconfig "$kc" --request-timeout=8s get ns kube-system -o jsonpath='{.metadata.uid}' 2>/dev/null)
  if [ -n "$uid" ]; then
    echo '##KUBECONFIG'
    echo "$kc"
    echo '##UID'
    echo "$uid"
    exit 0
  fi
done
exit 1
"#;

/// 环境变量名 → 默认端口（变量里只有主机没有端口时用）
const PORT_KEYWORDS: &[(&str, i64)] = &[
    ("REDIS", 6379),
    ("KAFKA", 9092),
    ("BROKER", 9092),
    ("RABBIT", 5672),
    ("AMQP", 5672),
    ("ELASTIC", 9200),
    ("ES_", 9200),
    ("MONGO", 27017),
    ("ZOOKEEPER", 2181),
    ("ZK_", 2181),
    ("ETCD", 2379),
    ("MINIO", 9000),
    ("S3_", 9000),
    ("NACOS", 8848),
    ("PROMETHEUS", 9090),
];

/// 一轮推断的产出
#[derive(Debug, Default)]
pub struct K8sDependencyOutcome {
    pub clusters: usize,
    pub failed: usize,
    pub workloads: usize,
    pub observed: usize,
    pub added: usize,
    pub removed: usize,
}

/// 发现到的 K8s 集群（控制节点 + kubeconfig + uid）
#[derive(Debug, Clone)]
struct Cluster {
    server_id: String,
    server_name: String,
    kubeconfig: String,
    uid: String,
}

/// 工作负载引用（rid + 展示名 + 该负载引用到的地址）
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WorkloadRefs {
    pub rid: String,
    pub name: String,
    pub kind: String,
    pub namespace: String,
    /// 该工作负载的 pod 所在节点 IP（用于 RUNS_ON → 服务器）
    pub hosts: Vec<String>,
    pub refs: Vec<(String, Option<i64>)>,
}

/// 资源地址索引：`(host, port) → resource_id`；无端口时按「主机上唯一资源」兜底
struct TargetIndex {
    by_host_port: HashMap<(String, i64), String>,
    unique_by_host: HashMap<String, Option<String>>,
}

impl TargetIndex {
    fn build(resources: &[crab_storage::OpsResourcePo]) -> Self {
        Self::build_from(
            resources
                .iter()
                .map(|resource| (resource.id.as_str(), resource.address.as_str())),
        )
    }

    fn build_from<'a>(pairs: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        let mut by_host_port = HashMap::new();
        let mut unique_by_host: HashMap<String, Option<String>> = HashMap::new();
        for (id, address) in pairs {
            let Some((host, port)) = split_host_port(address) else {
                continue;
            };
            let host = normalize_host(&host);
            if host.is_empty() {
                continue;
            }
            by_host_port
                .entry((host.clone(), port))
                .or_insert_with(|| id.to_string());
            unique_by_host
                .entry(host)
                .and_modify(|slot| *slot = None)
                .or_insert_with(|| Some(id.to_string()));
        }
        Self {
            by_host_port,
            unique_by_host,
        }
    }

    fn resolve(&self, host: &str, port: Option<i64>) -> Option<&str> {
        let host = normalize_host(host);
        if host.is_empty() {
            return None;
        }
        if let Some(port) = port {
            return self
                .by_host_port
                .get(&(host, port))
                .map(String::as_str);
        }
        self.unique_by_host.get(&host).and_then(|slot| slot.as_deref())
    }
}

pub struct K8sDependencyInfer {
    topology: Option<Arc<ResourceTopology>>,
    ssh_pool: Arc<SshConnectionPool>,
    server_mapper: Arc<dyn OpsServerMapper>,
    resource_mapper: Arc<dyn OpsResourceMapper>,
    config_mapper: Arc<dyn SystemConfigMapper>,
}

impl K8sDependencyInfer {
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

    /// 后台循环：等主机采集热身，再按周期推断
    pub async fn run(self: Arc<Self>) {
        sleep(Duration::from_secs(150)).await;
        let mut clusters: Vec<Cluster> = Vec::new();
        let mut probed_round: u64 = 0;
        let mut observed_streak: HashMap<(String, String), u64> = HashMap::new();
        let mut miss_streak: HashMap<(String, String), u64> = HashMap::new();
        let mut workload_miss: HashMap<String, u64> = HashMap::new();
        let mut first = true;
        let mut round: u64 = 0;
        loop {
            let interval = self.read_interval_secs().await;
            if !first {
                sleep(Duration::from_secs(interval)).await;
            }
            first = false;
            round += 1;
            if !self.enabled().await {
                continue;
            }
            let since_probe = round.saturating_sub(probed_round);
            // 还没发现集群时每轮都重试（探测本身很轻）；已发现后半小时刷新一次
            let probe_due = if clusters.is_empty() {
                since_probe >= 1
            } else {
                since_probe * interval >= CLUSTER_REFRESH_SECS
            };
            if probe_due {
                probed_round = round;
                match self.detect_clusters().await {
                    Ok(found) => {
                        clusters = found;
                        for cluster in &clusters {
                            tracing::info!(
                                server = %cluster.server_name,
                                uid = %cluster.uid,
                                "[ops] K8s 依赖发现：发现集群"
                            );
                        }
                        tracing::info!(
                            clusters = clusters.len(),
                            "[ops] K8s 依赖发现：集群探测完成"
                        );
                    }
                    Err(e) => tracing::warn!(error = %e, "[ops] K8s 依赖发现：集群探测失败"),
                }
            }
            if clusters.is_empty() {
                continue;
            }
            match self
                .round(
                    &clusters,
                    &mut observed_streak,
                    &mut miss_streak,
                    &mut workload_miss,
                )
                .await
            {
                Ok(outcome) => tracing::info!(
                    clusters = outcome.clusters,
                    failed = outcome.failed,
                    workloads = outcome.workloads,
                    observed = outcome.observed,
                    added = outcome.added,
                    removed = outcome.removed,
                    "[ops] K8s 依赖发现：一轮完成"
                ),
                Err(e) => tracing::warn!(error = %e, "[ops] K8s 依赖发现失败"),
            }
        }
    }

    async fn detect_clusters(&self) -> Result<Vec<Cluster>, String> {
        let servers = self
            .server_mapper
            .select_all()
            .await
            .map_err(|e| format!("查询主机清单失败：{e}"))?;
        let targets: Vec<_> = servers
            .into_iter()
            .filter(|s| matches!(s.status.as_str(), "online" | "warning"))
            .collect();
        let results = stream::iter(targets)
            .map(|server| {
                let pool = self.ssh_pool.clone();
                async move {
                    let result = pool.exec(&server.id, CLUSTER_PROBE_CMD, None).await;
                    (server, result)
                }
            })
            .buffer_unordered(FETCH_CONCURRENCY)
            .collect::<Vec<_>>()
            .await;

        let mut clusters: Vec<Cluster> = Vec::new();
        let mut seen_uid: HashSet<String> = HashSet::new();
        for (server, result) in results {
            let Ok(result) = result else { continue };
            if result.exit_code != 0 {
                continue;
            }
            // 同一集群的多个控制节点只保留第一个
            let Some((kubeconfig, uid)) = parse_cluster_probe(&result.stdout) else {
                continue;
            };
            if !seen_uid.insert(uid.clone()) {
                continue;
            }
            clusters.push(Cluster {
                server_id: server.id.clone(),
                server_name: server.name.clone(),
                kubeconfig,
                uid,
            });
        }
        Ok(clusters)
    }

    async fn round(
        &self,
        clusters: &[Cluster],
        observed_streak: &mut HashMap<(String, String), u64>,
        miss_streak: &mut HashMap<(String, String), u64>,
        workload_miss: &mut HashMap<String, u64>,
    ) -> Result<K8sDependencyOutcome, String> {
        let Some(graph) = self.topology.clone() else {
            return Ok(K8sDependencyOutcome::default());
        };
        let resources = self
            .resource_mapper
            .select_all_for_graph()
            .await
            .map_err(|e| format!("查询资源清单失败：{e}"))?;
        let index = TargetIndex::build(&resources);
        // 工作负载 → 服务器：pod 的 status.hostIP 对齐 ops_server.host
        let servers = self
            .server_mapper
            .select_all()
            .await
            .map_err(|e| format!("查询主机清单失败：{e}"))?;
        let mut server_by_host: HashMap<String, String> = HashMap::new();
        for server in &servers {
            let host = normalize_host(&server.host);
            if !host.is_empty() {
                server_by_host
                    .entry(host)
                    .or_insert_with(|| server.id.clone());
            }
        }

        let mut outcome = K8sDependencyOutcome {
            clusters: clusters.len(),
            ..Default::default()
        };

        // 拉取每个集群的 pods / configmaps（一个集群失败不影响其它集群）
        let fetches = stream::iter(clusters.to_vec())
            .map(|cluster| {
                let pool = self.ssh_pool.clone();
                async move {
                    let cmd = fetch_cmd(&cluster.kubeconfig);
                    let result = pool.exec(&cluster.server_id, &cmd, None).await;
                    (cluster, result)
                }
            })
            .buffer_unordered(FETCH_CONCURRENCY)
            .collect::<Vec<_>>()
            .await;

        let mut observed: HashSet<(String, String)> = HashSet::new();
        let mut unresolved_samples = 0usize;
        let mut seen_workloads: HashSet<String> = HashSet::new();
        let mut healthy_uid: HashSet<String> = HashSet::new();

        for (cluster, result) in fetches {
            let result = match result {
                Ok(result) if result.exit_code == 0 => result,
                _ => {
                    outcome.failed += 1;
                    tracing::debug!(
                        server = %cluster.server_name,
                        "[ops] K8s 依赖发现：拉取对象失败"
                    );
                    continue;
                }
            };
            let Some((pods, configmaps)) = parse_fetch(&result.stdout) else {
                outcome.failed += 1;
                continue;
            };
            healthy_uid.insert(cluster.uid.clone());
            let workloads = extract_workloads(&cluster.uid, &pods, &configmaps);
            let ref_total: usize = workloads.iter().map(|w| w.refs.len()).sum();
            tracing::debug!(
                cluster = %cluster.server_name,
                workloads = workloads.len(),
                refs = ref_total,
                "[ops] K8s 依赖发现：集群解析"
            );
            outcome.workloads += workloads.len();
            for workload in workloads {
                if let Err(e) = graph.upsert_workload_node(
                    &workload.rid,
                    &workload.name,
                    &workload.kind,
                    &workload.namespace,
                    &cluster.uid,
                ) {
                    tracing::debug!(rid = %workload.rid, error = %e, "[ops] K8s 依赖发现：工作负载节点写入失败");
                    continue;
                }
                seen_workloads.insert(workload.rid.clone());
                for host_ip in &workload.hosts {
                    if let Some(server_id) = server_by_host.get(&normalize_host(host_ip)) {
                        let _ = graph.add_runs_on(&workload.rid, server_id, "workload");
                    }
                }
                for (host, port) in workload.refs {
                    match index.resolve(&host, port) {
                        Some(target) => {
                            observed.insert((workload.rid.clone(), target.to_string()));
                        }
                        None => {
                            if unresolved_samples < 15 {
                                unresolved_samples += 1;
                                tracing::debug!(host = %host, port = ?port, "[ops] K8s 依赖发现：引用未命中资源");
                            }
                        }
                    }
                }
            }
        }
        outcome.observed = observed.len();

        // 1) 连续观测到阈值后落边
        for pair in &observed {
            let streak = observed_streak.entry(pair.clone()).or_insert(0);
            *streak += 1;
            if *streak < CONFIRM_ROUNDS {
                continue;
            }
            if graph
                .add_workload_edge(&pair.0, &pair.1, ORIGIN_K8S)
                .unwrap_or(false)
            {
                outcome.added += 1;
            }
        }

        // 2) 本轮没看到的边累计缺失，达到阈值后删除（只删 origin=k8s）
        for (pair, streak) in observed_streak.iter_mut() {
            if observed.contains(pair) {
                continue;
            }
            *streak += 1;
            if *streak < EXPIRE_ROUNDS {
                continue;
            }
            if graph
                .remove_workload_edge(&pair.0, &pair.1, ORIGIN_K8S)
                .is_ok()
            {
                outcome.removed += 1;
            }
        }
        observed_streak.retain(|pair, streak| observed.contains(pair) || *streak < EXPIRE_ROUNDS);
        miss_streak.clear();

        // 3) 工作负载节点消失 3 轮后清理；只清理本轮成功拉取的集群，避免一次 SSH 抖动清空所有节点
        let existing = graph.list_workloads().unwrap_or_default();
        for node in existing {
            if seen_workloads.contains(&node.id) {
                workload_miss.remove(&node.id);
                continue;
            }
            if !healthy_uid.contains(&node.cluster) {
                continue;
            }
            let miss = workload_miss.entry(node.id.clone()).or_insert(0);
            *miss += 1;
            if *miss >= EXPIRE_ROUNDS {
                if graph.delete_workload_node(&node.id).is_ok() {
                    outcome.removed += 1;
                }
                workload_miss.remove(&node.id);
            }
        }

        Ok(outcome)
    }

    async fn enabled(&self) -> bool {
        self.read_u64_config(KEY_ENABLED, 0, 1, 1).await == 1
    }

    async fn read_interval_secs(&self) -> u64 {
        self.read_u64_config(KEY_INTERVAL, 60, 86_400, 600).await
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

/// 控制节点探测结果 → (kubeconfig, uid)
pub(crate) fn parse_cluster_probe(stdout: &str) -> Option<(String, String)> {
    let mut kubeconfig = String::new();
    let mut uid = String::new();
    let mut lines = stdout.lines();
    while let Some(line) = lines.next() {
        match line.trim() {
            "##KUBECONFIG" => kubeconfig = lines.next().unwrap_or("").trim().to_string(),
            "##UID" => uid = lines.next().unwrap_or("").trim().to_string(),
            _ => {}
        }
    }
    if uid.is_empty() || !is_safe_path(&kubeconfig) {
        return None;
    }
    Some((kubeconfig, uid))
}

/// kubeconfig 路径必须是无空格的安全字符（拼进 shell 命令前防注入）
fn is_safe_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 200
        && path
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-'))
}

fn fetch_cmd(kubeconfig: &str) -> String {
    format!(
        r#"PATH=/usr/local/bin:/usr/bin:/bin; export PATH
echo '##PODS'
kubectl --kubeconfig {kubeconfig} --request-timeout=20s get pods -A -o json 2>/dev/null
echo '##CONFIGMAPS'
kubectl --kubeconfig {kubeconfig} --request-timeout=20s get cm -A -o json 2>/dev/null
"#
    )
}

/// 切分并解析拉取结果
fn parse_fetch(stdout: &str) -> Option<(Value, Value)> {
    let (_, after_pods) = stdout.split_once("##PODS")?;
    let (pods_raw, cms_raw) = after_pods.split_once("##CONFIGMAPS")?;
    let pods: Value = serde_json::from_str(pods_raw.trim()).ok()?;
    let cms: Value = serde_json::from_str(cms_raw.trim()).ok()?;
    Some((pods, cms))
}

/// 从 pods / configmaps 里抽出「工作负载 → 地址引用」
pub(crate) fn extract_workloads(cluster: &str, pods: &Value, configmaps: &Value) -> Vec<WorkloadRefs> {
    let mut map: HashMap<String, WorkloadRefs> = HashMap::new();

    let mut cm_users: HashMap<(String, String), Vec<String>> = HashMap::new();
    if let Some(items) = pods.get("items").and_then(Value::as_array) {
        for pod in items {
            let Some((namespace, kind, name)) = workload_identity(pod) else {
                continue;
            };
            let rid = format!(
                "k8s:{cluster}:{namespace}:{kind}.{name}",
                cluster = sanitize_token(cluster),
                namespace = sanitize_token(&namespace),
                kind = sanitize_token(&kind),
                name = sanitize_token(&name),
            );
            let entry = map.entry(rid.clone()).or_insert_with(|| WorkloadRefs {
                rid: rid.clone(),
                name: format!("{namespace}/{name}"),
                kind: kind.clone(),
                namespace: namespace.clone(),
                hosts: Vec::new(),
                refs: Vec::new(),
            });
            if let Some(host_ip) = pod.pointer("/status/hostIP").and_then(Value::as_str) {
                if !entry.hosts.iter().any(|existing| existing == host_ip) {
                    entry.hosts.push(host_ip.to_string());
                }
            }
            collect_pod_refs(pod, &mut entry.refs);
            for cm_name in configmap_users(pod) {
                cm_users
                    .entry((namespace.clone(), cm_name))
                    .or_default()
                    .push(rid.clone());
            }
        }
    }

    if let Some(items) = configmaps.get("items").and_then(Value::as_array) {
        for cm in items {
            let namespace = cm
                .pointer("/metadata/namespace")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let Some(cm_name) = cm.pointer("/metadata/name").and_then(Value::as_str) else {
                continue;
            };
            let Some(data) = cm.get("data").and_then(Value::as_object) else {
                continue;
            };
            let refs: Vec<(String, Option<i64>)> = data
                .values()
                .filter_map(Value::as_str)
                .flat_map(refs_from_text)
                .collect();
            if refs.is_empty() {
                continue;
            }
            // 只挂到真正挂载/引用这个 ConfigMap 的工作负载；没被任何 pod 引用就跳过，
            // 不猜归属（配置项可能被多个应用共用，猜错比不猜更糟）。
            let users = cm_users
                .get(&(namespace.clone(), cm_name.to_string()))
                .cloned()
                .unwrap_or_default();
            for rid in users {
                if let Some(entry) = map.get_mut(&rid) {
                    entry.refs.extend(refs.iter().cloned());
                }
            }
        }
    }

    map.into_values().collect()
}

/// pod → (namespace, pod 名, 工作负载 kind, 工作负载名)；无 owner 的裸 Pod 跳过（名字不稳定）
fn workload_identity(pod: &Value) -> Option<(String, String, String)> {
    let namespace = pod.pointer("/metadata/namespace")?.as_str()?.to_string();
    let owner = pod
        .pointer("/metadata/ownerReferences/0")
        .and_then(Value::as_object)?;
    let owner_kind = owner.get("kind").and_then(Value::as_str).unwrap_or("");
    let owner_name = owner.get("name").and_then(Value::as_str).unwrap_or("");
    if owner_kind.is_empty() || owner_name.is_empty() {
        return None;
    }
    let labels = pod.pointer("/metadata/labels").and_then(Value::as_object);
    let label_name = labels
        .and_then(|labels| {
            labels
                .get("app.kubernetes.io/name")
                .or_else(|| labels.get("app"))
                .or_else(|| labels.get("k8s-app"))
        })
        .and_then(Value::as_str);

    let (kind, name) = match owner_kind {
        "ReplicaSet" => {
            let name = label_name
                .map(str::to_string)
                .or_else(|| owner_name.rsplit_once('-').map(|(head, _)| head.to_string()))
                .unwrap_or_else(|| owner_name.to_string());
            ("Deployment".to_string(), name)
        }
        other => (other.to_string(), owner_name.to_string()),
    };
    Some((namespace, kind, name))
}

fn collect_pod_refs(pod: &Value, refs: &mut Vec<(String, Option<i64>)>) {
    let Some(containers) = pod.pointer("/spec/containers").and_then(Value::as_array) else {
        return;
    };
    for container in containers {
        if let Some(env) = container.get("env").and_then(Value::as_array) {
            for item in env {
                let Some(name) = item.get("name").and_then(Value::as_str) else {
                    continue;
                };
                if let Some(value) = item.get("value").and_then(Value::as_str) {
                    refs.extend(refs_from_env(name, value));
                }
            }
        }
        for key in ["args", "command"] {
            if let Some(args) = container.get(key).and_then(Value::as_array) {
                for arg in args.iter().filter_map(Value::as_str) {
                    refs.extend(refs_from_text(arg));
                }
            }
        }
    }
}

/// pod 引用到的 ConfigMap 名称（volume / envFrom / valueFrom）
fn configmap_users(pod: &Value) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut push = |name: &str| {
        if !name.is_empty() && !names.iter().any(|existing| existing == name) {
            names.push(name.to_string());
        }
    };
    if let Some(volumes) = pod.pointer("/spec/volumes").and_then(Value::as_array) {
        for volume in volumes {
            if let Some(name) = volume
                .pointer("/configMap/name")
                .and_then(Value::as_str)
            {
                push(name);
            }
            if let Some(sources) = volume
                .pointer("/projected/sources")
                .and_then(Value::as_array)
            {
                for source in sources {
                    if let Some(name) = source
                        .pointer("/configMap/name")
                        .and_then(Value::as_str)
                    {
                        push(name);
                    }
                }
            }
        }
    }
    let Some(containers) = pod.pointer("/spec/containers").and_then(Value::as_array) else {
        return names;
    };
    for container in containers {
        if let Some(env_from) = container.get("envFrom").and_then(Value::as_array) {
            for item in env_from {
                if let Some(name) = item
                    .pointer("/configMapRef/name")
                    .and_then(Value::as_str)
                {
                    push(name);
                }
            }
        }
        if let Some(env) = container.get("env").and_then(Value::as_array) {
            for item in env {
                if let Some(name) = item
                    .pointer("/valueFrom/configMapKeyRef/name")
                    .and_then(Value::as_str)
                {
                    push(name);
                }
            }
        }
    }
    names
}

/// 环境变量取值 → 地址引用（URL / host:port / 列表 / 主机名+变量名默认端口）
pub(crate) fn refs_from_env(name: &str, value: &str) -> Vec<(String, Option<i64>)> {
    let value = value.trim();
    if value.is_empty() || value.len() > 1024 || value.contains(char::is_whitespace) {
        return Vec::new();
    }
    let mut refs = Vec::new();
    // 逗号分隔的多地址（Kafka brokers、ES 节点列表）
    for token in value.split(',') {
        let token = token.trim();
        if token.is_empty() {
            continue;
        }
        if let Some(ref_one) = ref_from_url(token) {
            refs.push(ref_one);
            continue;
        }
        if let Some((host, port)) = split_host_port(strip_scheme_token(token)) {
            push_ref(&mut refs, host, Some(port));
            continue;
        }
        if looks_like_host(token) {
            if let Some(port) = default_port_for_env(name) {
                push_ref(&mut refs, token.to_string(), Some(port));
            }
        }
    }
    refs
}

fn ref_from_url(token: &str) -> Option<(String, Option<i64>)> {
    let scheme_split = token.split_once("://")?;
    let scheme = scheme_split.0.to_ascii_lowercase();
    let rest = scheme_split.1;
    let authority = rest.split('/').next()?;
    let hostpart = authority.rsplit('@').next()?;
    if let Some((host, port)) = split_host_port(hostpart) {
        return Some((host, Some(port)));
    }
    if hostpart.is_empty() {
        return None;
    }
    // scheme 不认识的（http 等）且地址里没有端口 ⇒ 不猜，避免错配
    let port = scheme_default_port(&scheme)?;
    Some((hostpart.to_string(), Some(port)))
}

fn scheme_default_port(scheme: &str) -> Option<i64> {
    match scheme {
        "redis" | "rediss" => Some(6379),
        "kafka" => Some(9092),
        "amqp" | "amqps" => Some(5672),
        "mongodb" => Some(27017),
        "zookeeper" => Some(2181),
        "elasticsearch" => Some(9200),
        _ => None,
    }
}

/// `redis://user:pass@host:port/db` 去掉 scheme / 认证后当普通 token 再解析
fn strip_scheme_token(token: &str) -> &str {
    match token.split_once("://") {
        Some((_, rest)) => rest.split('/').next().unwrap_or(rest),
        None => token,
    }
}

fn default_port_for_env(name: &str) -> Option<i64> {
    let upper = name.to_ascii_uppercase();
    PORT_KEYWORDS
        .iter()
        .find(|(keyword, _)| upper.contains(keyword))
        .map(|(_, port)| *port)
}

fn looks_like_host(token: &str) -> bool {
    if token.len() < 4 || token.contains('/') || token.contains(':') {
        return false;
    }
    // IPv4 或主机名（含点/短横线）；13 位纯数字不当作主机
    token.chars().all(|c| {
        c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')
    }) && (token.contains('.') || token.contains('-') || token.chars().all(|c| c.is_ascii_digit()))
}

fn push_ref(refs: &mut Vec<(String, Option<i64>)>, host: String, port: Option<i64>) {
    if refs.iter().any(|(h, p)| h == &host && *p == port) {
        return;
    }
    refs.push((host, port));
}

/// 从任意文本（ConfigMap 值、容器 args）里提取 `IPv4:port` 引用
pub(crate) fn refs_from_text(text: &str) -> Vec<(String, Option<i64>)> {
    let mut refs = Vec::new();
    let bytes = text.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        if !bytes[index].is_ascii_digit() {
            index += 1;
            continue;
        }
        let start = index;
        // 读 IPv4：四段数字，点分隔
        let mut octets = 0usize;
        let mut valid = true;
        while octets < 4 {
            let octet_start = index;
            while index < bytes.len() && bytes[index].is_ascii_digit() {
                index += 1;
            }
            let octet_len = index - octet_start;
            if octet_len == 0 || octet_len > 3 {
                valid = false;
                break;
            }
            let octet: u32 = text[octet_start..index].parse().unwrap_or(999);
            if octet > 255 {
                valid = false;
                break;
            }
            octets += 1;
            if octets < 4 {
                if index < bytes.len() && bytes[index] == b'.' {
                    index += 1;
                } else {
                    valid = false;
                    break;
                }
            }
        }
        if !valid || octets != 4 {
            index = start + 1;
            continue;
        }
        if index < bytes.len() && bytes[index] == b':' {
            let port_start = index + 1;
            let mut port_end = port_start;
            while port_end < bytes.len() && bytes[port_end].is_ascii_digit() {
                port_end += 1;
            }
            if port_end > port_start {
                if let Ok(port) = text[port_start..port_end].parse::<i64>() {
                    if (1..=65535).contains(&port) {
                        push_ref(
                            &mut refs,
                            text[start..index].to_string(),
                            Some(port),
                        );
                    }
                }
            }
        }
        index = (index + 1).min(bytes.len());
    }
    refs
}

fn sanitize_token(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "unknown".to_string()
    } else {
        cleaned
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_output_is_parsed() {
        let stdout = "##KUBECONFIG\n/etc/kubernetes/admin.conf\n##UID\n8f2c1d4e-aa11\n";
        let (kc, uid) = parse_cluster_probe(stdout).unwrap();
        assert_eq!(kc, "/etc/kubernetes/admin.conf");
        assert_eq!(uid, "8f2c1d4e-aa11");
        assert!(parse_cluster_probe("##KUBECONFIG\n/tmp/kc\n##UID\n").is_none());
        assert!(parse_cluster_probe("##KUBECONFIG\n/tmp/k c\n##UID\nu").is_none());
    }

    #[test]
    fn env_refs_support_urls_lists_and_default_ports() {
        assert_eq!(
            refs_from_env("REDIS_URL", "redis://user:pass@10.106.251.17:6379/0"),
            vec![("10.106.251.17".to_string(), Some(6379))]
        );
        assert_eq!(
            refs_from_env(
                "SW_STORAGE_ES_CLUSTER_NODES",
                "10.55.1.95:9200,10.106.251.38:9200"
            ),
            vec![
                ("10.55.1.95".to_string(), Some(9200)),
                ("10.106.251.38".to_string(), Some(9200))
            ]
        );
        assert_eq!(
            refs_from_env("REDIS_HOST", "10.106.251.17"),
            vec![("10.106.251.17".to_string(), Some(6379))]
        );
        assert!(refs_from_env("POD_NAME", "abc").is_empty());
    }

    #[test]
    fn text_refs_find_ipv4_endpoints() {
        let text = "spring:\n  redis:\n    host: 10.106.251.17\n    url: http://10.106.251.38:9200/x\nbad: 10.999.1.1:80";
        let refs = refs_from_text(text);
        assert_eq!(refs, vec![("10.106.251.38".to_string(), Some(9200))]);
    }

    #[test]
    fn workload_identity_and_refs_from_pod_json() {
        let pods: Value = serde_json::from_str(
            r#"{"items":[
              {"metadata":{"namespace":"istio-system","name":"ratelimit-5d9d98dfb6-lgrwt",
                "labels":{"app":"ratelimit"},
                "ownerReferences":[{"kind":"ReplicaSet","name":"ratelimit-5d9d98dfb6"}]},
               "spec":{"containers":[{
                 "name":"ratelimit",
                 "env":[{"name":"REDIS_URL","value":"10.106.251.17:6379"}],
                 "envFrom":[{"configMapRef":{"name":"skywalking"}}]
               }]}}
            ]}"#,
        )
        .unwrap();
        let cms: Value = serde_json::from_str(
            r#"{"items":[{"metadata":{"namespace":"istio-system","name":"skywalking"},
              "data":{"application.yml":"es: 10.106.251.38:9200"}}]}"#,
        )
        .unwrap();
        let workloads = extract_workloads("uid-1", &pods, &cms);
        let pod_workload = workloads
            .iter()
            .find(|w| w.kind == "Deployment")
            .expect("部署工作负载");
        assert_eq!(pod_workload.name, "istio-system/ratelimit");
        assert_eq!(
            pod_workload.refs,
            vec![
                ("10.106.251.17".to_string(), Some(6379)),
                ("10.106.251.38".to_string(), Some(9200))
            ]
        );
    }

    #[test]
    fn target_index_resolves_host_port_and_unique_host() {
        let index = TargetIndex::build_from([
            ("redis-17", "10.106.251.17:6379"),
            ("es-38", "10.106.251.38:9200"),
        ]);
        assert_eq!(index.resolve("10.106.251.17", Some(6379)), Some("redis-17"));
        assert_eq!(index.resolve("10.106.251.17", None), Some("redis-17"));
        assert_eq!(index.resolve("10.106.251.17", Some(9092)), None);
        assert_eq!(index.resolve("10.106.251.99", Some(6379)), None);
    }
}
