//! 「可观测」分类（category_id = `observability`）工具契约测试
//!
//! 覆盖工具层（LLM 入参 → handler 调用）：
//! - 清单工具 `listMetricSources` / `listTraceSources`：只回显安全字段（**绝不含 token**）、
//!   空清单给可读提示、按 kind 分离；
//! - 查询工具 `queryPromql` / `queryTraceById` / `searchTraces` / `listMetricTags`：
//!   `sourceCode` 必填、未指定/不存在时错误串**列出可用编码**且不触达查询方法
//!   （不回退默认源）、编码大小写不敏感去空格并按规范编码下发、
//!   取值范围兜底（limit 上限、lookback 默认值）；
//! - 分类归属、权限过滤、使用等级门控与全量工具名唯一性。
//! 真实的 Prometheus / Jaeger 后端查询由 src-tauri 侧 handler 测试覆盖。

mod common;

use std::sync::{Arc, Mutex};

use crab_chatagent::handler::ops::OpsObsSourceVo;
use crab_chatagent::handler::{OpsObservabilityHandler, OpsTraceQueryReq};
use crab_chatagent::tools::{
    build_tool_categories, get_tool_categories_metadata, ListMetricSourcesTool, ListMetricTagsTool,
    ListTraceSourcesTool, QueryPromqlTool, QueryTraceByIdTool, SearchTracesTool, ToolBuildContext,
};
use crab_chatagent::UsageLevel;
use crab_chatmodel::{FunctionTool, FunctionToolResult};
use crab_reactmodel::ToolPermissionType;
use serde_json::{json, Value};

/// 「可观测」分类的六个工具名（清单在前，便于提示词先给编码）
const OBS_TOOL_NAMES: [&str; 6] = [
    "listMetricSources",
    "listTraceSources",
    "queryPromql",
    "queryTraceById",
    "searchTraces",
    "listMetricTags",
];

/// `query_metrics` 实际收到的入参：(source_code, promql, range_minutes, step_secs, limit)
type MetricsCall = (String, String, Option<u64>, Option<u64>, Option<usize>);

/// 记录入参并返回固定结果的 mock 可观测处理器
#[derive(Default)]
struct MockObservabilityHandler {
    /// 已配置的源（清单）
    sources: Vec<OpsObsSourceVo>,
    /// 每次 query_metrics 的入参
    metrics_calls: Mutex<Vec<MetricsCall>>,
    /// 每次 query_traces 的入参：(source_code, req)
    trace_calls: Mutex<Vec<(String, OpsTraceQueryReq)>>,
    /// 每次 list_metric_tags 的 source_code
    tags_calls: Mutex<Vec<String>>,
    /// 每次 list_sources 的 kind
    list_calls: Mutex<Vec<String>>,
    /// `Some(消息)` 时全部方法返回该错误（模拟「未配置数据源」）
    fail: Option<String>,
}

impl MockObservabilityHandler {
    /// 无任何已配置源
    fn empty() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// 配置若干源：`(kind, code)`
    fn with_sources(sources: &[(&str, &str)]) -> Arc<Self> {
        Arc::new(Self {
            sources: sources.iter().map(|(k, c)| sample_source(k, c)).collect(),
            ..Default::default()
        })
    }

    /// 所有方法都返回该错误
    fn failing(message: &str) -> Arc<Self> {
        Arc::new(Self {
            fail: Some(message.to_string()),
            ..Default::default()
        })
    }

    fn last_metrics_call(&self) -> MetricsCall {
        self.metrics_calls
            .lock()
            .unwrap()
            .last()
            .cloned()
            .expect("query_metrics 未被调用")
    }

    fn last_trace_call(&self) -> (String, OpsTraceQueryReq) {
        self.trace_calls
            .lock()
            .unwrap()
            .last()
            .cloned()
            .expect("query_traces 未被调用")
    }

    fn query_call_count(&self) -> usize {
        self.metrics_calls.lock().unwrap().len()
            + self.trace_calls.lock().unwrap().len()
            + self.tags_calls.lock().unwrap().len()
    }
}

