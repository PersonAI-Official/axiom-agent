//! 可观测工具模块（运维模式 · 高级）
//!
//! 提供外部指标源（Prometheus 协议）与链路源（标准 Jaeger HTTP API）的工具集，统一归类为
//! 「可观测」分类（category_id = `observability`），与其它分类一致参与权限配置
//! （`ToolPermissionType`）与使用等级裁剪（仅高级模式注册，见 `build_tool_categories`）。
//!
//! 工具清单：
//! - 清单：`listMetricSources` / `listTraceSources`（**不含 token 等凭据**）
//! - 查询：`queryPromql` / `queryTraceById` / `searchTraces` / `listMetricTags`
//!   —— 四者**必填 `sourceCode`**（先用清单工具拿编码）；编码未指定或不存在即 failure，
//!   且错误串列出当前可用编码，**不回退默认源**。
//!
//! 数据依赖 [`OpsObservabilityHandler`]（由 src-tauri 侧注入「系统配置 → 运维配置」中
//! 保存的可观测源清单）。handler 缺失时 [`build_ops_observability_tools`] 返回空，
//! 分类由 `build_tool_categories` 末尾的空分类兜底隐藏。

use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde::Serialize;
use serde_json::Value;

use crate::handler::{OpsObservabilityHandler, OpsTraceQueryReq};
use crate::tools::{require_str, ToolBuildContext};

/// 执行器标识
const EXECUTOR_ID: &str = "opsObservability";

/// searchTraces 缺省回看时长（分钟）
const DEFAULT_LOOKBACK_MINUTES: u64 = 30;
/// searchTraces 返回条数默认值
const DEFAULT_SEARCH_LIMIT: u64 = 15;
/// searchTraces 返回条数上限
const MAX_SEARCH_LIMIT: u64 = 100;

fn to_json_text<T: Serialize>(v: &T) -> String {
    serde_json::to_string_pretty(v).unwrap_or_else(|e| format!("序列化失败: {}", e))
}

/// 读取可选字符串参数（缺省、空串与纯空白均视为未提供）
fn opt_str<'a>(arguments: &'a Value, key: &str) -> Option<&'a str> {
    arguments[key]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

// ─── 源类型与编码校验 ─────────────────────────────────────────

/// 源类型：指标源 / 链路源
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SourceKind {
    Metric,
    Trace,
}

impl SourceKind {
    /// handler `list_sources(kind)` 入参
    fn key(self) -> &'static str {
        match self {
            Self::Metric => "metric",
            Self::Trace => "trace",
        }
    }

    /// 中文标签（错误信息用）
    fn label(self) -> &'static str {
        match self {
            Self::Metric => "指标源",
            Self::Trace => "链路源",
        }
    }

    /// 对应清单工具名（错误信息引导用）
    fn list_tool(self) -> &'static str {
        match self {
            Self::Metric => "listMetricSources",
            Self::Trace => "listTraceSources",
        }
    }
}

/// 「可用编码：a, b」；当前一个源都没有时给出可操作提示
fn available_hint(codes: &[&str]) -> String {
    if codes.is_empty() {
        "当前没有可用编码（请先在「系统配置 → 运维配置」中新增数据源）".to_string()
    } else {
        format!("可用编码：{}", codes.join(", "))
    }
}

/// 解析并校验必填的 `sourceCode`（大小写不敏感去空格，返回源清单中的规范编码）
///
/// - 未指定 → failure，错误串列出**当前可用编码**
/// - 编码不存在 → failure，错误串列出**当前可用编码**
/// - handler 取清单失败 → 直接透传其错误
///
/// 任何情况下都**不回退默认源**。
fn require_source_code(
    handler: &dyn OpsObservabilityHandler,
    arguments: &Value,
    kind: SourceKind,
) -> Result<String, FunctionToolResult> {
    let sources = match handler.list_sources(kind.key()) {
        Ok(list) => list,
        Err(e) => return Err(FunctionToolResult::failure(e, EXECUTOR_ID)),
    };
    let codes: Vec<&str> = sources.iter().map(|s| s.code.as_str()).collect();

    match opt_str(arguments, "sourceCode") {
        None => Err(FunctionToolResult::failure(
            format!(
                "未指定{}编码（sourceCode 必填，不回退默认源）；请先调用 {} 获取可用编码；{}",
                kind.label(),
                kind.list_tool(),
                available_hint(&codes)
            ),
            EXECUTOR_ID,
        )),
        Some(raw) => match sources.iter().find(|s| s.code.eq_ignore_ascii_case(raw)) {
            Some(found) => Ok(found.code.clone()),
            None => Err(FunctionToolResult::failure(
                format!(
                    "未找到编码为 {} 的{}；请先用 {} 核对编码；{}",
                    raw,
                    kind.label(),
                    kind.list_tool(),
                    available_hint(&codes)
                ),
                EXECUTOR_ID,
            )),
        },
    }
}

