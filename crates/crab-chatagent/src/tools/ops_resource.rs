//! 中间件 / 应用资产与依赖拓扑工具模块（运维模式）
//!
//! 让智能体用自然语言查询、新增、修改、删除中间件与应用，并读取依赖拓扑。
//! 查询只读；新增/修改/删除在 src-tauri 侧完成校验、凭证加密、图库同步与审计。

use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde::Serialize;
use serde_json::Value;

use crate::handler::{OpsResourceAddDto, OpsResourceHandler};
use crate::tools::{require_str, ToolBuildContext};

const EXECUTOR_RESOURCE: &str = "opsResource";
const EXECUTOR_TOPOLOGY: &str = "opsTopology";

fn to_json_text<T: Serialize>(v: &T) -> String {
    serde_json::to_string_pretty(v).unwrap_or_else(|e| format!("序列化失败: {}", e))
}

fn page_arg(arguments: &Value, name: &str, default: u32) -> Result<u32, String> {
    match arguments.get(name) {
        None | Some(Value::Null) => Ok(default),
        Some(value) => value
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| format!("{name} 必须是正整数")),
    }
}

fn opt_str(arguments: &Value, name: &str) -> Option<String> {
    arguments
        .get(name)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
}

// ─── listResourceTypes ───────────────────────────────────────

pub struct ListResourceTypesTool {
    handler: Arc<dyn OpsResourceHandler>,
}

