//! MCP 服务器配置处理器实现
//!
//! 桥接 `crab-chatagent` 的 `McpServerConfigHandler` 到 `McpServerMapper` + `McpRuntime`，
//! 写操作复刻 `commands/mcp.rs` 的"落库 + 连接管理"编排：
//! 新增/更新且启用时触发连接（异步重连），禁用时断开连接，删除前先断开连接。

use std::sync::Arc;

use crab_chatagent::handler::{McpServerConfigHandler, McpServerConfigSaveDto, McpServerConfigVo};
use crab_storage::{McpServerMapper, McpServerPo};

use crate::commands::mcp::{
    McpServerSaveParams, params_to_config, parse_json_array, parse_json_object, po_to_config,
};

use super::block_on_async;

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
        McpServerConfigVo {
            id: po.id.clone(),
            name: po.name.clone(),
            description: po.description.clone(),
            transport_type: po.transport_type.clone(),
            command: po.command.clone(),
            args: parse_json_array(&po.args_json),
            env: parse_json_object(&po.env_json),
            url: po.url.clone(),
            headers: parse_json_object(&po.headers_json),
            enabled: po.enabled == 1,
            timeout_secs: po.timeout_secs,
            connected,
            tool_count,
        }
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
            None => self.create(dto),
            Some(id) => self.update(id, dto),
        }
    }

    fn delete(&self, id: &str) -> Result<(), String> {
        block_on_async(self.mcp_runtime.disconnect(id));
        block_on_async(self.mcp_server_mapper.delete(id)).map_err(|e| e.to_string())
    }
}

impl TauriMcpServerConfigHandler {
    fn to_save_params(dto: &McpServerConfigSaveDto, oauth_enabled: Option<bool>) -> McpServerSaveParams {
        McpServerSaveParams {
            id: dto.id.clone(),
            name: dto.name.clone(),
            description: dto.description.clone(),
            transport_type: dto.transport_type.clone(),
            command: dto.command.clone(),
            args: dto.args.clone(),
            env: dto.env.clone(),
            url: dto.url.clone(),
            headers: dto.headers.clone(),
            enabled: dto.enabled,
            oauth_enabled,
            timeout_secs: dto.timeout_secs,
        }
    }

    fn create(&self, dto: McpServerConfigSaveDto) -> Result<McpServerConfigVo, String> {
        let id = uuid::Uuid::new_v4().to_string().replace('-', "");
        let params = Self::to_save_params(&dto, Some(false));
        params_to_config(&id, &params).map_err(|e| e.to_string())?;
        let po = McpServerPo {
            id: id.clone(),
            name: dto.name.clone(),
            description: dto.description.clone(),
            transport_type: dto.transport_type.clone(),
            command: dto.command.clone(),
            args_json: Some(
                serde_json::to_string(&dto.args.clone().unwrap_or_default())
                    .map_err(|e| e.to_string())?,
            ),
            env_json: Some(
                serde_json::to_string(&dto.env.clone().unwrap_or_default())
                    .map_err(|e| e.to_string())?,
            ),
            url: dto.url.clone(),
            headers_json: Some(
                serde_json::to_string(&dto.headers.clone().unwrap_or_default())
                    .map_err(|e| e.to_string())?,
            ),
            enabled: if dto.enabled.unwrap_or(true) { 1 } else { 0 },
            oauth_enabled: 0,
            timeout_secs: dto.timeout_secs.unwrap_or(60),
            create_time: None,
            update_time: None,
        };
        block_on_async(self.mcp_server_mapper.insert(&po)).map_err(|e| e.to_string())?;

        if po.enabled == 1 {
            let config = po_to_config(&po).map_err(|e| e.to_string())?;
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

        let params = Self::to_save_params(&dto, Some(old.oauth_enabled == 1));
        let config = params_to_config(&id, &params).map_err(|e| e.to_string())?;
        let po = McpServerPo {
            id: id.clone(),
            name: dto.name.clone(),
            description: dto.description.clone(),
            transport_type: dto.transport_type.clone(),
            command: dto.command.clone(),
            args_json: Some(
                serde_json::to_string(&dto.args.clone().unwrap_or_default())
                    .map_err(|e| e.to_string())?,
            ),
            env_json: Some(
                serde_json::to_string(&dto.env.clone().unwrap_or_default())
                    .map_err(|e| e.to_string())?,
            ),
            url: dto.url.clone(),
            headers_json: Some(
                serde_json::to_string(&dto.headers.clone().unwrap_or_default())
                    .map_err(|e| e.to_string())?,
            ),
            enabled: if dto.enabled.unwrap_or(old.enabled == 1) {
                1
            } else {
                0
            },
            oauth_enabled: old.oauth_enabled,
            timeout_secs: dto.timeout_secs.unwrap_or(old.timeout_secs),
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
