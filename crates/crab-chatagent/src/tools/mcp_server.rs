//! MCP 服务器配置工具模块
//!
//! 提供 MCP 服务器配置的增删改查工具实现。

use std::collections::HashMap;
use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde_json::Value;

use crate::handler::{McpServerConfigHandler, McpServerConfigSaveDto};
use crate::tools::ToolBuildContext;

/// 执行器标识
const EXECUTOR_ID: &str = "mcp_server";

const ENABLED_CONNECT_HINT: &str = "。新配置的服务器已触发连接，其远程工具将在下一次会话中可用";

pub const DEFAULT_ASK_TOOLS: &[&str] = &["addMcpServer", "updateMcpServer", "deleteMcpServer"];

fn extract_save_dto(arguments: &Value, id: Option<String>) -> Result<McpServerConfigSaveDto, String> {
    let name = arguments
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if name.is_empty() {
        return Err("name is required".to_string());
    }
    let transport_type = arguments
        .get("transportType")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let command = arguments
        .get("command")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let url = arguments
        .get("url")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    match transport_type.as_str() {
        "stdio" => {
            if command.as_deref().map(|c| c.trim().is_empty()).unwrap_or(true) {
                return Err("command is required when transportType is stdio".to_string());
            }
        }
        "http" => {
            if url.as_deref().map(|u| u.trim().is_empty()).unwrap_or(true) {
                return Err("url is required when transportType is http".to_string());
            }
        }
        _ => return Err("transportType must be stdio or http".to_string()),
    }
    Ok(McpServerConfigSaveDto {
        id,
        agent_id: None,
        name,
        description: arguments
            .get("description")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        transport_type,
        command,
        args: arguments
            .get("args")
            .and_then(|v| serde_json::from_value::<Vec<String>>(v.clone()).ok()),
        env: arguments
            .get("env")
            .and_then(|v| serde_json::from_value::<HashMap<String, String>>(v.clone()).ok()),
        url,
        headers: arguments
            .get("headers")
            .and_then(|v| serde_json::from_value::<HashMap<String, String>>(v.clone()).ok()),
        enabled: arguments.get("enabled").and_then(|v| v.as_bool()),
        oauth_enabled: arguments.get("oauthEnabled").and_then(|v| v.as_bool()),
        timeout_secs: arguments
            .get("timeoutSecs")
            .and_then(|v| v.as_i64())
            .map(|n| n as i32),
    })
}

fn config_params(name_required: bool) -> Vec<FunctionToolParam> {
    vec![
        FunctionToolParam::new("name", "string", Some(name_required), "MCP 服务器的显示名称"),
        FunctionToolParam::new("description", "string", Some(false), "MCP 服务器的描述"),
        FunctionToolParam::new("transportType", "string", Some(name_required), "传输类型：stdio（本地命令）或 http（远程服务）"),
        FunctionToolParam::new("command", "string", Some(false), "启动命令，transportType 为 stdio 时必填，如 npx"),
        FunctionToolParam::new("args", "array", Some(false), "stdio 传输的命令参数，如 [\"-y\", \"@modelcontextprotocol/server-filesystem\"]"),
        FunctionToolParam::new("env", "object", Some(false), "stdio 传输的环境变量，键值对对象"),
        FunctionToolParam::new("url", "string", Some(false), "服务 URL，transportType 为 http 时必填，如 http://localhost:8000/mcp"),
        FunctionToolParam::new("headers", "object", Some(false), "http 传输的 HTTP 请求头，键值对对象"),
        FunctionToolParam::new("enabled", "boolean", Some(false), "是否启用该服务器；新增时默认 true，更新时省略则保持当前状态"),
        FunctionToolParam::new("oauthEnabled", "boolean", Some(false), "是否启用 OAuth 授权，仅 transportType 为 http 时有效；更新时省略则保持当前配置"),
        FunctionToolParam::new("timeoutSecs", "number", Some(false), "连接/调用超时时间（秒），默认 60"),
    ]
}

// ─── 查询 MCP 服务器列表 ──────────────────────────────────────

/// 查询 MCP 服务器列表工具
pub struct ListMcpServersTool {
    handler: Arc<dyn McpServerConfigHandler>,
}

