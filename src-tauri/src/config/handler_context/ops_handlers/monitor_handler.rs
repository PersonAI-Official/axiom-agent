use std::collections::HashMap;
use std::sync::Arc;

use crab_chatagent::handler::{
    OpsAlertVo, OpsClusterOverviewVo, OpsMetricSampleVo, OpsMonitorHandler, OpsTopConsumerVo,
};

use super::block_on_async;
use super::shared::OpsSharedDeps;
use super::utils::metric_po_to_vo;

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
        level: Option<&str>,
        include_resolved: bool,
    ) -> Result<Vec<OpsAlertVo>, String> {
        if let Some(id) = server_id {
            self.deps.authorize_server_id(id)?;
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

        // 白名单会话（如 agent-report 告警处理）：仅返回绑定服务器的告警
        let allowed = self.deps.allowed_servers();
        Ok(alerts
            .iter()
            .filter(|a| {
                allowed
                    .as_ref()
                    .map_or(true, |set| set.contains(a.server_id.as_str()))
            })
            .filter(|a| level.map_or(true, |l| a.level == l))
            .map(|a| OpsAlertVo {
                id: a.id.clone(),
                server_id: a.server_id.clone(),
                server_name: name_map.get(a.server_id.as_str()).map(|s| s.to_string()),
                level: a.level.clone(),
                metric: None,
                message: a.message.clone(),
                analysis: a.analysis.clone(),
                resolved: a.resolved != 0,
                create_time: a.create_time.clone().unwrap_or_default(),
                resolve_time: if a.resolved != 0 {
                    a.update_time.clone()
                } else {
                    None
                },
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
            level: level.to_string(),
            message: message.to_string(),
            resolved: 0,
            analyze_status: "pending".to_string(),
            handle_status: "pending".to_string(),
            analysis: None,
            create_time: None,
            update_time: None,
            resolved_at: None,
        };
        block_on_async(self.deps.ops_alert_mapper.insert(&alert))
            .map_err(|e| format!("插入告警失败: {e}"))?;

        // 走 §4.3 联动排查（防抖天然生效）；未注入排查器时跳过
        if let Some(analyzer) = self.deps.alert_analyzer() {
            let alert_id = alert.id.clone();
            tokio::spawn(async move {
                analyzer.on_alert_created(alert_id).await;
            });
        }
        Ok(alert.id)
    }
}