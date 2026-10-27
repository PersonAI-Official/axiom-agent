//! 中间件 / 应用管理命令（15-中间件与应用管理设计 §5）
//!
//! 一个页面「中间件与应用」承载全部非主机、非 SQL 的运维资产：
//! - 列表 = 问题清单（每行只带 1 个诊断指标 + 趋势微图，按严重度排序）
//! - 详情 = 一句话结论 + 4 个核心信号 + 未恢复告警 + 1 张主趋势图，其余折叠
//! - 指标走通用键值表（`ops_resource_metric`），类型语义由 `resource_profile` 解释
//! - 依赖关系（DEPENDS_ON）只存 Grafeo 图库；承载主机 / 归属应用是一跳字段

use std::collections::HashMap;

use tauri::State;

use crate::config::credential_crypto;
use crate::config::resource_profile::{self, DataPlane, Profile};
use crate::config::resource_topology::TopologyNode;
use crate::config::AppState;
use crate::error::{AppError, Res};

use crab_storage::{
    OpsAlertPo, OpsResourceAlertRulePo, OpsResourcePo,
};

// ───────────────────────── 返回 VO ─────────────────────────

/// 指标定义 VO（页面按它渲染标签 / 单位 / 精度 / 阈值建议）
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetricDefVo {
    pub key: String,
    pub label: String,
    pub unit: String,
    pub precision: u8,
    pub pinned: bool,
    pub diagnostic: bool,
    pub warning: Option<f64>,
    pub critical: Option<f64>,
    /// 阈值方向：true = 越大越差（CPU/内存类），false = 越小越差（命中率类）
    pub higher_is_worse: bool,
}

/// 类型 profile VO
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileVo {
    pub type_code: String,
    pub label: String,
    pub kind: String,
    pub default_port: u16,
    pub data_plane: String,
    pub data_plane_label: String,
    pub requires_credential: bool,
    pub address_hint: String,
    pub params_hint: String,
    pub probe_path: String,
    pub runbook: Vec<String>,
    pub metrics: Vec<MetricDefVo>,
}

fn profile_vo(profile: &Profile) -> ProfileVo {
    ProfileVo {
        type_code: profile.type_code.to_string(),
        label: profile.label.to_string(),
        kind: profile.kind.to_string(),
        default_port: profile.default_port,
        data_plane: profile.data_plane.as_str().to_string(),
        data_plane_label: profile.data_plane.label().to_string(),
        requires_credential: profile.requires_credential,
        address_hint: profile.address_hint.to_string(),
        params_hint: profile.params_hint.to_string(),
        probe_path: profile.probe_path.to_string(),
        runbook: profile.runbook.iter().map(|s| s.to_string()).collect(),
        metrics: profile
            .metrics
            .iter()
            .map(|d| MetricDefVo {
                key: d.key.to_string(),
                label: d.label.to_string(),
                unit: d.unit.to_string(),
                precision: d.precision,
                pinned: d.is_pinned(),
                diagnostic: d.is_diagnostic(),
                warning: if d.warning.is_nan() { None } else { Some(d.warning) },
                critical: if d.critical.is_nan() { None } else { Some(d.critical) },
                higher_is_worse: d.higher_is_worse,
            })
            .collect(),
    }
}

/// 列表项 VO
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceListItemVo {
    pub id: String,
    pub kind: String,
    pub type_code: String,
    pub type_label: String,
    pub name: String,
    pub server_id: String,
    pub server_name: Option<String>,
    pub app_id: String,
    pub app_name: Option<String>,
    pub data_plane: String,
    pub data_plane_label: String,
    pub address: String,
    pub status: String,
    pub status_text: String,
    /// 采集失败原因属于「鉴权失败」：补凭据即可恢复，不是网络不通
    pub needs_auth: bool,
    pub install_type: String,
    pub enabled: bool,
    pub group_name: String,
    pub tags: String,
    pub last_collect_at: Option<String>,
    pub last_probe_at: Option<String>,
    /// 列表诊断指标（问题陈述用）
    pub diagnostic_key: String,
    pub diagnostic_label: String,
    pub diagnostic_unit: String,
    pub diagnostic_value: Option<f64>,
    pub alert_count: i64,
    /// 列表展示的多诊断指标（最多 3 个，按 profile 声明顺序；缺值的跳过）
    pub diagnostics: Vec<DiagnosticItemVo>,
    /// 趋势微图数值（诊断指标最近若干个采样点，按时间正序）
    pub trend: Vec<f64>,
    /// 成员实例数（kind=app）
    pub member_count: i64,
}

/// 列表里的单个诊断指标（多诊断指标展示用）
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticItemVo {
    pub key: String,
    pub label: String,
    pub unit: String,
    pub precision: u8,
    pub value: f64,
    pub text: Option<String>,
}

/// 指标当前值 VO
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetricValueVo {
    pub key: String,
    pub label: String,
    pub unit: String,
    pub precision: u8,
    pub pinned: bool,
    pub value: f64,
    pub text: Option<String>,
}

/// 告警规则 VO
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleVo {
    pub id: String,
    pub resource_id: String,
    pub metric_key: String,
    pub metric_label: String,
    pub op: String,
    pub warning: Option<f64>,
    pub critical: Option<f64>,
    pub for_secs: i64,
    pub enabled: bool,
    pub notify_channel_ids: String,
}

/// 采集日志 VO
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectLogVo {
    pub id: String,
    pub resource_id: String,
    pub data_plane: String,
    pub command: Option<String>,
    pub status: String,
    pub duration_ms: i64,
    pub metrics_count: i64,
    pub error: Option<String>,
    pub create_time: Option<String>,
}

/// 关系节点（上游 / 下游）
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RelatedNodeVo {
    pub id: String,
    pub name: String,
    pub status: String,
    pub type_label: String,
    /// 关系来源：`auto` = 运行期连接观测；`k8s` = K8s 对象引用；`manual` = 人工登记
    pub origin: String,
    /// 节点种类：`resource` = 纳管资源；`workload` = K8s 工作负载；`host` = 主机
    pub node_kind: String,
}

/// 全局依赖拓扑：一层节点（服务器 / 资源 / 主机应用 / K8s 工作负载）
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TopologyGraphNodeVo {
    pub id: String,
    pub name: String,
    /// `server` / `resource` / `app` / `workload`
    pub kind: String,
    /// 副标题：主机地址、类型名、Deployment · 集群
    pub sub: String,
    pub status: String,
    /// 资源 / 应用 / 工作负载所属服务器（服务器节点为空）
    pub server_id: String,
    /// 细分类型：`middleware` / `app`（资源与主机进程）、`workload`、空（服务器）
    pub sub_kind: String,
}

