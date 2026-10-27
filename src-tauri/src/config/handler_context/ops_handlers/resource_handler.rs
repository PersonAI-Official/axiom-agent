//! 中间件 / 应用与依赖拓扑工具 handler（src-tauri 侧实现）
//!
//! 查询直读 SQLite / 图库；新增、修改、删除复用与页面命令一致的校验口径：
//! profile 校验 → 同名校验 → 凭证加密 → 落库 → 种子告警规则 → 图节点同步 → 审计。
//! 凭证只写密钥表、永不回显。

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crab_chatagent::handler::{
    OpsResourceAddDto, OpsResourceDetailVo, OpsResourceHandler, OpsResourceMetricVo,
    OpsResourcePageVo, OpsResourceRelationVo, OpsResourceRuleVo, OpsResourceTestSampleVo,
    OpsResourceTestVo, OpsResourceTypeVo, OpsResourceVo, OpsTopologyEdgeVo, OpsTopologyGraphVo,
    OpsTopologyNodeVo,
};
use crab_storage::{
    OpsResourceAlertRuleMapper, OpsResourceCollectLogMapper, OpsResourceFilter, OpsResourceMapper,
    OpsResourceMetricMapper,
};
use serde_json::Value;

use super::block_on_async;
use super::shared::{OpsAuditEntry, OpsSharedDeps, AUDIT_SUCCESS, LEVEL_HIGH};
use crate::config::credential_crypto;
use crate::config::resource_collector::OpsResourceCollector;
use crate::config::resource_discovery::{seed_rules, ResourceAutoDiscover};
use crate::config::resource_profile;
use crate::config::resource_topology::{ResourceTopology, TopologyNode};

/// 资源 / 拓扑工具依赖（app_state 在资源组件构建完成后晚绑定注入）
pub struct OpsResourceToolDeps {
    pub db: Arc<crab_storage::DbPool>,
    pub data_dir: std::path::PathBuf,
    pub ops_resource_mapper: Arc<dyn OpsResourceMapper>,
    pub ops_resource_metric_mapper: Arc<dyn OpsResourceMetricMapper>,
    pub ops_resource_alert_rule_mapper: Arc<dyn OpsResourceAlertRuleMapper>,
    pub ops_resource_collect_log_mapper: Arc<dyn OpsResourceCollectLogMapper>,
    pub ops_alert_mapper: Arc<dyn crab_storage::OpsAlertMapper>,
    pub ops_server_mapper: Arc<dyn crab_storage::OpsServerMapper>,
    pub ops_resource_collector: Arc<OpsResourceCollector>,
    pub ops_resource_discovery: Arc<ResourceAutoDiscover>,
    pub resource_topology: Option<Arc<ResourceTopology>>,
}

pub struct TauriOpsResourceHandler {
    shared: Arc<OpsSharedDeps>,
    deps: Arc<OpsResourceToolDeps>,
}

impl TauriOpsResourceHandler {
    pub fn new(shared: Arc<OpsSharedDeps>, deps: Arc<OpsResourceToolDeps>) -> Self {
        Self { shared, deps }
    }

    fn audit(&self, resource: &crab_storage::OpsResourcePo, command: String, status: &str) {
        self.shared.write_audit(OpsAuditEntry {
            session_id: None,
            server_id: resource.server_id.clone(),
            server_name: resource.name.clone(),
            operator: "agent".to_string(),
            intent: command.clone(),
            explanation: None,
            command,
            risk: LEVEL_HIGH.to_string(),
            status: status.to_string(),
            output: None,
            exit_code: None,
            duration_ms: 0,
            confirmed_by: None,
        });
    }
}

fn parse_tags(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
        .collect()
}