impl ListMcpServersTool {
    pub fn new(handler: Arc<dyn McpServerConfigHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ListMcpServersTool {
    fn name(&self) -> &str {
        "listMcpServers"
    }

    fn description(&self) -> &str {
        "列出全部 MCP 服务器配置（含启用状态、连接状态、工具数量）；新增或修改前先调用它核对已有服务器"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![]
    }

    async fn execute(&self, _arguments: Value) -> FunctionToolResult {
        let servers = self.handler.list();
        if servers.is_empty() {
            return FunctionToolResult::success("No MCP servers configured", EXECUTOR_ID);
        }
        let json = serde_json::to_string_pretty(&servers).unwrap_or_default();
        FunctionToolResult::success(json, EXECUTOR_ID)
    }
}

// ─── 查询 MCP 服务器详情 ──────────────────────────────────────

/// 查询 MCP 服务器详情工具
pub struct GetMcpServerTool {
    handler: Arc<dyn McpServerConfigHandler>,
}

impl GetMcpServerTool {
    pub fn new(handler: Arc<dyn McpServerConfigHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for GetMcpServerTool {
    fn name(&self) -> &str {
        "getMcpServer"
    }

    fn description(&self) -> &str {
        "根据 ID 获取 MCP 服务器配置详情"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "id",
            "string",
            Some(true),
            "要获取的 MCP 服务器 ID",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let id = arguments
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if id.is_empty() {
            return FunctionToolResult::failure("id is required", EXECUTOR_ID);
        }
        match self.handler.get_by_id(&id) {
            Some(vo) => {
                let json = serde_json::to_string_pretty(&vo).unwrap_or_default();
                FunctionToolResult::success(json, EXECUTOR_ID)
            }
            None => FunctionToolResult::success(
                format!("MCP server {} not found", id),
                EXECUTOR_ID,
            ),
        }
    }
}

// ─── 新增 MCP 服务器 ──────────────────────────────────────────

/// 新增 MCP 服务器工具
pub struct AddMcpServerTool {
    handler: Arc<dyn McpServerConfigHandler>,
}

impl AddMcpServerTool {
    pub fn new(handler: Arc<dyn McpServerConfigHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for AddMcpServerTool {
    fn name(&self) -> &str {
        "addMcpServer"
    }

    fn description(&self) -> &str {
        "新增 MCP 服务器配置（stdio 本地命令或 http 远程服务）；enabled 为 true 时会自动触发连接，其远程工具在下一次会话中可用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        config_params(true)
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let dto = match extract_save_dto(&arguments, None) {
            Ok(dto) => dto,
            Err(e) => return FunctionToolResult::failure(e, EXECUTOR_ID),
        };
        match self.handler.save(dto) {
            Ok(vo) => {
                let mut msg = format!("MCP server '{}' created successfully, ID: {}", vo.name, vo.id);
                if vo.enabled {
                    msg.push_str(ENABLED_CONNECT_HINT);
                }
                FunctionToolResult::success(msg, EXECUTOR_ID)
            }
            Err(e) => FunctionToolResult::failure(
                format!("Failed to add MCP server: {}", e),
                EXECUTOR_ID,
            ),
        }
    }
}

// ─── 更新 MCP 服务器 ──────────────────────────────────────────

/// 更新 MCP 服务器工具
pub struct UpdateMcpServerTool {
    handler: Arc<dyn McpServerConfigHandler>,
}

impl UpdateMcpServerTool {
    pub fn new(handler: Arc<dyn McpServerConfigHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for UpdateMcpServerTool {
    fn name(&self) -> &str {
        "updateMcpServer"
    }

    fn description(&self) -> &str {
        "根据 ID 更新 MCP 服务器配置（含启停切换，更新会整体覆盖配置，先调用 getMcpServer 获取当前值）；启用时按新配置重连，禁用时断开连接，远程工具变更在下一次会话中生效"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        let mut params = vec![FunctionToolParam::new(
            "id",
            "string",
            Some(true),
            "要更新的 MCP 服务器 ID",
        )];
        params.extend(config_params(true));
        params
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let id = arguments
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if id.is_empty() {
            return FunctionToolResult::failure("id is required", EXECUTOR_ID);
        }
        let dto = match extract_save_dto(&arguments, Some(id.clone())) {
            Ok(dto) => dto,
            Err(e) => return FunctionToolResult::failure(e, EXECUTOR_ID),
        };
        match self.handler.save(dto) {
            Ok(vo) => {
                let mut msg = format!("MCP server {} updated successfully", id);
                if vo.enabled {
                    msg.push_str(ENABLED_CONNECT_HINT);
                } else {
                    msg.push_str("。服务器已禁用并断开连接");
                }
                FunctionToolResult::success(msg, EXECUTOR_ID)
            }
            Err(e) => FunctionToolResult::failure(
                format!("Failed to update MCP server {}: {}", id, e),
                EXECUTOR_ID,
            ),
        }
    }
}

// ─── 删除 MCP 服务器 ──────────────────────────────────────────

/// 删除 MCP 服务器工具
pub struct DeleteMcpServerTool {
    handler: Arc<dyn McpServerConfigHandler>,
}

impl DeleteMcpServerTool {
    pub fn new(handler: Arc<dyn McpServerConfigHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for DeleteMcpServerTool {
    fn name(&self) -> &str {
        "deleteMcpServer"
    }

    fn description(&self) -> &str {
        "根据 ID 删除 MCP 服务器配置；会先断开连接再删除，属于破坏性操作，执行前请确认"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "id",
            "string",
            Some(true),
            "要删除的 MCP 服务器 ID",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let id = arguments
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if id.is_empty() {
            return FunctionToolResult::failure("id is required", EXECUTOR_ID);
        }
        match self.handler.delete(&id) {
            Ok(()) => FunctionToolResult::success(
                format!("MCP server {} deleted successfully", id),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(
                format!("Failed to delete MCP server {}: {}", id, e),
                EXECUTOR_ID,
            ),
        }
    }
}

// ─── 工具构建入口 ────────────────────────────────────────────

/// 构建 MCP 服务器配置工具集合
///
/// handler 缺失时返回空 vec，分类由上层自动隐藏。
pub fn build_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    let Some(h) = ctx.mcp_server_config_handler.clone() else {
        return vec![];
    };
    vec![
        Arc::new(ListMcpServersTool::new(h.clone())),
        Arc::new(GetMcpServerTool::new(h.clone())),
        Arc::new(AddMcpServerTool::new(h.clone())),
        Arc::new(UpdateMcpServerTool::new(h.clone())),
        Arc::new(DeleteMcpServerTool::new(h)),
    ]
}