/// 全局依赖拓扑：一条边
/// 主机进程粗分类：进程名命中中间件/采集器关键词的，不当成业务应用
fn classify_host_process(name: &str) -> &'static str {
    // 监控 / 采集组件：既不承载业务流量（不是中间件），也不是业务前后端服务（不是应用）
    const AGENT: &[&str] = &[
        "exporter", "prometheus", "vmagent", "victoria", "logstash", "filebeat", "fluent",
        "telegraf", "metricbeat", "jaeger", "skywalking", "loki", "grafana", "alloy", "otel",
    ];
    const MIDDLEWARE: &[&str] = &[
        "redis", "sentinel", "kafka", "zookeeper", "zk", "etcd", "elastic", "es_", "mongo",
        "rabbit", "amqp", "minio", "nacos", "haproxy", "nginx", "mysql", "postgres", "clickhouse",
    ];
    let lower = name.to_ascii_lowercase();
    if AGENT.iter().any(|keyword| lower.contains(keyword)) {
        "agent"
    } else if MIDDLEWARE.iter().any(|keyword| lower.contains(keyword)) {
        "middleware"
    } else {
        "app"
    }
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TopologyGraphEdgeVo {
    pub from: String,
    pub to: String,
    /// `auto` / `k8s` / `manual`；`runs_on` 表示部署关系
    pub origin: String,
    /// 边类型：`runs_on` / `depends`
    pub edge_kind: String,
    pub from_kind: String,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TopologyGraphVo {
    pub nodes: Vec<TopologyGraphNodeVo>,
    pub edges: Vec<TopologyGraphEdgeVo>,
    /// 图库不可用时的原因
    pub message: String,
}

/// 全局依赖拓扑（服务器 → 应用/负载 → 中间件）
#[tauri::command]
pub async fn ops_resource_topology(
    state: State<'_, AppState>,
) -> Result<Res<TopologyGraphVo>, AppError> {
    let Some(graph) = state.resource_topology.as_ref() else {
        return Ok(Res::ok(TopologyGraphVo {
            nodes: Vec::new(),
            edges: Vec::new(),
            message: "图库未启用".to_string(),
        }));
    };
    let resources = state
        .ops_resource_mapper
        .select_all_for_graph()
        .await
        .map_err(|e| storage_err("查询资源失败", e))?;
    let servers = graph.list_servers().unwrap_or_default();
    let apps = graph.list_apps().unwrap_or_default();
    let workloads = graph.list_workloads().unwrap_or_default();
    let runs_on = graph.list_runs_on().unwrap_or_default();

    let server_names: HashMap<String, String> = servers
        .iter()
        .map(|server| (server.id.clone(), server.name.clone()))
        .collect();
    let resource_server: HashMap<String, String> = resources
        .iter()
        .map(|resource| (resource.id.clone(), resource.server_id.clone()))
        .collect();

    let mut nodes = Vec::new();
    for server in &servers {
        nodes.push(TopologyGraphNodeVo {
            id: server.id.clone(),
            name: server.name.clone(),
            kind: "server".to_string(),
            sub: server.host.clone(),
            status: server.status.clone(),
            server_id: String::new(),
            sub_kind: String::new(),
        });
    }
    for resource in &resources {
        let label = resource_profile::profile_for(&resource.type_code)
            .map(|profile| profile.label.to_string())
            .unwrap_or_else(|| resource.type_code.clone());
        nodes.push(TopologyGraphNodeVo {
            id: resource.id.clone(),
            name: resource.name.clone(),
            kind: "resource".to_string(),
            sub: label,
            status: resource.status.clone(),
            server_id: resource.server_id.clone(),
            sub_kind: resource.kind.clone(),
        });
    }
    for app in &apps {
        nodes.push(TopologyGraphNodeVo {
            id: app.id.clone(),
            name: app.name.clone(),
            kind: "app".to_string(),
            sub: match classify_host_process(&app.name) {
                "middleware" => "中间件进程".to_string(),
                "agent" => "监控组件".to_string(),
                _ => "主机应用".to_string(),
            },
            status: "unknown".to_string(),
            server_id: app.server_id.clone(),
            sub_kind: classify_host_process(&app.name).to_string(),
        });
    }
    for workload in &workloads {
        nodes.push(TopologyGraphNodeVo {
            id: workload.id.clone(),
            name: workload.name.clone(),
            kind: "workload".to_string(),
            sub: format!("{} · {}", workload.kind, workload.cluster),
            status: "unknown".to_string(),
            server_id: String::new(),
            sub_kind: "workload".to_string(),
        });
    }

    let resource_kind = |rid: &str| resource_server.contains_key(rid);
    let mut edges = Vec::new();
    for edge in &runs_on {
        edges.push(TopologyGraphEdgeVo {
            from: edge.from.clone(),
            to: edge.to.clone(),
            origin: "runs_on".to_string(),
            edge_kind: "runs_on".to_string(),
            from_kind: edge.from_kind.clone(),
        });
    }
    for edge in graph.list_edges().unwrap_or_default() {
        edges.push(TopologyGraphEdgeVo {
            from: edge.from.clone(),
            to: edge.to.clone(),
            origin: edge.origin.clone(),
            edge_kind: "depends".to_string(),
            from_kind: "resource".to_string(),
        });
    }
    for edge in graph.list_workload_edges().unwrap_or_default() {
        edges.push(TopologyGraphEdgeVo {
            from: edge.from.clone(),
            to: edge.to.clone(),
            origin: edge.origin.clone(),
            edge_kind: "depends".to_string(),
            from_kind: "workload".to_string(),
        });
    }
    for edge in graph.list_app_edges().unwrap_or_default() {
        edges.push(TopologyGraphEdgeVo {
            from: edge.from.clone(),
            to: edge.to.clone(),
            origin: edge.origin.clone(),
            edge_kind: "depends".to_string(),
            from_kind: if resource_kind(&edge.from) { "resource" } else { "app" }.to_string(),
        });
    }
    let _ = server_names;

    Ok(Res::ok(TopologyGraphVo {
        nodes,
        edges,
        message: String::new(),
    }))
}

/// 资源详情 VO
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceDetailVo {
    pub resource: ResourceListItemVo,
    pub profile: ProfileVo,
    pub rules: Vec<RuleVo>,
    pub latest: Vec<MetricValueVo>,
    pub alerts: Vec<OpsAlertPo>,
    pub collect_logs: Vec<CollectLogVo>,
    pub upstream: Vec<RelatedNodeVo>,
    pub downstream: Vec<RelatedNodeVo>,
    pub members: Vec<ResourceListItemVo>,
    pub host: Option<RelatedNodeVo>,
    /// 拓扑图是否可用（图库打开失败时页面隐藏依赖区）
    pub topology_available: bool,
}

/// 概览统计
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceSummaryVo {
    pub total: i64,
    pub online: i64,
    pub warning: i64,
    pub offline: i64,
    pub unknown: i64,
    pub middleware_total: i64,
    pub app_total: i64,
}

/// 列表筛选请求
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceFilterRequest {
    pub kind: Option<String>,
    pub type_code: Option<String>,
    pub server_id: Option<String>,
    pub app_id: Option<String>,
    pub status: Option<String>,
    pub keyword: Option<String>,
    #[serde(default)]
    pub enabled_only: bool,
}

/// 新增 / 更新请求
///
/// - `id` 缺省 = 新增
/// - `credential` 缺省或空串 = 保持原凭证不变（新增时留空 = 无凭证）
/// - `clear_credential = true` = 显式清空凭证
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceUpsertRequest {
    pub id: Option<String>,
    pub kind: Option<String>,
    pub type_code: String,
    pub name: String,
    #[serde(default)]
    pub server_id: String,
    #[serde(default)]
    pub app_id: String,
    pub data_plane: Option<String>,
    #[serde(default)]
    pub address: String,
    pub credential: Option<String>,
    #[serde(default)]
    pub clear_credential: bool,
    pub install_type: Option<String>,
    pub probe_url: Option<String>,
    pub params_json: Option<String>,
    pub tags: Option<String>,
    pub group_name: Option<String>,
    pub notify_channel_ids: Option<String>,
    pub enabled: Option<bool>,
}

/// 立即检测结果
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceTestVo {
    pub ok: bool,
    pub status_text: String,
    pub samples: Vec<TestSampleVo>,
}

/// 立即检测的单条样本
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TestSampleVo {
    pub key: String,
    pub label: String,
    pub value: f64,
    pub unit: String,
    pub text: Option<String>,
}

/// 自动发现候选
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoverItemVo {
    pub type_code: String,
    pub type_label: String,
    pub name: String,
    pub address: String,
    pub install_type: String,
    pub service_record_id: String,
    pub server_id: String,
    pub port: i64,
    pub confidence: String,
    pub reason: String,
    /// 是否已纳管（同类型同名同主机）
    pub managed: bool,
}

/// 批量导入结果
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportResultVo {
    pub created: i64,
    pub skipped: i64,
}

/// 趋势 VO
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrendVo {
    pub key: String,
    pub label: String,
    pub unit: String,
    pub precision: u8,
    pub points: Vec<TrendPointVo>,
    pub avg: f64,
    pub min: f64,
    pub max: f64,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrendPointVo {
    pub ts: String,
    pub value: f64,
}

// ───────────────────────── 辅助 ─────────────────────────

fn storage_err(context: &str, e: impl std::fmt::Display) -> AppError {
    AppError::Database(crab_storage::StorageError::Other(format!("{context}: {e}")))
}

/// 列表项组装所需的一次性上下文
struct ListContext {
    server_names: HashMap<String, String>,
    app_names: HashMap<String, String>,
    /// 承载主机最近一次 CPU / 内存使用率（%），用于列表「CPU / 内存 / 专属指标」三件套
    server_metrics: HashMap<String, (f64, f64)>,
}

impl ListContext {
    async fn load(state: &AppState, resources: &[OpsResourcePo]) -> Result<Self, AppError> {
        let server_ids: Vec<String> = resources
            .iter()
            .map(|r| r.server_id.clone())
            .filter(|id| !id.is_empty())
            .collect::<std::collections::HashSet<_>>()
            .into_iter()
            .collect();
        let server_names = if server_ids.is_empty() {
            HashMap::new()
        } else {
            state
                .ops_server_mapper
                .select_names_by_ids(&server_ids)
                .await
                .map_err(|e| storage_err("查询主机名失败", e))?
                .into_iter()
                .collect()
        };
        let app_names: HashMap<String, String> = resources
            .iter()
            .filter(|r| r.kind == "app" && !r.name.is_empty())
            .map(|r| (r.id.clone(), r.name.clone()))
            .collect();
        let server_metrics = state
            .ops_server_metric_mapper
            .select_latest_all()
            .await
            .map_err(|e| storage_err("查询主机最新指标失败", e))?
            .into_iter()
            .map(|po| (po.server_id, (po.cpu, po.memory)))
            .collect();
        Ok(Self {
            server_names,
            app_names,
            server_metrics,
        })
    }
}

async fn build_list_items(
    state: &AppState,
    resources: Vec<OpsResourcePo>,
    with_trend: bool,
) -> Result<Vec<ResourceListItemVo>, AppError> {
    let ctx = ListContext::load(state, &resources).await?;
    let ids: Vec<String> = resources.iter().map(|r| r.id.clone()).collect();
    let latest = state
        .ops_resource_metric_mapper
        .latest_by_resources(&ids)
        .await
        .map_err(|e| storage_err("查询资源最新指标失败", e))?;
    let mut latest_map: HashMap<String, HashMap<String, (f64, Option<String>)>> = HashMap::new();
    for po in latest {
        latest_map
            .entry(po.resource_id)
            .or_default()
            .insert(po.metric_key, (po.value_num, po.value_text));
    }

    let mut items = Vec::with_capacity(resources.len());
    for resource in resources {
        let profile = resource_profile::profile_for(&resource.type_code);
        let values = latest_map.remove(&resource.id).unwrap_or_default();
        let mut diagnostic = profile.and_then(|p| p.diagnostic());
        // 诊断指标本轮没采到（例如 tomcat 没配 probe_url → 没有 http_up）时，
        // 退到「本轮第一个有值的指标」，避免列表固定显示一个永远为 — 的指标。
        if diagnostic
            .map(|d| !values.contains_key(d.key))
            .unwrap_or(true)
        {
            if let Some(p) = profile {
                if let Some(fallback) = p.metrics.iter().find(|d| values.contains_key(d.key)) {
                    diagnostic = Some(fallback);
                }
            }
        }
        let diagnostic_key = diagnostic
            .map(|d| d.key.to_string())
            .or_else(|| {
                profile
                    .and_then(|p| p.metrics.first())
                    .map(|d| d.key.to_string())
            })
            .unwrap_or_default();
        let diagnostic_value = values.get(&diagnostic_key).map(|(v, _)| *v);
        // 多诊断指标：profile 里标了 diagnostic 的按顺序取，最多 3 个；
        // 目的不是堆指标，而是让「可达 / 连接堆积 / 磁盘水位」这类并列信号同屏可见。
        let mut diagnostics: Vec<DiagnosticItemVo> = Vec::new();
        if let Some(p) = profile {
            for def in p.metrics.iter().filter(|d| d.is_diagnostic()) {
                let Some((value, text)) = values.get(def.key) else { continue };
                diagnostics.push(DiagnosticItemVo {
                    key: def.key.to_string(),
                    label: def.label.to_string(),
                    unit: def.unit.to_string(),
                    precision: def.precision,
                    value: *value,
                    text: text.clone(),
                });
                if diagnostics.len() >= 3 {
                    break;
                }
            }
        }
        // 列表诊断三件套：承载主机 CPU、内存 + 该类型最核心的专属指标。
        // 应用是逻辑分组（server_id 为空），沿用 profile 里的成员视角，不硬塞主机指标。
        if !resource.server_id.is_empty() {
            if let Some((cpu, memory)) = ctx.server_metrics.get(&resource.server_id) {
                let specific: Vec<DiagnosticItemVo> = diagnostics.into_iter().take(1).collect();
                diagnostics = vec![
                    DiagnosticItemVo {
                        key: "host_cpu".to_string(),
                        label: "CPU".to_string(),
                        unit: "%".to_string(),
                        precision: 1,
                        value: *cpu,
                        text: None,
                    },
                    DiagnosticItemVo {
                        key: "host_memory".to_string(),
                        label: "内存".to_string(),
                        unit: "%".to_string(),
                        precision: 1,
                        value: *memory,
                        text: None,
                    },
                ];
                diagnostics.extend(specific);
            }
        }
        // 未恢复告警数（资源实体维度）
        let alert_count = state
            .ops_alert_mapper
            .select_unresolved_by_entity("resource", &resource.id)
            .await
            .map(|list| list.len() as i64)
            .unwrap_or(0);
        let trend = if with_trend && !diagnostic_key.is_empty() {
            let from = (chrono::Utc::now() - chrono::Duration::hours(1))
                .format("%Y-%m-%d %H:%M:%S")
                .to_string();
            state
                .ops_resource_metric_mapper
                .select_detail(&resource.id, &diagnostic_key, &from)
                .await
                .map(|points| {
                    // 最多取 24 个点做微图（等距抽样）
                    let step = (points.len() / 24).max(1);
                    points
                        .iter()
                        .rev()
                        .step_by(step)
                        .take(24)
                        .map(|p| p.value)
                        .collect::<Vec<_>>()
                        .into_iter()
                        .rev()
                        .collect()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let member_count = if resource.kind == "app" {
            state
                .ops_resource_mapper
                .select_by_app(&resource.id)
                .await
                .map(|list| list.len() as i64)
                .unwrap_or(0)
        } else {
            0
        };
        items.push(ResourceListItemVo {
            id: resource.id.clone(),
            kind: resource.kind.clone(),
            type_code: resource.type_code.clone(),
            type_label: profile.map(|p| p.label.to_string()).unwrap_or_else(|| resource.type_code.clone()),
            name: resource.name.clone(),
            server_id: resource.server_id.clone(),
            server_name: ctx.server_names.get(&resource.server_id).cloned(),
            app_id: resource.app_id.clone(),
            app_name: ctx.app_names.get(&resource.app_id).cloned(),
            data_plane: resource.data_plane.clone(),
            data_plane_label: DataPlane::parse(&resource.data_plane)
                .map(|p| p.label().to_string())
                .unwrap_or_else(|| resource.data_plane.clone()),
            address: resource.address.clone(),
            status: resource.status.clone(),
            needs_auth: is_auth_required_error(&resource.status_text),
            status_text: resource.status_text.clone(),
            install_type: resource.install_type.clone(),
            enabled: resource.enabled == 1,
            group_name: resource.group_name.clone(),
            tags: resource.tags.clone(),
            last_collect_at: resource.last_collect_at.clone(),
            last_probe_at: resource.last_probe_at.clone(),
            diagnostic_key,
            diagnostic_label: diagnostic.map(|d| d.label.to_string()).unwrap_or_default(),
            diagnostic_unit: diagnostic.map(|d| d.unit.to_string()).unwrap_or_default(),
            diagnostic_value,
            alert_count,
            diagnostics,
            trend,
            member_count,
        });
    }
    // 按严重度排序：offline → 有 critical 告警 → warning → 未知 → online，同级按名称
    items.sort_by(|a, b| {
        let rank = |item: &ResourceListItemVo| -> i32 {
            match (item.status.as_str(), item.alert_count > 0) {
                ("offline", _) => 0,
                (_, true) if item.status == "warning" => 1,
                ("warning", _) => 2,
                ("unknown", _) => 3,
                _ => 4,
            }
        };
        rank(a)
            .cmp(&rank(b))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(items)
}

/// 采集失败是否属于「缺凭据 / 鉴权失败」
///
/// 以此区分「网络不通/端口没监听」与「通但没权限」：后者补凭据即可恢复，
/// 列表状态列要单独打「需认证」标签，而不是笼统显示不可达让人去查网络。
fn is_auth_required_error(status_text: &str) -> bool {
    let lower = status_text.to_ascii_lowercase();
    const MARKERS: [&str; 13] = [
        "noauth",
        "wrongpass",
        "authentication required",
        "authentication",
        "unauthorized",
        "401",
        "invalid password",
        "access denied",
        "permission denied",
        "auth failed",
        "auth required",
        "认证",
        "鉴权",
    ];
    MARKERS.iter().any(|marker| lower.contains(marker))
}

fn rule_vo(rule: OpsResourceAlertRulePo, profile: Option<&Profile>) -> RuleVo {
    RuleVo {
        metric_label: profile
            .map(|p| p.metric_label(&rule.metric_key))
            .unwrap_or_else(|| rule.metric_key.clone()),
        id: rule.id,
        resource_id: rule.resource_id,
        metric_key: rule.metric_key,
        op: rule.op,
        warning: rule.warning,
        critical: rule.critical,
        for_secs: rule.for_secs,
        enabled: rule.enabled == 1,
        notify_channel_ids: rule.notify_channel_ids,
    }
}

/// 从 profile 的建议值种规则（幂等：已存在同 key+op 不覆盖用户改过的阈值）
async fn seed_rules(state: &AppState, resource: &OpsResourcePo) -> Result<(), AppError> {
    crate::config::resource_discovery::seed_rules(&state.ops_resource_alert_rule_mapper, resource)
        .await
        .map_err(AppError::Internal)
}

fn default_data_plane(type_code: &str) -> String {
    resource_profile::profile_for(type_code)
        .map(|p| p.data_plane.as_str().to_string())
        .unwrap_or_else(|| "probe".to_string())
}

// ───────────────────────── 命令实现 ─────────────────────────

/// 全部内置类型 profile（新增表单与详情页共用）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_resource_profiles() -> Result<Res<Vec<ProfileVo>>, AppError> {
    Ok(Res::ok(
        resource_profile::all_profiles().iter().map(profile_vo).collect(),
    ))
}

/// 资源列表（问题清单）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_resource_list(
    state: State<'_, AppState>,
    filter: Option<ResourceFilterRequest>,
) -> Result<Res<Vec<ResourceListItemVo>>, AppError> {
    let filter = filter.unwrap_or_default();
    let resources = state
        .ops_resource_mapper
        .select_filtered(&crab_storage::OpsResourceFilter {
            kind: filter.kind,
            type_code: filter.type_code,
            server_id: filter.server_id,
            app_id: filter.app_id,
            status: filter.status,
            keyword: filter.keyword,
            enabled_only: filter.enabled_only,
        })
        .await
        .map_err(|e| storage_err("查询资源列表失败", e))?;
    Ok(Res::ok(build_list_items(&state, resources, true).await?))
}

/// 概览统计（页面顶部状态条）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_resource_summary(
    state: State<'_, AppState>,
) -> Result<Res<ResourceSummaryVo>, AppError> {
    let counts = state
        .ops_resource_mapper
        .count_by_status(None)
        .await
        .map_err(|e| storage_err("统计资源状态失败", e))?;
    let mut vo = ResourceSummaryVo {
        total: 0,
        online: 0,
        warning: 0,
        offline: 0,
        unknown: 0,
        middleware_total: 0,
        app_total: 0,
    };
    for (status, count) in counts {
        vo.total += count;
        match status.as_str() {
            "online" => vo.online += count,
            "warning" => vo.warning += count,
            "offline" => vo.offline += count,
            _ => vo.unknown += count,
        }
    }
    vo.middleware_total = state
        .ops_resource_mapper
        .count_by_kind("middleware")
        .await
        .map_err(|e| storage_err("统计中间件数失败", e))?;
    vo.app_total = state
        .ops_resource_mapper
        .count_by_kind("app")
        .await
        .map_err(|e| storage_err("统计应用数失败", e))?;
    Ok(Res::ok(vo))
}

/// 资源详情（首屏结论 + 核心信号 + 告警 + 趋势所需的全部数据）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_resource_get(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<ResourceDetailVo>, AppError> {
    let resource = state
        .ops_resource_mapper
        .get_by_id(&id)
        .await
        .map_err(|e| storage_err("查询资源失败", e))?
        .ok_or_else(|| AppError::NotFound(format!("资源不存在：{id}")))?;
    let profile = resource_profile::profile_for(&resource.type_code);
    let mut items = build_list_items(&state, vec![resource.clone()], true).await?;
    let item = items.remove(0);
    let profile_vo = profile.map(profile_vo).unwrap_or_else(|| ProfileVo {
        type_code: resource.type_code.clone(),
        label: resource.type_code.clone(),
        kind: resource.kind.clone(),
        default_port: 0,
        data_plane: resource.data_plane.clone(),
        data_plane_label: resource.data_plane.clone(),
        requires_credential: false,
        address_hint: String::new(),
        params_hint: String::new(),
        probe_path: String::new(),
        runbook: Vec::new(),
        metrics: Vec::new(),
    });

    let rules = state
        .ops_resource_alert_rule_mapper
        .select_by_resource(&id)
        .await
        .map_err(|e| storage_err("查询告警规则失败", e))?
        .into_iter()
        .map(|rule| rule_vo(rule, profile))
        .collect();
    let latest_pos = state
        .ops_resource_metric_mapper
        .latest_by_resource(&id)
        .await
        .map_err(|e| storage_err("查询最新指标失败", e))?;
    let latest = latest_pos
        .into_iter()
        .map(|po| {
            let def = profile.and_then(|p| p.metric(&po.metric_key));
            MetricValueVo {
                key: po.metric_key.clone(),
                label: def.map(|d| d.label.to_string()).unwrap_or_else(|| po.metric_key.clone()),
                unit: def.map(|d| d.unit.to_string()).unwrap_or_default(),
                precision: def.map(|d| d.precision).unwrap_or(1),
                pinned: def.map(|d| d.is_pinned()).unwrap_or(false),
                value: po.value_num,
                text: po.value_text,
            }
        })
        .collect();
    let alerts = state
        .ops_alert_mapper
        .select_unresolved_by_entity("resource", &id)
        .await
        .map_err(|e| storage_err("查询资源告警失败", e))?;
    let collect_logs = state
        .ops_resource_collect_log_mapper
        .select_by_resource(&id, 20)
        .await
        .map_err(|e| storage_err("查询采集日志失败", e))?
        .into_iter()
        .map(|log| CollectLogVo {
            id: log.id,
            resource_id: log.resource_id,
            data_plane: log.data_plane,
            command: log.command,
            status: log.status,
            duration_ms: log.duration_ms,
            metrics_count: log.metrics_count,
            error: log.error,
            create_time: log.create_time,
        })
        .collect();

    // 依赖关系（图库）：上游 = 依赖本资源的人（故障影响面），下游 = 本资源依赖谁
    let (mut upstream, mut downstream) = (Vec::new(), Vec::new());
    let mut topology_available = false;
    if let Some(graph) = state.resource_topology.as_ref() {
        topology_available = true;
        let all = state
            .ops_resource_mapper
            .select_all_for_graph()
            .await
            .map_err(|e| storage_err("查询资源清单失败", e))?;
        let by_id: HashMap<String, OpsResourcePo> =
            all.into_iter().map(|r| (r.id.clone(), r)).collect();
        // 边来源：资源↔资源（auto/manual）与 工作负载→资源（k8s）
        let edge_origin: HashMap<(String, String), String> = graph
            .list_edges()
            .unwrap_or_default()
            .into_iter()
            .chain(graph.list_workload_edges().unwrap_or_default())
            .chain(graph.list_app_edges().unwrap_or_default())
            .map(|e| ((e.from, e.to), e.origin))
            .collect();
        // K8s 工作负载只存在于图库：详情抽屉把它展示成「谁依赖本资源」
        // 主机应用（连接观测自动发现）与它们跑在哪台服务器
        let app_nodes: HashMap<String, crate::config::resource_topology::TopologyApp> = graph
            .list_apps()
            .unwrap_or_default()
            .into_iter()
            .map(|app| (app.id.clone(), app))
            .collect();
        let server_names: HashMap<String, String> = graph
            .list_servers()
            .unwrap_or_default()
            .into_iter()
            .map(|server| (server.id.clone(), server.name))
            .collect();
        let runs_on: HashMap<String, String> = graph
            .list_runs_on()
            .unwrap_or_default()
            .into_iter()
            .map(|edge| (edge.from, edge.to))
            .collect();
        let workload_hosts_of: HashMap<String, Vec<String>> = {
            let mut map: HashMap<String, Vec<String>> = HashMap::new();
            for edge in graph.list_runs_on().unwrap_or_default() {
                if edge.from_kind != "workload" {
                    continue;
                }
                if let Some(name) = server_names.get(&edge.to) {
                    map.entry(edge.from).or_default().push(name.clone());
                }
            }
            map
        };
        let workload_nodes: HashMap<String, crate::config::resource_topology::TopologyWorkload> =
            graph
                .list_workloads()
                .unwrap_or_default()
                .into_iter()
                .map(|node| (node.id.clone(), node))
                .collect();
        let to_node = |rid: String, from: &str, to: &str| -> RelatedNodeVo {
            let origin = edge_origin
                .get(&(from.to_string(), to.to_string()))
                .cloned()
                .unwrap_or_else(|| {
                    crate::config::resource_topology::ORIGIN_MANUAL.to_string()
                });
            if let Some(r) = by_id.get(&rid) {
                return RelatedNodeVo {
                    id: r.id.clone(),
                    name: r.name.clone(),
                    status: r.status.clone(),
                    type_label: resource_profile::profile_for(&r.type_code)
                        .map(|p| p.label.to_string())
                        .unwrap_or_else(|| r.type_code.clone()),
                    origin,
                    node_kind: "resource".to_string(),
                };
            }
            if let Some(app) = app_nodes.get(&rid) {
                let host = runs_on
                    .get(&rid)
                    .and_then(|server_id| server_names.get(server_id))
                    .cloned()
                    .unwrap_or_default();
                return RelatedNodeVo {
                    id: app.id.clone(),
                    name: app.name.clone(),
                    status: "unknown".to_string(),
                    type_label: if host.is_empty() {
                        "主机应用".to_string()
                    } else {
                        format!("主机应用 · {host}")
                    },
                    origin,
                    node_kind: "app".to_string(),
                };
            }
            if let Some(w) = workload_nodes.get(&rid) {
                let hosts = workload_hosts_of
                    .get(&rid)
                    .cloned()
                    .unwrap_or_default();
                return RelatedNodeVo {
                    id: w.id.clone(),
                    name: w.name.clone(),
                    status: "unknown".to_string(),
                    type_label: if hosts.is_empty() {
                        format!("{} · {}", w.kind, w.cluster)
                    } else {
                        format!("{} · {}", w.kind, hosts.join("/"))
                    },
                    origin,
                    node_kind: "workload".to_string(),
                };
            }
            RelatedNodeVo {
                id: rid.clone(),
                name: rid,
                status: "unknown".to_string(),
                type_label: String::new(),
                origin,
                node_kind: "resource".to_string(),
            }
        };
        upstream = graph
            .upstream_of(&id)
            .unwrap_or_default()
            .into_iter()
            .map(|rid| to_node(rid.clone(), &rid, &id))
            .collect();
        downstream = graph
            .downstream_of(&id)
            .unwrap_or_default()
            .into_iter()
            .map(|rid| to_node(rid.clone(), &id, &rid))
            .collect();
    }
    let members = if resource.kind == "app" {
        let list = state
            .ops_resource_mapper
            .select_by_app(&id)
            .await
            .map_err(|e| storage_err("查询应用成员失败", e))?;
        build_list_items(&state, list, false).await?
    } else {
        Vec::new()
    };
    let host = if resource.server_id.is_empty() {
        None
    } else {
        state
            .ops_server_mapper
            .get_by_id(&resource.server_id)
            .await
            .ok()
            .flatten()
            .map(|server| RelatedNodeVo {
                id: server.id,
                name: server.name,
                status: server.status,
                type_label: "主机".to_string(),
                origin: String::new(),
                node_kind: "host".to_string(),
            })
    };

    Ok(Res::ok(ResourceDetailVo {
        resource: item,
        profile: profile_vo,
        rules,
        latest,
        alerts,
        collect_logs,
        upstream,
        downstream,
        members,
        host,
        topology_available,
    }))
}

/// 新增资源
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_resource_create(
    state: State<'_, AppState>,
    payload: ResourceUpsertRequest,
) -> Result<Res<ResourceDetailVo>, AppError> {
    let profile = resource_profile::profile_for(&payload.type_code)
        .ok_or_else(|| AppError::Validation(format!("不支持的类型：{}", payload.type_code)))?;
    let name = payload.name.trim().to_string();
    if name.is_empty() {
        return Err(AppError::Validation("资源名称不能为空".to_string()));
    }
    let address = payload.address.trim().to_string();
    if address.is_empty() && profile.kind != "app" {
        return Err(AppError::Validation("连接地址不能为空".to_string()));
    }
    let server_id = payload.server_id.trim().to_string();
    if state
        .ops_resource_mapper
        .name_exists(profile.kind, profile.type_code, &name, &server_id, None)
        .await
        .map_err(|e| storage_err("校验同名资源失败", e))?
    {
        return Err(AppError::Validation(format!(
            "同一主机下已存在同名资源：{name}"
        )));
    }
    let data_plane = payload
        .data_plane
        .as_deref()
        .map(str::trim)
        .filter(|v| DataPlane::parse(v).is_some())
        .map(str::to_string)
        .unwrap_or_else(|| default_data_plane(profile.type_code));
    let credential = match payload.credential.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        Some(plain) => Some(
            credential_crypto::encrypt(&state.data_dir, plain)
                .map_err(|e| AppError::Internal(format!("凭证加密失败: {e}")))?,
        ),
        None => None,
    };
    let resource = OpsResourcePo {
        id: uuid::Uuid::new_v4().to_string(),
        kind: profile.kind.to_string(),
        type_code: profile.type_code.to_string(),
        name: name.clone(),
        server_id: server_id.clone(),
        app_id: payload.app_id.trim().to_string(),
        data_plane,
        address,
        credential,
        install_type: payload
            .install_type
            .as_deref()
            .map(str::trim)
            .filter(|v| matches!(*v, "direct" | "docker" | "podman" | "k8s"))
            .unwrap_or("direct")
            .to_string(),
        service_record_id: String::new(),
        probe_url: payload.probe_url.map(|v| v.trim().to_string()).filter(|v| !v.is_empty()),
        params_json: payload
            .params_json
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "{}".to_string()),
        status: "unknown".to_string(),
        status_text: String::new(),
        enabled: if payload.enabled.unwrap_or(true) { 1 } else { 0 },
        tags: payload.tags.unwrap_or_default(),
        group_name: payload.group_name.unwrap_or_default(),
        notify_channel_ids: payload.notify_channel_ids.unwrap_or_default(),
        last_probe_at: None,
        last_collect_at: None,
        create_time: None,
        update_time: None,
    };
    state
        .ops_resource_mapper
        .insert(&resource)
        .await
        .map_err(|e| storage_err("写入资源失败", e))?;
    seed_rules(&state, &resource).await?;
    if let Some(graph) = state.resource_topology.as_ref() {
        let _ = graph.upsert_node(&TopologyNode {
            id: resource.id.clone(),
            name: resource.name.clone(),
            kind: resource.kind.clone(),
            type_code: resource.type_code.clone(),
            status: resource.status.clone(),
        });
    }
    Ok(Res::ok(ops_resource_get(state, resource.id).await?.data.unwrap()))
}

/// 更新资源
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_resource_update(
    state: State<'_, AppState>,
    payload: ResourceUpsertRequest,
) -> Result<Res<ResourceDetailVo>, AppError> {
    let id = payload
        .id
        .as_deref()
        .ok_or_else(|| AppError::Validation("缺少资源 id".to_string()))?
        .to_string();
    let mut resource = state
        .ops_resource_mapper
        .get_by_id(&id)
        .await
        .map_err(|e| storage_err("查询资源失败", e))?
        .ok_or_else(|| AppError::NotFound(format!("资源不存在：{id}")))?;
    let profile = resource_profile::profile_for(&payload.type_code)
        .ok_or_else(|| AppError::Validation(format!("不支持的类型：{}", payload.type_code)))?;
    let name = payload.name.trim().to_string();
    if name.is_empty() {
        return Err(AppError::Validation("资源名称不能为空".to_string()));
    }
    let server_id = payload.server_id.trim().to_string();
    if state
        .ops_resource_mapper
        .name_exists(profile.kind, profile.type_code, &name, &server_id, Some(&id))
        .await
        .map_err(|e| storage_err("校验同名资源失败", e))?
    {
        return Err(AppError::Validation(format!(
            "同一主机下已存在同名资源：{name}"
        )));
    }
    resource.kind = profile.kind.to_string();
    resource.type_code = profile.type_code.to_string();
    resource.name = name;
    resource.server_id = server_id;
    resource.app_id = payload.app_id.trim().to_string();
    resource.address = payload.address.trim().to_string();
    if let Some(plane) = payload.data_plane.as_deref().and_then(DataPlane::parse) {
        resource.data_plane = plane.as_str().to_string();
    }
    if let Some(install) = payload.install_type.as_deref() {
        if matches!(install, "direct" | "docker" | "podman" | "k8s") {
            resource.install_type = install.to_string();
        }
    }
    resource.probe_url = payload.probe_url.map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    if let Some(params) = payload.params_json.map(|v| v.trim().to_string()) {
        resource.params_json = if params.is_empty() {
            "{}".to_string()
        } else {
            params
        };
    }
    if let Some(tags) = payload.tags {
        resource.tags = tags;
    }
    if let Some(group) = payload.group_name {
        resource.group_name = group;
    }
    if let Some(channels) = payload.notify_channel_ids {
        resource.notify_channel_ids = channels;
    }
    if let Some(enabled) = payload.enabled {
        resource.enabled = if enabled { 1 } else { 0 };
    }
    state
        .ops_resource_mapper
        .update(&resource)
        .await
        .map_err(|e| storage_err("更新资源失败", e))?;
    // 凭证：显式清空 > 新值 > 保持不变
    if payload.clear_credential {
        state
            .ops_resource_mapper
            .update_credential(&id, None)
            .await
            .map_err(|e| storage_err("清空资源凭证失败", e))?;
    } else if let Some(plain) = payload
        .credential
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        let encrypted = credential_crypto::encrypt(&state.data_dir, plain)
            .map_err(|e| AppError::Internal(format!("凭证加密失败: {e}")))?;
        state
            .ops_resource_mapper
            .update_credential(&id, Some(&encrypted))
            .await
            .map_err(|e| storage_err("更新资源凭证失败", e))?;
    }
    if let Some(graph) = state.resource_topology.as_ref() {
        let _ = graph.upsert_node(&TopologyNode {
            id: resource.id.clone(),
            name: resource.name.clone(),
            kind: resource.kind.clone(),
            type_code: resource.type_code.clone(),
            status: resource.status.clone(),
        });
    }
    Ok(Res::ok(ops_resource_get(state, id).await?.data.unwrap()))
}

