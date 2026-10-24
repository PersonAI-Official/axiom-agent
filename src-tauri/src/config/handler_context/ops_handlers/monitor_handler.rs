use std::collections::HashMap;
use std::sync::Arc;

use crab_chatagent::handler::{
    OpsAlertVo, OpsClusterOverviewVo, OpsMetricSampleVo, OpsMonitorHandler, OpsTopConsumerVo,
};

use super::block_on_async;
use super::shared::OpsSharedDeps;
use super::utils::metric_po_to_vo;
use crate::config::time_format::local_time;

// ─── monitor（监控告警；reportAlert 是唯一写操作，仅落库告警） ──

pub struct TauriOpsMonitorHandler {
    deps: Arc<OpsSharedDeps>,
}

impl TauriOpsMonitorHandler {
    pub fn new(deps: Arc<OpsSharedDeps>) -> Self {
        Self { deps }
    }
}

impl OpsMonitorHandler for TauriOpsMonitorHandler {
    fn query_metrics(
        &self,
        server_id: &str,
        minutes: u32,
    ) -> Result<Vec<OpsMetricSampleVo>, String> {
        self.deps.authorize_server_id(server_id)?;
        let minutes = minutes.clamp(1, 1440) as i64;
        let end = chrono::Utc::now();
        let start = end - chrono::Duration::minutes(minutes);
        let fmt = "%Y-%m-%d %H:%M:%S";
        let rows = block_on_async(
            self.deps.ops_server_metric_mapper.select_by_server_time_range(
                server_id,
                &start.format(fmt).to_string(),
                &end.format(fmt).to_string(),
            ),
        )
        .map_err(|e| format!("查询指标失败: {e}"))?;
        Ok(rows.iter().map(metric_po_to_vo).collect())
    }

