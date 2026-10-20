//! 可观测 handler（运维模式 · 高级可观测工具分类的数据依赖）
//!
//! 实现 crab-chatagent `handler::ops::OpsObservabilityHandler`：
//! - `list_sources`     指标源 / 链路源清单（**不含 token**，供 listMetricSources / listTraceSources）
//! - `query_metrics`    PromQL 指标查询（按 `source_code` 指定源，复用 `ops_metric_query` 同一套 Provider）
//! - `query_traces`     链路查询（按 `source_code` 指定源；标准 Jaeger HTTP API：TraceID 精确查询 / 条件 + 时间范围过滤）
//! - `list_metric_tags` 指定指标源标签深钻（缓存按源编码分开存且带 30 分钟 TTL，命中新鲜缓存直接返回，
//!   过期/缺失时触发一次刷新；原生 Prometheus 走标准 labels 接口，业务封装（custom）源从一次真实查询
//!   响应的序列标签聚合，两条路径共用同一缓存）
//!
//! 数据源为「系统配置 → 运维配置」中保存的可观测源清单（多源，按编码指定）；全部只读，
//! 未配置/编码不存在/查询失败时返回 `Err`，由工具层转为 failure 供智能体解释原因。
//! **不做默认源静默回退**：编码为空一律拒绝（工具层已做可用编码校验）。
//! 同步签名经 [`super::block_on_async`] 桥接异步 HTTP 查询。

use std::sync::Arc;

use crab_chatagent::handler::ops::OpsObsSourceVo;
use crab_chatagent::handler::{OpsObservabilityHandler, OpsTraceQueryReq};
use serde_json::Value;

use super::block_on_async;
use super::shared::OpsSharedDeps;
use crate::commands::ops::{
    query_metric_series, query_traces_json, read_metric_tags_cache, refresh_metric_tags,
    OpsTraceSearchParams, OBS_SOURCE_KIND_METRIC, OBS_SOURCE_KIND_TRACE,
};

/// queryMetrics 缺省返回序列数上限（智能体上下文友好）
const DEFAULT_SERIES_LIMIT: usize = 20;
/// queryMetrics 序列数上限（工具层契约：实现方按 100 截断）
const MAX_SERIES_LIMIT: usize = 100;

// ─── 可观测 handler ──────────────────────────────────────────

pub struct TauriOpsObservabilityHandler {
    deps: Arc<OpsSharedDeps>,
}

impl TauriOpsObservabilityHandler {
    pub fn new(deps: Arc<OpsSharedDeps>) -> Self {
        Self { deps }
    }
}

/// 归一源类型：metric / trace（兼容历史 metrics / tracing）
fn normalize_source_kind(kind: &str) -> Result<&'static str, String> {
    match kind.trim().to_ascii_lowercase().as_str() {
        OBS_SOURCE_KIND_METRIC | "metrics" => Ok(OBS_SOURCE_KIND_METRIC),
        OBS_SOURCE_KIND_TRACE | "tracing" => Ok(OBS_SOURCE_KIND_TRACE),
        other => Err(format!(
            "不支持的源类型：{other}（仅支持 metric / trace）"
        )),
    }
}

/// handler 侧兜底：编码为空一律拒绝，**不静默回退默认源**（工具层已校验并提示可用编码）
fn require_source_code(raw: &str, label: &str, list_tool: &str) -> Result<String, String> {
    let code = raw.trim();
    if code.is_empty() {
        return Err(format!(
            "未指定{label}编码（sourceCode 必填，不回退默认源）：请先调用 {list_tool} 获取可用编码"
        ));
    }
    Ok(code.to_string())
}

