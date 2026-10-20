//! 可观测工具模块（运维模式 · 高级）
//!
//! 提供 PromQL 指标查询与链路（Trace）查询工具，统一归类为「可观测」分类
//! （category_id = `observability`），与其它分类一致参与权限配置（`ToolPermissionType`）
//! 与使用等级裁剪（仅高级模式注册，见 `build_tool_categories`）。
//!
//! 数据依赖 [`OpsObservabilityHandler`]（由 src-tauri 侧注入「系统配置 → 运维配置」中
//! 保存的外部指标源与链路源）。handler 缺失时 [`build_ops_observability_tools`] 返回空，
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

// ─── queryPromql ─────────────────────────────────────────────

/// PromQL 指标查询工具（外部指标源）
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
        "使用 PromQL 查询外部指标源的时序数据；rangeMinutes 缺省为即时查询（返回当前值与标签），指定后按回看时长做范围查询；结果含序列标签与数据点（时间/值）"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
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
        let promql = match require_str(&arguments, "promql", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let range_minutes = arguments["rangeMinutes"].as_u64();
        let step_secs = arguments["stepSecs"].as_u64();
        let limit = arguments["limit"].as_u64().map(|v| v as usize);

        match self
            .handler
            .query_metrics(promql, range_minutes, step_secs, limit)
        {
            Ok(value) => FunctionToolResult::success(to_json_text(&value), EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── queryTraceById ──────────────────────────────────────────

/// 按 TraceID 精确查询链路的工具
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
        "按 TraceID 精确查询链路，返回该链路的 span 结构（服务、操作、耗时、状态与父子调用关系）"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "traceId",
            "string",
            Some(true),
            "链路 TraceID（十六进制字符串）",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let trace_id = match require_str(&arguments, "traceId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let req = OpsTraceQueryReq {
            trace_id: Some(trace_id.to_string()),
            ..Default::default()
        };

        match self.handler.query_traces(&req) {
            Ok(value) => FunctionToolResult::success(to_json_text(&value), EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── searchTraces ────────────────────────────────────────────

/// 按条件 + 时间范围检索链路的工具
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
        "按条件与时间范围过滤检索链路（Trace）：可按服务/操作/状态/最小耗时过滤；startMs/endMs 指定 Unix 毫秒时间窗口，两者均缺省时按 lookbackMinutes 回看（默认 30 分钟）；limit 默认 15、上限 100"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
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

        match self.handler.query_traces(&req) {
            Ok(value) => FunctionToolResult::success(to_json_text(&value), EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── listMetricTags ──────────────────────────────────────────

/// 列出指标源标签（tag）维度的工具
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
        "列出外部指标源已有的标签（tag）名与采样取值，用于选择 PromQL 的过滤维度；构造 PromQL 前不确定标签名时先调用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![]
    }

    async fn execute(&self, _arguments: Value) -> FunctionToolResult {
        match self.handler.list_metric_tags() {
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
            Arc::new(QueryPromqlTool::new(handler.clone())),
            Arc::new(QueryTraceByIdTool::new(handler.clone())),
            Arc::new(SearchTracesTool::new(handler.clone())),
            Arc::new(ListMetricTagsTool::new(handler.clone())),
        ],
        None => vec![],
    }
}