fn resource_vo(
    po: &crab_storage::OpsResourcePo,
    server_names: &HashMap<String, String>,
    metrics: Vec<crab_storage::OpsResourceMetricPo>,
    alert_count: u32,
) -> OpsResourceVo {
    let profile = resource_profile::profile_for(&po.type_code);
    let metric_list = if metrics.is_empty() {
        Vec::new()
    } else {
        let mut result: Vec<OpsResourceMetricVo> = Vec::new();
        for po_metric in metrics {
            let def = profile.and_then(|p| p.metric(&po_metric.metric_key));
            if result.len() >= 12 {
                break;
            }
            result.push(OpsResourceMetricVo {
                key: po_metric.metric_key.clone(),
                label: def
                    .map(|d| d.label.to_string())
                    .unwrap_or_else(|| po_metric.metric_key.clone()),
                unit: def.map(|d| d.unit.to_string()).unwrap_or_default(),
                value: po_metric.value_num,
                text: po_metric.value_text,
            });
        }
        result
    };
    OpsResourceVo {
        id: po.id.clone(),
        kind: po.kind.clone(),
        type_code: po.type_code.clone(),
        type_label: profile
            .map(|p| p.label.to_string())
            .unwrap_or_else(|| po.type_code.clone()),
        name: po.name.clone(),
        server_id: po.server_id.clone(),
        server_name: server_names.get(&po.server_id).cloned(),
        app_id: po.app_id.clone(),
        address: po.address.clone(),
        data_plane: po.data_plane.clone(),
        status: po.status.clone(),
        status_text: po.status_text.clone(),
        needs_auth: profile.map(|p| p.requires_credential).unwrap_or(false)
            && po.credential.as_deref().map(str::is_empty).unwrap_or(true),
        enabled: po.enabled != 0,
        install_type: po.install_type.clone(),
        tags: parse_tags(&po.tags),
        group_name: if po.group_name.trim().is_empty() {
            None
        } else {
            Some(po.group_name.clone())
        },
        last_collect_at: po.last_collect_at.clone(),
        last_probe_at: po.last_probe_at.clone(),
        alert_count,
        metrics: metric_list,
    }
}

impl TauriOpsResourceHandler {
    fn server_names(&self) -> Result<HashMap<String, String>, String> {
        let servers = block_on_async(self.deps.ops_server_mapper.select_all())
            .map_err(|e| format!("查询服务器清单失败: {e}"))?;
        Ok(servers.into_iter().map(|s| (s.id, s.name)).collect())
    }

    fn find_resource(
        &self,
        id_or_name: &str,
    ) -> Result<Option<crab_storage::OpsResourcePo>, String> {
        let key = id_or_name.trim();
        if key.is_empty() {
            return Err("资源 ID 或名称不能为空".to_string());
        }
        if let Some(po) = block_on_async(self.deps.ops_resource_mapper.get_by_id(key))
            .map_err(|e| format!("查询资源失败: {e}"))?
        {
            return Ok(Some(po));
        }
        let all = block_on_async(self.deps.ops_resource_mapper.select_all_for_graph())
            .map_err(|e| format!("查询资源清单失败: {e}"))?;
        let matches: Vec<_> = all.into_iter().filter(|r| r.name.trim() == key).collect();
        match matches.len() {
            0 => Ok(None),
            1 => Ok(matches.into_iter().next()),
            _ => Err(format!(
                "名称「{key}」对应多个资源（{} 个），请改用资源 ID",
                matches.len()
            )),
        }
    }

    fn build_vo(
        &self,
        po: &crab_storage::OpsResourcePo,
        server_names: &HashMap<String, String>,
        alert_counts: &HashMap<String, u32>,
    ) -> Result<OpsResourceVo, String> {
        let metrics = block_on_async(
            self.deps
                .ops_resource_metric_mapper
                .latest_by_resource(&po.id),
        )
        .map_err(|e| format!("查询最新指标失败: {e}"))?;
        Ok(resource_vo(
            po,
            server_names,
            metrics,
            *alert_counts.get(&po.id).unwrap_or(&0),
        ))
    }

    fn alert_counts(&self) -> HashMap<String, u32> {
        let mut counts = HashMap::new();
        let Ok(alerts) = block_on_async(self.deps.ops_alert_mapper.select_unresolved(None)) else {
            return counts;
        };
        for alert in alerts {
            if alert.entity_type == "resource" {
                *counts.entry(alert.entity_id).or_insert(0) += 1;
            }
        }
        counts
    }
}

