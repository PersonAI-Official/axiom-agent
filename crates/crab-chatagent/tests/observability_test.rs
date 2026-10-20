//! 「可观测」分类（category_id = `observability`）工具契约测试
//!
//! 覆盖工具层（LLM 入参 → handler 调用）：四个工具名与分类归属、参数校验、
//! 取值范围兜底（limit 上限、lookback 默认值）、handler 报错透传、
//! 权限过滤与使用等级门控、以及全量工具名唯一性。
//! 真实的 Prometheus / Trace 后端查询由 src-tauri 侧 handler 测试覆盖。

mod common;

use std::sync::{Arc, Mutex};

use crab_chatagent::handler::{OpsObservabilityHandler, OpsTraceQueryReq};
use crab_chatagent::tools::{
    build_tool_categories, get_tool_categories_metadata, ListMetricTagsTool, QueryPromqlTool,
    QueryTraceByIdTool, SearchTracesTool, ToolBuildContext,
};
use crab_chatagent::UsageLevel;
use crab_chatmodel::{FunctionTool, FunctionToolResult};
use crab_reactmodel::ToolPermissionType;
use serde_json::{json, Value};

/// `query_metrics` 实际收到的入参：(promql, range_minutes, step_secs, limit)
type MetricsCall = (String, Option<u64>, Option<u64>, Option<usize>);

/// 记录入参并返回固定结果的 mock 可观测处理器
#[derive(Default)]
struct MockObservabilityHandler {
    /// 每次 query_metrics 的入参
    metrics_calls: Mutex<Vec<MetricsCall>>,
    /// query_traces 实际收到的查询条件
    trace_calls: Mutex<Vec<OpsTraceQueryReq>>,
    /// list_metric_tags 调用次数
    tags_calls: Mutex<u32>,
    /// `Some(消息)` 时全部查询返回该错误（模拟「未配置数据源」）
    fail: Option<String>,
}

impl MockObservabilityHandler {
    fn ok() -> Arc<Self> {
        Arc::new(Self::default())
    }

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

    fn last_trace_call(&self) -> OpsTraceQueryReq {
        self.trace_calls
            .lock()
            .unwrap()
            .last()
            .cloned()
            .expect("query_traces 未被调用")
    }
}

impl OpsObservabilityHandler for MockObservabilityHandler {
    fn query_metrics(
        &self,
        promql: &str,
        range_minutes: Option<u64>,
        step_secs: Option<u64>,
        limit: Option<usize>,
    ) -> Result<Value, String> {
        self.metrics_calls.lock().unwrap().push((
            promql.to_string(),
            range_minutes,
            step_secs,
            limit,
        ));
        match &self.fail {
            Some(message) => Err(message.clone()),
            None => Ok(json!({
                "series": [{ "metric": { "__name__": "up" }, "values": [[1700000000000u64, "1"]] }]
            })),
        }
    }

    fn query_traces(&self, req: &OpsTraceQueryReq) -> Result<Value, String> {
        self.trace_calls.lock().unwrap().push(req.clone());
        match &self.fail {
            Some(message) => Err(message.clone()),
            None => Ok(json!({ "total": 1, "traces": [{ "traceId": "4d1f0a", "service": "order" }] })),
        }
    }