/// 删除资源（连带清理规则 / 指标 / 采集日志 / 告警 / 图节点）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_resource_delete(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<()>, AppError> {
    let resource = state
        .ops_resource_mapper
        .get_by_id(&id)
        .await
        .map_err(|e| storage_err("查询资源失败", e))?
        .ok_or_else(|| AppError::NotFound(format!("资源不存在：{id}")))?;
    state
        .ops_resource_mapper
        .delete(&id)
        .await
        .map_err(|e| storage_err("删除资源失败", e))?;
    let _ = state
        .ops_resource_alert_rule_mapper
        .delete_by_resource(&id)
        .await;
    let _ = state.ops_resource_collect_log_mapper.delete_by_resource(&id).await;
    let _ = state
        .ops_alert_mapper
        .delete_by_entity("resource", &id)
        .await;
    // 指标明细 / 聚合按资源清理（mapper 无单资源删除接口，直接按库清理，避免残留）
    let resource_id = id.clone();
    let _ = state
        .db
        .query(move |conn| {
            for table in [
                "ops_resource_metric",
                "ops_resource_metric_hourly",
                "ops_resource_metric_daily",
            ] {
                let sql = format!("DELETE FROM {table} WHERE resource_id = ?1");
                let _ = conn.execute(&sql, rusqlite::params![resource_id]);
            }
            Ok(())
        })
        .await;
    if let Some(graph) = state.resource_topology.as_ref() {
        let _ = graph.delete_node(&resource.id);
    }
    // 记入自动发现跳过清单：手工删除过的实例不再被后台自动纳管回来
    state.ops_resource_discovery.remember_deleted(&resource).await;
    Ok(Res::<()>::ok_empty())
}

