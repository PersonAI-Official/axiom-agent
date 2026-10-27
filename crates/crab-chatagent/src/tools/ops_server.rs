//! 服务器资产工具模块（运维模式）
//!
//! 对应设计文档 §5.2.1，提供服务器资产的查询、增删改与 SSH 批量连接测试。
//! 增删改的风险审查、人工确认与审计在 src-tauri 侧 handler 实现内部完成。

use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde::Serialize;
use serde_json::Value;

use crate::handler::{
    OpsServerAddDto, OpsServerHandler, OpsServerPageVo, MAX_BATCH_TEST_SERVERS,
};
use crate::tools::{require_str, ToolBuildContext};

/// 执行器标识
const EXECUTOR_ID: &str = "opsServer";

fn to_json_text<T: Serialize>(v: &T) -> String {
    serde_json::to_string_pretty(v).unwrap_or_else(|e| format!("序列化失败: {}", e))
}

// ─── pageServer / searchServer ────────────────────────────────

fn page_arg(arguments: &Value, name: &str, default: u32) -> Result<u32, String> {
    match arguments.get(name) {
        None | Some(Value::Null) => Ok(default),
        Some(value) => value
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| format!("{name} 必须是正整数")),
    }
}

fn build_page_result(result: Result<OpsServerPageVo, String>) -> FunctionToolResult {
    match result {
        Ok(page) => FunctionToolResult::success(to_json_text(&page), EXECUTOR_ID),
        Err(error) => FunctionToolResult::failure(error, EXECUTOR_ID),
    }
}

/// 分页列出服务器资产；仅在用户需要浏览服务器清单时调用。
pub struct PageServersTool {
    handler: Arc<dyn OpsServerHandler>,
}

impl PageServersTool {
    pub fn new(handler: Arc<dyn OpsServerHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for PageServersTool {
    fn name(&self) -> &str {
        "pageServer"
    }
    fn description(&self) -> &str {
        "分页浏览全部服务器资产摘要（名称/IP/系统/标签/状态/资源水位）。仅在用户明确要求浏览服务器清单时调用；会话已绑定服务器信息已在系统上下文中提供。每页最多 100 条。"
    }
    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("page", "integer", Some(false), "页码，从 1 开始，默认 1"),
            FunctionToolParam::new(
                "pageSize",
                "integer",
                Some(false),
                "每页数量，默认 50，最大 100",
            ),
        ]
    }
    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let (page, page_size) = match (
            page_arg(&arguments, "page", 1),
            page_arg(&arguments, "pageSize", 50),
        ) {
            (Ok(page), Ok(size)) => (page, size),
            (Err(error), _) | (_, Err(error)) => {
                return FunctionToolResult::failure(error, EXECUTOR_ID)
            }
        };
        build_page_result(self.handler.page_servers(page, page_size))
    }
}

/// 按名称/IP、标签或 IP 网段检索服务器，并分页返回摘要。
pub struct SearchServersTool {
    handler: Arc<dyn OpsServerHandler>,
}