    fn list_metric_tags(&self) -> Result<Value, String> {
        *self.tags_calls.lock().unwrap() += 1;
        match &self.fail {
            Some(message) => Err(message.clone()),
            None => Ok(json!({ "tags": ["service", "instance"] })),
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

// ─── 分类注册与元数据 ─────────────────────────────────────────

#[test]
fn metadata_registers_observability_category_with_the_four_tool_names() {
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
        vec!["queryPromql", "queryTraceById", "searchTraces", "listMetricTags"]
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

    // 工具名全局唯一（既有 100+ 工具 + 本次新增四个）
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
    let handler = MockObservabilityHandler::ok();

    // 高级 + handler：注册
    assert_eq!(
        category_tool_names(
            &context_with(Some(handler.clone()), UsageLevel::Advanced),
            "observability"
        ),
        vec!["queryPromql", "queryTraceById", "searchTraces", "listMetricTags"]
    );

    // 中级（低于高级）：不注册
    assert!(
        category_tool_names(&context_with(Some(handler.clone()), UsageLevel::Intermediate), "observability")
            .is_empty()
    );

    // handler 缺失：不注册
    assert!(category_tool_names(&context_with(None, UsageLevel::Advanced), "observability").is_empty());
}

#[test]
fn observability_tool_names_do_not_collide_with_existing_categories() {
    let handler = MockObservabilityHandler::ok();
    let ctx = context_with(Some(handler), UsageLevel::Advanced);
    let names = all_tool_names(&ctx);

    let mut unique = names.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), names.len(), "构建出的工具名必须唯一：{names:?}");

    for name in ["queryPromql", "queryTraceById", "searchTraces", "listMetricTags"] {
        assert_eq!(
            names.iter().filter(|n| n.as_str() == name).count(),
            1,
            "{name} 应恰好出现一次"
        );
        // 四个工具名只能归属 observability 分类，不得被其它分类重复占用
        let owners: Vec<String> = build_tool_categories(&ctx)
            .into_iter()
            .filter(|c| c.tools.iter().any(|t| t.tool_name == name))
            .map(|c| c.category_id)
            .collect();
        assert_eq!(owners, vec!["observability".to_string()], "{name} 归属：{owners:?}");
    }
}

#[test]
fn permission_deny_filters_observability_tools_and_hides_category() {
    use std::collections::HashMap;

    let handler = MockObservabilityHandler::ok();

    // 单个工具 DENY：该工具从分类中消失，其余保留
    let mut ctx = context_with(Some(handler.clone()), UsageLevel::Advanced);
    ctx.permission_map
        .insert("queryPromql".to_string(), ToolPermissionType::No);
    let names = category_tool_names(&ctx, "observability");
    assert_eq!(names, vec!["queryTraceById", "searchTraces", "listMetricTags"]);

    // 四个工具全部 DENY：空分类被兜底隐藏
    let denied: HashMap<String, ToolPermissionType> = ["queryPromql", "queryTraceById", "searchTraces", "listMetricTags"]
        .iter()
        .map(|n| (n.to_string(), ToolPermissionType::No))
        .collect();
    let mut ctx = context_with(Some(handler), UsageLevel::Advanced);
    ctx.permission_map = denied;
    assert!(category_tool_names(&ctx, "observability").is_empty());
}

// ─── queryPromql ─────────────────────────────────────────────

#[tokio::test]
async fn query_promql_forwards_expression_and_optional_ranges() {
    let handler = MockObservabilityHandler::ok();
    let tool = QueryPromqlTool::new(handler.clone());

    assert_eq!(tool.name(), "queryPromql");
    let params = tool.parameters();
    assert_eq!(params.len(), 4);
    assert_eq!(params[0].name, "promql");
    assert_eq!(params[0].required, Some(true));
    assert_eq!(params[1].name, "rangeMinutes");
    assert_eq!(params[2].name, "stepSecs");
    assert_eq!(params[3].name, "limit");
    assert!(tool.description().contains("即时查询"));

    // 仅传 promql：其余按未提供下发（即时查询）
    let result = tool.execute(json!({ "promql": "up" })).await;
    assert!(result.success, "{}", result.result);
    assert!(result.result.contains("\"up\""), "{}", result.result);
    assert_eq!(
        handler.last_metrics_call(),
        ("up".to_string(), None, None, None)
    );

    // 全参下发
    let result = tool
        .execute(json!({ "promql": "up", "rangeMinutes": 30, "stepSecs": 15, "limit": 5 }))
        .await;
    assert!(result.success, "{}", result.result);
    assert_eq!(
        handler.last_metrics_call(),
        ("up".to_string(), Some(30), Some(15), Some(5))
    );
}

#[tokio::test]
async fn query_promql_rejects_missing_or_blank_expression() {
    let handler = MockObservabilityHandler::ok();
    let tool = QueryPromqlTool::new(handler.clone());

    for arguments in [json!({}), json!({ "promql": "" }), json!({ "promql": "   " })] {
        let result: FunctionToolResult = tool.execute(arguments.clone()).await;
        assert!(!result.success, "应拒绝：{arguments}");
        assert!(result.result.contains("promql"), "{}", result.result);
    }
    assert!(
        handler.metrics_calls.lock().unwrap().is_empty(),
        "非法入参不得触达 handler"
    );
}

// ─── queryTraceById ──────────────────────────────────────────

#[tokio::test]
async fn query_trace_by_id_requires_trace_id_and_sets_only_trace_id() {
    let handler = MockObservabilityHandler::ok();
    let tool = QueryTraceByIdTool::new(handler.clone());

    assert_eq!(tool.name(), "queryTraceById");
    let params = tool.parameters();
    assert_eq!(params.len(), 1);
    assert_eq!(params[0].name, "traceId");
    assert_eq!(params[0].required, Some(true));

    let result = tool.execute(json!({ "traceId": "4d1f0a" })).await;
    assert!(result.success, "{}", result.result);
    assert!(result.result.contains("4d1f0a"), "{}", result.result);

    let req = handler.last_trace_call();
    assert_eq!(req.trace_id.as_deref(), Some("4d1f0a"));
    assert!(req.service.is_none() && req.operation.is_none() && req.limit.is_none());

    for arguments in [json!({}), json!({ "traceId": "  " })] {
        let result = tool.execute(arguments).await;
        assert!(!result.success);
    }
    assert_eq!(handler.trace_calls.lock().unwrap().len(), 1, "仅合法入参触达 handler");
}

// ─── searchTraces ────────────────────────────────────────────

#[tokio::test]
async fn search_traces_applies_default_lookback_and_limit() {
    let handler = MockObservabilityHandler::ok();
    let tool = SearchTracesTool::new(handler.clone());

    assert_eq!(tool.name(), "searchTraces");
    assert!(tool.description().contains("时间范围"));
    assert!(tool.description().contains("lookbackMinutes"));
    assert_eq!(tool.parameters().len(), 8);

    let result = tool.execute(json!({})).await;
    assert!(result.success, "{}", result.result);

    let req = handler.last_trace_call();
    assert_eq!(req.trace_id, None);
    assert_eq!(req.lookback_minutes, Some(30), "缺省回看 30 分钟");
    assert_eq!(req.limit, Some(15), "缺省返回 15 条");
    assert!(req.start_ms.is_none() && req.end_ms.is_none());

    // limit 超上限被收敛到 100；lookbackMinutes 传入即生效
    let result = tool
        .execute(json!({ "limit": 500, "lookbackMinutes": 120 }))
        .await;
    assert!(result.success, "{}", result.result);
    let req = handler.last_trace_call();
    assert_eq!(req.limit, Some(100));
    assert_eq!(req.lookback_minutes, Some(120));
}

#[tokio::test]
async fn search_traces_forwards_filters_and_time_range() {
    let handler = MockObservabilityHandler::ok();
    let tool = SearchTracesTool::new(handler.clone());

    let result = tool
        .execute(json!({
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

    let req = handler.last_trace_call();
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
    let result = tool.execute(json!({ "startMs": 1700000000000u64 })).await;
    assert!(result.success, "{}", result.result);
    assert_eq!(handler.last_trace_call().lookback_minutes, None);

    // 空白字符串视为未提供
    let result = tool
        .execute(json!({ "service": "  ", "operation": "", "state": "success" }))
        .await;
    assert!(result.success, "{}", result.result);
    let req = handler.last_trace_call();
    assert!(req.service.is_none() && req.operation.is_none());
    assert_eq!(req.state.as_deref(), Some("success"));
}

#[tokio::test]
async fn search_traces_rejects_invalid_state_without_touching_handler() {
    let handler = MockObservabilityHandler::ok();
    let tool = SearchTracesTool::new(handler.clone());

    for state in ["failed", "ERROR", "all ", "1"] {
        let result = tool.execute(json!({ "state": state })).await;
        // 注意："all " 两端空白会被裁剪成合法值，故单独断言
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
async fn list_metric_tags_takes_no_parameters_and_returns_handler_payload() {
    let handler = MockObservabilityHandler::ok();
    let tool = ListMetricTagsTool::new(handler.clone());

    assert_eq!(tool.name(), "listMetricTags");
    assert!(tool.parameters().is_empty());

    let result = tool.execute(json!({})).await;
    assert!(result.success, "{}", result.result);
    assert!(result.result.contains("\"service\""), "{}", result.result);
    assert_eq!(*handler.tags_calls.lock().unwrap(), 1);
}

// ─── 错误透传 ────────────────────────────────────────────────

#[tokio::test]
async fn handler_error_message_is_passed_through_as_failure() {
    let handler = MockObservabilityHandler::failing("error: 未配置外部指标源，请先在「系统配置 → 运维配置」中添加");
    let tool = QueryPromqlTool::new(handler.clone());

    let result = tool.execute(json!({ "promql": "up" })).await;
    assert!(!result.success);
    assert!(result.result.contains("未配置外部指标源"), "{}", result.result);

    let trace_tool = QueryTraceByIdTool::new(handler.clone());
    let result = trace_tool.execute(json!({ "traceId": "4d1f0a" })).await;
    assert!(!result.success);
    assert!(result.result.contains("未配置外部指标源"), "{}", result.result);

    let tags_tool = ListMetricTagsTool::new(handler);
    let result = tags_tool.execute(json!({})).await;
    assert!(!result.success);
    assert!(result.result.contains("未配置外部指标源"), "{}", result.result);
}