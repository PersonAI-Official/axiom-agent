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

/// JSON 值的类型中文名（用于「当前类型不符（收到 X）」）
fn value_type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "布尔",
        Value::Number(_) => "数字",
        Value::String(_) => "字符串",
        Value::Array(_) => "数组",
        Value::Object(_) => "对象",
    }
}

/// 读取**可选字符串**参数：
/// - 缺席 / 显式 `null` → `Ok(None)`（按「未提供」，保持既有语义）；
/// - 字符串 → 去首尾空白，空串视为未提供；
/// - **存在但类型不符** → `Err(failure)`，点名字段、期望类型与**收到的类型**。
///
/// 口径与 task-46/49 的 `httpRequest` 一致：类型不符**不得**静默当作没传
/// （旧实现用 `opt_str`，`service: 123` 会静默变成"未给 service"，再让后端回
/// 「需要服务名（service）」，把模型引向错误结论）。
fn optional_str_arg<'a>(
    arguments: &'a Value,
    key: &str,
) -> Result<Option<&'a str>, FunctionToolResult> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            Ok(if trimmed.is_empty() { None } else { Some(trimmed) })
        }
        Some(other) => Err(FunctionToolResult::failure(
            format!(
                "参数 {} 必须是字符串；当前类型不符（收到 {}），请传字符串",
                key,
                value_type_name(other)
            ),
            EXECUTOR_ID,
        )),
    }
}

/// 读取**可选数字**（非负整数）参数：缺席 / `null` → `Ok(None)`；
/// 存在但非数字（含数字字符串 `"50"`）或数字但非非负整数（小数 / 负数）→ `Err(failure)`。
fn optional_u64_arg(arguments: &Value, key: &str) -> Result<Option<u64>, FunctionToolResult> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => match n.as_u64() {
            Some(v) => Ok(Some(v)),
            None => Err(FunctionToolResult::failure(
                format!(
                    "参数 {} 必须是数字（非负整数）；当前取值 {} 不符，请传非负整数",
                    key, n
                ),
                EXECUTOR_ID,
            )),
        },
        Some(other) => Err(FunctionToolResult::failure(
            format!(
                "参数 {} 必须是数字；当前类型不符（收到 {}），请传数字",
                key,
                value_type_name(other)
            ),
            EXECUTOR_ID,
        )),
    }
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

    // sourceCode 是必填项：缺席 / `null` / 空串 → 既有的"未指定"文案；
    // 但**存在且类型不符**（如 `sourceCode: 123`）不得退化成"未指定"这种误导文案。
    let raw = optional_str_arg(arguments, "sourceCode")?;
    match raw {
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
        let range_minutes = match optional_u64_arg(&arguments, "rangeMinutes") {
            Ok(v) => v,
            Err(e) => return e,
        };
        let step_secs = match optional_u64_arg(&arguments, "stepSecs") {
            Ok(v) => v,
            Err(e) => return e,
        };
        let limit = match optional_u64_arg(&arguments, "limit") {
            Ok(v) => v.map(|v| v as usize),
            Err(e) => return e,
        };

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
        "从指定链路源按条件与时间范围过滤检索链路（先用 listTraceSources 拿 sourceCode）：可按服务/操作/状态/最小耗时过滤；startMs/endMs 指定 Unix 毫秒时间窗口，两者均缺省时按 lookbackMinutes 回看（默认 30 分钟）；limit 默认 15、上限 100。service 是本工具的必要条件（Jaeger 需要服务名）：只给时间范围会被后端拒绝，错误会点名 service；按 TraceID 精确查询请改用 queryTraceById。state 仅支持 all（全部，缺省）/ error（只失败），不支持按成功过滤：Jaeger 只能按标签正向匹配，正常链路通常不带 error 标签，查「成功」只会得到空列表。"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            source_code_param(SourceKind::Trace),
            FunctionToolParam::new(
                "service",
                "string",
                Some(false),
                "按服务名过滤：本工具（时间范围检索）必须给 service（Jaeger 需要服务名，只给时间范围会被后端拒绝并点名 service）；按 TraceID 精确查询请改用 queryTraceById",
            ),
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
                "按状态过滤：all（全部，缺省）/ error（只失败）；不支持按成功过滤——Jaeger 只能按标签正向匹配，正常链路通常不带 error 标签，传 error=false 只会得到空列表，要看失败用 error，看全部省略本参数",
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

        // 类型不符（非字符串）→ 明确失败，不得静默当作未提供；`null`/缺席仍按未提供。
        // 归一化：`trim` 由助手完成，此处补 `to_ascii_lowercase`，与后端
        // `build_trace_request` 的 `trim().to_ascii_lowercase()` 口径一致 ——
        // `"Success"`/`"SUCCESS"` 属于**能识别**的输入，应拿到同一条"不受支持 + 替代"文案，
        // 而不是笼统的"参数非法"；下发的也是归一化后的值，保证两端语义一致。
        let state = match optional_str_arg(&arguments, "state") {
            Ok(v) => v.map(|s| s.to_ascii_lowercase()),
            Err(e) => return e,
        };
        if let Some(s) = state.as_deref() {
            match s {
                "all" | "error" => {}
                // state=success **显式拒绝并给替代方案**（与后端同一口径，见
                // `commands/ops/server_commands.rs::build_trace_request`）：
                // Jaeger 的 tags 只能正向匹配（存在该标签且值相等），没有"非 error"语义；
                // 正常链路根本不打 error 标签，发 tags={"error":"false"} 只会得到空列表。
                "success" => {
                    return FunctionToolResult::failure(
                        "state=success 不受支持：Jaeger 只能按标签正向过滤，无法筛选「未标记失败」的链路（正常链路通常不带 error 标签，传 error=false 只会返回空列表）；请改用 state=error 只看失败，或省略 state 查全部。",
                        EXECUTOR_ID,
                    )
                }
                _ => {
                    return FunctionToolResult::failure(
                        "error: state 参数非法，仅支持 all / error",
                        EXECUTOR_ID,
                    )
                }
            }
        }

        let limit = match optional_u64_arg(&arguments, "limit") {
            Ok(v) => v
                .map(|v| v.clamp(1, MAX_SEARCH_LIMIT) as u32)
                .unwrap_or(DEFAULT_SEARCH_LIMIT as u32),
            Err(e) => return e,
        };
        let start_ms = match optional_u64_arg(&arguments, "startMs") {
            Ok(v) => v,
            Err(e) => return e,
        };
        let end_ms = match optional_u64_arg(&arguments, "endMs") {
            Ok(v) => v,
            Err(e) => return e,
        };
        // lookbackMinutes 仅在显式时间窗口缺省时下发，避免与 startMs/endMs 语义冲突
        let lookback_minutes = if start_ms.is_none() && end_ms.is_none() {
            match optional_u64_arg(&arguments, "lookbackMinutes") {
                Ok(v) => Some(v.map(|v| v.max(1)).unwrap_or(DEFAULT_LOOKBACK_MINUTES)),
                Err(e) => return e,
            }
        } else {
            None
        };

        let service = match optional_str_arg(&arguments, "service") {
            Ok(v) => v.map(str::to_string),
            Err(e) => return e,
        };
        let operation = match optional_str_arg(&arguments, "operation") {
            Ok(v) => v.map(str::to_string),
            Err(e) => return e,
        };
        let min_duration_ms = match optional_u64_arg(&arguments, "minDurationMs") {
            Ok(v) => v,
            Err(e) => return e,
        };

        let req = OpsTraceQueryReq {
            trace_id: None,
            service,
            operation,
            state: state.clone(),
            min_duration_ms,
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