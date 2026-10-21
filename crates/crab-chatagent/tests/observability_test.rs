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
        .execute(json!({ "sourceCode": "trace-a", "service": "  ", "operation": "", "state": "all" }))
        .await;
    assert!(result.success, "{}", result.result);
    let (_, req) = handler.last_trace_call();
    assert!(req.service.is_none() && req.operation.is_none());
    assert_eq!(req.state.as_deref(), Some("all"));
}

#[tokio::test]
async fn search_traces_rejects_invalid_state_without_touching_handler() {
    let handler = MockObservabilityHandler::with_sources(&[("trace", "trace-a")]);
    let tool = SearchTracesTool::new(handler.clone());

    // 非法值：无法识别 / 已退役的 success 取值
    for state in ["failed", "1", "bogus", "success"] {
        let result = tool
            .execute(json!({ "sourceCode": "trace-a", "state": state }))
            .await;
        assert!(!result.success, "应拒绝 state = {state}");
        assert!(result.result.contains("state"), "{}", result.result);
    }

    // 合法值：大小写/空白归一后判定（task-61 A 的**有意行为变更**：
    // `"ERROR"` 从"参数非法"变为"放行并归一为 error"，与后端 `to_ascii_lowercase` 对齐）
    for state in ["all ", "ERROR"] {
        let result = tool
            .execute(json!({ "sourceCode": "trace-a", "state": state }))
            .await;
        assert!(result.success, "{state} 归一后合法：{}", result.result);
    }
    assert_eq!(
        handler.trace_calls.lock().unwrap().len(),
        2,
        "仅合法入参触达 handler（all / ERROR）"
    );
}

/// `state=success` 必须**明确拒绝并给替代方案**（task-54 交付 B）：
/// 真机（Jaeger v1.76.0）实测 `tags={"error":"false"}` 只匹配显式打了该标签的 span，
/// 正常链路不打 → 选「成功」得到空列表（误导，看起来像"没有链路"）。
/// Jaeger 只能按标签**正向**匹配，无法表达"非 error"，故工具侧不得再宣传 success。
#[tokio::test]
async fn search_traces_rejects_success_state_with_alternatives() {
    let handler = MockObservabilityHandler::with_sources(&[("trace", "trace-a")]);
    let tool = SearchTracesTool::new(handler.clone());

    let result = tool
        .execute(json!({ "sourceCode": "trace-a", "service": "order", "state": "success" }))
        .await;

    assert!(!result.success, "state=success 必须明确失败：{}", result.result);
    assert!(
        result.result.contains("state=success 不受支持"),
        "须点名不支持成功过滤：{}",
        result.result
    );
    assert!(
        result.result.contains("state=error"),
        "须给出替代方案（只看失败）：{}",
        result.result
    );
    assert!(
        result.result.contains("省略 state"),
        "须给出替代方案（查全部）：{}",
        result.result
    );
    assert_eq!(
        handler.trace_calls.lock().unwrap().len(),
        0,
        "拒绝时必须不触达 handler（不得静默下发 error=false）"
    );
}