/// 构造一条源清单项（tags/remark 有值，便于断言回显）
fn sample_source(kind: &str, code: &str) -> OpsObsSourceVo {
    OpsObsSourceVo {
        code: code.to_string(),
        kind: kind.to_string(),
        name: format!("源 {code}"),
        tags: vec!["prod".to_string(), "核心".to_string()],
        api_type: if kind == "trace" { "jaeger" } else { "prometheus" }.to_string(),
        base_url: format!("http://{code}.example.com:9090"),
        remark: format!("{code} 备注"),
    }
}

impl OpsObservabilityHandler for MockObservabilityHandler {
    fn list_sources(&self, kind: &str) -> Result<Vec<OpsObsSourceVo>, String> {
        self.list_calls.lock().unwrap().push(kind.to_string());
        match &self.fail {
            Some(message) => Err(message.clone()),
            None => Ok(self
                .sources
                .iter()
                .filter(|s| s.kind == kind)
                .cloned()
                .collect()),
        }
    }

    fn query_metrics(
        &self,
        source_code: &str,
        promql: &str,
        range_minutes: Option<u64>,
        step_secs: Option<u64>,
        limit: Option<usize>,
    ) -> Result<Value, String> {
        self.metrics_calls.lock().unwrap().push((
            source_code.to_string(),
            promql.to_string(),
            range_minutes,
            step_secs,
            limit,
        ));
        match &self.fail {
            Some(message) => Err(message.clone()),
            None => Ok(json!({
                "sourceCode": source_code,
                "series": [{ "metric": { "__name__": "up" }, "values": [[1700000000000u64, "1"]] }]
            })),
        }
    }

    fn query_traces(
        &self,
        source_code: &str,
        req: &OpsTraceQueryReq,
    ) -> Result<Value, String> {
        self.trace_calls
            .lock()
            .unwrap()
            .push((source_code.to_string(), req.clone()));
        match &self.fail {
            Some(message) => Err(message.clone()),
            None => Ok(json!({
                "sourceCode": source_code,
                "total": 1,
                "traces": [{ "traceId": "4d1f0a", "service": "order" }]
            })),
        }
    }

    fn list_metric_tags(&self, source_code: &str) -> Result<Value, String> {
        self.tags_calls.lock().unwrap().push(source_code.to_string());
        match &self.fail {
            Some(message) => Err(message.clone()),
            None => Ok(json!({ "sourceCode": source_code, "tags": ["service", "instance"] })),
        }
    }
}

// ─── 构建辅助 ─────────────────────────────────────────────────

fn context_with(
    handler: Option<Arc<MockObservabilityHandler>>,
    level: UsageLevel,
) -> ToolBuildContext {
    let mut ctx = common::build_mock_context();
    if let Some(handler) = handler {
        let handler: Arc<dyn OpsObservabilityHandler> = handler;
        ctx.ops_observability_handler = Some(handler);
    }
    ctx.usage_level = level;
    ctx
}

fn category_tool_names(ctx: &ToolBuildContext, category_id: &str) -> Vec<String> {
    build_tool_categories(ctx)
        .into_iter()
        .filter(|c| c.category_id == category_id)
        .flat_map(|c| c.tools.into_iter().map(|t| t.tool_name))
        .collect()
}

fn all_tool_names(ctx: &ToolBuildContext) -> Vec<String> {
    build_tool_categories(ctx)
        .into_iter()
        .flat_map(|c| c.tools.into_iter().map(|t| t.tool_name))
        .collect()
}

/// 断言失败串包含「可用编码」清单
fn assert_available_codes(result: &FunctionToolResult, expected: &str) {
    assert!(!result.success, "应失败：{}", result.result);
    assert!(
        result.result.contains("可用编码："),
        "错误串必须列出可用编码：{}",
        result.result
    );
    assert!(
        result.result.contains(expected),
        "错误串应含 {expected}：{}",
        result.result
    );
}

// ─── 分类注册与元数据 ─────────────────────────────────────────