/// 启用 / 停用资源
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_resource_set_enabled(
    state: State<'_, AppState>,
    id: String,
    enabled: bool,
) -> Result<Res<()>, AppError> {
    let mut resource = state
        .ops_resource_mapper
        .get_by_id(&id)
        .await
        .map_err(|e| storage_err("查询资源失败", e))?
        .ok_or_else(|| AppError::NotFound(format!("资源不存在：{id}")))?;
    resource.enabled = if enabled { 1 } else { 0 };
    state
        .ops_resource_mapper
        .update(&resource)
        .await
        .map_err(|e| storage_err("更新资源启停失败", e))?;
    Ok(Res::<()>::ok_empty())
}

/// 立即检测（真实采集一次，不落库；用于新增/改配置后的即时验证）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_resource_test(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<ResourceTestVo>, AppError> {
    let resource = state
        .ops_resource_mapper
        .get_by_id(&id)
        .await
        .map_err(|e| storage_err("查询资源失败", e))?
        .ok_or_else(|| AppError::NotFound(format!("资源不存在：{id}")))?;
    let profile = resource_profile::profile_for(&resource.type_code);
    match state.ops_resource_collector.sample_now(&resource).await {
        Ok(samples) => {
            // 「立即检测」不只是连通性验证：同步落一次指标/日志/状态/告警，
            // 否则页面点完仍是「待采集」，用户会以为检测没生效。
            state.ops_resource_collector.collect_one(&resource).await;
            Ok(Res::ok(ResourceTestVo {
            ok: true,
            status_text: format!("检测成功，返回 {} 项指标", samples.len()),
            samples: samples
                .into_iter()
                .map(|s| {
                    let def = profile.and_then(|p| p.metric(&s.key));
                    TestSampleVo {
                        label: def.map(|d| d.label.to_string()).unwrap_or_else(|| s.key.clone()),
                        unit: def.map(|d| d.unit.to_string()).unwrap_or_default(),
                        key: s.key,
                        value: s.num,
                        text: s.text,
                    }
                })
                .collect(),
            }))
        }
        Err(e) => Ok(Res::ok(ResourceTestVo {
            ok: false,
            status_text: e,
            samples: Vec::new(),
        })),
    }
}