/// task-61 A：`state` 归一化（`trim` + `to_ascii_lowercase`）与后端对齐。
///
/// 有意行为变更：`" Success "` / `"SUCCESS"` / `"sUcCeSs"` 从"参数非法"改为
/// 与后端一致的「不受支持 + 替代方案」；`"ERROR"` 放行并按 `error` 下发。
#[tokio::test]
async fn search_traces_normalizes_state_case_and_whitespace() {
    let handler = MockObservabilityHandler::with_sources(&[("trace", "trace-a")]);
    let tool = SearchTracesTool::new(handler.clone());

    // 大小写/空白变体的 success → 同一条"不受支持 + 替代"文案，且不触达 handler
    for raw in [" Success ", "SUCCESS", "sUcCeSs", "success"] {
        let result = tool
            .execute(json!({ "sourceCode": "trace-a", "service": "order", "state": raw }))
            .await;
        assert!(!result.success, "{raw} 必须失败：{}", result.result);
        assert!(
            result.result.contains("state=success 不受支持"),
            "{raw} 应拿到「能识别但不支持」的统一文案：{}",
            result.result
        );
        assert!(
            result.result.contains("state=error") && result.result.contains("省略 state"),
            "{raw} 须给出替代方案：{}",
            result.result
        );
        assert!(
            !result.result.contains("参数非法"),
            "{raw} 属能识别的输入，不应报笼统的参数非法：{}",
            result.result
        );
    }
    assert_eq!(
        handler.trace_calls.lock().unwrap().len(),
        0,
        "success 变体一律不得触达 handler"
    );

    // "ERROR" 放行，且下发归一化后的 "error"（与后端 to_ascii_lowercase 口径一致）
    let result = tool
        .execute(json!({ "sourceCode": "trace-a", "service": "order", "state": "ERROR" }))
        .await;
    assert!(result.success, "ERROR 应放行：{}", result.result);
    let (_, req) = handler.last_trace_call();
    assert_eq!(req.state.as_deref(), Some("error"), "下发值应已归一化为小写");

    // " All " 同理
    let result = tool
        .execute(json!({ "sourceCode": "trace-a", "service": "order", "state": " All " }))
        .await;
    assert!(result.success, "All 应放行：{}", result.result);
    assert_eq!(handler.last_trace_call().1.state.as_deref(), Some("all"));

    // 仍无法识别的值 → 仍然非法（并列出实际支持的集合）
    let result = tool
        .execute(json!({ "sourceCode": "trace-a", "service": "order", "state": "bogus" }))
        .await;
    assert!(!result.success, "bogus 应非法：{}", result.result);
    assert!(
        result.result.contains("仅支持 all / error"),
        "非法值须列出实际支持的集合：{}",
        result.result
    );
}