#[test]
fn metadata_registers_observability_category_with_six_tool_names() {
    let metadata = get_tool_categories_metadata();
    let category = metadata
        .iter()
        .find(|c| c.category_id == "observability")
        .expect("元数据必须包含 category_id = observability 的分类");
    assert_eq!(category.category_name, "可观测");
    assert_eq!(
        category
            .tools
            .iter()
            .map(|t| t.name)
            .collect::<Vec<_>>(),
        OBS_TOOL_NAMES.to_vec()
    );
    for tool in &category.tools {
        assert!(
            category.description.contains(tool.name),
            "分类描述应覆盖工具名 {}：{}",
            tool.name,
            category.description
        );
    }
}

#[test]
fn tool_and_category_names_are_unique_across_all_metadata() {
    let metadata = get_tool_categories_metadata();

    // 分类 id 唯一
    let mut ids: Vec<&str> = metadata.iter().map(|c| c.category_id).collect();
    let total_ids = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), total_ids, "分类 id 必须唯一");

    // 工具名全局唯一（既有 100+ 工具 + 本次新增）
    let mut names: Vec<&str> = metadata
        .iter()
        .flat_map(|c| c.tools.iter().map(|t| t.name))
        .collect();
    let total = names.len();
    assert!(total > 100, "元数据应覆盖 100+ 工具，实际 {}", total);
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), total, "工具名在全部分类中必须唯一");
}

#[test]
fn category_is_registered_only_with_handler_and_advanced_level() {
    let handler = MockObservabilityHandler::with_sources(&[("metric", "prod")]);

    // 高级 + handler：注册全部六个工具
    assert_eq!(
        category_tool_names(
            &context_with(Some(handler.clone()), UsageLevel::Advanced),
            "observability"
        ),
        OBS_TOOL_NAMES.to_vec()
    );

    // 中级（低于高级）：不注册
    assert!(category_tool_names(
        &context_with(Some(handler), UsageLevel::Intermediate),
        "observability"
    )
    .is_empty());

    // handler 缺失：不注册
    assert!(category_tool_names(&context_with(None, UsageLevel::Advanced), "observability").is_empty());
}

#[test]
fn observability_tool_names_do_not_collide_with_existing_categories() {
    let handler = MockObservabilityHandler::with_sources(&[("metric", "prod")]);
    let ctx = context_with(Some(handler), UsageLevel::Advanced);
    let names = all_tool_names(&ctx);

    let mut unique = names.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), names.len(), "构建出的工具名必须唯一：{names:?}");

    for name in OBS_TOOL_NAMES {
        assert_eq!(
            names.iter().filter(|n| n.as_str() == name).count(),
            1,
            "{name} 应恰好出现一次"
        );
        let owners: Vec<String> = build_tool_categories(&ctx)
            .into_iter()
            .filter(|c| c.tools.iter().any(|t| t.tool_name == name))
            .map(|c| c.category_id)
            .collect();
        assert_eq!(
            owners,
            vec!["observability".to_string()],
            "{name} 归属：{owners:?}"
        );
    }
}

#[test]
fn permission_deny_filters_observability_tools_and_hides_category() {
    use std::collections::HashMap;

    let handler = MockObservabilityHandler::with_sources(&[("metric", "prod")]);

    // 单个工具 DENY：该工具从分类中消失，其余保留
    let mut ctx = context_with(Some(handler.clone()), UsageLevel::Advanced);
    ctx.permission_map
        .insert("queryPromql".to_string(), ToolPermissionType::No);
    let names = category_tool_names(&ctx, "observability");
    assert_eq!(names.len(), OBS_TOOL_NAMES.len() - 1);
    assert!(!names.iter().any(|n| n == "queryPromql"));

    // 六个工具全部 DENY：空分类被兜底隐藏
    let denied: HashMap<String, ToolPermissionType> = OBS_TOOL_NAMES
        .iter()
        .map(|n| (n.to_string(), ToolPermissionType::No))
        .collect();
    let mut ctx = context_with(Some(handler), UsageLevel::Advanced);
    ctx.permission_map = denied;
    assert!(category_tool_names(&ctx, "observability").is_empty());
}

// ─── 清单工具 ────────────────────────────────────────────────

