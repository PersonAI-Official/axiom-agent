//! 服务器资产工具模块（运维模式）
//!
//! 对应设计文档 §5.2.1，提供服务器资产的查询、增删改与 SSH 连接测试。
//! 增删改的风险审查、人工确认与审计在 src-tauri 侧 handler 实现内部完成。

use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde::Serialize;
use serde_json::Value;

use crate::handler::{OpsServerAddDto, OpsServerHandler};
use crate::tools::{require_str, ToolBuildContext};

/// 执行器标识
const EXECUTOR_ID: &str = "opsServer";

fn to_json_text<T: Serialize>(v: &T) -> String {
    serde_json::to_string_pretty(v).unwrap_or_else(|e| format!("序列化失败: {}", e))
}

// ─── listServers ─────────────────────────────────────────────

/// 查询服务器资产列表工具
pub struct ListServersTool {
    handler: Arc<dyn OpsServerHandler>,
}

impl ListServersTool {
    pub fn new(handler: Arc<dyn OpsServerHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ListServersTool {
    fn name(&self) -> &str {
        "listServers"
    }

    fn description(&self) -> &str {
        "查询服务器资产列表与实时状态（名称/地址/系统/标签/资源水位）；了解集群规模或按标签定位目标服务器时使用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("keyword", "string", Some(false), "按名称/IP/系统过滤"),
            FunctionToolParam::new("tag", "string", Some(false), "按标签过滤"),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let keyword = arguments["keyword"].as_str();
        let tag = arguments["tag"].as_str();

        match self.handler.list_servers(keyword, tag) {
            Ok(servers) if servers.is_empty() => {
                FunctionToolResult::success("无服务器资产记录", EXECUTOR_ID)
            }
            Ok(servers) => FunctionToolResult::success(to_json_text(&servers), EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── getServer ───────────────────────────────────────────────

/// 查询单台服务器详情工具
pub struct GetServerTool {
    handler: Arc<dyn OpsServerHandler>,
}

impl GetServerTool {
    pub fn new(handler: Arc<dyn OpsServerHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for GetServerTool {
    fn name(&self) -> &str {
        "getServer"
    }

    fn description(&self) -> &str {
        "查询单台服务器详情（连接信息、最新指标、最近操作）"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "serverId",
            "string",
            Some(true),
            "服务器 ID",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let server_id = match require_str(&arguments, "serverId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };

        match self.handler.get_server(server_id) {
            Ok(Some(detail)) => FunctionToolResult::success(to_json_text(&detail), EXECUTOR_ID),
            Ok(None) => FunctionToolResult::failure(
                format!("服务器不存在: {}", server_id),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── addServer ───────────────────────────────────────────────

/// 新增服务器资产工具
pub struct AddServerTool {
    handler: Arc<dyn OpsServerHandler>,
}

impl AddServerTool {
    pub fn new(handler: Arc<dyn OpsServerHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for AddServerTool {
    fn name(&self) -> &str {
        "addServer"
    }

    fn description(&self) -> &str {
        "新增服务器资产（写入后自动做连接测试与系统识别）"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "name",
                "string",
                Some(false),
                "主机名（选填，为空时自动通过 SSH 命令探测回填）",
            ),
            FunctionToolParam::new("host", "string", Some(true), "IP 或域名"),
            FunctionToolParam::new(
                "port",
                "integer",
                Some(false),
                "连接端口，SSH 默认 22，plugin 默认 50051",
            ),
            FunctionToolParam::new(
                "username",
                "string",
                Some(false),
                "SSH 登录用户（authType 为 plugin 时不使用，可省略）",
            ),
            FunctionToolParam::new(
                "authType",
                "string",
                Some(true),
                "password / private_key / plugin",
            ),
            FunctionToolParam::new(
                "credential",
                "string",
                Some(true),
                "密码、私钥内容或插件授权码（plugin），仅存密钥表，不回显",
            ),
            FunctionToolParam::new("tags", "string", Some(false), "标签，逗号分隔"),
            FunctionToolParam::new("location", "string", Some(false), "机房位置"),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        // 主机名选填：为空时由后端连接测试后命令探测回填
        let name = arguments["name"]
            .as_str()
            .map(|s| s.to_string())
            .unwrap_or_default();
        let host = match require_str(&arguments, "host", EXECUTOR_ID) {
            Ok(s) => s.to_string(),
            Err(e) => return e,
        };
        let username = arguments["username"]
            .as_str()
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let auth_type = match require_str(&arguments, "authType", EXECUTOR_ID) {
            Ok(s) => s.to_string(),
            Err(e) => return e,
        };
        if auth_type != "password" && auth_type != "private_key" && auth_type != "plugin" {
            return FunctionToolResult::failure(
                "error: authType 参数非法，仅支持 password、private_key 或 plugin",
                EXECUTOR_ID,
            );
        }
        // plugin 方式不依赖用户名（gRPC 插件连接以授权码鉴权），缺省提交 '-'（与前端一致）
        let username = if auth_type == "plugin" && username.is_empty() {
            "-".to_string()
        } else {
            username
        };
        if username.is_empty() {
            return FunctionToolResult::failure(
                "Missing required parameter: username",
                EXECUTOR_ID,
            );
        }
        let credential = match require_str(&arguments, "credential", EXECUTOR_ID) {
            Ok(s) => s.to_string(),
            Err(e) => return e,
        };
        let port = arguments["port"].as_u64().map(|p| p as u16);
        let tags = arguments["tags"].as_str().map(|s| s.to_string());
        let location = arguments["location"].as_str().map(|s| s.to_string());

        let dto = OpsServerAddDto {
            name,
            host,
            port,
            username,
            auth_type,
            credential,
            tags,
            location,
        };
        match self.handler.add_server(dto) {
            Ok(id) => FunctionToolResult::success(
                format!("服务器新增成功，ID: {}", id),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── updateServer ────────────────────────────────────────────

/// 修改服务器资产信息工具
pub struct UpdateServerTool {
    handler: Arc<dyn OpsServerHandler>,
}

impl UpdateServerTool {
    pub fn new(handler: Arc<dyn OpsServerHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for UpdateServerTool {
    fn name(&self) -> &str {
        "updateServer"
    }

    fn description(&self) -> &str {
        "修改服务器资产信息（标签、位置、连接参数）；不影响主机本身"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("serverId", "string", Some(true), "服务器 ID"),
            FunctionToolParam::new(
                "fields",
                "object",
                Some(true),
                "待更新字段（name/tags/location/port/username）",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let server_id = match require_str(&arguments, "serverId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let fields = match arguments.get("fields").filter(|v| v.is_object()) {
            Some(v) => v.clone(),
            None => {
                return FunctionToolResult::failure(
                    "Missing required parameter: fields（object）",
                    EXECUTOR_ID,
                )
            }
        };

        match self.handler.update_server(server_id, fields) {
            Ok(()) => FunctionToolResult::success(
                format!("服务器 {} 更新成功", server_id),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── removeServer ────────────────────────────────────────────

/// 删除服务器资产工具
pub struct RemoveServerTool {
    handler: Arc<dyn OpsServerHandler>,
}

impl RemoveServerTool {
    pub fn new(handler: Arc<dyn OpsServerHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for RemoveServerTool {
    fn name(&self) -> &str {
        "removeServer"
    }

    fn description(&self) -> &str {
        "删除服务器资产（同时清理其指标与告警数据，审计保留）；不可逆"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "serverId",
            "string",
            Some(true),
            "服务器 ID",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let server_id = match require_str(&arguments, "serverId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };

        match self.handler.remove_server(server_id) {
            Ok(()) => FunctionToolResult::success(
                format!("服务器 {} 已删除", server_id),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── testConnection ──────────────────────────────────────────

/// SSH 连接测试工具
pub struct TestConnectionTool {
    handler: Arc<dyn OpsServerHandler>,
}

impl TestConnectionTool {
    pub fn new(handler: Arc<dyn OpsServerHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for TestConnectionTool {
    fn name(&self) -> &str {
        "testConnection"
    }

    fn description(&self) -> &str {
        "对指定服务器发起 SSH 连接测试，返回连通性、延迟与系统发行版"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "serverId",
            "string",
            Some(true),
            "服务器 ID",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let server_id = match require_str(&arguments, "serverId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };

        match self.handler.test_connection(server_id) {
            Ok(vo) => FunctionToolResult::success(to_json_text(&vo), EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── 工具构建 ────────────────────────────────────────────────

/// 构建服务器资产分类的全部工具；handler 缺失时返回空（分类由外层隐藏）
pub fn build_ops_server_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    match &ctx.ops_server_handler {
        Some(handler) => vec![
            Arc::new(ListServersTool::new(handler.clone())),
            Arc::new(GetServerTool::new(handler.clone())),
            Arc::new(AddServerTool::new(handler.clone())),
            Arc::new(UpdateServerTool::new(handler.clone())),
            Arc::new(RemoveServerTool::new(handler.clone())),
            Arc::new(TestConnectionTool::new(handler.clone())),
        ],
        None => vec![],
    }
}
