//! MCP 服务器配置处理器实现
//!
//! 桥接 `crab-chatagent` 的 `McpServerConfigHandler` 到 `McpServerMapper` + `McpRuntime`，
//! 写操作复刻 `commands/mcp.rs` 的"落库 + 连接管理"编排：
//! 新增/更新且启用时触发连接（异步重连），禁用时断开连接，删除前先断开连接。
//!
//! AI 端通过 `McpServerConfigSaveDto` 传入结构化数据，此处将其序列化为 raw_config JSON 后存储。

use std::collections::HashMap;
use std::sync::Arc;

use crab_chatagent::handler::{McpServerConfigHandler, McpServerConfigSaveDto, McpServerConfigVo};
use crab_storage::{McpServerMapper, McpServerPo};

use crate::commands::mcp::parse_raw_config;

use super::block_on_async;

/// 将 McpServerConfigSaveDto 序列化为 raw_config JSON
fn dto_to_raw_config(dto: &McpServerConfigSaveDto) -> String {
    let mut map = serde_json::Map::new();
    map.insert("name".to_string(), serde_json::Value::String(dto.name.clone()));
    if let Some(desc) = &dto.description {
        map.insert("description".to_string(), serde_json::Value::String(desc.clone()));
    }
    map.insert(
        "timeoutSecs".to_string(),
        serde_json::Value::Number(serde_json::Number::from(dto.timeout_secs.unwrap_or(60))),
    );
    match dto.transport_type.as_str() {
        "http" => {
            if let Some(url) = &dto.url {
                map.insert("url".to_string(), serde_json::Value::String(url.clone()));
            }
            if let Some(headers) = &dto.headers {
                let h = serde_json::Value::Object(
                    headers
                        .iter()
                        .map(|(k, v)| (k.clone(), serde_json::Value::String(v.clone())))
                        .collect(),
                );
                map.insert("headers".to_string(), h);
            }
            map.insert(
                "oauthEnabled".to_string(),
                serde_json::Value::Bool(dto.oauth_enabled.unwrap_or(false)),
            );
        }
        _ => {
            if let Some(cmd) = &dto.command {
                map.insert("command".to_string(), serde_json::Value::String(cmd.clone()));
            }
            if let Some(args) = &dto.args {
                map.insert(
                    "args".to_string(),
                    serde_json::Value::Array(
                        args.iter()
                            .map(|a| serde_json::Value::String(a.clone()))
                            .collect(),
                    ),
                );
            }
            if let Some(env) = &dto.env {
                let e = serde_json::Value::Object(
                    env.iter()
                        .map(|(k, v)| (k.clone(), serde_json::Value::String(v.clone())))
                        .collect(),
                );
                map.insert("env".to_string(), e);
            }
        }
    }
    serde_json::Value::Object(map).to_string()
}

/// 更新时合并 DTO 与现有 raw_config：
/// DTO 未提供（None/空）的 args/env/headers/oauthEnabled 保留旧值，其余按 DTO 覆盖
fn merge_raw_config(dto: &McpServerConfigSaveDto, old_raw_config: &str) -> String {
    let new_raw = dto_to_raw_config(dto);
    let serde_json::Value::Object(mut new_map) =
        serde_json::from_str::<serde_json::Value>(&new_raw).unwrap_or(serde_json::Value::Null)
    else {
        return new_raw;
    };
    let old_val = serde_json::from_str::<serde_json::Value>(old_raw_config).ok();
    let old_config = old_val.and_then(|val| {
        val.get("mcpServers")
            .and_then(|v| v.as_object())
            .and_then(|m| m.values().next())
            .cloned()
            .unwrap_or(val)
            .as_object()
            .cloned()
    });
    let Some(old) = old_config else {
        return new_raw;
    };
    let keep_old = |new_map: &mut serde_json::Map<String, serde_json::Value>, key: &str, keep: bool| {
        if keep {
            match old.get(key) {
                Some(v) => {
                    new_map.insert(key.to_string(), v.clone());
                }
                None => {
                    new_map.remove(key);
                }
            }
        }
    };
    if dto.transport_type.as_str() != "http" {
        keep_old(&mut new_map, "args", dto.args.as_ref().map(|a| a.is_empty()).unwrap_or(true));
        keep_old(&mut new_map, "env", dto.env.as_ref().map(|e| e.is_empty()).unwrap_or(true));
    } else {
        keep_old(&mut new_map, "headers", dto.headers.as_ref().map(|h| h.is_empty()).unwrap_or(true));
        keep_old(&mut new_map, "oauthEnabled", dto.oauth_enabled.is_none());
    }
    serde_json::Value::Object(new_map).to_string()
}