#[tokio::test]
async fn list_metric_sources_returns_safe_fields_without_token() {
    let handler = MockObservabilityHandler::with_sources(&[
        ("metric", "prod"),
        ("metric", "dev"),
        ("trace", "trace-prod"),
    ]);
    let tool = ListMetricSourcesTool::new(handler.clone());

    assert_eq!(tool.name(), "listMetricSources");
    assert!(tool.parameters().is_empty(), "清单工具无入参");
    assert!(tool.description().contains("sourceCode"));

    let result = tool.execute(json!({})).await;
    assert!(result.success, "{}", result.result);

    // 只含指标源，且字段齐全
    assert!(result.result.contains("\"code\": \"prod\""), "{}", result.result);
    assert!(result.result.contains("\"code\": \"dev\""), "{}", result.result);
    assert!(!result.result.contains("trace-prod"), "不得混入链路源");
    for field in ["code", "kind", "name", "tags", "apiType", "baseUrl", "remark"] {
        assert!(result.result.contains(field), "缺字段 {field}：{}", result.result);
    }
    // **绝不泄露 token / 凭据**（清单 VO 本身不含该字段）
    let lowered = result.result.to_ascii_lowercase();
    for forbidden in ["token", "credential", "secret", "password"] {
        assert!(
            !lowered.contains(forbidden),
            "清单不得出现 {forbidden}：{}",
            result.result
        );
    }
    assert_eq!(*handler.list_calls.lock().unwrap(), vec!["metric".to_string()]);
}

#[tokio::test]
async fn list_trace_sources_is_kind_scoped_and_hints_when_empty() {
    let handler = MockObservabilityHandler::with_sources(&[
        ("metric", "prod"),
        ("trace", "trace-prod"),
    ]);
    let tool = ListTraceSourcesTool::new(handler.clone());

    assert_eq!(tool.name(), "listTraceSources");
    let result = tool.execute(json!({})).await;
    assert!(result.success, "{}", result.result);
    assert!(result.result.contains("trace-prod"), "{}", result.result);
    assert!(!result.result.contains("\"code\": \"prod\""), "不得混入指标源");
    // 智能体据此判断该源用哪种协议 → apiType 必须在；且**绝不回显 token/凭据**
    assert!(
        result.result.contains("\"apiType\": \"jaeger\""),
        "清单缺 apiType：{}",
        result.result
    );
    let lowered = result.result.to_ascii_lowercase();
    for forbidden in ["token", "credential", "secret", "password"] {
        assert!(
            !lowered.contains(forbidden),
            "链路源清单不得出现 {forbidden}：{}",
            result.result
        );
    }

    // 空清单：空数组 + 可读提示
    let empty_tool = ListTraceSourcesTool::new(MockObservabilityHandler::empty());
    let result = empty_tool.execute(json!({})).await;
    assert!(result.success, "{}", result.result);
    assert!(result.result.starts_with("[]"), "{}", result.result);
    assert!(result.result.contains("尚未配置链路源"), "{}", result.result);

    let empty_metric_tool = ListMetricSourcesTool::new(MockObservabilityHandler::empty());
    let result = empty_metric_tool.execute(json!({})).await;
    assert!(result.success, "{}", result.result);
    assert!(result.result.contains("尚未配置指标源"), "{}", result.result);
}

// ─── queryPromql ─────────────────────────────────────────────

#[tokio::test]
async fn query_promql_requires_source_code_and_lists_available_codes() {
    let handler = MockObservabilityHandler::with_sources(&[("metric", "prod"), ("metric", "dev")]);
    let tool = QueryPromqlTool::new(handler.clone());

    assert_eq!(tool.name(), "queryPromql");
    let params = tool.parameters();
    assert_eq!(params.len(), 5);
    assert_eq!(params[0].name, "sourceCode");
    assert_eq!(params[0].required, Some(true), "sourceCode 必填");
    assert_eq!(params[1].name, "promql");
    assert_eq!(params[1].required, Some(true));
    assert!(tool.description().contains("listMetricSources"));

    // 未指定 sourceCode → failure 且列出可用编码，不得触达查询方法
    for arguments in [json!({ "promql": "up" }), json!({ "sourceCode": "", "promql": "up" }), json!({ "sourceCode": "  ", "promql": "up" })] {
        let result = tool.execute(arguments.clone()).await;
        assert_available_codes(&result, "prod, dev");
        assert!(result.result.contains("未指定指标源编码"), "{}", result.result);
    }
    assert_eq!(handler.query_call_count(), 0, "未指定编码不得回退默认源");

    // 编码不存在 → failure 且列出可用编码
    let result = tool
        .execute(json!({ "sourceCode": "nope", "promql": "up" }))
        .await;
    assert_available_codes(&result, "prod, dev");
    assert!(result.result.contains("未找到编码为 nope 的指标源"), "{}", result.result);
    assert_eq!(handler.query_call_count(), 0);
}