/// 源记录 → 清单简要 VO（**不含 token/凭据**：仅编码 / 类型 / 名称 / 标签 / API 形态 / 地址 / 备注）
fn po_to_brief(po: &crab_storage::ObsSourcePo) -> OpsObsSourceVo {
    OpsObsSourceVo {
        code: po.code.clone(),
        kind: po.kind.clone(),
        name: po.name.clone(),
        tags: po
            .tags
            .split(',')
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect(),
        api_type: po.api_type.clone(),
        base_url: po.base_url.clone(),
        remark: po.remark.clone(),
    }
}

impl OpsObservabilityHandler for TauriOpsObservabilityHandler {
    fn list_sources(&self, kind: &str) -> Result<Vec<OpsObsSourceVo>, String> {
        let mapper = self.deps.obs_source_mapper.clone();
        let kind = normalize_source_kind(kind)?;
        let rows = block_on_async(async move {
            mapper
                .select_all(Some(kind))
                .await
                .map_err(|e| e.to_string())
        })?;
        Ok(rows.iter().map(po_to_brief).collect())
    }

    fn query_metrics(
        &self,
        source_code: &str,
        promql: &str,
        range_minutes: Option<u64>,
        step_secs: Option<u64>,
        limit: Option<usize>,
    ) -> Result<Value, String> {
        let source_code = require_source_code(source_code, "指标源", "listMetricSources")?;
        let mapper = self.deps.obs_source_mapper.clone();
        let data_dir = self.deps.data_dir.clone();
        let promql = promql.trim().to_string();
        // 工具层默认值 20、上限 100（控制台直连查询仍走 ops_metric_query 的「不限制」语义）
        let limit = Some(limit.unwrap_or(DEFAULT_SERIES_LIMIT).clamp(1, MAX_SERIES_LIMIT));
        // 按 sourceCode 精确取源查询（编码不存在时由底层报错，不回退默认源）
        let series = block_on_async(async move {
            query_metric_series(
                &*mapper,
                &data_dir,
                &source_code,
                &promql,
                range_minutes,
                step_secs,
                limit,
            )
            .await
        })?;
        serde_json::to_value(&series).map_err(|e| format!("指标结果序列化失败: {e}"))
    }

    fn query_traces(
        &self,
        source_code: &str,
        req: &OpsTraceQueryReq,
    ) -> Result<Value, String> {
        let source_code = require_source_code(source_code, "链路源", "listTraceSources")?;
        let mapper = self.deps.obs_source_mapper.clone();
        let data_dir = self.deps.data_dir.clone();
        let params = OpsTraceSearchParams {
            service: req.service.clone(),
            operation: req.operation.clone(),
            state: req.state.clone(),
            min_duration_ms: req.min_duration_ms,
            limit: req.limit,
            lookback_minutes: req.lookback_minutes,
            trace_id: req.trace_id.clone(),
            start_ms: req.start_ms,
            end_ms: req.end_ms,
        };
        // 按 sourceCode 精确取源查询（编码不存在时由底层报错，不回退默认源）
        block_on_async(async move {
            query_traces_json(&*mapper, &data_dir, &source_code, &params).await
        })
    }

    fn list_metric_tags(&self, source_code: &str) -> Result<Value, String> {
        let source_code = require_source_code(source_code, "指标源", "listMetricSources")?;
        let obs_mapper = self.deps.obs_source_mapper.clone();
        let cache_mapper = self.deps.system_config_mapper.clone();
        let data_dir = self.deps.data_dir.clone();
        // 缓存带 TTL（METRIC_TAG_CACHE_TTL_SECS，30 分钟）且按源编码分开存：read_metric_tags_cache
        // 对过期/缺失缓存返回 None → 此处按同一编码主动刷新，智能体不会长期读到陈旧标签
        let vo = block_on_async(async move {
            match read_metric_tags_cache(&*cache_mapper, &source_code).await {
                Some(cached) => Ok(cached),
                None => {
                    refresh_metric_tags(&*obs_mapper, &*cache_mapper, &data_dir, &source_code).await
                }
            }
        })?;
        serde_json::to_value(&vo).map_err(|e| format!("标签结果序列化失败: {e}"))
    }
}