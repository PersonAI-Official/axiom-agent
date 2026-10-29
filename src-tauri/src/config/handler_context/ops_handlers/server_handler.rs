use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::Arc;

use futures_util::StreamExt;
use serde_json::Value;

use crab_chatagent::handler::{
    OpsAuditBriefVo, OpsServerAddDto, OpsServerDetailVo, OpsServerHandler, OpsServerVo,
    OpsTestConnectionItemVo, OpsTestConnectionsVo, MAX_BATCH_TEST_SERVERS,
};

use crab_storage::OpsServerMetricPo;

use super::block_on_async;
use super::shared::{
    OpsAuditEntry, OpsSharedDeps, AUDIT_SUCCESS, LEVEL_HIGH, LEVEL_LOW,
};
use crate::config::credential_crypto;
use crate::config::time_format::local_time;
use super::utils::{
    metric_po_to_vo, normalize_auth_type, now_string, server_po_to_vo, write_back_test_error,
    write_back_test_result,
};

// ─── server（服务器资产） ────────────────────────────────────

pub struct TauriOpsServerHandler {
    deps: Arc<OpsSharedDeps>,
}

impl TauriOpsServerHandler {
    pub fn new(deps: Arc<OpsSharedDeps>) -> Self {
        Self { deps }
    }
}

impl OpsServerHandler for TauriOpsServerHandler {
    fn list_servers(
        &self,
        keyword: Option<&str>,
        tag: Option<&str>,
    ) -> Result<Vec<OpsServerVo>, String> {
        let servers = block_on_async(async {
            match keyword {
                Some(kw) if !kw.trim().is_empty() => {
                    self.deps.ops_server_mapper.select_by_keyword(kw.trim()).await
                }
                _ => self.deps.ops_server_mapper.select_all().await,
            }
        })
        .map_err(|e| format!("查询服务器列表失败: {e}"))?;

        let latest = block_on_async(self.deps.ops_server_metric_mapper.select_latest_all())
            .unwrap_or_default();
        let latest_map: HashMap<&str, &OpsServerMetricPo> =
            latest.iter().map(|m| (m.server_id.as_str(), m)).collect();

        let tag = tag.map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
        Ok(servers
            .iter()
            .filter(|po| {
                tag.as_ref().map_or(true, |t| {
                    po.tags
                        .split(',')
                        .map(|x| x.trim())
                        .any(|x| !x.is_empty() && x == t)
                })
            })
            .map(|po| server_po_to_vo(po, latest_map.get(po.id.as_str()).copied()))
            .collect())
    }

    fn get_server(&self, server_id: &str) -> Result<Option<OpsServerDetailVo>, String> {
        let po = match block_on_async(self.deps.ops_server_mapper.get_by_id(server_id))
            .map_err(|e| format!("查询服务器失败: {e}"))?
        {
            Some(po) => po,
            None => return Ok(None),
        };

        let latest = block_on_async(self.deps.ops_server_metric_mapper.select_latest_all())
            .unwrap_or_default();
        let latest_metric = latest
            .iter()
            .find(|m| m.server_id == po.id)
            .map(metric_po_to_vo);

        let page = block_on_async(self.deps.ops_audit_log_mapper.select_page(
            &crab_storage::OpsAuditQueryFilter {
                server_id: Some(server_id.to_string()),
                page: 1,
                size: 5,
                ..Default::default()
            },
        ))
        .map_err(|e| format!("查询审计日志失败: {e}"))?;

        let recent_operations = page
            .records
            .iter()
            .map(|r| OpsAuditBriefVo {
                time: local_time(r.create_time.as_deref()),
                tool: r
                    .command
                    .split(' ')
                    .next()
                    .filter(|t| t.ends_with("File") || t.ends_with("Backup") || *t == "remoteRunCommand")
                    .unwrap_or("remoteRunCommand")
                    .to_string(),
                intent: r.intent.clone(),
                result: r.status.clone(),
            })
            .collect();

        Ok(Some(OpsServerDetailVo {
            server: server_po_to_vo(&po, None),
            latest_metric,
            recent_operations,
        }))
    }