#[tokio::test]
async fn query_promql_with_valid_source_forwards_canonical_code_and_ranges() {
    let handler = MockObservabilityHandler::with_sources(&[("metric", "prod"), ("metric", "dev")]);
    let tool = QueryPromqlTool::new(handler.clone());

    // 仅传 promql：范围参数按未提供下发（即时查询）
    let result = tool
        .execute(json!({ "sourceCode": " prod ", "promql": "up" }))
        .await;
    assert!(result.success, "{}", result.result);
    assert_eq!(
        handler.last_metrics_call(),
        ("prod".to_string(), "up".to_string(), None, None, None),
        "编码去空格后按规范编码下发"
    );
    assert!(result.result.contains("\"sourceCode\": \"prod\""), "{}", result.result);

    // 大小写不敏感 + 全参下发
    let result = tool
        .execute(json!({
            "sourceCode": "DEV",
            "promql": "up",
            "rangeMinutes": 30,
            "stepSecs": 15,
            "limit": 5
        }))
        .await;
    assert!(result.success, "{}", result.result);
    assert_eq!(
        handler.last_metrics_call(),
        ("dev".to_string(), "up".to_string(), Some(30), Some(15), Some(5))
    );

    // 有编码但 promql 为空：仍拒绝
    let result = tool
        .execute(json!({ "sourceCode": "prod", "promql": "   " }))
        .await;
    assert!(!result.success);
    assert!(result.result.contains("promql"), "{}", result.result);
}

#[tokio::test]
async fn query_tools_report_no_code_when_no_source_configured() {
    let tool = QueryPromqlTool::new(MockObservabilityHandler::empty());
    let result = tool.execute(json!({ "promql": "up" })).await;
    assert!(!result.success);
    assert!(
        result.result.contains("当前没有可用编码"),
        "无可用源时应给出可操作提示：{}",
        result.result
    );

    let tool = SearchTracesTool::new(MockObservabilityHandler::empty());
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
    assert!(result.result.contains("当前没有可用编码"), "{}", result.result);
}

// ─── queryTraceById ──────────────────────────────────────────

#[tokio::test]
async fn query_trace_by_id_requires_metric_kind_scoped_source_code() {
    let handler = MockObservabilityHandler::with_sources(&[
        ("metric", "prod"),
        ("trace", "trace-prod"),
    ]);
    let tool = QueryTraceByIdTool::new(handler.clone());

    assert_eq!(tool.name(), "queryTraceById");
    assert_eq!(tool.parameters()[0].name, "sourceCode");
    assert!(tool.description().contains("listTraceSources"));

    // 未指定 → 列出**链路源**可用编码（不含指标源 prod）
    let result = tool.execute(json!({ "traceId": "4d1f0a" })).await;
    assert_available_codes(&result, "trace-prod");
    assert!(!result.result.contains("prod,") && !result.result.contains("：prod"), "不得列出指标源编码：{}", result.result);

    // 指到指标源编码 → 视为不存在（kind 隔离）
    let result = tool
        .execute(json!({ "sourceCode": "prod", "traceId": "4d1f0a" }))
        .await;
    assert_available_codes(&result, "trace-prod");

    // 合法编码 → 只带 trace_id 下发
    let result = tool
        .execute(json!({ "sourceCode": "trace-prod", "traceId": "4d1f0a" }))
        .await;
    assert!(result.success, "{}", result.result);
    let (source_code, req) = handler.last_trace_call();
    assert_eq!(source_code, "trace-prod");
    assert_eq!(req.trace_id.as_deref(), Some("4d1f0a"));
    assert!(req.service.is_none() && req.limit.is_none() && req.lookback_minutes.is_none());

    // traceId 缺失仍拒绝
    let result = tool.execute(json!({ "sourceCode": "trace-prod" })).await;
    assert!(!result.success);
    assert!(result.result.contains("traceId"), "{}", result.result);
}