/// 测试「表单里尚未保存的配置」（编辑时改了地址 / 凭证，点测试不应拿旧值）
///
/// 只走 `sample_now`，不落指标、不改状态；凭证若填了新的用新的，
/// 没填则沿用已保存的加密凭证，兼容「只改地址不改密码」的场景。
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_resource_probe_draft(
    state: State<'_, AppState>,
    payload: ResourceUpsertRequest,
) -> Result<Res<ResourceTestVo>, AppError> {
    let profile = resource_profile::profile_for(&payload.type_code)
        .ok_or_else(|| AppError::Validation(format!("不支持的类型：{}", payload.type_code)))?;
    let name = payload.name.trim().to_string();
    let address = payload.address.trim().to_string();
    if address.is_empty() && profile.kind != "app" {
        return Err(AppError::Validation("连接地址不能为空".to_string()));
    }
    let existing = match payload.id.as_deref() {
        Some(id) if !id.is_empty() => state
            .ops_resource_mapper
            .get_by_id(id)
            .await
            .map_err(|e| storage_err("查询资源失败", e))?,
        _ => None,
    };
    let saved_credential = existing.as_ref().and_then(|r| r.credential.clone());
    let credential = if payload.clear_credential {
        None
    } else {
        match payload
            .credential
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            Some(plain) => Some(
                credential_crypto::encrypt(&state.data_dir, plain)
                    .map_err(|e| AppError::Internal(format!("凭证加密失败: {e}")))?,
            ),
            None => saved_credential,
        }
    };
    let data_plane = payload
        .data_plane
        .as_deref()
        .map(str::trim)
        .filter(|v| DataPlane::parse(v).is_some())
        .map(str::to_string)
        .unwrap_or_else(|| default_data_plane(profile.type_code));
    let resource = OpsResourcePo {
        id: payload
            .id
            .clone()
            .filter(|id| !id.is_empty())
            .unwrap_or_else(|| format!("draft-{}", uuid::Uuid::new_v4())),
        kind: profile.kind.to_string(),
        type_code: profile.type_code.to_string(),
        name,
        server_id: payload.server_id.trim().to_string(),
        app_id: payload.app_id.trim().to_string(),
        data_plane,
        address,
        credential,
        install_type: payload
            .install_type
            .as_deref()
            .map(str::trim)
            .filter(|v| matches!(*v, "direct" | "docker" | "podman" | "k8s"))
            .unwrap_or("direct")
            .to_string(),
        service_record_id: String::new(),
        probe_url: payload
            .probe_url
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty()),
        params_json: payload
            .params_json
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "{}".to_string()),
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
    };
    match state.ops_resource_collector.sample_now(&resource).await {
        Ok(samples) => Ok(Res::ok(ResourceTestVo {
            ok: true,
            status_text: format!("检测成功，返回 {} 项指标", samples.len()),
            samples: samples
                .into_iter()
                .map(|sample| {
                    let def = profile.metric(&sample.key);
                    TestSampleVo {
                        label: def.map(|d| d.label.to_string()).unwrap_or_else(|| sample.key.clone()),
                        unit: def.map(|d| d.unit.to_string()).unwrap_or_default(),
                        key: sample.key,
                        value: sample.num,
                        text: sample.text,
                    }
                })
                .collect(),
        })),
        Err(e) => Ok(Res::ok(ResourceTestVo {
            ok: false,
            status_text: e,
            samples: Vec::new(),
        })),
    }
}