    fn add_server(&self, request: OpsServerAddDto) -> Result<String, String> {
        if request.host.trim().is_empty() {
            return Err("连接地址不能为空".to_string());
        }
        if request.credential.is_empty() {
            return Err("凭证不能为空".to_string());
        }

        let server_id = uuid::Uuid::new_v4().to_string();
        let now = now_string();
        // 主机名选填：为空时保留空串，连接测试成功后由命令探测结果回填
        let name = request.name.trim().to_string();

        let auth_type = normalize_auth_type(&request.auth_type);
        // 端口缺省：plugin 为 gRPC 插件默认端口，其余按 SSH 22
        let port = request.port.unwrap_or(if auth_type == "plugin" {
            crate::config::plugin_connection_pool::DEFAULT_PLUGIN_PORT
        } else {
            22
        }) as i64;
        // 凭证加密后入库（与数据源凭证共用 AES-256-GCM + secret.key 主密钥）
        let credential_encrypted = credential_crypto::encrypt_server_credential(
            &self.deps.data_dir,
            &request.credential,
        )
        .map_err(|e| format!("凭证加密失败: {e}"))?;
        let po = crab_storage::OpsServerPo {
            id: server_id.clone(),
            name: name.clone(),
            host: request.host.trim().to_string(),
            port,
            username: request.username.trim().to_string(),
            auth_type,
            credential: Some(credential_encrypted),
            distro: String::new(),
            tags: request.tags.unwrap_or_default(),
            location: request.location.unwrap_or_default(),
            status: "offline".to_string(),
            last_connected_at: None,
            create_time: Some(now.clone()),
            update_time: Some(now),
            notify_channel_ids: String::new(),
            group_id: String::new(),
            // 已废弃：外部指标源不再参与服务器采集（仅用于 agent 工具/看板查询）；
            // OpsServerPo 字段来自外部 crate，字面量必须给出中性空值
            metric_source: String::new(),
            metric_instance: String::new(),
        };
        block_on_async(self.deps.ops_server_mapper.insert(&po))
            .map_err(|e| format!("写入服务器资产失败: {e}"))?;

        // 后台自动连接测试并回写 distro/status
        {
            let pool = self.deps.ssh_pool.clone();
            let mapper = self.deps.ops_server_mapper.clone();
            let sid = server_id.clone();
            block_on_async(async move {
                tokio::spawn(async move {
                    match pool.test_connection(&sid).await {
                        Ok(result) => write_back_test_result(&mapper, &sid, &result).await,
                        Err(e) => {
                            tracing::warn!(server_id = sid, error = %e, "[ops] 自动连接测试失败")
                        }
                    }
                });
            });
        }

        // 新服务器接入：确保默认三级危险扫描任务存在，并在 5 分钟后触发一次全量危险扫描
        //（on_server_added 内部 tokio::spawn，需经 block_on_async 进入运行时上下文）
        if let Some(engine) = self.deps.scan_engine() {
            let sid = server_id.clone();
            block_on_async(async move {
                engine.on_server_added(sid);
            });
        }

        // 主机名为空时审计用地址展示，避免出现空名
        let audit_name = if name.is_empty() {
            po.host.clone()
        } else {
            name.clone()
        };
        self.deps.write_audit(OpsAuditEntry {
            session_id: None,
            server_id: server_id.clone(),
            server_name: audit_name.clone(),
            operator: "agent".to_string(),
            intent: format!("新增服务器资产 {}({}:{})", audit_name, po.host, po.port),
            explanation: None,
            command: format!("addServer {} {}:{}", audit_name, po.host, po.port),
            risk: LEVEL_LOW.to_string(),
            status: AUDIT_SUCCESS.to_string(),
            output: None,
            exit_code: None,
            duration_ms: 0,
            confirmed_by: Some("user".to_string()),
        });

        Ok(server_id)
    }

    fn update_server(&self, server_id: &str, fields: Value) -> Result<(), String> {
        self.deps.authorize_server_id(server_id)?;
        let mut po = self.deps.server_po(server_id)?;

        let obj = fields
            .as_object()
            .ok_or_else(|| "fields 必须为 JSON 对象".to_string())?;
        let get_str = |key: &str| -> Option<String> {
            obj.get(key).and_then(|v| match v {
                Value::String(s) => Some(s.clone()),
                Value::Array(arr) => Some(
                    arr.iter()
                        .filter_map(|x| x.as_str())
                        .collect::<Vec<_>>()
                        .join(","),
                ),
                _ => None,
            })
        };

        if let Some(v) = get_str("name") {
            po.name = v;
        }
        if let Some(v) = get_str("tags") {
            po.tags = v;
        }
        if let Some(v) = get_str("location") {
            po.location = v;
        }
        if let Some(v) = get_str("username") {
            po.username = v;
        }
        if let Some(v) = obj.get("port").and_then(|v| v.as_u64()) {
            po.port = v as i64;
        }

        block_on_async(self.deps.ops_server_mapper.update(&po))
            .map_err(|e| format!("更新服务器失败: {e}"))?;
        // 连接信息可能已变更，断开缓存会话强制重连
        block_on_async(self.deps.ssh_pool.disconnect(server_id));

        self.deps.write_audit(OpsAuditEntry {
            session_id: None,
            server_id: po.id.clone(),
            server_name: po.name.clone(),
            operator: "agent".to_string(),
            intent: format!("修改服务器资产信息：{}", fields),
            explanation: None,
            command: format!("updateServer {}", po.id),
            risk: LEVEL_LOW.to_string(),
            status: AUDIT_SUCCESS.to_string(),
            output: None,
            exit_code: None,
            duration_ms: 0,
            confirmed_by: Some("user".to_string()),
        });
        Ok(())
    }