impl ListResourceTypesTool {
    pub fn new(handler: Arc<dyn OpsResourceHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ListResourceTypesTool {
    fn name(&self) -> &str {
        "listResourceTypes"
    }

    fn description(&self) -> &str {
        "列出内置的中间件 / 应用类型（typeCode、中文名、归属 kind、默认端口、地址填写示例、参数提示、核心指标）。新增资源前先用它确认 typeCode 与地址格式；不要凭经验猜 typeCode。"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![]
    }

    async fn execute(&self, _arguments: Value) -> FunctionToolResult {
        match self.handler.list_resource_types() {
            Ok(types) => FunctionToolResult::success(to_json_text(&types), EXECUTOR_RESOURCE),
            Err(error) => FunctionToolResult::failure(error, EXECUTOR_RESOURCE),
        }
    }
}

// ─── searchResources ────────────────────────────────────────

/// 分页 / 检索中间件与应用
pub struct SearchResourcesTool {
    handler: Arc<dyn OpsResourceHandler>,
}

impl SearchResourcesTool {
    pub fn new(handler: Arc<dyn OpsResourceHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for SearchResourcesTool {
    fn name(&self) -> &str {
        "searchResources"
    }

    fn description(&self) -> &str {
        "检索中间件与应用资产（名称/地址/标签关键词，可按 kind、typeCode、状态、承载服务器过滤）并分页返回摘要与最新指标。回答「有哪些 Redis」「哪些资源告警」「10.x 上跑了什么」或分析某台服务器状况（传 serverId）先调用它；结果里含 id，后续修改/删除用该 id。每页最多 100 条。"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("keyword", "string", Some(false), "名称 / 地址 / 标签关键词"),
            FunctionToolParam::new(
                "kind",
                "string",
                Some(false),
                "middleware（中间件）或 app（业务应用）",
            ),
            FunctionToolParam::new(
                "typeCode",
                "string",
                Some(false),
                "类型编码，如 redis、kafka；先用 listResourceTypes 查",
            ),
            FunctionToolParam::new(
                "status",
                "string",
                Some(false),
                "online / warning / offline / unknown",
            ),
            FunctionToolParam::new("serverId", "string", Some(false), "承载服务器 ID"),
            FunctionToolParam::new("page", "integer", Some(false), "页码，从 1 开始，默认 1"),
            FunctionToolParam::new(
                "pageSize",
                "integer",
                Some(false),
                "每页数量，默认 30，最大 100",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let (page, page_size) = match (
            page_arg(&arguments, "page", 1),
            page_arg(&arguments, "pageSize", 30),
        ) {
            (Ok(page), Ok(size)) => (page, size),
            (Err(error), _) | (_, Err(error)) => {
                return FunctionToolResult::failure(error, EXECUTOR_RESOURCE)
            }
        };
        match self.handler.search_resources(
            opt_str(&arguments, "keyword").as_deref(),
            opt_str(&arguments, "kind").as_deref(),
            opt_str(&arguments, "typeCode").as_deref(),
            opt_str(&arguments, "status").as_deref(),
            opt_str(&arguments, "serverId").as_deref(),
            page,
            page_size,
        ) {
            Ok(page) => FunctionToolResult::success(to_json_text(&page), EXECUTOR_RESOURCE),
            Err(error) => FunctionToolResult::failure(error, EXECUTOR_RESOURCE),
        }
    }
}

// ─── getResource ────────────────────────────────────────────

pub struct GetResourceTool {
    handler: Arc<dyn OpsResourceHandler>,
}

impl GetResourceTool {
    pub fn new(handler: Arc<dyn OpsResourceHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for GetResourceTool {
    fn name(&self) -> &str {
        "getResource"
    }

    fn description(&self) -> &str {
        "查询单个中间件 / 应用详情：基础信息、最新指标、告警规则、上下游依赖、同机资源、最近采集错误。可用资源 id 或名称；名称重复时会提示改用 id。"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "resourceIdOrName",
            "string",
            Some(true),
            "资源 ID 或资源名称",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let key = match require_str(&arguments, "resourceIdOrName", EXECUTOR_RESOURCE) {
            Ok(s) => s,
            Err(e) => return e,
        };
        match self.handler.get_resource(key) {
            Ok(Some(detail)) => {
                FunctionToolResult::success(to_json_text(&detail), EXECUTOR_RESOURCE)
            }
            Ok(None) => FunctionToolResult::failure(
                format!("资源不存在：{key}；可先用 searchResources 查 id"),
                EXECUTOR_RESOURCE,
            ),
            Err(error) => FunctionToolResult::failure(error, EXECUTOR_RESOURCE),
        }
    }
}

// ─── addResource ────────────────────────────────────────────

pub struct AddResourceTool {
    handler: Arc<dyn OpsResourceHandler>,
}

impl AddResourceTool {
    pub fn new(handler: Arc<dyn OpsResourceHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for AddResourceTool {
    fn name(&self) -> &str {
        "addResource"
    }

    fn description(&self) -> &str {
        "新增中间件 / 应用资源：按 typeCode 落库并种默认告警规则，写入依赖图。凭证加密入库、不回显。地址格式先用 listResourceTypes 确认；serverId 来自 searchServer。"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "typeCode",
                "string",
                Some(true),
                "类型编码，如 redis、kafka、java-app",
            ),
            FunctionToolParam::new(
                "name",
                "string",
                Some(true),
                "资源名称（同一主机下不可重名）",
            ),
            FunctionToolParam::new(
                "serverId",
                "string",
                Some(false),
                "承载服务器 ID；业务应用可留空",
            ),
            FunctionToolParam::new(
                "address",
                "string",
                Some(true),
                "连接地址 host:port；应用类型可留空",
            ),
            FunctionToolParam::new(
                "credential",
                "string",
                Some(false),
                "连接凭证（密码 / Token），加密存储且不回显",
            ),
            FunctionToolParam::new(
                "paramsJson",
                "string",
                Some(false),
                "连接参数 JSON，如 {\"database\":\"0\",\"tls\":\"false\"}",
            ),
            FunctionToolParam::new("probeUrl", "string", Some(false), "自定义探活 URL"),
            FunctionToolParam::new(
                "installType",
                "string",
                Some(false),
                "direct / docker / podman / k8s",
            ),
            FunctionToolParam::new(
                "dataPlane",
                "string",
                Some(false),
                "采集口径：collect / probe",
            ),
            FunctionToolParam::new(
                "appId",
                "string",
                Some(false),
                "归属应用 ID（业务应用实例可选）",
            ),
            FunctionToolParam::new("tags", "string", Some(false), "标签，逗号分隔"),
            FunctionToolParam::new("groupName", "string", Some(false), "资源分组"),
            FunctionToolParam::new("enabled", "boolean", Some(false), "是否启用，默认 true"),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let type_code = match require_str(&arguments, "typeCode", EXECUTOR_RESOURCE) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let name = match require_str(&arguments, "name", EXECUTOR_RESOURCE) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let address = arguments
            .get("address")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        let dto = OpsResourceAddDto {
            type_code: type_code.to_string(),
            name: name.to_string(),
            server_id: opt_str(&arguments, "serverId").unwrap_or_default(),
            address,
            credential: opt_str(&arguments, "credential"),
            params_json: opt_str(&arguments, "paramsJson"),
            probe_url: opt_str(&arguments, "probeUrl"),
            install_type: opt_str(&arguments, "installType"),
            data_plane: opt_str(&arguments, "dataPlane"),
            app_id: opt_str(&arguments, "appId"),
            tags: opt_str(&arguments, "tags"),
            group_name: opt_str(&arguments, "groupName"),
            enabled: arguments.get("enabled").and_then(Value::as_bool),
        };
        match self.handler.add_resource(dto) {
            Ok(id) => {
                FunctionToolResult::success(format!("资源新增成功，ID: {}", id), EXECUTOR_RESOURCE)
            }
            Err(error) => FunctionToolResult::failure(error, EXECUTOR_RESOURCE),
        }
    }
}

// ─── updateResource ─────────────────────────────────────────

pub struct UpdateResourceTool {
    handler: Arc<dyn OpsResourceHandler>,
}

impl UpdateResourceTool {
    pub fn new(handler: Arc<dyn OpsResourceHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for UpdateResourceTool {
    fn name(&self) -> &str {
        "updateResource"
    }

    fn description(&self) -> &str {
        "修改中间件 / 应用资源。fields 只需传要改的字段：name/address/serverId/appId/typeCode/credential/clearCredential/paramsJson/probeUrl/installType/dataPlane/tags/groupName/enabled。credential 传新值会覆盖并加密；clearCredential=true 清空凭证。"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "resourceId",
                "string",
                Some(true),
                "资源 ID（先用 searchResources 查）",
            ),
            FunctionToolParam::new(
                "fields",
                "object",
                Some(true),
                "待更新字段对象，仅传需要修改的键",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let resource_id = match require_str(&arguments, "resourceId", EXECUTOR_RESOURCE) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let fields = match arguments.get("fields").filter(|v| v.is_object()) {
            Some(v) => v.clone(),
            None => {
                return FunctionToolResult::failure(
                    "Missing required parameter: fields（object）",
                    EXECUTOR_RESOURCE,
                )
            }
        };
        match self.handler.update_resource(resource_id, fields) {
            Ok(()) => FunctionToolResult::success(
                format!("资源 {} 更新成功", resource_id),
                EXECUTOR_RESOURCE,
            ),
            Err(error) => FunctionToolResult::failure(error, EXECUTOR_RESOURCE),
        }
    }
}

// ─── removeResource ─────────────────────────────────────────

pub struct RemoveResourceTool {
    handler: Arc<dyn OpsResourceHandler>,
}

impl RemoveResourceTool {
    pub fn new(handler: Arc<dyn OpsResourceHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for RemoveResourceTool {
    fn name(&self) -> &str {
        "removeResource"
    }

    fn description(&self) -> &str {
        "删除中间件 / 应用资源（连带规则、指标、采集日志、告警与图节点），不可逆。必须先 searchResources 确认 id，并在对话中向用户复述要删除的名称后再调用。"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "resourceId",
            "string",
            Some(true),
            "资源 ID（必须来自 searchResources 结果）",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let resource_id = match require_str(&arguments, "resourceId", EXECUTOR_RESOURCE) {
            Ok(s) => s,
            Err(e) => return e,
        };
        match self.handler.remove_resource(resource_id) {
            Ok(()) => FunctionToolResult::success(
                format!("资源 {} 已删除", resource_id),
                EXECUTOR_RESOURCE,
            ),
            Err(error) => FunctionToolResult::failure(error, EXECUTOR_RESOURCE),
        }
    }
}

// ─── testResourceConnection ─────────────────────────────────

pub struct TestResourceConnectionTool {
    handler: Arc<dyn OpsResourceHandler>,
}

impl TestResourceConnectionTool {
    pub fn new(handler: Arc<dyn OpsResourceHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for TestResourceConnectionTool {
    fn name(&self) -> &str {
        "testResourceConnection"
    }

    fn description(&self) -> &str {
        "用已保存配置对中间件 / 应用真实采集一次（不落库、不改状态），验证地址与凭证是否可用；返回成功/失败原因和采到的指标采样。新增或修改凭证后建议先测试。"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "resourceId",
            "string",
            Some(true),
            "资源 ID",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let resource_id = match require_str(&arguments, "resourceId", EXECUTOR_RESOURCE) {
            Ok(s) => s,
            Err(e) => return e,
        };
        match self.handler.test_resource(resource_id) {
            Ok(result) => FunctionToolResult::success(to_json_text(&result), EXECUTOR_RESOURCE),
            Err(error) => FunctionToolResult::failure(error, EXECUTOR_RESOURCE),
        }
    }
}

// ─── queryTopology ──────────────────────────────────────────

pub struct QueryTopologyTool {
    handler: Arc<dyn OpsResourceHandler>,
}

impl QueryTopologyTool {
    pub fn new(handler: Arc<dyn OpsResourceHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for QueryTopologyTool {
    fn name(&self) -> &str {
        "queryTopology"
    }

    fn description(&self) -> &str {
        "查询依赖拓扑节点与边（业务依赖 depends / 部署 runs_on）。可按承载服务器（ID/名称/IP）、节点类型、名称关键词过滤；默认包含 K8s 负载。回答「A 依赖谁 / 谁依赖 A / 这台机器上部署了什么 / 拓扑里有哪些中间件」或分析服务器状况（server 传该机 ID/IP/名称）优先用它；单节点上下游用 getResourceRelations。"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("server", "string", Some(false), "服务器 ID、名称或 IP"),
            FunctionToolParam::new(
                "kind",
                "string",
                Some(false),
                "server / resource / workload / app",
            ),
            FunctionToolParam::new("keyword", "string", Some(false), "节点名称关键词"),
            FunctionToolParam::new(
                "includeWorkloads",
                "boolean",
                Some(false),
                "是否包含 K8s 负载，默认 true",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let include_workloads = arguments
            .get("includeWorkloads")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        match self.handler.query_topology(
            opt_str(&arguments, "server").as_deref(),
            opt_str(&arguments, "kind").as_deref(),
            opt_str(&arguments, "keyword").as_deref(),
            include_workloads,
        ) {
            Ok(graph) => FunctionToolResult::success(to_json_text(&graph), EXECUTOR_TOPOLOGY),
            Err(error) => FunctionToolResult::failure(error, EXECUTOR_TOPOLOGY),
        }
    }
}

// ─── getResourceRelations ───────────────────────────────────

pub struct GetResourceRelationsTool {
    handler: Arc<dyn OpsResourceHandler>,
}

impl GetResourceRelationsTool {
    pub fn new(handler: Arc<dyn OpsResourceHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for GetResourceRelationsTool {
    fn name(&self) -> &str {
        "getResourceRelations"
    }

    fn description(&self) -> &str {
        "查询单个中间件 / 应用的上下游依赖与同机资源（含同机部署的其它中间件/应用），用于影响面分析。参数为资源 ID 或名称。"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "resourceIdOrName",
            "string",
            Some(true),
            "资源 ID 或名称",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let key = match require_str(&arguments, "resourceIdOrName", EXECUTOR_TOPOLOGY) {
            Ok(s) => s,
            Err(e) => return e,
        };
        match self.handler.resource_relations(key) {
            Ok(detail) => FunctionToolResult::success(to_json_text(&detail), EXECUTOR_TOPOLOGY),
            Err(error) => FunctionToolResult::failure(error, EXECUTOR_TOPOLOGY),
        }
    }
}

// ─── addDependency ──────────────────────────────────────────

pub struct AddDependencyTool {
    handler: Arc<dyn OpsResourceHandler>,
}

impl AddDependencyTool {
    pub fn new(handler: Arc<dyn OpsResourceHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for AddDependencyTool {
    fn name(&self) -> &str {
        "addDependency"
    }

    fn description(&self) -> &str {
        "新增资源依赖边：from 依赖 to（如业务应用依赖 Redis/Kafka）。两端口径须为已纳管资源 ID 或名称，自动补建图节点；只改依赖关系，不修改资源本身。"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("from", "string", Some(true), "上游资源 ID 或名称（依赖方）"),
            FunctionToolParam::new("to", "string", Some(true), "下游资源 ID 或名称（被依赖方）"),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let from = match require_str(&arguments, "from", EXECUTOR_TOPOLOGY) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let to = match require_str(&arguments, "to", EXECUTOR_TOPOLOGY) {
            Ok(s) => s,
            Err(e) => return e,
        };
        match self.handler.add_dependency(from, to) {
            Ok(()) => FunctionToolResult::success(
                format!("已新增依赖：{} -> {}", from, to),
                EXECUTOR_TOPOLOGY,
            ),
            Err(error) => FunctionToolResult::failure(error, EXECUTOR_TOPOLOGY),
        }
    }
}

// ─── removeDependency ───────────────────────────────────────

pub struct RemoveDependencyTool {
    handler: Arc<dyn OpsResourceHandler>,
}

impl RemoveDependencyTool {
    pub fn new(handler: Arc<dyn OpsResourceHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for RemoveDependencyTool {
    fn name(&self) -> &str {
        "removeDependency"
    }

    fn description(&self) -> &str {
        "删除资源依赖边（from 依赖 to），人工登记与自动推断的边都可删；只改依赖关系，不删除资源。先用 queryTopology 或 getResourceRelations 确认方向。"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("from", "string", Some(true), "上游资源 ID 或名称（依赖方）"),
            FunctionToolParam::new("to", "string", Some(true), "下游资源 ID 或名称（被依赖方）"),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let from = match require_str(&arguments, "from", EXECUTOR_TOPOLOGY) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let to = match require_str(&arguments, "to", EXECUTOR_TOPOLOGY) {
            Ok(s) => s,
            Err(e) => return e,
        };
        match self.handler.remove_dependency(from, to) {
            Ok(()) => FunctionToolResult::success(
                format!("已删除依赖：{} -> {}", from, to),
                EXECUTOR_TOPOLOGY,
            ),
            Err(error) => FunctionToolResult::failure(error, EXECUTOR_TOPOLOGY),
        }
    }
}

// ─── 工具构建 ────────────────────────────────────────────────

/// 中间件 / 应用资产分类工具；handler 缺失时返回空（分类由外层隐藏）
pub fn build_ops_resource_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    match &ctx.ops_resource_handler {
        Some(handler) => vec![
            Arc::new(ListResourceTypesTool::new(handler.clone())),
            Arc::new(SearchResourcesTool::new(handler.clone())),
            Arc::new(GetResourceTool::new(handler.clone())),
            Arc::new(AddResourceTool::new(handler.clone())),
            Arc::new(UpdateResourceTool::new(handler.clone())),
            Arc::new(RemoveResourceTool::new(handler.clone())),
            Arc::new(TestResourceConnectionTool::new(handler.clone())),
        ],
        None => vec![],
    }
}

/// 依赖拓扑分类工具；handler 缺失时返回空
pub fn build_ops_topology_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    match &ctx.ops_resource_handler {
        Some(handler) => vec![
            Arc::new(QueryTopologyTool::new(handler.clone())),
            Arc::new(GetResourceRelationsTool::new(handler.clone())),
            Arc::new(AddDependencyTool::new(handler.clone())),
            Arc::new(RemoveDependencyTool::new(handler.clone())),
        ],
        None => vec![],
    }
}