/// 自动发现：从「已纳管主机 + 服务基线」中识别可纳管的中间件
///
/// 与后台自动纳管共用 `resource_discovery` 的识别 / 去重规则，这里只做
/// 「按主机过滤 + 是否已纳管标记 + 转 VO」，不重复实现分类逻辑。
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_resource_discover(
    state: State<'_, AppState>,
    server_id: Option<String>,
) -> Result<Res<Vec<DiscoverItemVo>>, AppError> {
    let scope = server_id.as_deref().filter(|value| !value.trim().is_empty());
    let candidates = state
        .ops_resource_discovery
        .candidates_all()
        .await
        .map_err(AppError::Internal)?;
    let mut items: Vec<DiscoverItemVo> = candidates
        .into_iter()
        .filter(|(candidate, _)| scope.is_none_or(|id| candidate.server_id == id))
        .map(|(candidate, managed)| DiscoverItemVo {
            type_code: candidate.type_code.to_string(),
            type_label: candidate.type_label.to_string(),
            name: candidate.name,
            address: candidate.address,
            install_type: candidate.install_type,
            service_record_id: candidate.service_record_id,
            server_id: candidate.server_id,
            port: candidate.port as i64,
            confidence: candidate.confidence.to_string(),
            reason: candidate.reason,
            managed,
        })
        .collect();
    items.sort_by(|a, b| {
        a.server_id
            .cmp(&b.server_id)
            .then_with(|| a.type_code.cmp(&b.type_code))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(Res::ok(items))
}

/// 批量导入自动发现结果
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_resource_import(
    state: State<'_, AppState>,
    server_id: String,
    items: Vec<DiscoverItemVo>,
) -> Result<Res<ImportResultVo>, AppError> {
    let mut created = 0i64;
    let mut skipped = 0i64;
    for item in items {
        let Some(profile) = resource_profile::profile_for(&item.type_code) else {
            skipped += 1;
            continue;
        };
        if state
            .ops_resource_mapper
            .name_exists(
                profile.kind,
                profile.type_code,
                &item.name,
                &server_id,
                None,
            )
            .await
            .map_err(|e| storage_err("校验同名资源失败", e))?
        {
            skipped += 1;
            continue;
        }
        let resource = OpsResourcePo {
            id: uuid::Uuid::new_v4().to_string(),
            kind: profile.kind.to_string(),
            type_code: profile.type_code.to_string(),
            name: item.name.clone(),
            server_id: server_id.clone(),
            app_id: String::new(),
            data_plane: default_data_plane(profile.type_code),
            address: if item.address.trim().is_empty() {
                item.port.to_string()
            } else {
                item.address.clone()
            },
            credential: None,
            install_type: if item.install_type.trim().is_empty() {
                "direct".to_string()
            } else {
                item.install_type.clone()
            },
            service_record_id: item.service_record_id.clone(),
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
        };
        if let Err(e) = state.ops_resource_mapper.insert(&resource).await {
            tracing::warn!(name = %resource.name, error = %e, "[ops] 导入资源失败");
            skipped += 1;
            continue;
        }
        seed_rules(&state, &resource).await?;
        if let Some(graph) = state.resource_topology.as_ref() {
            let _ = graph.upsert_node(&TopologyNode {
                id: resource.id.clone(),
                name: resource.name.clone(),
                kind: resource.kind.clone(),
                type_code: resource.type_code.clone(),
                status: resource.status.clone(),
            });
        }
        created += 1;
    }
    Ok(Res::ok(ImportResultVo { created, skipped }))
}

/// 指标趋势（明细 / 小时 / 日按时间范围自动切换）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_resource_metric_trend(
    state: State<'_, AppState>,
    resource_id: String,
    metric_key: String,
    range: Option<String>,
) -> Result<Res<TrendVo>, AppError> {
    let resource = state
        .ops_resource_mapper
        .get_by_id(&resource_id)
        .await
        .map_err(|e| storage_err("查询资源失败", e))?
        .ok_or_else(|| AppError::NotFound(format!("资源不存在：{resource_id}")))?;
    let profile = resource_profile::profile_for(&resource.type_code);
    let def = profile.and_then(|p| p.metric(&metric_key));
    let range = range.unwrap_or_else(|| "1h".to_string());
    let (from, source) = match range.as_str() {
        "6h" => (
            (chrono::Utc::now() - chrono::Duration::hours(6)).format("%Y-%m-%d %H:%M:%S").to_string(),
            "detail",
        ),
        "24h" => (
            (chrono::Utc::now() - chrono::Duration::hours(24)).format("%Y-%m-%d %H:%M:%S").to_string(),
            "detail",
        ),
        "7d" => (
            (chrono::Utc::now() - chrono::Duration::days(7)).format("%Y-%m-%d %H:00:00").to_string(),
            "hourly",
        ),
        "30d" => (
            (chrono::Utc::now() - chrono::Duration::days(30)).format("%Y-%m-%d").to_string(),
            "daily",
        ),
        _ => (
            (chrono::Utc::now() - chrono::Duration::hours(1)).format("%Y-%m-%d %H:%M:%S").to_string(),
            "detail",
        ),
    };
    let points = match source {
        "hourly" => state
            .ops_resource_metric_mapper
            .select_hourly(&resource_id, &metric_key, &from)
            .await,
        "daily" => state
            .ops_resource_metric_mapper
            .select_daily(&resource_id, &metric_key, &from)
            .await,
        _ => {
            state
                .ops_resource_metric_mapper
                .select_detail(&resource_id, &metric_key, &from)
                .await
        }
    }
    .map_err(|e| storage_err("查询指标趋势失败", e))?;
    let values: Vec<f64> = points.iter().map(|p| p.value).collect();
    let avg = if values.is_empty() {
        0.0
    } else {
        values.iter().sum::<f64>() / values.len() as f64
    };
    let min = values.iter().cloned().fold(f64::INFINITY, f64::min);
    let max = values.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    Ok(Res::ok(TrendVo {
        key: metric_key.clone(),
        label: def.map(|d| d.label.to_string()).unwrap_or_else(|| metric_key.clone()),
        unit: def.map(|d| d.unit.to_string()).unwrap_or_default(),
        precision: def.map(|d| d.precision).unwrap_or(1),
        points: points
            .into_iter()
            .map(|p| TrendPointVo {
                ts: p.ts,
                value: p.value,
            })
            .collect(),
        avg: if values.is_empty() { 0.0 } else { avg },
        min: if values.is_empty() { 0.0 } else { min },
        max: if values.is_empty() { 0.0 } else { max },
    }))
}

/// 告警规则清单
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_resource_rules(
    state: State<'_, AppState>,
    resource_id: String,
) -> Result<Res<Vec<RuleVo>>, AppError> {
    let resource = state
        .ops_resource_mapper
        .get_by_id(&resource_id)
        .await
        .map_err(|e| storage_err("查询资源失败", e))?
        .ok_or_else(|| AppError::NotFound(format!("资源不存在：{resource_id}")))?;
    let profile = resource_profile::profile_for(&resource.type_code);
    let rules = state
        .ops_resource_alert_rule_mapper
        .select_by_resource(&resource_id)
        .await
        .map_err(|e| storage_err("查询告警规则失败", e))?
        .into_iter()
        .map(|rule| rule_vo(rule, profile))
        .collect();
    Ok(Res::ok(rules))
}

/// 更新单条规则
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_resource_rule_update(
    state: State<'_, AppState>,
    rule_id: String,
    warning: Option<f64>,
    critical: Option<f64>,
    for_secs: Option<i64>,
    enabled: Option<bool>,
    notify_channel_ids: Option<String>,
) -> Result<Res<RuleVo>, AppError> {
    let rule = state
        .ops_resource_alert_rule_mapper
        .get_by_id(&rule_id)
        .await
        .map_err(|e| storage_err("查询告警规则失败", e))?
        .ok_or_else(|| AppError::NotFound(format!("规则不存在：{rule_id}")))?;
    state
        .ops_resource_alert_rule_mapper
        .update_threshold(
            &rule_id,
            warning,
            critical,
            for_secs.unwrap_or(rule.for_secs).clamp(0, 86400),
            enabled.unwrap_or(rule.enabled == 1),
            notify_channel_ids.as_deref().unwrap_or(&rule.notify_channel_ids),
        )
        .await
        .map_err(|e| storage_err("更新告警规则失败", e))?;
    let updated = state
        .ops_resource_alert_rule_mapper
        .get_by_id(&rule_id)
        .await
        .map_err(|e| storage_err("查询告警规则失败", e))?
        .ok_or_else(|| AppError::NotFound(format!("规则不存在：{rule_id}")))?;
    let resource = state
        .ops_resource_mapper
        .get_by_id(&updated.resource_id)
        .await
        .ok()
        .flatten();
    let profile = resource
        .as_ref()
        .and_then(|r| resource_profile::profile_for(&r.type_code));
    Ok(Res::ok(rule_vo(updated, profile)))
}

/// 重置规则为 profile 建议值（先删后种）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_resource_rule_reset(
    state: State<'_, AppState>,
    resource_id: String,
) -> Result<Res<Vec<RuleVo>>, AppError> {
    let resource = state
        .ops_resource_mapper
        .get_by_id(&resource_id)
        .await
        .map_err(|e| storage_err("查询资源失败", e))?
        .ok_or_else(|| AppError::NotFound(format!("资源不存在：{resource_id}")))?;
    state
        .ops_resource_alert_rule_mapper
        .delete_by_resource(&resource_id)
        .await
        .map_err(|e| storage_err("清理旧规则失败", e))?;
    seed_rules(&state, &resource).await?;
    ops_resource_rules(state, resource_id).await
}