/// `po_to_vo` 从 raw_config 解析出的展示字段
struct VoFields {
    description: Option<String>,
    transport_type: String,
    command: Option<String>,
    args: Vec<String>,
    env: HashMap<String, String>,
    url: Option<String>,
    headers: HashMap<String, String>,
    timeout_secs: u64,
    oauth_enabled: bool,
}

impl std::default::Default for VoFields {
    fn default() -> Self {
        Self {
            description: None,
            transport_type: "stdio".to_string(),
            command: None,
            args: Vec::new(),
            env: HashMap::new(),
            url: None,
            headers: HashMap::new(),
            timeout_secs: 60,
            oauth_enabled: false,
        }
    }
}

pub struct TauriMcpServerConfigHandler {
    mcp_server_mapper: Arc<dyn McpServerMapper>,
    mcp_runtime: Arc<crab_mcp::McpRuntime>,
}

impl TauriMcpServerConfigHandler {
    pub fn new(
        mcp_server_mapper: Arc<dyn McpServerMapper>,
        mcp_runtime: Arc<crab_mcp::McpRuntime>,
    ) -> Self {
        Self {
            mcp_server_mapper,
            mcp_runtime,
        }
    }

    fn po_to_vo(&self, po: &McpServerPo) -> McpServerConfigVo {
        let connected = self.mcp_runtime.is_connected(&po.id);
        let tool_count = self
            .mcp_runtime
            .list_tools(&po.id)
            .map(|t| t.len())
            .unwrap_or(0);
        // 从 raw_config 解析结构化字段供 AI 使用
        let fields = Self::parse_vo_fields(&po.raw_config);
        McpServerConfigVo {
            id: po.id.clone(),
            agent_id: None,
            name: po.name.clone(),
            description: fields.description,
            transport_type: fields.transport_type,
            command: fields.command,
            args: fields.args,
            env: fields.env,
            url: fields.url,
            headers: fields.headers,
            enabled: po.enabled == 1,
            oauth_enabled: fields.oauth_enabled,
            timeout_secs: fields.timeout_secs as i32,
            connected,
            tool_count,
        }
    }

    /// 从 raw_config 中提取 Vo 展示字段
    fn parse_vo_fields(raw_config: &str) -> VoFields {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(raw_config) {
            let config = val
                .get("mcpServers")
                .and_then(|v| v.as_object())
                .and_then(|m| m.values().next())
                .unwrap_or(&val);
            let description = config.get("description").and_then(|v| v.as_str()).map(|s| s.to_string());
            let is_http = config.get("url").and_then(|v| v.as_str()).is_some_and(|s| !s.is_empty());
            let transport_type = if is_http { "http".to_string() } else { "stdio".to_string() };
            let command = if is_http {
                None
            } else {
                config.get("command").and_then(|v| v.as_str()).map(|s| s.to_string())
            };
            let url = if is_http {
                config.get("url").and_then(|v| v.as_str()).map(|s| s.to_string())
            } else {
                None
            };
            let args = config
                .get("args")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|a| a.as_str().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default();
            let string_map = |key: &str| -> HashMap<String, String> {
                config
                    .get(key)
                    .and_then(|v| v.as_object())
                    .map(|obj| {
                        obj.iter()
                            .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                            .collect()
                    })
                    .unwrap_or_default()
            };
            let env = string_map("env");
            let headers = string_map("headers");
            let timeout_secs = config.get("timeoutSecs").and_then(|v| v.as_i64()).unwrap_or(60) as u64;
            let oauth_enabled = is_http
                && config
                    .get("oauthEnabled")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
            return VoFields {
                description,
                transport_type,
                command,
                args,
                env,
                url,
                headers,
                timeout_secs: timeout_secs.max(1),
                oauth_enabled,
            };
        }
        VoFields::default()
    }