    fn remove_server(&self, server_id: &str) -> Result<(), String> {
        self.deps.authorize_server_id(server_id)?;
        let po = self.deps.server_po(server_id)?;

        block_on_async(self.deps.ssh_pool.disconnect(server_id));
        match self.deps.asset_purge() {
            // 统一清理：服务器行 / 指标 / 告警 / 服务基线 / 承载的中间件与应用 / 依赖拓扑
            Some(purge) => block_on_async(purge.purge_server(server_id))?,
            // 降级（清理器未注入，仅测试/早期启动）：至少保持原有清理行为
            None => {
                block_on_async(self.deps.ops_server_mapper.delete(server_id))
                    .map_err(|e| format!("删除服务器失败: {e}"))?;
                let _ = block_on_async(self.deps.ops_server_metric_mapper.delete_by_server(server_id));
                let _ = block_on_async(self.deps.ops_alert_mapper.delete_by_server(server_id));
            }
        }

        self.deps.write_audit(OpsAuditEntry {
            session_id: None,
            server_id: po.id.clone(),
            server_name: po.name.clone(),
            operator: "agent".to_string(),
            intent: format!("删除服务器资产 {}({}:{})", po.name, po.host, po.port),
            explanation: None,
            command: format!("removeServer {}", po.id),
            risk: LEVEL_HIGH.to_string(),
            status: AUDIT_SUCCESS.to_string(),
            output: None,
            exit_code: None,
            duration_ms: 0,
            confirmed_by: Some("user".to_string()),
        });
        Ok(())
    }

    fn test_connections(&self, server_ids: &[String]) -> Result<OpsTestConnectionsVo, String> {
        if server_ids.is_empty() {
            return Err("serverIds 不能为空，至少测试一台服务器".to_string());
        }
        // 入参去重保序（工具层已去重，此处再收口一次：直连调用重复 ID 会对同一台并发建连）
        let mut seen = HashSet::new();
        let ids: Vec<String> = server_ids
            .iter()
            .filter(|server_id| seen.insert(server_id.as_str()))
            .cloned()
            .collect();
        if ids.len() > MAX_BATCH_TEST_SERVERS {
            return Err(format!(
                "单次最多测试 {MAX_BATCH_TEST_SERVERS} 台服务器，请分批调用"
            ));
        }
        // 逐台并发测试并限流：单台失败不中断其余台，结果按入参顺序返回
        let deps = self.deps.clone();
        block_on_async(async move {
            let results = futures_util::stream::iter(ids.into_iter().map(|server_id| {
                let deps = deps.clone();
                async move { test_one_connection(&deps, &server_id).await }
            }))
            .buffered(BATCH_TEST_CONCURRENCY)
            .collect::<Vec<_>>()
            .await;
            Ok::<OpsTestConnectionsVo, String>(summarize_test_results(results))
        })
    }
}

/// 批量连接测试的并发上限（避免同时向大量主机发起 SSH 连接）
const BATCH_TEST_CONCURRENCY: usize = 5;

/// 批量连接测试 · 单台：服务器不存在/查询失败直接生成失败项，不发起连接
async fn test_one_connection(deps: &Arc<OpsSharedDeps>, server_id: &str) -> OpsTestConnectionItemVo {
    let po = match deps.ops_server_mapper.get_by_id(server_id).await {
        Ok(Some(po)) => po,
        Ok(None) => {
            return failed_connection_item(server_id, "", "", format!("服务器不存在: {server_id}"))
        }
        Err(e) => {
            return failed_connection_item(server_id, "", "", format!("查询服务器失败: {e}"))
        }
    };

    // 强制新建连接做测试（同单台测试语义）
    deps.ssh_pool.disconnect(server_id).await;
    match deps.ssh_pool.test_connection(server_id).await {
        Ok(result) => {
            write_back_test_result(&deps.ops_server_mapper, server_id, &result).await;
            OpsTestConnectionItemVo {
                server_id: server_id.to_string(),
                name: po.name.clone(),
                host: po.host.clone(),
                success: result.ok,
                latency_ms: Some(result.latency_ms),
                os_release: (!result.distro.is_empty()).then(|| result.distro.clone()),
                error: result.error.clone(),
            }
        }
        Err(e) => {
            // 连接层直接报错（非 ok=false，如插件通道异常）：同样置离线，避免状态停留在旧值
            write_back_test_error(&deps.ops_server_mapper, server_id).await;
            failed_connection_item(server_id, &po.name, &po.host, e)
        }
    }
}

/// 构造连接测试失败项（未发起连接 / 连接层报错）
fn failed_connection_item(
    server_id: &str,
    name: &str,
    host: &str,
    error: String,
) -> OpsTestConnectionItemVo {
    OpsTestConnectionItemVo {
        server_id: server_id.to_string(),
        name: name.to_string(),
        host: host.to_string(),
        success: false,
        latency_ms: None,
        os_release: None,
        error: Some(error),
    }
}

/// 汇总逐台结果（保持入参顺序）并生成一句话统计
fn summarize_test_results(results: Vec<OpsTestConnectionItemVo>) -> OpsTestConnectionsVo {
    let total = results.len();
    let success_count = results.iter().filter(|item| item.success).count();
    let failed_count = total - success_count;
    OpsTestConnectionsVo {
        total,
        success_count,
        failed_count,
        summary: format!("批量连接测试完成：共 {total} 台，成功 {success_count} 台，失败 {failed_count} 台"),
        results,
    }
}