impl SearchServersTool {
    pub fn new(handler: Arc<dyn OpsServerHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for SearchServersTool {
    fn name(&self) -> &str {
        "searchServer"
    }
    fn description(&self) -> &str {
        "按服务器名称/IP 关键词、标签或 CIDR 网段检索资产；支持组合条件和分页。CIDR 例如 10.20.0.0/16。仅在需要查询当前会话绑定目标之外的服务器资产信息时调用；检索结果不代表可操作授权。每页最多 100 条。"
    }
    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("keyword", "string", Some(false), "名称或 IP 地址关键词"),
            FunctionToolParam::new("tag", "string", Some(false), "服务器标签精确匹配"),
            FunctionToolParam::new(
                "cidr",
                "string",
                Some(false),
                "IP 网段，如 10.20.0.0/16 或 2001:db8::/32",
            ),
            FunctionToolParam::new("page", "integer", Some(false), "页码，从 1 开始，默认 1"),
            FunctionToolParam::new(
                "pageSize",
                "integer",
                Some(false),
                "每页数量，默认 50，最大 100",
            ),
        ]
    }
    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let keyword = arguments["keyword"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let tag = arguments["tag"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let cidr = arguments["cidr"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if keyword.is_none() && tag.is_none() && cidr.is_none() {
            return FunctionToolResult::failure(
                "至少提供 keyword、tag、cidr 中的一个检索条件",
                EXECUTOR_ID,
            );
        }
        let (page, page_size) = match (
            page_arg(&arguments, "page", 1),
            page_arg(&arguments, "pageSize", 50),
        ) {
            (Ok(page), Ok(size)) => (page, size),
            (Err(error), _) | (_, Err(error)) => {
                return FunctionToolResult::failure(error, EXECUTOR_ID)
            }
        };
        build_page_result(
            self.handler
                .search_servers(keyword, tag, cidr, page, page_size),
        )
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
        "查询单台服务器详情（连接信息、最新指标、最近操作）。分析服务器状况时先调用本工具建立基线，再结合 queryMetrics、searchResources、queryTopology、listAlerts 及可观测工具交叉取证，不要只看 CPU/内存"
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

// ─── testServersConnection ───────────────────────────────────

/// 批量 SSH 连接测试工具（单台测试同样使用本工具）
pub struct TestServersConnectionTool {
    handler: Arc<dyn OpsServerHandler>,
}

impl TestServersConnectionTool {
    pub fn new(handler: Arc<dyn OpsServerHandler>) -> Self {
        Self { handler }
    }
}

/// 解析 serverIds 入参：缺省/空数组返回空列表（由调用方展开为全量资产），
/// 非法元素直接报错；重复 ID 去重并保留首次出现顺序。
fn parse_server_ids(arguments: &Value) -> Result<Vec<String>, String> {
    let items = match arguments.get("serverIds") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(items)) => items,
        Some(_) => return Err("serverIds 必须是服务器 ID 字符串数组".to_string()),
    };
    let mut ids: Vec<String> = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let Some(raw) = item.as_str() else {
            return Err(format!("serverIds[{index}] 必须是服务器 ID 字符串"));
        };
        let id = raw.trim();
        if id.is_empty() {
            return Err(format!("serverIds[{index}] 不能为空"));
        }
        if !ids.iter().any(|existing| existing == id) {
            ids.push(id.to_string());
        }
    }
    Ok(ids)
}

#[async_trait::async_trait]
impl FunctionTool for TestServersConnectionTool {
    fn name(&self) -> &str {
        "testServersConnection"
    }

    fn description(&self) -> &str {
        "批量测试服务器 SSH 连接（单台测试也用它）：逐台独立测试并返回每台的连通性、延迟与系统发行版，单台失败不影响其余台；测试结果会刷新相应服务器的在线状态（失败置离线）。不传 serverIds 时测试服务器资产中的全部服务器，单次最多 50 台，资产超过 50 台时必须用 serverIds 分批。"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "serverIds",
            "array",
            Some(false),
            "待测试的服务器 ID 字符串数组；省略或传空数组表示测试服务器资产中的全部服务器（资产超过 50 台时会报错，需改用 serverIds 分批），单次最多 50 台",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let requested = match parse_server_ids(&arguments) {
            Ok(ids) => ids,
            Err(error) => return FunctionToolResult::failure(error, EXECUTOR_ID),
        };
        // 未指定目标：展开为全量资产（数量上限统一在下方拦截）
        let server_ids = if requested.is_empty() {
            match self.handler.list_servers(None, None) {
                Ok(servers) => servers.into_iter().map(|server| server.id).collect(),
                Err(error) => return FunctionToolResult::failure(error, EXECUTOR_ID),
            }
        } else {
            requested
        };
        if server_ids.is_empty() {
            return FunctionToolResult::failure("服务器资产为空，没有可测试的服务器", EXECUTOR_ID);
        }
        if server_ids.len() > MAX_BATCH_TEST_SERVERS {
            return FunctionToolResult::failure(
                format!(
                    "本次需测试 {} 台服务器，超过单次上限 {} 台，请用 serverIds 分批测试",
                    server_ids.len(),
                    MAX_BATCH_TEST_SERVERS
                ),
                EXECUTOR_ID,
            );
        }

        match self.handler.test_connections(&server_ids) {
            Ok(vo) => FunctionToolResult::success(to_json_text(&vo), EXECUTOR_ID),
            Err(error) => FunctionToolResult::failure(error, EXECUTOR_ID),
        }
    }
}

// ─── 工具构建 ────────────────────────────────────────────────

/// 构建服务器资产分类的全部工具；handler 缺失时返回空（分类由外层隐藏）
pub fn build_ops_server_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    match &ctx.ops_server_handler {
        Some(handler) => vec![
            Arc::new(PageServersTool::new(handler.clone())),
            Arc::new(SearchServersTool::new(handler.clone())),
            Arc::new(GetServerTool::new(handler.clone())),
            Arc::new(AddServerTool::new(handler.clone())),
            Arc::new(UpdateServerTool::new(handler.clone())),
            Arc::new(RemoveServerTool::new(handler.clone())),
            Arc::new(TestServersConnectionTool::new(handler.clone())),
        ],
        None => vec![],
    }
}