impl OpsResourceHandler for TauriOpsResourceHandler {
    fn list_resource_types(&self) -> Result<Vec<OpsResourceTypeVo>, String> {
        Ok(resource_profile::all_profiles()
            .iter()
            .map(|profile| OpsResourceTypeVo {
                type_code: profile.type_code.to_string(),
                label: profile.label.to_string(),
                kind: profile.kind.to_string(),
                default_port: profile.default_port,
                data_plane: profile.data_plane.as_str().to_string(),
                requires_credential: profile.requires_credential,
                address_hint: profile.address_hint.to_string(),
                params_hint: profile.params_hint.to_string(),
                metrics: profile
                    .metrics
                    .iter()
                    .map(|m| format!("{}（{}）", m.key, m.label))
                    .collect(),
            })
            .collect())
    }

    fn search_resources(
        &self,
        keyword: Option<&str>,
        kind: Option<&str>,
        type_code: Option<&str>,
        status: Option<&str>,
        server_id: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> Result<OpsResourcePageVo, String> {
        if page == 0 || page_size == 0 || page_size > 100 {
            return Err("page 必须大于 0，pageSize 必须在 1 到 100 之间".to_string());
        }
        let filter = OpsResourceFilter {
            kind: kind.map(str::to_string),
            type_code: type_code.map(str::to_string),
            server_id: server_id.map(str::to_string),
            status: status.map(str::to_string),
            keyword: keyword.map(str::to_string),
            ..Default::default()
        };
        let mut records = block_on_async(self.deps.ops_resource_mapper.select_filtered(&filter))
            .map_err(|e| format!("查询资源列表失败: {e}"))?;
        records.sort_by(|a, b| {
            a.kind
                .cmp(&b.kind)
                .then(a.type_code.cmp(&b.type_code))
                .then(a.name.cmp(&b.name))
        });
        let total = records.len() as u64;
        let start = ((page - 1) as usize).saturating_mul(page_size as usize);
        let slice: Vec<_> = records
            .into_iter()
            .skip(start)
            .take(page_size as usize)
            .collect();
        let server_names = self.server_names()?;
        let alert_counts = self.alert_counts();
        let mut vos = Vec::with_capacity(slice.len());
        for po in &slice {
            vos.push(self.build_vo(po, &server_names, &alert_counts)?);
        }
        Ok(OpsResourcePageVo {
            page,
            page_size,
            total,
            has_more: start.saturating_add(vos.len()) < total as usize,
            records: vos,
        })
    }

    fn get_resource(&self, id_or_name: &str) -> Result<Option<OpsResourceDetailVo>, String> {
        let Some(po) = self.find_resource(id_or_name)? else {
            return Ok(None);
        };
        let server_names = self.server_names()?;
        let alert_counts = self.alert_counts();
        let vo = self.build_vo(&po, &server_names, &alert_counts)?;
        let rules = block_on_async(
            self.deps
                .ops_resource_alert_rule_mapper
                .select_by_resource(&po.id),
        )
        .map_err(|e| format!("查询告警规则失败: {e}"))?
        .into_iter()
        .map(|rule| {
            let label = resource_profile::profile_for(&po.type_code)
                .and_then(|p| p.metric(&rule.metric_key))
                .map(|m| m.label.to_string())
                .unwrap_or_else(|| rule.metric_key.clone());
            OpsResourceRuleVo {
                metric_key: rule.metric_key,
                metric_label: label,
                op: rule.op,
                warning: rule.warning,
                critical: rule.critical,
                for_secs: rule.for_secs,
                enabled: rule.enabled != 0,
            }
        })
        .collect();
        let mut upstream = Vec::new();
        let mut downstream = Vec::new();
        if let Some(graph) = self.deps.resource_topology.as_ref() {
            let all = block_on_async(self.deps.ops_resource_mapper.select_all_for_graph())
                .map_err(|e| format!("查询资源清单失败: {e}"))?;
            let by_id: HashMap<String, &crab_storage::OpsResourcePo> =
                all.iter().map(|r| (r.id.clone(), r)).collect();
            let origin = |from: &str, to: &str| {
                graph
                    .list_edges()
                    .unwrap_or_default()
                    .into_iter()
                    .find(|e| e.from == from && e.to == to)
                    .map(|e| e.origin)
                    .unwrap_or_else(|| "auto".to_string())
            };
            let relation = |id: &str, origin_value: String| {
                let r = by_id.get(id);
                OpsResourceRelationVo {
                    id: id.to_string(),
                    name: r.map(|v| v.name.clone()).unwrap_or_else(|| id.to_string()),
                    kind: r.map(|v| v.kind.clone()).unwrap_or_default(),
                    type_code: r.map(|v| v.type_code.clone()).unwrap_or_default(),
                    origin: origin_value,
                }
            };
            for id in graph.upstream_of(&po.id).unwrap_or_default() {
                let o = origin(&id, &po.id);
                upstream.push(relation(&id, o));
            }
            for id in graph.downstream_of(&po.id).unwrap_or_default() {
                let o = origin(&po.id, &id);
                downstream.push(relation(&id, o));
            }
        }
        let co_located = if po.server_id.trim().is_empty() {
            Vec::new()
        } else {
            block_on_async(
                self.deps
                    .ops_resource_mapper
                    .select_by_server(&po.server_id),
            )
            .map_err(|e| format!("查询同机资源失败: {e}"))?
            .into_iter()
            .filter(|r| r.id != po.id)
            .map(|r| OpsResourceRelationVo {
                id: r.id,
                name: r.name,
                kind: r.kind,
                type_code: r.type_code,
                origin: "runs_on".to_string(),
            })
            .collect()
        };
        let last_error = block_on_async(
            self.deps
                .ops_resource_collect_log_mapper
                .select_by_resource(&po.id, 1),
        )
        .ok()
        .and_then(|logs| logs.into_iter().next())
        .and_then(|log| log.error)
        .filter(|e| !e.trim().is_empty());
        Ok(Some(OpsResourceDetailVo {
            resource: vo,
            upstream,
            downstream,
            co_located,
            rules,
            last_error,
        }))
    }

    fn add_resource(&self, request: OpsResourceAddDto) -> Result<String, String> {
        let profile = resource_profile::profile_for(&request.type_code).ok_or_else(|| {
            format!(
                "不支持的类型：{}（先用 listResourceTypes 查）",
                request.type_code
            )
        })?;
        let name = request.name.trim().to_string();
        if name.is_empty() {
            return Err("资源名称不能为空".to_string());
        }
        let address = request.address.trim().to_string();
        if address.is_empty() && profile.kind != "app" {
            return Err("连接地址不能为空".to_string());
        }
        let server_id = request.server_id.trim().to_string();
        if block_on_async(self.deps.ops_resource_mapper.name_exists(
            profile.kind,
            profile.type_code,
            &name,
            &server_id,
            None,
        ))
        .map_err(|e| format!("校验同名资源失败: {e}"))?
        {
            return Err(format!("同一主机下已存在同名资源：{name}"));
        }
        let credential = match request
            .credential
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            Some(plain) => Some(
                credential_crypto::encrypt(&self.deps.data_dir, plain)
                    .map_err(|e| format!("凭证加密失败: {e}"))?,
            ),
            None => None,
        };
        let data_plane = request
            .data_plane
            .as_deref()
            .map(str::trim)
            .filter(|v| matches!(*v, "collect" | "probe"))
            .map(str::to_string)
            .unwrap_or_else(|| profile.data_plane.as_str().to_string());
        let po = crab_storage::OpsResourcePo {
            id: uuid::Uuid::new_v4().to_string(),
            kind: profile.kind.to_string(),
            type_code: profile.type_code.to_string(),
            name: name.clone(),
            server_id,
            app_id: request.app_id.unwrap_or_default().trim().to_string(),
            data_plane,
            address,
            credential,
            install_type: request
                .install_type
                .as_deref()
                .map(str::trim)
                .filter(|v| matches!(*v, "direct" | "docker" | "podman" | "k8s"))
                .unwrap_or("direct")
                .to_string(),
            service_record_id: String::new(),
            probe_url: request
                .probe_url
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty()),
            params_json: request
                .params_json
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| "{}".to_string()),
            status: "unknown".to_string(),
            status_text: String::new(),
            enabled: if request.enabled.unwrap_or(true) {
                1
            } else {
                0
            },
            tags: request.tags.unwrap_or_default(),
            group_name: request.group_name.unwrap_or_default(),
            notify_channel_ids: String::new(),
            last_probe_at: None,
            last_collect_at: None,
            create_time: None,
            update_time: None,
        };
        block_on_async(self.deps.ops_resource_mapper.insert(&po))
            .map_err(|e| format!("写入资源失败: {e}"))?;
        let _ = block_on_async(seed_rules(&self.deps.ops_resource_alert_rule_mapper, &po));
        if let Some(graph) = self.deps.resource_topology.as_ref() {
            let _ = graph.upsert_node(&TopologyNode {
                id: po.id.clone(),
                name: po.name.clone(),
                kind: po.kind.clone(),
                type_code: po.type_code.clone(),
                status: po.status.clone(),
            });
        }
        self.audit(
            &po,
            format!("addResource {}({})", po.name, po.address),
            AUDIT_SUCCESS,
        );
        Ok(po.id)
    }

    fn update_resource(&self, resource_id: &str, fields: Value) -> Result<(), String> {
        let mut po = block_on_async(self.deps.ops_resource_mapper.get_by_id(resource_id))
            .map_err(|e| format!("查询资源失败: {e}"))?
            .ok_or_else(|| format!("资源不存在：{resource_id}"))?;
        let type_code = fields
            .get("typeCode")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .unwrap_or(&po.type_code)
            .to_string();
        let profile = resource_profile::profile_for(&type_code)
            .ok_or_else(|| format!("不支持的类型：{type_code}"))?;
        let name = fields
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .unwrap_or(&po.name)
            .to_string();
        let server_id = fields
            .get("serverId")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or(&po.server_id)
            .to_string();
        if block_on_async(self.deps.ops_resource_mapper.name_exists(
            profile.kind,
            profile.type_code,
            &name,
            &server_id,
            Some(resource_id),
        ))
        .map_err(|e| format!("校验同名资源失败: {e}"))?
        {
            return Err(format!("同一主机下已存在同名资源：{name}"));
        }
        po.kind = profile.kind.to_string();
        po.type_code = profile.type_code.to_string();
        po.name = name;
        po.server_id = server_id;
        if let Some(v) = fields.get("appId").and_then(Value::as_str) {
            po.app_id = v.trim().to_string();
        }
        if let Some(v) = fields.get("address").and_then(Value::as_str) {
            po.address = v.trim().to_string();
        }
        if let Some(v) = fields.get("dataPlane").and_then(Value::as_str) {
            if matches!(v.trim(), "collect" | "probe") {
                po.data_plane = v.trim().to_string();
            }
        }
        if let Some(v) = fields.get("installType").and_then(Value::as_str) {
            if matches!(v.trim(), "direct" | "docker" | "podman" | "k8s") {
                po.install_type = v.trim().to_string();
            }
        }
        if let Some(v) = fields.get("probeUrl").and_then(Value::as_str) {
            po.probe_url = Some(v.trim().to_string()).filter(|s| !s.is_empty());
        }
        if let Some(v) = fields.get("paramsJson").and_then(Value::as_str) {
            po.params_json = if v.trim().is_empty() {
                "{}".to_string()
            } else {
                v.trim().to_string()
            };
        }
        if let Some(v) = fields.get("tags").and_then(Value::as_str) {
            po.tags = v.trim().to_string();
        }
        if let Some(v) = fields.get("groupName").and_then(Value::as_str) {
            po.group_name = v.trim().to_string();
        }
        if let Some(v) = fields.get("enabled").and_then(Value::as_bool) {
            po.enabled = if v { 1 } else { 0 };
        }
        block_on_async(self.deps.ops_resource_mapper.update(&po))
            .map_err(|e| format!("更新资源失败: {e}"))?;
        let clear = fields
            .get("clearCredential")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if clear {
            block_on_async(
                self.deps
                    .ops_resource_mapper
                    .update_credential(resource_id, None),
            )
            .map_err(|e| format!("清空凭证失败: {e}"))?;
        } else if let Some(plain) = fields
            .get("credential")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            let encrypted = credential_crypto::encrypt(&self.deps.data_dir, plain)
                .map_err(|e| format!("凭证加密失败: {e}"))?;
            block_on_async(
                self.deps
                    .ops_resource_mapper
                    .update_credential(resource_id, Some(&encrypted)),
            )
            .map_err(|e| format!("更新凭证失败: {e}"))?;
        }
        if let Some(graph) = self.deps.resource_topology.as_ref() {
            let _ = graph.upsert_node(&TopologyNode {
                id: po.id.clone(),
                name: po.name.clone(),
                kind: po.kind.clone(),
                type_code: po.type_code.clone(),
                status: po.status.clone(),
            });
        }
        self.audit(&po, format!("updateResource {}", po.name), AUDIT_SUCCESS);
        Ok(())
    }

    fn remove_resource(&self, resource_id: &str) -> Result<(), String> {
        let po = block_on_async(self.deps.ops_resource_mapper.get_by_id(resource_id))
            .map_err(|e| format!("查询资源失败: {e}"))?
            .ok_or_else(|| format!("资源不存在：{resource_id}"))?;
        block_on_async(self.deps.ops_resource_mapper.delete(resource_id))
            .map_err(|e| format!("删除资源失败: {e}"))?;
        let _ = block_on_async(
            self.deps
                .ops_resource_alert_rule_mapper
                .delete_by_resource(resource_id),
        );
        let _ = block_on_async(
            self.deps
                .ops_resource_collect_log_mapper
                .delete_by_resource(resource_id),
        );
        let _ = block_on_async(
            self.deps
                .ops_alert_mapper
                .delete_by_entity("resource", resource_id),
        );
        let rid = resource_id.to_string();
        let _ = block_on_async(self.deps.db.query(move |conn| {
            for table in [
                "ops_resource_metric",
                "ops_resource_metric_hourly",
                "ops_resource_metric_daily",
            ] {
                let sql = format!("DELETE FROM {table} WHERE resource_id = ?1");
                let _ = conn.execute(&sql, rusqlite::params![rid]);
            }
            Ok(())
        }));
        if let Some(graph) = self.deps.resource_topology.as_ref() {
            let _ = graph.delete_node(&po.id);
        }
        // 记入自动发现跳过清单：智能体手工删过的实例不再被后台自动纳管回来
        let _ = block_on_async(self.deps.ops_resource_discovery.remember_deleted(&po));
        self.audit(&po, format!("removeResource {}", po.name), AUDIT_SUCCESS);
        Ok(())
    }

    fn test_resource(&self, resource_id: &str) -> Result<OpsResourceTestVo, String> {
        let po = block_on_async(self.deps.ops_resource_mapper.get_by_id(resource_id))
            .map_err(|e| format!("查询资源失败: {e}"))?
            .ok_or_else(|| format!("资源不存在：{resource_id}"))?;
        let profile = resource_profile::profile_for(&po.type_code);
        match block_on_async(self.deps.ops_resource_collector.sample_now(&po)) {
            Ok(samples) => Ok(OpsResourceTestVo {
                ok: true,
                status_text: format!("检测成功，返回 {} 项指标", samples.len()),
                samples: samples
                    .into_iter()
                    .map(|sample| {
                        let def = profile.and_then(|p| p.metric(&sample.key));
                        OpsResourceTestSampleVo {
                            label: def
                                .map(|d| d.label.to_string())
                                .unwrap_or_else(|| sample.key.clone()),
                            unit: def.map(|d| d.unit.to_string()).unwrap_or_default(),
                            key: sample.key,
                            value: sample.num,
                            text: sample.text,
                        }
                    })
                    .collect(),
            }),
            Err(error) => Ok(OpsResourceTestVo {
                ok: false,
                status_text: error,
                samples: Vec::new(),
            }),
        }
    }

    fn query_topology(
        &self,
        server: Option<&str>,
        kind: Option<&str>,
        keyword: Option<&str>,
        include_workloads: bool,
    ) -> Result<OpsTopologyGraphVo, String> {
        let graph = self
            .deps
            .resource_topology
            .as_ref()
            .ok_or_else(|| "依赖拓扑图不可用（图库打开失败）".to_string())?;
        let resources = block_on_async(self.deps.ops_resource_mapper.select_all_for_graph())
            .map_err(|e| format!("查询资源清单失败: {e}"))?;
        let by_id: HashMap<String, &crab_storage::OpsResourcePo> =
            resources.iter().map(|r| (r.id.clone(), r)).collect();
        let servers = graph.list_servers().unwrap_or_default();
        let apps = graph.list_apps().unwrap_or_default();
        let workloads = if include_workloads {
            graph.list_workloads().unwrap_or_default()
        } else {
            Vec::new()
        };
        let runs_on = graph.list_runs_on().unwrap_or_default();
        let server_of: HashMap<&str, &str> = runs_on
            .iter()
            .map(|e| (e.from.as_str(), e.to.as_str()))
            .collect();

        // 服务器过滤：ID / 名称 / IP 任一精确或包含匹配
        let server_filter = server.map(str::trim).filter(|s| !s.is_empty());
        let matched_servers: HashSet<String> = match server_filter {
            Some(key) => servers
                .iter()
                .filter(|s| {
                    s.id == key
                        || s.name == key
                        || s.host == key
                        || s.name.contains(key)
                        || s.host.contains(key)
                })
                .map(|s| s.id.clone())
                .collect(),
            None => servers.iter().map(|s| s.id.clone()).collect(),
        };

        let mut nodes = Vec::new();
        let mut edges = Vec::new();
        let mut known: HashSet<String> = HashSet::new();
        let kind_filter = kind
            .map(|k| k.trim().to_lowercase())
            .filter(|k| !k.is_empty());
        let keyword_filter = keyword
            .map(|k| k.trim().to_lowercase())
            .filter(|k| !k.is_empty());
        let mut push = |node: OpsTopologyNodeVo, nodes: &mut Vec<OpsTopologyNodeVo>| {
            if let Some(k) = &kind_filter {
                if &node.kind != k {
                    return;
                }
            }
            if let Some(kw) = &keyword_filter {
                if !node.name.to_lowercase().contains(kw) {
                    return;
                }
            }
            if let Some(key) = server_filter {
                let hosted = node
                    .server_id
                    .as_deref()
                    .map(|sid| matched_servers.contains(sid))
                    .unwrap_or(false);
                let is_server = node.kind == "server"
                    && (node.id == key
                        || node.name.contains(key)
                        || matched_servers.contains(&node.id));
                if !hosted && !is_server {
                    return;
                }
            }
            known.insert(node.id.clone());
            nodes.push(node);
        };
        if kind_filter.as_deref().map_or(true, |k| k == "server") {
            for s in &servers {
                push(
                    OpsTopologyNodeVo {
                        id: s.id.clone(),
                        name: s.name.clone(),
                        kind: "server".to_string(),
                        type_code: "server".to_string(),
                        status: s.status.clone(),
                        server_id: None,
                        server_name: None,
                    },
                    &mut nodes,
                );
            }
        }
        if kind_filter.as_deref().map_or(true, |k| k == "resource") {
            for r in &resources {
                if server_filter.is_some() && !matched_servers.contains(&r.server_id) {
                    continue;
                }
                push(
                    OpsTopologyNodeVo {
                        id: r.id.clone(),
                        name: r.name.clone(),
                        kind: "resource".to_string(),
                        type_code: r.type_code.clone(),
                        status: r.status.clone(),
                        server_id: Some(r.server_id.clone()).filter(|s| !s.is_empty()),
                        server_name: None,
                    },
                    &mut nodes,
                );
            }
        }
        if kind_filter.as_deref().map_or(true, |k| k == "app") {
            for a in &apps {
                let sid = server_of.get(a.id.as_str()).copied().map(str::to_string);
                if server_filter.is_some()
                    && !sid
                        .as_deref()
                        .map(|s| matched_servers.contains(s))
                        .unwrap_or(false)
                {
                    continue;
                }
                push(
                    OpsTopologyNodeVo {
                        id: a.id.clone(),
                        name: a.name.clone(),
                        kind: "app".to_string(),
                        type_code: a.kind.clone(),
                        status: String::new(),
                        server_id: sid,
                        server_name: None,
                    },
                    &mut nodes,
                );
            }
        }
        if include_workloads && kind_filter.as_deref().map_or(true, |k| k == "workload") {
            for w in &workloads {
                let sid = server_of.get(w.id.as_str()).copied().map(str::to_string);
                if server_filter.is_some()
                    && !sid
                        .as_deref()
                        .map(|s| matched_servers.contains(s))
                        .unwrap_or(false)
                {
                    continue;
                }
                push(
                    OpsTopologyNodeVo {
                        id: w.id.clone(),
                        name: w.name.clone(),
                        kind: "workload".to_string(),
                        type_code: w.kind.clone(),
                        status: String::new(),
                        server_id: sid,
                        server_name: None,
                    },
                    &mut nodes,
                );
            }
        }
        let mut edge_push = |from: String, to: String, edge_kind: &str, origin: String| {
            if known.contains(&from) && known.contains(&to) {
                edges.push(OpsTopologyEdgeVo {
                    from,
                    to,
                    edge_kind: edge_kind.to_string(),
                    origin,
                });
            }
        };
        for e in graph.list_edges().unwrap_or_default() {
            edge_push(e.from, e.to, "depends", e.origin);
        }
        for e in graph.list_workload_edges().unwrap_or_default() {
            edge_push(e.from, e.to, "depends", e.origin);
        }
        for e in graph.list_app_edges().unwrap_or_default() {
            edge_push(e.from, e.to, "depends", e.origin);
        }
        for e in &runs_on {
            edge_push(
                e.from.clone(),
                e.to.clone(),
                "runs_on",
                "deploy".to_string(),
            );
        }
        // 补服务器名，便于直接回答「在哪台机器上」
        let server_names: HashMap<String, String> = servers
            .iter()
            .map(|s| (s.id.clone(), s.name.clone()))
            .collect();
        for node in &mut nodes {
            node.server_name = node
                .server_id
                .as_deref()
                .and_then(|sid| server_names.get(sid).cloned());
        }
        let totals = (
            by_id.len() + servers.len() + apps.len() + workloads.len(),
            graph.list_edges().unwrap_or_default().len()
                + graph.list_workload_edges().unwrap_or_default().len()
                + graph.list_app_edges().unwrap_or_default().len()
                + runs_on.len(),
        );
        Ok(OpsTopologyGraphVo {
            total_nodes: totals.0,
            total_edges: totals.1,
            nodes,
            edges,
            message: None,
        })
    }

    fn resource_relations(&self, id_or_name: &str) -> Result<OpsResourceDetailVo, String> {
        match self.get_resource(id_or_name)? {
            Some(detail) => Ok(detail),
            None => Err(format!("资源不存在：{id_or_name}")),
        }
    }

    fn add_dependency(&self, from: &str, to: &str) -> Result<(), String> {
        let graph = self
            .deps
            .resource_topology
            .as_ref()
            .ok_or_else(|| "依赖拓扑图不可用（图库打开失败）".to_string())?;
        let from_po = self
            .find_resource(from)?
            .ok_or_else(|| format!("上游资源不存在：{from}"))?;
        let to_po = self
            .find_resource(to)?
            .ok_or_else(|| format!("下游资源不存在：{to}"))?;
        if from_po.id == to_po.id {
            return Err("不能依赖自身".to_string());
        }
        for resource in [&from_po, &to_po] {
            let _ = graph.upsert_node(&TopologyNode {
                id: resource.id.clone(),
                name: resource.name.clone(),
                kind: resource.kind.clone(),
                type_code: resource.type_code.clone(),
                status: resource.status.clone(),
            });
        }
        graph
            .add_edge(&from_po.id, &to_po.id)
            .map_err(|e| format!("新增依赖失败: {e}"))?;
        self.audit(
            &from_po,
            format!("addDependency {} -> {}", from_po.name, to_po.name),
            AUDIT_SUCCESS,
        );
        Ok(())
    }

    fn remove_dependency(&self, from: &str, to: &str) -> Result<(), String> {
        let graph = self
            .deps
            .resource_topology
            .as_ref()
            .ok_or_else(|| "依赖拓扑图不可用（图库打开失败）".to_string())?;
        let from_po = self
            .find_resource(from)?
            .ok_or_else(|| format!("上游资源不存在：{from}"))?;
        let to_po = self
            .find_resource(to)?
            .ok_or_else(|| format!("下游资源不存在：{to}"))?;
        graph
            .remove_edge(&from_po.id, &to_po.id)
            .map_err(|e| format!("删除依赖失败: {e}"))?;
        self.audit(
            &from_po,
            format!("removeDependency {} -> {}", from_po.name, to_po.name),
            AUDIT_SUCCESS,
        );
        Ok(())
    }
}
