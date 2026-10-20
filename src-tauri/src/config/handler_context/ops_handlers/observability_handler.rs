//! 可观测 handler（运维模式 · 高级可观测工具分类的数据依赖）
//!
//! 实现 crab-chatagent `handler::ops::OpsObservabilityHandler`：
//! - `query_metrics`    PromQL 指标查询（外部指标源，复用 `ops_metric_query` 同一套配置与 Provider）
//! - `query_traces`     链路查询（标准 Jaeger HTTP API：TraceID 精确查询 / 条件 + 时间范围过滤）
//! - `list_metric_tags` 指标源标签深钻（读 `system_config.opsMetricTagCache`，缓存带 30 分钟 TTL，
//!   命中新鲜缓存直接返回，过期/缺失时触发一次刷新；原生 Prometheus 走标准 labels 接口，
//!   业务封装（custom）源从一次真实查询响应的序列标签聚合，两条路径共用同一缓存）
//!
//! 数据源为「系统配置 → 运维配置」中保存的外部指标源与链路源；全部只读，
//! 未配置或查询失败时返回 `Err`，由工具层转为 failure 供智能体解释原因。
//! 同步签名经 [`super::block_on_async`] 桥接异步 HTTP 查询。

use std::sync::Arc;

use crab_chatagent::handler::{OpsObservabilityHandler, OpsTraceQueryReq};
use serde_json::Value;

use super::block_on_async;
use super::shared::OpsSharedDeps;
use crate::commands::ops::{
    query_metric_series, query_traces_json, read_metric_tags_cache, refresh_metric_tags,
    OpsTraceSearchParams,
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

impl OpsObservabilityHandler for TauriOpsObservabilityHandler {
    fn query_metrics(
        &self,
        promql: &str,
        range_minutes: Option<u64>,
        step_secs: Option<u64>,
        limit: Option<usize>,
    ) -> Result<Value, String> {
        let mapper = self.deps.system_config_mapper.clone();
        let data_dir = self.deps.data_dir.clone();
        let promql = promql.trim().to_string();
        // 工具层默认值 20、上限 100（控制台直连查询仍走 ops_metric_query 的「不限制」语义）
        let limit = Some(limit.unwrap_or(DEFAULT_SERIES_LIMIT).clamp(1, MAX_SERIES_LIMIT));
        let series = block_on_async(async move {
            query_metric_series(&*mapper, &data_dir, &promql, range_minutes, step_secs, limit).await
        })?;
        serde_json::to_value(&series).map_err(|e| format!("指标结果序列化失败: {e}"))
    }

    fn query_traces(&self, req: &OpsTraceQueryReq) -> Result<Value, String> {
        let mapper = self.deps.system_config_mapper.clone();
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
        block_on_async(async move { query_traces_json(&*mapper, &data_dir, &params).await })
    }

    fn list_metric_tags(&self) -> Result<Value, String> {
        let mapper = self.deps.system_config_mapper.clone();
        let data_dir = self.deps.data_dir.clone();
        // 缓存带 TTL（METRIC_TAG_CACHE_TTL_SECS，30 分钟）：read_metric_tags_cache 对
        // 过期/缺失缓存返回 None → 此处主动刷新，智能体不会长期读到陈旧标签
        let vo = block_on_async(async move {
            match read_metric_tags_cache(&*mapper).await {
                Some(cached) => Ok(cached),
                None => refresh_metric_tags(&*mapper, &data_dir).await,
            }
        })?;
        serde_json::to_value(&vo).map_err(|e| format!("标签结果序列化失败: {e}"))
    }
}