// ─── searchTraces ────────────────────────────────────────────

#[tokio::test]
async fn search_traces_requires_source_code_before_defaults_apply() {
    let handler = MockObservabilityHandler::with_sources(&[("trace", "trace-a"), ("trace", "trace-b")]);
    let tool = SearchTracesTool::new(handler.clone());

    assert_eq!(tool.name(), "searchTraces");
    assert_eq!(tool.parameters().len(), 9);
    assert_eq!(tool.parameters()[0].name, "sourceCode");
    assert!(tool.description().contains("listTraceSources"));

    let result = tool.execute(json!({ "service": "order" })).await;
    assert_available_codes(&result, "trace-a, trace-b");
    assert!(result.result.contains("未指定链路源编码"), "{}", result.result);
    assert_eq!(handler.trace_calls.lock().unwrap().len(), 0);

    // 合法编码 + 缺省值
    let result = tool.execute(json!({ "sourceCode": "trace-a" })).await;
    assert!(result.success, "{}", result.result);
    let (source_code, req) = handler.last_trace_call();
    assert_eq!(source_code, "trace-a");
    assert_eq!(req.lookback_minutes, Some(30), "缺省回看 30 分钟");
    assert_eq!(req.limit, Some(15), "缺省返回 15 条");
    assert!(req.start_ms.is_none() && req.end_ms.is_none());

    // limit 超上限收敛；lookbackMinutes 生效
    let result = tool
        .execute(json!({ "sourceCode": "trace-b", "limit": 500, "lookbackMinutes": 120 }))
        .await;
    assert!(result.success, "{}", result.result);
    let (_, req) = handler.last_trace_call();
    assert_eq!(req.limit, Some(100));
    assert_eq!(req.lookback_minutes, Some(120));
}

#[tokio::test]
async fn search_traces_forwards_filters_and_time_range() {
    let handler = MockObservabilityHandler::with_sources(&[("trace", "trace-a")]);
    let tool = SearchTracesTool::new(handler.clone());

    let result = tool
        .execute(json!({
            "sourceCode": "trace-a",
            "service": "order-service",
            "operation": "POST /orders",
            "state": "error",
            "minDurationMs": 800,
            "startMs": 1700000000000u64,
            "endMs": 1700000600000u64,
            "limit": 20,
        }))
        .await;
    assert!(result.success, "{}", result.result);

    let (source_code, req) = handler.last_trace_call();
    assert_eq!(source_code, "trace-a");
    assert_eq!(req.service.as_deref(), Some("order-service"));
    assert_eq!(req.operation.as_deref(), Some("POST /orders"));
    assert_eq!(req.state.as_deref(), Some("error"));
    assert_eq!(req.min_duration_ms, Some(800));
    assert_eq!(req.start_ms, Some(1700000000000));
    assert_eq!(req.end_ms, Some(1700000600000));
    assert_eq!(req.limit, Some(20));
    assert_eq!(
        req.lookback_minutes, None,
        "显式时间窗口存在时不下发 lookbackMinutes（避免语义冲突）"
    );

    // 仅给起点（endMs 缺省）：同样视为显式窗口
    let result = tool
        .execute(json!({ "sourceCode": "trace-a", "startMs": 1700000000000u64 }))
        .await;
    assert!(result.success, "{}", result.result);
    assert_eq!(handler.last_trace_call().1.lookback_minutes, None);

    // 空白字符串视为未提供
    let result = tool
        .execute(json!({ "sourceCode": "trace-a", "service": "  ", "operation": "", "state": "success" }))
        .await;
    assert!(result.success, "{}", result.result);
    let (_, req) = handler.last_trace_call();
    assert!(req.service.is_none() && req.operation.is_none());
    assert_eq!(req.state.as_deref(), Some("success"));
}