/// 采集日志
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_resource_collect_logs(
    state: State<'_, AppState>,
    resource_id: Option<String>,
    limit: Option<i64>,
) -> Result<Res<Vec<CollectLogVo>>, AppError> {
    let limit = limit.unwrap_or(50).clamp(1, 500);
    let logs = match resource_id.as_deref().filter(|v| !v.trim().is_empty()) {
        Some(id) => state
            .ops_resource_collect_log_mapper
            .select_by_resource(id, limit)
            .await
            .map_err(|e| storage_err("查询采集日志失败", e))?,
        None => state
            .ops_resource_collect_log_mapper
            .select_recent(limit)
            .await
            .map_err(|e| storage_err("查询采集日志失败", e))?,
    };
    Ok(Res::ok(
        logs.into_iter()
            .map(|log| CollectLogVo {
                id: log.id,
                resource_id: log.resource_id,
                data_plane: log.data_plane,
                command: log.command,
                status: log.status,
                duration_ms: log.duration_ms,
                metrics_count: log.metrics_count,
                error: log.error,
                create_time: log.create_time,
            })
            .collect(),
    ))
}

/// 「排查会话」上下文：前端据此新建会话（自动绑定承载主机）并发送首条消息
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceChatContextVo {
    /// 会话标题（新建会话时使用）
    pub title: String,
    /// 需要绑定的主机 id（承载主机；无主机时为空）
    pub server_ids: Vec<String>,
    /// 首条消息内容：资源 / 主机 / 最新指标 / 阈值 / 采集日志 / 告警 + 排查要求
    pub content: String,
}