    fn spawn_connect(&self, config: crab_mcp::McpServerConfig) {
        let runtime = self.mcp_runtime.clone();
        tokio::spawn(async move {
            if let Err(e) = runtime.connect(&config).await {
                tracing::warn!(server_id = %config.id, error = %e, "MCP 服务器自动连接失败");
            }
        });
    }
}

impl McpServerConfigHandler for TauriMcpServerConfigHandler {
    fn list(&self) -> Vec<McpServerConfigVo> {
        block_on_async(self.mcp_server_mapper.list())
            .map(|pos| pos.iter().map(|po| self.po_to_vo(po)).collect())
            .unwrap_or_default()
    }

    fn get_by_id(&self, id: &str) -> Option<McpServerConfigVo> {
        block_on_async(self.mcp_server_mapper.get_by_id(id))
            .ok()
            .flatten()
            .map(|po| self.po_to_vo(&po))
    }

    fn save(&self, dto: McpServerConfigSaveDto) -> Result<McpServerConfigVo, String> {
        if dto.name.trim().is_empty() {
            return Err("服务器名称不能为空".to_string());
        }
        let id = dto
            .id
            .as_deref()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        match id {
            None => self.create(dto.name.clone(), dto_to_raw_config(&dto), dto.enabled),
            Some(id) => self.update(id, dto),
        }
    }

    fn delete(&self, id: &str) -> Result<(), String> {
        block_on_async(self.mcp_runtime.disconnect(id));
        block_on_async(self.mcp_server_mapper.delete(id)).map_err(|e| e.to_string())
    }
}

impl TauriMcpServerConfigHandler {
    fn create(&self, name: String, raw_config: String, enabled: Option<bool>) -> Result<McpServerConfigVo, String> {
        let id = uuid::Uuid::new_v4().to_string().replace('-', "");
        let config = parse_raw_config(&id, &raw_config).map_err(|e| e.to_string())?;
        let po = McpServerPo {
            id: id.clone(),
            name,
            raw_config,
            enabled: if enabled.unwrap_or(true) { 1 } else { 0 },
            create_time: None,
            update_time: None,
        };
        block_on_async(self.mcp_server_mapper.insert(&po)).map_err(|e| e.to_string())?;

        if po.enabled == 1 {
            self.spawn_connect(config);
        }

        let saved = block_on_async(self.mcp_server_mapper.get_by_id(&id))
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "MCP 服务器保存失败".to_string())?;
        Ok(self.po_to_vo(&saved))
    }

    fn update(&self, id: String, dto: McpServerConfigSaveDto) -> Result<McpServerConfigVo, String> {
        let old = block_on_async(self.mcp_server_mapper.get_by_id(&id))
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "MCP 服务器不存在".to_string())?;

        let raw_config = merge_raw_config(&dto, &old.raw_config);
        let config = parse_raw_config(&id, &raw_config).map_err(|e| e.to_string())?;
        let name = config.name.clone();
        let po = McpServerPo {
            id: id.clone(),
            name,
            raw_config,
            enabled: if dto.enabled.unwrap_or(old.enabled == 1) {
                1
            } else {
                0
            },
            create_time: old.create_time.clone(),
            update_time: None,
        };
        block_on_async(self.mcp_server_mapper.update(&po)).map_err(|e| e.to_string())?;

        if po.enabled == 1 {
            self.spawn_connect(config);
        } else {
            block_on_async(self.mcp_runtime.disconnect(&id));
        }

        let saved = block_on_async(self.mcp_server_mapper.get_by_id(&id))
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "MCP 服务器不存在".to_string())?;
        Ok(self.po_to_vo(&saved))
    }
}