/// `sourceCode` 参数定义（四个查询工具共用同一措辞）
fn source_code_param(kind: SourceKind) -> FunctionToolParam {
    FunctionToolParam::new(
        "sourceCode",
        "string",
        Some(true),
        match kind {
            SourceKind::Metric => {
                "指标源编码（必填）：先用 listMetricSources 获取 code，再把该 code 传到这里"
            }
            SourceKind::Trace => {
                "链路源编码（必填）：先用 listTraceSources 获取 code，再把该 code 传到这里"
            }
        },
    )
}

// ─── listMetricSources ───────────────────────────────────────

/// 指标源清单工具
pub struct ListMetricSourcesTool {
    handler: Arc<dyn OpsObservabilityHandler>,
}

impl ListMetricSourcesTool {
    pub fn new(handler: Arc<dyn OpsObservabilityHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ListMetricSourcesTool {
    fn name(&self) -> &str {
        "listMetricSources"
    }

    fn description(&self) -> &str {
        "列出已配置的外部指标源清单（code/kind/name/tags/apiType/baseUrl/remark，不含 token 等凭据）；查询指标前必须先调用本工具拿到源编码，再把 code 作为 sourceCode 传给 queryPromql / listMetricTags"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![]
    }

    async fn execute(&self, _arguments: Value) -> FunctionToolResult {
        list_sources_result(&*self.handler, SourceKind::Metric)
    }
}

// ─── listTraceSources ────────────────────────────────────────

/// 链路源清单工具
pub struct ListTraceSourcesTool {
    handler: Arc<dyn OpsObservabilityHandler>,
}

impl ListTraceSourcesTool {
    pub fn new(handler: Arc<dyn OpsObservabilityHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ListTraceSourcesTool {
    fn name(&self) -> &str {
        "listTraceSources"
    }

    fn description(&self) -> &str {
        "列出已配置的链路源清单（code/kind/name/tags/apiType/baseUrl/remark，不含 token 等凭据）；查询链路前必须先调用本工具拿到源编码，再把 code 作为 sourceCode 传给 queryTraceById / searchTraces"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![]
    }

    async fn execute(&self, _arguments: Value) -> FunctionToolResult {
        list_sources_result(&*self.handler, SourceKind::Trace)
    }
}

/// 清单工具统一返回：空清单 → 空数组 + 可读提示；否则 JSON 数组
fn list_sources_result(
    handler: &dyn OpsObservabilityHandler,
    kind: SourceKind,
) -> FunctionToolResult {
    match handler.list_sources(kind.key()) {
        Ok(sources) if sources.is_empty() => FunctionToolResult::success(
            format!(
                "[]\n尚未配置{}；请先在「系统配置 → 运维配置」中新增，再把它对应的 code 作为 sourceCode 传给查询工具",
                kind.label()
            ),
            EXECUTOR_ID,
        ),
        Ok(sources) => FunctionToolResult::success(to_json_text(&sources), EXECUTOR_ID),
        Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
    }
}

// ─── queryPromql ─────────────────────────────────────────────

/// PromQL 指标查询工具（按 sourceCode 指定外部指标源）
pub struct QueryPromqlTool {
    handler: Arc<dyn OpsObservabilityHandler>,
}

impl QueryPromqlTool {
    pub fn new(handler: Arc<dyn OpsObservabilityHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for QueryPromqlTool {
    fn name(&self) -> &str {
        "queryPromql"
    }

    fn description(&self) -> &str {
        "使用 PromQL 查询指定外部指标源的时序数据（先用 listMetricSources 拿 sourceCode）；rangeMinutes 缺省为即时查询（返回当前值与标签），指定后按回看时长做范围查询；结果含序列标签与数据点（时间/值）"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            source_code_param(SourceKind::Metric),
            FunctionToolParam::new(
                "promql",
                "string",
                Some(true),
                "PromQL 表达式，如 up、sum(rate(http_requests_total[5m])) by (service)",
            ),
            FunctionToolParam::new(
                "rangeMinutes",
                "number",
                Some(false),
                "回看时长（分钟）；不传为即时查询，传入则查询该范围内的时序数据",
            ),
            FunctionToolParam::new(
                "stepSecs",
                "number",
                Some(false),
                "范围查询的采样步长（秒）；不传由指标源按时间范围自动选择",
            ),
            FunctionToolParam::new(
                "limit",
                "number",
                Some(false),
                "返回序列数上限（最大 100）；不传由指标源决定",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let source_code = match require_source_code(&*self.handler, &arguments, SourceKind::Metric) {
            Ok(code) => code,
            Err(e) => return e,
        };
        let promql = match require_str(&arguments, "promql", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let range_minutes = arguments["rangeMinutes"].as_u64();
        let step_secs = arguments["stepSecs"].as_u64();
        let limit = arguments["limit"].as_u64().map(|v| v as usize);

        match self
            .handler
            .query_metrics(&source_code, promql, range_minutes, step_secs, limit)
        {
            Ok(value) => FunctionToolResult::success(to_json_text(&value), EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── queryTraceById ──────────────────────────────────────────

/// 按 TraceID 精确查询链路的工具（按 sourceCode 指定链路源）
pub struct QueryTraceByIdTool {
    handler: Arc<dyn OpsObservabilityHandler>,
}

impl QueryTraceByIdTool {
    pub fn new(handler: Arc<dyn OpsObservabilityHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for QueryTraceByIdTool {
    fn name(&self) -> &str {
        "queryTraceById"
    }

    fn description(&self) -> &str {
        "按 TraceID 从指定链路源精确查询链路（先用 listTraceSources 拿 sourceCode），返回该链路的 span 结构（服务、操作、耗时、状态与父子调用关系）"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            source_code_param(SourceKind::Trace),
            FunctionToolParam::new(
                "traceId",
                "string",
                Some(true),
                "链路 TraceID（十六进制字符串）",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let source_code = match require_source_code(&*self.handler, &arguments, SourceKind::Trace) {
            Ok(code) => code,
            Err(e) => return e,
        };
        let trace_id = match require_str(&arguments, "traceId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let req = OpsTraceQueryReq {
            trace_id: Some(trace_id.to_string()),
            ..Default::default()
        };

        match self.handler.query_traces(&source_code, &req) {
            Ok(value) => FunctionToolResult::success(to_json_text(&value), EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── searchTraces ────────────────────────────────────────────

/// 按条件 + 时间范围检索链路的工具（按 sourceCode 指定链路源）
pub struct SearchTracesTool {
    handler: Arc<dyn OpsObservabilityHandler>,
}

impl SearchTracesTool {
    pub fn new(handler: Arc<dyn OpsObservabilityHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for SearchTracesTool {
    fn name(&self) -> &str {
        "searchTraces"
    }

    fn description(&self) -> &str {
        "从指定链路源按条件与时间范围过滤检索链路（先用 listTraceSources 拿 sourceCode）：可按服务/操作/状态/最小耗时过滤；startMs/endMs 指定 Unix 毫秒时间窗口，两者均缺省时按 lookbackMinutes 回看（默认 30 分钟）；limit 默认 15、上限 100"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            source_code_param(SourceKind::Trace),
            FunctionToolParam::new("service", "string", Some(false), "按服务名过滤（可选）"),
            FunctionToolParam::new(
                "operation",
                "string",
                Some(false),
                "按操作/接口名过滤（可选）",
            ),
            FunctionToolParam::new(
                "state",
                "string",
                Some(false),
                "按状态过滤：all（全部）/ error（异常）/ success（成功）；不传为全部",
            ),
            FunctionToolParam::new(
                "minDurationMs",
                "number",
                Some(false),
                "最小耗时（毫秒，可选）；用于筛选慢链路",
            ),
            FunctionToolParam::new(
                "startMs",
                "number",
                Some(false),
                "时间范围起点（Unix 毫秒，可选）",
            ),
            FunctionToolParam::new(
                "endMs",
                "number",
                Some(false),
                "时间范围终点（Unix 毫秒，可选）",
            ),
            FunctionToolParam::new(
                "lookbackMinutes",
                "number",
                Some(false),
                "回看时长（分钟，默认 30）；仅当 startMs/endMs 均未指定时生效",
            ),
            FunctionToolParam::new(
                "limit",
                "number",
                Some(false),
                "返回条数上限，默认 15，最大 100",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let source_code = match require_source_code(&*self.handler, &arguments, SourceKind::Trace) {
            Ok(code) => code,
            Err(e) => return e,
        };

        let state = opt_str(&arguments, "state");
        if let Some(s) = state {
            if !matches!(s, "all" | "error" | "success") {
                return FunctionToolResult::failure(
                    "error: state 参数非法，仅支持 all / error / success",
                    EXECUTOR_ID,
                );
            }
        }

        let limit = arguments["limit"]
            .as_u64()
            .map(|v| v.clamp(1, MAX_SEARCH_LIMIT) as u32)
            .unwrap_or(DEFAULT_SEARCH_LIMIT as u32);
        let start_ms = arguments["startMs"].as_u64();
        let end_ms = arguments["endMs"].as_u64();
        // lookbackMinutes 仅在显式时间窗口缺省时下发，避免与 startMs/endMs 语义冲突
        let lookback_minutes = if start_ms.is_none() && end_ms.is_none() {
            Some(
                arguments["lookbackMinutes"]
                    .as_u64()
                    .map(|v| v.max(1))
                    .unwrap_or(DEFAULT_LOOKBACK_MINUTES),
            )
        } else {
            None
        };

        let req = OpsTraceQueryReq {
            trace_id: None,
            service: opt_str(&arguments, "service").map(str::to_string),
            operation: opt_str(&arguments, "operation").map(str::to_string),
            state: state.map(str::to_string),
            min_duration_ms: arguments["minDurationMs"].as_u64(),
            start_ms,
            end_ms,
            lookback_minutes,
            limit: Some(limit),
        };

        match self.handler.query_traces(&source_code, &req) {
            Ok(value) => FunctionToolResult::success(to_json_text(&value), EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── listMetricTags ──────────────────────────────────────────

/// 列出指定指标源标签（tag）维度的工具
pub struct ListMetricTagsTool {
    handler: Arc<dyn OpsObservabilityHandler>,
}

impl ListMetricTagsTool {
    pub fn new(handler: Arc<dyn OpsObservabilityHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ListMetricTagsTool {
    fn name(&self) -> &str {
        "listMetricTags"
    }

    fn description(&self) -> &str {
        "列出指定外部指标源（先用 listMetricSources 拿 sourceCode）已有的标签（tag）名与采样取值，用于选择 PromQL 的过滤维度；构造 PromQL 前不确定标签名时先调用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![source_code_param(SourceKind::Metric)]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let source_code = match require_source_code(&*self.handler, &arguments, SourceKind::Metric) {
            Ok(code) => code,
            Err(e) => return e,
        };

        match self.handler.list_metric_tags(&source_code) {
            Ok(value) => FunctionToolResult::success(to_json_text(&value), EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── 工具构建 ────────────────────────────────────────────────

/// 构建「可观测」分类的全部工具；handler 缺失时返回空（分类由外层隐藏）
pub fn build_ops_observability_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    match &ctx.ops_observability_handler {
        Some(handler) => vec![
            Arc::new(ListMetricSourcesTool::new(handler.clone())),
            Arc::new(ListTraceSourcesTool::new(handler.clone())),
            Arc::new(QueryPromqlTool::new(handler.clone())),
            Arc::new(QueryTraceByIdTool::new(handler.clone())),
            Arc::new(SearchTracesTool::new(handler.clone())),
            Arc::new(ListMetricTagsTool::new(handler.clone())),
        ],
        None => vec![],
    }
}