/// 组装「中间件排查会话」上下文
///
/// 把资源本身、承载主机、最新指标、阈值规则、最近采集日志、未恢复告警打包成一段
/// 可直接发给智能体的排查请求；前端建会话时绑定 `serverIds`，智能体就能直接对该主机
/// 执行只读排查命令（SSH 通道已在采集侧验证可用）。
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_resource_chat_context(
    state: State<'_, AppState>,
    resource_id: String,
) -> Result<Res<ResourceChatContextVo>, AppError> {
    let resource = state
        .ops_resource_mapper
        .get_by_id(&resource_id)
        .await
        .map_err(|e| storage_err("查询资源失败", e))?
        .ok_or_else(|| AppError::NotFound(format!("资源不存在：{resource_id}")))?;
    let profile = resource_profile::profile_for(&resource.type_code);
    let type_label = profile
        .map(|p| p.label.to_string())
        .unwrap_or_else(|| resource.type_code.clone());
    let server = if resource.server_id.trim().is_empty() {
        None
    } else {
        state
            .ops_server_mapper
            .get_by_id(&resource.server_id)
            .await
            .ok()
            .flatten()
    };
    let latest = state
        .ops_resource_metric_mapper
        .latest_by_resource(&resource.id)
        .await
        .unwrap_or_default();
    let rules = state
        .ops_resource_alert_rule_mapper
        .select_by_resource(&resource.id)
        .await
        .unwrap_or_default();
    let logs = state
        .ops_resource_collect_log_mapper
        .select_by_resource(&resource.id, 5)
        .await
        .unwrap_or_default();
    let alerts = state
        .ops_alert_mapper
        .select_unresolved_by_entity("resource", &resource.id)
        .await
        .unwrap_or_default();

    let mut out = String::new();
    out.push_str(&format!(
        "请排查并分析这个中间件实例的当前状态与潜在问题：{type_label}「{}」。\n\n",
        resource.name
    ));
    out.push_str("## 资源信息\n");
    out.push_str(&format!("- 类型：{type_label}（{}）\n", resource.type_code));
    out.push_str(&format!(
        "- 名称：{}\n- 地址：{}\n- 安装方式：{}\n- 采集口径：{}\n",
        resource.name,
        if resource.address.trim().is_empty() { "未填写" } else { resource.address.as_str() },
        if resource.install_type.trim().is_empty() { "unknown" } else { resource.install_type.as_str() },
        default_data_plane(&resource.type_code),
    ));
    out.push_str(&format!(
        "- 当前状态：{}（{}）\n",
        resource.status,
        if resource.status_text.trim().is_empty() { "无状态说明" } else { resource.status_text.as_str() }
    ));
    out.push_str(&format!(
        "- 最近成功采集：{}；最近探测：{}\n",
        resource.last_collect_at.as_deref().unwrap_or("无记录"),
        resource.last_probe_at.as_deref().unwrap_or("无记录"),
    ));
    if let Some(profile) = profile {
        if !profile.runbook.is_empty() {
            out.push_str(&format!("- 该类型处置手册：{}\n", profile.runbook.join("；")));
        }
    }

    match server.as_ref() {
        Some(server) => {
            out.push_str("\n## 承载主机（会话已绑定，可直接只读排查）\n");
            out.push_str(&format!(
                "- 名称：{}\n- 地址：{}:{}\n- 登录用户：{}\n- 系统：{}\n- 主机状态：{}\n",
                server.name,
                server.host,
                server.port,
                server.username,
                if server.distro.trim().is_empty() { "未知" } else { server.distro.as_str() },
                server.status,
            ));
        }
        None => {
            out.push_str("\n## 承载主机\n- 未绑定主机：只能用已有指标判断，无法执行远程命令\n");
        }
    }

    out.push_str("\n## 最新指标（最近一次成功采集）\n");
    if latest.is_empty() {
        out.push_str("- 暂无指标数据（采集失败或尚未采集）\n");
    } else {
        for metric in &latest {
            let label = profile
                .and_then(|p| p.metrics.iter().find(|m| m.key == metric.metric_key))
                .map(|m| (m.label, m.unit))
                .unwrap_or((metric.metric_key.as_str(), ""));
            let value = metric
                .value_text
                .clone()
                .filter(|text| !text.trim().is_empty())
                .unwrap_or_else(|| format_plain_number(metric.value_num));
            if label.1.is_empty() {
                out.push_str(&format!("- {}：{}\n", label.0, value));
            } else {
                out.push_str(&format!("- {}：{} {}\n", label.0, value, label.1));
            }
        }
    }

    out.push_str("\n## 阈值规则\n");
    if rules.is_empty() {
        out.push_str("- 未配置阈值规则\n");
    } else {
        for rule in &rules {
            let label = profile
                .and_then(|p| p.metrics.iter().find(|m| m.key == rule.metric_key))
                .map(|m| m.label)
                .unwrap_or(rule.metric_key.as_str());
            let op = match rule.op.as_str() {
                "gte" => "≥",
                "lte" => "≤",
                "gt" => ">",
                "lt" => "<",
                other => other,
            };
            let threshold = |value: Option<f64>| match value {
                Some(v) => format_plain_number(v),
                None => "-".to_string(),
            };
            out.push_str(&format!(
                "- {label} {op} 警告 {} / 严重 {}（{}）\n",
                threshold(rule.warning),
                threshold(rule.critical),
                if rule.enabled == 1 { "启用" } else { "停用" }
            ));
        }
    }

    out.push_str("\n## 最近采集日志\n");
    if logs.is_empty() {
        out.push_str("- 无采集记录\n");
    } else {
        for log in &logs {
            out.push_str(&format!(
                "- {} {} · {}ms · {} 项{}\n",
                log.create_time.as_deref().unwrap_or("-"),
                if log.status == "success" { "成功" } else { "失败" },
                log.duration_ms,
                log.metrics_count,
                log.error
                    .as_deref()
                    .filter(|e| !e.trim().is_empty())
                    .map(|e| format!(" · {}", e.chars().take(200).collect::<String>()))
                    .unwrap_or_default(),
            ));
        }
    }

    out.push_str("\n## 未恢复告警\n");
    if alerts.is_empty() {
        out.push_str("- 当前无未恢复告警\n");
    } else {
        for alert in &alerts {
            out.push_str(&format!(
                "- [{}] {}\n",
                alert.level,
                alert.message.chars().take(200).collect::<String>()
            ));
        }
    }

    out.push_str("\n## 排查要求\n");
    out.push_str("1. 先用一句话给结论：健康 / 异常，以及最可能的原因。\n");
    out.push_str("2. 列出可疑点并按可能性排序（结合指标、阈值、采集日志与主机侧证据）。\n");
    out.push_str("3. 需要更多证据时直接在承载主机上执行**只读**命令（查看进程、端口监听、配置、日志），不要重启/删除/改配置。\n");
    out.push_str("4. 最后给出可执行的下一步建议；若证据不足，明确说明还缺什么。\n");

    Ok(Res::ok(ResourceChatContextVo {
        title: format!("排查：{}", resource.name),
        server_ids: if resource.server_id.trim().is_empty() {
            Vec::new()
        } else {
            vec![resource.server_id.clone()]
        },
        content: out,
    }))
}

/// 数字格式化（去掉多余小数位与 -0）
fn format_plain_number(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{value:.0}")
    } else {
        let text = format!("{value:.2}");
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// 资源未恢复告警
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_resource_alerts(
    state: State<'_, AppState>,
    resource_id: String,
) -> Result<Res<Vec<OpsAlertPo>>, AppError> {
    let alerts = state
        .ops_alert_mapper
        .select_unresolved_by_entity("resource", &resource_id)
        .await
        .map_err(|e| storage_err("查询资源告警失败", e))?;
    Ok(Res::ok(alerts))
}

/// 新增依赖关系（`from` 依赖 `to`）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_resource_dependency_add(
    state: State<'_, AppState>,
    from: String,
    to: String,
) -> Result<Res<()>, AppError> {
    let graph = state
        .resource_topology
        .as_ref()
        .ok_or_else(|| AppError::Internal("依赖拓扑图不可用".to_string()))?;
    let from_resource = state
        .ops_resource_mapper
        .get_by_id(&from)
        .await
        .map_err(|e| storage_err("查询资源失败", e))?
        .ok_or_else(|| AppError::NotFound(format!("资源不存在：{from}")))?;
    let to_resource = state
        .ops_resource_mapper
        .get_by_id(&to)
        .await
        .map_err(|e| storage_err("查询资源失败", e))?
        .ok_or_else(|| AppError::NotFound(format!("资源不存在：{to}")))?;
    for resource in [&from_resource, &to_resource] {
        let _ = graph.upsert_node(&TopologyNode {
            id: resource.id.clone(),
            name: resource.name.clone(),
            kind: resource.kind.clone(),
            type_code: resource.type_code.clone(),
            status: resource.status.clone(),
        });
    }
    graph
        .add_edge(&from, &to)
        .map_err(|e| AppError::Validation(format!("新增依赖失败: {e}")))?;
    Ok(Res::<()>::ok_empty())
}

/// 删除依赖关系
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_resource_dependency_remove(
    state: State<'_, AppState>,
    from: String,
    to: String,
) -> Result<Res<()>, AppError> {
    let graph = state
        .resource_topology
        .as_ref()
        .ok_or_else(|| AppError::Internal("依赖拓扑图不可用".to_string()))?;
    graph
        .remove_edge(&from, &to)
        .map_err(|e| AppError::Internal(format!("删除依赖失败: {e}")))?;
    Ok(Res::<()>::ok_empty())
}

/// 服务器详情「承载资源」页签
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_server_resources(
    state: State<'_, AppState>,
    server_id: String,
) -> Result<Res<Vec<ResourceListItemVo>>, AppError> {
    let resources = state
        .ops_resource_mapper
        .select_by_server(&server_id)
        .await
        .map_err(|e| storage_err("查询主机承载资源失败", e))?;
    Ok(Res::ok(build_list_items(&state, resources, false).await?))
}

/// 手动触发全量采集（页面「立即刷新」按钮；也便于联调与实测）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_resource_collect_all(
    state: State<'_, AppState>,
) -> Result<Res<usize>, AppError> {
    let count = state
        .ops_resource_collector
        .collect_all()
        .await
        .map_err(|e| AppError::Internal(format!("触发采集失败: {e}")))?;
    Ok(Res::ok(count))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_vo_exposes_thresholds() {
        let profile = resource_profile::profile_for("redis").unwrap();
        let vo = profile_vo(profile);
        assert_eq!(vo.type_code, "redis");
        assert_eq!(vo.data_plane, "collect");
        assert!(vo.metrics.iter().any(|m| m.key == "used_memory_pct" && m.warning == Some(80.0)));
        assert!(vo.metrics.iter().filter(|m| m.pinned).count() <= 4);
        assert!(vo.metrics.iter().any(|m| m.diagnostic));
    }

    #[test]
    fn auth_required_errors_are_recognized() {
        // 真实采集日志里的两类鉴权失败必须识别成「需认证」
        assert!(is_auth_required_error(
            "连续失败 3 次：Redis INFO 执行失败: NOAUTH: Authentication required."
        ));
        assert!(is_auth_required_error("连续失败 3 次：HTTP 返回异常（http://10.106.251.86:15672/api/overview）：401"));
        assert!(is_auth_required_error("WRONGPASS invalid username-password pair"));
        // 网络类失败不能误判
        assert!(!is_auth_required_error("连续失败 3 次：TCP 连接失败 10.106.251.87:9092: Connection refused"));
        assert!(!is_auth_required_error("连续失败 3 次：error sending request"));
        assert!(!is_auth_required_error(""));
    }
}