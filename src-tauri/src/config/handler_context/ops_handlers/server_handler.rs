use std::collections::HashMap;
use std::sync::Arc;

use serde_json::Value;

use crab_chatagent::handler::{
    OpsAuditBriefVo, OpsServerAddDto, OpsServerDetailVo, OpsServerHandler, OpsServerVo,
    OpsTestConnectionVo,
};

use crab_storage::OpsServerMetricPo;

use super::block_on_async;
use super::shared::{
    OpsAuditEntry, OpsSharedDeps, AUDIT_SUCCESS, LEVEL_HIGH, LEVEL_LOW,
};
use crate::config::credential_crypto;
use super::utils::{
    metric_po_to_vo, normalize_auth_type, now_string, server_po_to_vo, write_back_test_result,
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
        // 白名单会话（如 agent-report 告警处理）：仅返回绑定的服务器
        let allowed = self.deps.allowed_servers();
        Ok(servers
            .iter()
            .filter(|po| {
                allowed
                    .as_ref()
                    .map_or(true, |set| set.contains(po.id.as_str()))
            })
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
        self.deps.authorize_server_id(server_id)?;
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
                time: r.create_time.clone().unwrap_or_default(),
                tool: r
                    .command
                    .split(' ')
                    .next()
                    .filter(|t| t.ends_with("File") || t.ends_with("Backup") || *t == "execCommand")
                    .unwrap_or("execCommand")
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

        let port = request.port.unwrap_or(22) as i64;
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
            auth_type: normalize_auth_type(&request.auth_type),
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
        block_on_async(self.deps.ops_server_mapper.delete(server_id))
            .map_err(|e| format!("删除服务器失败: {e}"))?;
        // 凭证随 ops_server 行一并删除；关联指标、告警清理（审计保留）
        let _ = block_on_async(self.deps.ops_server_metric_mapper.delete_by_server(server_id));
        let _ = block_on_async(self.deps.ops_alert_mapper.delete_by_server(server_id));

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

    fn test_connection(&self, server_id: &str) -> Result<OpsTestConnectionVo, String> {
        self.deps.authorize_server_id(server_id)?;
        self.deps.server_po(server_id)?;
        // 强制新建连接做测试
        block_on_async(self.deps.ssh_pool.disconnect(server_id));
        let result = block_on_async(self.deps.ssh_pool.test_connection(server_id))?;
        block_on_async(write_back_test_result(
            &self.deps.ops_server_mapper,
            server_id,
            &result,
        ));
        Ok(OpsTestConnectionVo {
            success: result.ok,
            latency_ms: Some(result.latency_ms),
            os_release: if result.distro.is_empty() {
                None
            } else {
                Some(result.distro)
            },
            error: result.error,
        })
    }
}