/// 文案锁定（task-54）：`searchTraces` 的描述必须如实写「service 必要」与
/// 「不支持按成功过滤」，且不得再出现把 `success` 当取值的措辞。
#[test]
fn search_traces_description_states_service_requirement_and_no_success_filter() {
    let handler = MockObservabilityHandler::with_sources(&[("trace", "trace-a")]);
    let tool = SearchTracesTool::new(handler);

    let desc = tool.description();
    // 既有要点逐字保留
    assert!(desc.contains("startMs/endMs 指定 Unix 毫秒时间窗口"), "{desc}");
    assert!(desc.contains("回看（默认 30 分钟）"), "{desc}");
    assert!(desc.contains("limit 默认 15、上限 100"), "{desc}");
    // A：service 是本工具的必要条件 + 指向 queryTraceById（本工具不支持按 TraceID 查）
    assert!(desc.contains("service 是本工具的必要条件"), "{desc}");
    assert!(desc.contains("queryTraceById"), "{desc}");
    // B：state 只支持 all/error
    assert!(
        desc.contains("state 仅支持 all（全部，缺省）/ error（只失败）"),
        "{desc}"
    );
    assert!(desc.contains("不支持按成功过滤"), "{desc}");
    // 反向守卫：模型可读文本里不得再出现 success 取值
    assert!(
        !desc.contains("success"),
        "描述不得再宣传 state=success：{desc}"
    );

    let params = tool.parameters();

    let service = params
        .iter()
        .find(|p| p.name == "service")
        .expect("service 参数存在");
    assert_eq!(
        service.required,
        Some(false),
        "schema 保持非必填（保持既有契约，由后端错误引导补 service）"
    );
    assert!(
        service.description.contains("必须给 service"),
        "service 说明须写明必要性：{}",
        service.description
    );
    assert!(
        !service.description.contains("可选"),
        "service 说明不得暗示可省：{}",
        service.description
    );
    assert!(
        service.description.contains("queryTraceById"),
        "service 说明须给出按 TraceID 查的正确工具：{}",
        service.description
    );

    let state = params
        .iter()
        .find(|p| p.name == "state")
        .expect("state 参数存在");
    assert!(
        state.description.contains("all（全部，缺省）/ error（只失败）"),
        "state 说明须只列 all/error：{}",
        state.description
    );
    assert!(
        state.description.contains("不支持按成功过滤"),
        "state 说明须写明不支持成功过滤：{}",
        state.description
    );
    assert!(
        !state.description.contains("success"),
        "state 说明不得再出现 success：{}",
        state.description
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
// ─── task-64：可选字段类型不符不得静默按缺省 ─────────────────
//
// 与 task-46/49（httpRequest）同一口径：字段**存在**但类型不符 → `failure` 并点名
// 「字段 + 期望类型 + 收到的类型」，且**不得派出查询**（handler 调用数 0）；
// `null` / 缺席仍按"未提供"（保持既有语义）。

/// `searchTraces`：可选字段类型不符 → 失败 + 点名 + handler 调用数 0
#[tokio::test]
async fn search_traces_rejects_wrong_typed_optionals() {
    let cases: Vec<(&str, Value, &str)> = vec![
        ("state", json!(123), "收到 数字"),
        ("state", json!(true), "收到 布尔"),
        ("service", json!(123), "收到 数字"),
        ("operation", json!(["a"]), "收到 数组"),
        ("limit", json!("50"), "收到 字符串"),
        ("startMs", json!("1700000000000"), "收到 字符串"),
        ("endMs", json!({ "a": 1 }), "收到 对象"),
        ("lookbackMinutes", json!("30"), "收到 字符串"),
        ("minDurationMs", json!(true), "收到 布尔"),
    ];

    for (key, bad_value, expect_type) in cases {
        let handler = MockObservabilityHandler::with_sources(&[("trace", "trace-a")]);
        let tool = SearchTracesTool::new(handler.clone());

        let mut args = json!({ "sourceCode": "trace-a", "service": "order" });
        args[key] = bad_value;
        let result = tool.execute(args).await;

        assert!(
            !result.success,
            "{key} 类型不符必须失败（不得静默按缺省）：{}",
            result.result
        );
        let expect_head = if key == "state" || key == "service" || key == "operation" {
            format!("参数 {key} 必须是字符串")
        } else {
            format!("参数 {key} 必须是数字")
        };
        assert!(
            result.result.contains(&expect_head),
            "{key} 须点名期望类型：{}",
            result.result
        );
        assert!(
            result.result.contains(expect_type),
            "{key} 须点名收到的类型：{}",
            result.result
        );
        assert_eq!(
            handler.query_call_count(),
            0,
            "{key} 类型不符时不得派出查询"
        );
    }
}

/// 数字字段的"是数字但非非负整数"（小数 / 负数）同样不得静默按缺省
#[tokio::test]
async fn search_traces_rejects_non_u64_numbers() {
    for (key, bad_value) in [
        ("limit", json!(1.5)),
        ("startMs", json!(-1)),
        ("lookbackMinutes", json!(2.7)),
    ] {
        let shown = bad_value.to_string();
        let handler = MockObservabilityHandler::with_sources(&[("trace", "trace-a")]);
        let tool = SearchTracesTool::new(handler.clone());

        let mut args = json!({ "sourceCode": "trace-a", "service": "order" });
        args[key] = bad_value;
        let result = tool.execute(args).await;

        assert!(!result.success, "{key}={shown} 必须失败：{}", result.result);
        assert!(
            result.result.contains(&format!("参数 {key} 必须是数字（非负整数）")),
            "{key} 须说明要求非负整数：{}",
            result.result
        );
        assert_eq!(handler.query_call_count(), 0, "{key} 不得派出查询");
    }
}

/// `queryPromql`：可选数字字段类型不符 → 失败 + 点名 + handler 调用数 0
#[tokio::test]
async fn query_promql_rejects_wrong_typed_optionals() {
    for (key, bad_value, expect_type) in [
        ("rangeMinutes", json!("15"), "收到 字符串"),
        ("stepSecs", json!(true), "收到 布尔"),
        ("limit", json!([1]), "收到 数组"),
    ] {
        let handler = MockObservabilityHandler::with_sources(&[("metric", "metric-a")]);
        let tool = QueryPromqlTool::new(handler.clone());

        let mut args = json!({ "sourceCode": "metric-a", "promql": "up" });
        args[key] = bad_value;
        let result = tool.execute(args).await;

        assert!(!result.success, "{key} 类型不符必须失败：{}", result.result);
        assert!(
            result.result.contains(&format!("参数 {key} 必须是数字")),
            "{key} 须点名期望类型：{}",
            result.result
        );
        assert!(
            result.result.contains(expect_type),
            "{key} 须点名收到的类型：{}",
            result.result
        );
        assert_eq!(handler.query_call_count(), 0, "{key} 不得派出查询");
    }
}

/// 反向守卫：**数字字面量必须通过**（`"50"` 失败 vs `50` 通过），且缺省值不变
#[tokio::test]
async fn numeric_optionals_accept_numbers_and_keep_defaults() {
    let handler = MockObservabilityHandler::with_sources(&[("trace", "trace-a")]);
    let tool = SearchTracesTool::new(handler.clone());

    // 合法数字 → 通过并原样下发
    let result = tool
        .execute(json!({
            "sourceCode": "trace-a", "service": "order",
            "limit": 50, "lookbackMinutes": 5, "minDurationMs": 800
        }))
        .await;
    assert!(result.success, "合法数字必须通过：{}", result.result);
    let (_, req) = handler.last_trace_call();
    assert_eq!(req.limit, Some(50));
    assert_eq!(req.lookback_minutes, Some(5));
    assert_eq!(req.min_duration_ms, Some(800));

    // 全部显式 null → 与缺席一致（不得变成错误），走既有缺省
    let result = tool
        .execute(json!({
            "sourceCode": "trace-a", "service": "order",
            "state": null, "operation": null, "limit": null,
            "startMs": null, "endMs": null, "lookbackMinutes": null, "minDurationMs": null
        }))
        .await;
    assert!(result.success, "显式 null 应按未提供：{}", result.result);
    let (_, req) = handler.last_trace_call();
    assert!(req.state.is_none() && req.operation.is_none() && req.min_duration_ms.is_none());
    assert!(req.start_ms.is_none() && req.end_ms.is_none());
    assert_eq!(req.limit, Some(15), "缺省 limit 应为 15");
    assert_eq!(req.lookback_minutes, Some(30), "缺省回看应为 30 分钟");
}

/// `sourceCode` 类型不符**不得**退化成误导的"未指定"（同类：task-49 的 `url` 非字符串）
#[tokio::test]
async fn source_code_wrong_type_is_not_reported_as_missing() {
    for bad_value in [json!(123), json!(true), json!(["metric-a"])] {
        let shown = bad_value.to_string();
        let handler = MockObservabilityHandler::with_sources(&[("metric", "metric-a")]);
        let tool = QueryPromqlTool::new(handler.clone());

        let mut args = json!({ "promql": "up" });
        args["sourceCode"] = bad_value;
        let result = tool.execute(args).await;

        assert!(!result.success, "sourceCode={shown} 必须失败：{}", result.result);
        assert!(
            result.result.contains("参数 sourceCode 必须是字符串"),
            "须点名类型不符：{}",
            result.result
        );
        assert!(
            !result.result.contains("未指定"),
            "不得退化成误导的「未指定」：{}",
            result.result
        );
        assert_eq!(handler.query_call_count(), 0, "sourceCode={shown} 不得派出查询");
    }

    // 缺席 / null 仍是既有的"未指定"文案（保持既有语义）
    let handler = MockObservabilityHandler::with_sources(&[("metric", "metric-a")]);
    let tool = QueryPromqlTool::new(handler.clone());
    let result = tool.execute(json!({ "promql": "up", "sourceCode": null })).await;
    assert!(!result.success);
    assert!(result.result.contains("未指定"), "{}", result.result);
}
