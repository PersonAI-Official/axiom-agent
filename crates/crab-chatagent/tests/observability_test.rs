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

use crab_chatagent::handler::ops::{OpsObsSourceSaveDto, OpsObsSourceVo};
use crab_chatagent::handler::{OpsObservabilityHandler, OpsTraceQueryReq};
use crab_chatagent::tools::{
    build_tool_categories, get_tool_categories_metadata, CreateMetricSourceTool,
    CreateTraceSourceTool, ListMetricSourcesTool, ListMetricTagsTool, ListTraceSourcesTool,
    QueryPromqlTool, QueryTraceByIdTool, SearchTracesTool, ToolBuildContext, UpdateMetricSourceTool,
    UpdateTraceSourceTool,
};
use crab_chatagent::UsageLevel;
use crab_chatmodel::{FunctionTool, FunctionToolResult};
use crab_reactmodel::ToolPermissionType;
use serde_json::{json, Value};

/// 「可观测」分类的六个工具名（清单在前，便于提示词先给编码）
const OBS_TOOL_NAMES: [&str; 10] = [
    "listMetricSources",
    "listTraceSources",
    "queryPromql",
    "queryTraceById",
    "searchTraces",
    "listMetricTags",
    // task-86：自然语言写入（改状态，默认每次询问）
    "createMetricSource",
    "updateMetricSource",
    "createTraceSource",
    "updateTraceSource",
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
    /// 每次 save_source 的入参（kind + DTO）
    save_calls: Mutex<Vec<(String, OpsObsSourceSaveDto)>>,
    /// 已成功写入的源（save_source 成功时追加/替换）——供清单读回，模拟「创建后 listXxxSources 读得到」
    saved: Mutex<Vec<OpsObsSourceVo>>,
    /// `Some(消息)` 时 save_source 返回该错误（模拟「编码已存在」等）
    save_error: Option<String>,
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
            None => {
                // 已保存的源也要能被清单读到（模拟「创建/修改后 listXxxSources 读得到」）
                let mut rows: Vec<OpsObsSourceVo> = self
                    .sources
                    .iter()
                    .filter(|s| s.kind == kind)
                    .cloned()
                    .collect();
                rows.extend(
                    self.saved
                        .lock()
                        .unwrap()
                        .iter()
                        .filter(|s| s.kind == kind)
                        .cloned(),
                );
                Ok(rows)
            }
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

    /// 记录写入入参；`save_error` 优先（模拟后端拒绝），否则回读一份「已落库」VO
    fn save_source(&self, kind: &str, req: OpsObsSourceSaveDto) -> Result<OpsObsSourceVo, String> {
        // 先记账：请求确实到达了处理器（即使后端随后拒绝）
        self.save_calls
            .lock()
            .unwrap()
            .push((kind.to_string(), req.clone()));
        if let Some(message) = &self.save_error {
            return Err(message.clone());
        }
        if let Some(message) = &self.fail {
            return Err(message.clone());
        }
        let code = req.code.clone();
        let vo = OpsObsSourceVo {
            code: code.clone(),
            kind: kind.to_string(),
            name: req.name.clone().unwrap_or_else(|| format!("源 {code}")),
            tags: req.tags.clone().unwrap_or_default(),
            api_type: req
                .api_type
                .clone()
                .unwrap_or_else(|| if kind == "trace" { "jaeger" } else { "prometheus" }.to_string()),
            base_url: req.base_url.clone().unwrap_or_default(),
            remark: req.remark.clone().unwrap_or_default(),
        };
        // 写入成功 → 清单可读（update 时按 code 替换，create 时追加）
        let mut saved = self.saved.lock().unwrap();
        match saved.iter_mut().find(|s| s.code == vo.code && s.kind == vo.kind) {
            Some(existing) => *existing = vo.clone(),
            None => saved.push(vo.clone()),
        }
        Ok(vo)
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
    assert!(desc.contains("limit 默认 15、上限 100"), "{desc}");
    // task-67：默认时间窗口必须写明（30 分钟）+ 空结果不等于没有链路
    // （原断言「回看（默认 30 分钟）」随本次文案强化而同步——有意变更）
    assert!(desc.contains("默认只查最近 30 分钟"), "{desc}");
    assert!(
        desc.contains("要查更早的链路必须显式传更大的 lookbackMinutes 或 startMs/endMs"),
        "{desc}"
    );
    assert!(
        desc.contains("空结果只表示该窗口内没有链路，不等于该源没有链路"),
        "{desc}"
    );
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

// ─── task-86：自然语言创建 / 修改指标源与链路源 ──────────────

fn save_call_count(handler: &MockObservabilityHandler) -> usize {
    handler.save_calls.lock().unwrap().len()
}

fn last_save_call(handler: &MockObservabilityHandler) -> (String, OpsObsSourceSaveDto) {
    handler
        .save_calls
        .lock()
        .unwrap()
        .last()
        .cloned()
        .expect("save_source 未被调用")
}

/// 用例①：非标准 apiType 显式报错、**列出支持集合**，且校验失败不触达写入
#[tokio::test]
async fn create_metric_source_rejects_non_standard_api_type() {
    for bad in ["custom", "poseidon", "native", "jaeger", "Prometheus-2"] {
        let handler = MockObservabilityHandler::empty();
        let tool = CreateMetricSourceTool::new(handler.clone());
        let result = tool
            .execute(json!({ "code": "m1", "baseUrl": "http://127.0.0.1:9090", "apiType": bad }))
            .await;
        assert!(!result.success, "apiType={bad} 必须被拒");
        assert!(
            result.result.contains("参数 apiType 只接受标准协议"),
            "{}",
            result.result
        );
        // 支持集合必须列出（指标 prometheus / 链路 jaeger）
        assert!(
            result.result.contains("prometheus") && result.result.contains("jaeger"),
            "错误文案必须列出支持集合：{}",
            result.result
        );
        assert_eq!(save_call_count(&handler), 0, "apiType={bad} 校验失败不得落库");
    }
}

/// 用例①（链路侧）：链路源只接受 jaeger
#[tokio::test]
async fn create_trace_source_rejects_non_standard_api_type() {
    for bad in ["prometheus", "zipkin", "custom"] {
        let handler = MockObservabilityHandler::empty();
        let tool = CreateTraceSourceTool::new(handler.clone());
        let result = tool
            .execute(json!({ "code": "t1", "baseUrl": "http://127.0.0.1:16686", "apiType": bad }))
            .await;
        assert!(!result.success, "apiType={bad} 必须被拒");
        assert!(
            result.result.contains("参数 apiType 只接受标准协议"),
            "{}",
            result.result
        );
        assert_eq!(save_call_count(&handler), 0);
    }
    // 反向守卫：标准协议通过
    let handler = MockObservabilityHandler::empty();
    let tool = CreateTraceSourceTool::new(handler.clone());
    let ok = tool
        .execute(json!({ "code": "t1", "baseUrl": "http://127.0.0.1:16686", "apiType": "Jaeger" }))
        .await;
    assert!(ok.success, "{}", ok.result);
    assert_eq!(last_save_call(&handler).1.api_type.as_deref(), Some("jaeger"));
}

/// 用例③：缺必填字段时错误**点名该字段**（中文），且不触达写入
#[tokio::test]
async fn create_source_missing_required_fields_name_the_field() {
    let handler = MockObservabilityHandler::empty();
    let tool = CreateMetricSourceTool::new(handler.clone());

    let no_code = tool.execute(json!({ "baseUrl": "http://127.0.0.1:9090" })).await;
    assert!(!no_code.success);
    assert!(no_code.result.contains("参数 code 必填"), "{}", no_code.result);

    let no_url = tool.execute(json!({ "code": "m1" })).await;
    assert!(!no_url.success);
    assert!(
        no_url.result.contains("参数 baseUrl 必填"),
        "{}",
        no_url.result
    );

    // code 类型不符同样点名该字段（不静默按缺省处理）
    let wrong_type = tool.execute(json!({ "code": 123, "baseUrl": "http://x" })).await;
    assert!(!wrong_type.success);
    assert!(
        wrong_type.result.contains("参数 code 必填"),
        "{}",
        wrong_type.result
    );
    assert_eq!(save_call_count(&handler), 0);
}

/// 用例③（反向守卫）：update 只要求 code，其余字段可缺省（未提供 = 保持原值）
#[tokio::test]
async fn update_source_requires_only_code_and_passes_only_provided_fields() {
    let handler = MockObservabilityHandler::with_sources(&[("metric", "metric-a")]);
    let tool = UpdateMetricSourceTool::new(handler.clone());
    let result = tool
        .execute(json!({ "code": "metric-a", "name": "新名称" }))
        .await;
    assert!(result.success, "{}", result.result);
    let (kind, dto) = last_save_call(&handler);
    assert_eq!(kind, "metric");
    assert!(dto.update, "updateXxxSource 必须标记 update=true");
    assert_eq!(dto.code, "metric-a");
    assert_eq!(dto.name.as_deref(), Some("新名称"));
    // 未提供字段一律 None（由 handler 侧 read-modify-write 保持原值）
    assert!(dto.base_url.is_none());
    assert!(dto.token.is_none(), "不传 token = 保持原 token");
    assert!(dto.series_path.is_none());
    assert!(dto.allow_intranet.is_none());
}

/// 用例②：code 重复 → 明确报错（透传后端「编码已存在」），不得静默覆盖
#[tokio::test]
async fn duplicate_code_is_rejected_and_not_overwritten() {
    let handler = Arc::new(MockObservabilityHandler {
        save_error: Some("编码已存在：dup-code".to_string()),
        ..Default::default()
    });
    let tool = CreateMetricSourceTool::new(handler.clone());
    let result = tool
        .execute(json!({ "code": "dup-code", "baseUrl": "http://127.0.0.1:9090" }))
        .await;
    assert!(!result.success);
    assert!(
        result.result.contains("编码已存在：dup-code"),
        "{}",
        result.result
    );
    assert_eq!(save_call_count(&handler), 1, "请求应到达后端由其唯一性判定");
}

/// 用例④（契约层）：创建成功后 `listMetricSources` 能读到该源；update 后读到更新值
#[tokio::test]
async fn created_and_updated_source_is_readable_via_list_tool() {
    let handler = MockObservabilityHandler::empty();
    let create = CreateMetricSourceTool::new(handler.clone());
    let result = create
        .execute(json!({ "code": "m-new", "baseUrl": "http://127.0.0.1:9090", "name": "新指标源" }))
        .await;
    assert!(result.success, "{}", result.result);
    // 回读结果与 listMetricSources 同形（且创建提示可执行）
    assert!(result.result.contains("m-new"), "{}", result.result);

    let list = ListMetricSourcesTool::new(handler.clone());
    let listed = list.execute(json!({})).await;
    assert!(listed.success, "{}", listed.result);
    assert!(listed.result.contains("m-new"), "创建后清单应读得到：{}", listed.result);

    let update = UpdateMetricSourceTool::new(handler.clone());
    let renamed = update
        .execute(json!({ "code": "m-new", "name": "改名后" }))
        .await;
    assert!(renamed.success, "{}", renamed.result);
    let listed = list.execute(json!({})).await;
    assert!(listed.result.contains("改名后"), "修改后清单应读到新值：{}", listed.result);
    // 链路源同理（tool 一致性）
    let create_trace = CreateTraceSourceTool::new(handler.clone());
    let created_trace = create_trace
        .execute(json!({ "code": "t-new", "baseUrl": "http://127.0.0.1:16686" }))
        .await;
    assert!(created_trace.success, "{}", created_trace.result);
    let list_trace = ListTraceSourcesTool::new(handler.clone());
    let listed_trace = list_trace.execute(json!({})).await;
    assert!(listed_trace.result.contains("t-new"), "{}", listed_trace.result);
    // 链路源修改同样走 update 分支
    let update_trace = UpdateTraceSourceTool::new(handler.clone());
    let renamed_trace = update_trace
        .execute(json!({ "code": "t-new", "remark": "链路改名备注" }))
        .await;
    assert!(renamed_trace.success, "{}", renamed_trace.result);
    let listed_trace = list_trace.execute(json!({})).await;
    assert!(
        listed_trace.result.contains("链路改名备注"),
        "{}",
        listed_trace.result
    );
}

/// 用例⑤：密钥明文**绝不出现在工具结果**（成功路径），但会传往后端落库路径
#[tokio::test]
async fn token_plaintext_never_appears_in_tool_output() {
    const SECRET: &str = "sk-live-PLAINTEXT-DEADBEEF-1234";
    let handler = MockObservabilityHandler::empty();
    let tool = CreateMetricSourceTool::new(handler.clone());
    let result = tool
        .execute(json!({
            "code": "m-secret",
            "baseUrl": "http://127.0.0.1:9090",
            "authScheme": "bearer",
            "token": SECRET
        }))
        .await;
    assert!(result.success, "{}", result.result);
    assert!(
        !result.result.contains(SECRET),
        "工具结果不得含密钥明文：{}",
        result.result
    );
    assert!(!result.result.contains("token"), "{}", result.result);
    // 但明文确实交给后端（加密落库由后端承担）
    assert_eq!(last_save_call(&handler).1.token.as_deref(), Some(SECRET));
}

/// 安全守卫（task-89）：`${...}` 占位符**被接受**（存占位符本身、查询前即时解析），
/// 且工具结果绝不回显该引用值；后端未登记时的报错由后端给出（点名占位符）
#[tokio::test]
async fn placeholder_token_is_accepted_and_never_echoed() {
    let handler = MockObservabilityHandler::empty();
    let tool = CreateMetricSourceTool::new(handler.clone());
    let result = tool
        .execute(json!({
            "code": "m-ph",
            "baseUrl": "http://127.0.0.1:9090",
            "token": "${secret_auth}-SHOULD-NOT-ECHO"
        }))
        .await;
    assert!(result.success, "占位符写法必须被接受：{}", result.result);
    assert!(
        !result.result.contains("SHOULD-NOT-ECHO"),
        "工具结果不得回显 token：{}",
        result.result
    );
    // 原样交给后端（存占位符本身；解析发生在查询前，且未登记时后端报错点名占位符）
    assert_eq!(
        last_save_call(&handler).1.token.as_deref(),
        Some("${secret_auth}-SHOULD-NOT-ECHO")
    );

    // 后端拒绝未登记的占位符时：透传错误文案、不回显命中值
    let handler = Arc::new(MockObservabilityHandler {
        save_error: Some("密钥占位符 ${missing_one} 未在密钥管理中登记，请先在 设置-密钥管理 中添加".to_string()),
        ..Default::default()
    });
    let tool = UpdateTraceSourceTool::new(handler.clone());
    let failed = tool
        .execute(json!({ "code": "t1", "token": "${missing_one}" }))
        .await;
    assert!(!failed.success);
    assert!(
        failed.result.contains("密钥占位符 ${missing_one} 未在密钥管理中登记"),
        "错误应点名占位符：{}",
        failed.result
    );
}

/// 类型不符（tags / allowIntranet）显式报错点名类型，不静默缺省
#[tokio::test]
async fn write_source_rejects_wrong_typed_optionals() {
    let cases: Vec<(&str, Value, &str)> = vec![
        ("tags", json!("prod"), "参数 tags 必须是字符串数组"),
        ("tags", json!([1, 2]), "参数 tags 必须是字符串数组"),
        ("allowIntranet", json!("true"), "参数 allowIntranet 必须是布尔值"),
        ("allowIntranet", json!(1), "参数 allowIntranet 必须是布尔值"),
        ("baseUrl", json!(9090), "参数 baseUrl 必须"),
    ];
    for (key, bad, expect) in cases {
        let handler = MockObservabilityHandler::empty();
        let tool = CreateTraceSourceTool::new(handler.clone());
        let mut args = json!({ "code": "t1", "baseUrl": "http://127.0.0.1:16686" });
        args[key] = bad;
        let result = tool.execute(args).await;
        assert!(!result.success, "{key} 类型不符必须失败");
        assert!(
            result.result.contains(expect),
            "{key} 文案应含「{expect}」，实际：{}",
            result.result
        );
        assert_eq!(save_call_count(&handler), 0);
    }
}

/// 注册：4 个写工具落在「可观测」分类（高级模式），基础模式不注册
#[tokio::test]
async fn write_tools_are_registered_in_observability_category() {
    let handler = MockObservabilityHandler::with_sources(&[("metric", "metric-a")]);
    let ctx = context_with(Some(handler.clone()), UsageLevel::Advanced);
    let names = category_tool_names(&ctx, "observability");
    for name in [
        "createMetricSource",
        "updateMetricSource",
        "createTraceSource",
        "updateTraceSource",
    ] {
        assert!(names.contains(&name.to_string()), "缺少写工具 {name}：{names:?}");
    }
    // 分类元数据也列出写工具（权限面板据此渲染、可逐工具配置权限）
    let meta = get_tool_categories_metadata()
        .into_iter()
        .find(|c| c.category_id == "observability")
        .expect("缺少 observability 分类元数据");
    for name in [
        "createMetricSource",
        "updateMetricSource",
        "createTraceSource",
        "updateTraceSource",
    ] {
        assert!(
            meta.tools.iter().any(|t| t.name == name),
            "分类元数据缺少 {name}"
        );
    }
    // 基础模式不注册（写工具仅在高级可观测分类内）
    let basic = context_with(Some(handler), UsageLevel::Basic);
    let basic_names = category_tool_names(&basic, "observability");
    assert!(
        !basic_names.contains(&"createMetricSource".to_string()),
        "{basic_names:?}"
    );
}