    fn cluster_overview(&self) -> Result<OpsClusterOverviewVo, String> {
        // 白名单会话（如 agent-report 告警处理）：统计口径限定在绑定的服务器内
        let allowed = self.deps.allowed_servers();
        let servers = block_on_async(self.deps.ops_server_mapper.select_all())
            .map_err(|e| format!("查询服务器列表失败: {e}"))?;
        let servers: Vec<_> = match &allowed {
            Some(set) => servers
                .into_iter()
                .filter(|s| set.contains(s.id.as_str()))
                .collect(),
            None => servers,
        };
        let count_of = |status: &str| servers.iter().filter(|s| s.status == status).count() as u32;
        let online = count_of("online");
        let alerting = count_of("warning");
        let offline = count_of("offline");

        let latest = block_on_async(self.deps.ops_server_metric_mapper.select_latest_all())
            .unwrap_or_default();
        let latest: Vec<_> = match &allowed {
            Some(set) => latest
                .into_iter()
                .filter(|m| set.contains(m.server_id.as_str()))
                .collect(),
            None => latest,
        };
        let avg = |f: fn(&crab_storage::OpsServerMetricPo) -> f64| {
            if latest.is_empty() {
                None
            } else {
                Some(latest.iter().map(f).sum::<f64>() / latest.len() as f64)
            }
        };

        let name_map: HashMap<&str, &str> =
            servers.iter().map(|s| (s.id.as_str(), s.name.as_str())).collect();

        // TOP 占用：每台取 CPU/内存/磁盘中的最高值，降序取前 5
        let mut tops: Vec<OpsTopConsumerVo> = latest
            .iter()
            .map(|m| {
                let (metric, value) = if m.cpu >= m.memory && m.cpu >= m.disk {
                    ("cpu", m.cpu)
                } else if m.memory >= m.disk {
                    ("memory", m.memory)
                } else {
                    ("disk", m.disk)
                };
                OpsTopConsumerVo {
                    server_id: m.server_id.clone(),
                    server_name: name_map
                        .get(m.server_id.as_str())
                        .map(|s| s.to_string())
                        .unwrap_or_default(),
                    metric: metric.to_string(),
                    value_percent: value,
                }
            })
            .collect();
        tops.sort_by(|a, b| {
            b.value_percent
                .partial_cmp(&a.value_percent)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        tops.truncate(5);

        Ok(OpsClusterOverviewVo {
            total: online + alerting + offline,
            online,
            alerting,
            offline,
            avg_cpu_percent: avg(|m| m.cpu),
            avg_memory_percent: avg(|m| m.memory),
            avg_disk_percent: avg(|m| m.disk),
            top_consumers: tops,
        })
    }

    fn list_alerts(
        &self,
        server_id: Option<&str>,
        source: Option<&str>,
        level: Option<&str>,
        include_resolved: bool,
    ) -> Result<Vec<OpsAlertVo>, String> {
        let source = match source {
            None => None,
            Some("server") => Some("server"),
            Some("datasource") => Some("datasource"),
            Some(other) => {
                return Err(format!(
                    "source 参数非法，仅支持 server / datasource: {other}"
                ))
            }
        };

        // 数据源 ID/名称集合（告警复用 ops_alert 表：数据库告警的 server_id 存数据源 ID）；
        // datasource_deps 未注入时为空，全部按服务器告警归类
        let datasources = self
            .deps
            .datasource_deps()
            .map(|d| block_on_async(d.ops_datasource_mapper.select_all()).unwrap_or_default())
            .unwrap_or_default();
        let ds_name_map: HashMap<&str, &str> = datasources
            .iter()
            .map(|d| (d.id.as_str(), d.name.as_str()))
            .collect();

        if let Some(id) = server_id {
            // 按目标类型分别走服务器/数据源白名单校验
            if ds_name_map.contains_key(id) {
                self.deps.authorize_datasource_id(id)?;
            } else {
                self.deps.authorize_server_id(id)?;
            }
        }
        let mut alerts = block_on_async(self.deps.ops_alert_mapper.select_unresolved(server_id))
            .map_err(|e| format!("查询告警失败: {e}"))?;
        if include_resolved {
            let mut resolved =
                block_on_async(self.deps.ops_alert_mapper.select_resolved(server_id, 50))
                    .map_err(|e| format!("查询告警失败: {e}"))?;
            alerts.append(&mut resolved);
        }

        let servers = block_on_async(self.deps.ops_server_mapper.select_all()).unwrap_or_default();
        let name_map: HashMap<&str, &str> =
            servers.iter().map(|s| (s.id.as_str(), s.name.as_str())).collect();

        // 白名单会话（如 agent-report 告警处理）：服务器告警按服务器白名单、
        // 数据库告警按数据源白名单分别过滤
        let allowed_servers = self.deps.allowed_servers();
        let allowed_datasources = self.deps.allowed_datasources();
        Ok(alerts
            .iter()
            .filter_map(|a| {
                let (alert_source, name) = match ds_name_map.get(a.server_id.as_str()) {
                    Some(ds_name) => ("datasource", Some(ds_name.to_string())),
                    None => (
                        "server",
                        name_map.get(a.server_id.as_str()).map(|s| s.to_string()),
                    ),
                };
                if let Some(s) = source {
                    if s != alert_source {
                        return None;
                    }
                }
                let allowed = match alert_source {
                    "datasource" => allowed_datasources
                        .as_ref()
                        .map_or(true, |set| set.contains(a.server_id.as_str())),
                    _ => allowed_servers
                        .as_ref()
                        .map_or(true, |set| set.contains(a.server_id.as_str())),
                };
                if !allowed {
                    return None;
                }
                if level.map_or(false, |l| a.level != l) {
                    return None;
                }
                Some(OpsAlertVo {
                    id: a.id.clone(),
                    source: Some(alert_source.to_string()),
                    server_id: a.server_id.clone(),
                    server_name: name,
                    level: a.level.clone(),
                    metric: None,
                    message: a.message.clone(),
                    analysis: a.analysis.clone(),
                    resolved: a.resolved != 0,
                    create_time: local_time(a.create_time.as_deref()),
                    resolve_time: if a.resolved != 0 {
                        a.update_time.as_deref().map(|t| local_time(Some(t)))
                    } else {
                        None
                    },
                })
            })
            .collect())
    }

    fn report_alert(&self, server_id: &str, level: &str, message: &str) -> Result<String, String> {
        if !matches!(level, "critical" | "warning" | "info") {
            return Err(format!(
                "level 参数非法，仅支持 critical / warning / info: {level}"
            ));
        }
        self.deps.authorize_server_id(server_id)?;
        self.deps.server_po(server_id)?;

        let alert = crab_storage::OpsAlertPo {
            id: uuid::Uuid::new_v4().to_string(),
            server_id: server_id.to_string(),
            entity_type: "server".to_string(),
            entity_id: String::new(),
            rule_key: String::new(),
            level: level.to_string(),
            message: message.to_string(),
            resolved: 0,
            analyze_status: "pending".to_string(),
            analysis: None,
            analyze_quest_id: None,
            create_time: None,
            update_time: None,
            resolved_at: None,
        };
        block_on_async(self.deps.ops_alert_mapper.insert(&alert))
            .map_err(|e| format!("插入告警失败: {e}"))?;

        // §4.3 联动排查由 OpsAlertAnalyzer 每 5 分钟轮询 pending 告警触发
        Ok(alert.id)
    }
}