#[tokio::test]
async fn search_traces_rejects_invalid_state_without_touching_handler() {
    let handler = MockObservabilityHandler::with_sources(&[("trace", "trace-a")]);
    let tool = SearchTracesTool::new(handler.clone());

    for state in ["failed", "ERROR", "all ", "1"] {
        let result = tool
            .execute(json!({ "sourceCode": "trace-a", "state": state }))
            .await;
        if state.trim() == "all" {
            assert!(result.success, "{state} 裁剪后合法");
        } else {
            assert!(!result.success, "应拒绝 state = {state}");
            assert!(result.result.contains("state"), "{}", result.result);
        }
    }
    assert_eq!(
        handler.trace_calls.lock().unwrap().len(),
        1,
        "仅合法入参触达 handler"
    );
}

// ─── listMetricTags ──────────────────────────────────────────

#[tokio::test]
async fn list_metric_tags_requires_source_code_and_forwards_it() {
    let handler = MockObservabilityHandler::with_sources(&[("metric", "prod"), ("trace", "trace-a")]);
    let tool = ListMetricTagsTool::new(handler.clone());

    assert_eq!(tool.name(), "listMetricTags");
    assert_eq!(tool.parameters().len(), 1);
    assert_eq!(tool.parameters()[0].name, "sourceCode");
    assert_eq!(tool.parameters()[0].required, Some(true));

    // 未指定 → 列出指标源可用编码
    let result = tool.execute(json!({})).await;
    assert_available_codes(&result, "prod");
    assert!(handler.tags_calls.lock().unwrap().is_empty());

    // 合法编码 → 下发给 handler
    let result = tool.execute(json!({ "sourceCode": "PROD" })).await;
    assert!(result.success, "{}", result.result);
    assert_eq!(*handler.tags_calls.lock().unwrap(), vec!["prod".to_string()]);
    assert!(result.result.contains("\"service\""), "{}", result.result);
}

// ─── handler 错误透传 ────────────────────────────────────────

#[tokio::test]
async fn handler_error_message_is_passed_through_as_failure() {
    let handler = MockObservabilityHandler::failing("error: 未配置外部指标源，请先在「系统配置 → 运维配置」中添加");

    // 取清单失败 → 直接透传（不伪造可用编码）
    let result = QueryPromqlTool::new(handler.clone())
        .execute(json!({ "sourceCode": "prod", "promql": "up" }))
        .await;
    assert!(!result.success);
    assert!(result.result.contains("未配置外部指标源"), "{}", result.result);

    let result = ListMetricSourcesTool::new(handler.clone())
        .execute(json!({}))
        .await;
    assert!(!result.success);
    assert!(result.result.contains("未配置外部指标源"), "{}", result.result);

    let result = ListMetricTagsTool::new(handler)
        .execute(json!({ "sourceCode": "prod" }))
        .await;
    assert!(!result.success);
    assert!(result.result.contains("未配置外部指标源"), "{}", result.result);
}

// ─── 错误串样例（人工核对可用编码是否实际列出） ──────────────

#[tokio::test]
async fn error_sample_lists_actual_available_codes() {
    let handler = MockObservabilityHandler::with_sources(&[("metric", "default"), ("metric", "prod")]);
    let tool = QueryPromqlTool::new(handler);

    // 未指定编码的实际错误串
    let missing = tool.execute(json!({ "promql": "up" })).await;
    println!("[样例-未指定] {}", missing.result);
    assert!(missing.result.contains("可用编码：default, prod"), "{}", missing.result);
    assert!(missing.result.contains("未指定指标源编码"), "{}", missing.result);

    // 编码不存在的实际错误串
    let unknown = tool
        .execute(json!({ "sourceCode": "staging", "promql": "up" }))
        .await;
    println!("[样例-不存在] {}", unknown.result);
    assert!(unknown.result.contains("可用编码：default, prod"), "{}", unknown.result);
    assert!(unknown.result.contains("未找到编码为 staging"), "{}", unknown.result);
}