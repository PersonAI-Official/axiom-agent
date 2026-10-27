//! 监控告警工具模块（运维模式）
//!
//! 对应设计文档 §5.2.2，提供指标查询、集群总览与告警列表（含数据库数据源告警），全部只读。

use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde::Serialize;
use serde_json::Value;

use crate::handler::OpsMonitorHandler;
use crate::tools::{require_str, ToolBuildContext};

/// 执行器标识
const EXECUTOR_ID: &str = "opsMonitor";

/// queryMetrics 回看时长默认值（分钟）
const DEFAULT_MINUTES: u32 = 60;
/// queryMetrics 回看时长上限（分钟）
const MAX_MINUTES: u32 = 1440;

fn to_json_text<T: Serialize>(v: &T) -> String {
    serde_json::to_string_pretty(v).unwrap_or_else(|e| format!("序列化失败: {}", e))
}

// ─── queryMetrics ────────────────────────────────────────────

/// 查询服务器指标采样序列工具
pub struct QueryMetricsTool {
    handler: Arc<dyn OpsMonitorHandler>,
}

impl QueryMetricsTool {
    pub fn new(handler: Arc<dyn OpsMonitorHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for QueryMetricsTool {
    fn name(&self) -> &str {
        "queryMetrics"
    }

    fn description(&self) -> &str {
        "查询指定服务器的指标采样序列（CPU/内存/磁盘/网络/负载）。分析服务器状况时与 searchResources（承载中间件/应用）、queryTopology（依赖关系）、listAlerts（告警）及可观测工具组合使用，不能仅凭本工具下结论"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("serverId", "string", Some(true), "服务器 ID"),
            FunctionToolParam::new(
                "minutes",
                "integer",
                Some(false),
                "回看时长，默认 60，最大 1440",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let server_id = match require_str(&arguments, "serverId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let minutes = arguments["minutes"]
            .as_u64()
            .map(|m| (m as u32).clamp(1, MAX_MINUTES))
            .unwrap_or(DEFAULT_MINUTES);

        match self.handler.query_metrics(server_id, minutes) {
            Ok(samples) if samples.is_empty() => FunctionToolResult::success(
                format!("服务器 {} 近 {} 分钟无指标采样数据", server_id, minutes),
                EXECUTOR_ID,
            ),
            Ok(samples) => FunctionToolResult::success(to_json_text(&samples), EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── getClusterOverview ──────────────────────────────────────

/// 获取集群总览工具
pub struct GetClusterOverviewTool {
    handler: Arc<dyn OpsMonitorHandler>,
}

impl GetClusterOverviewTool {
    pub fn new(handler: Arc<dyn OpsMonitorHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for GetClusterOverviewTool {
    fn name(&self) -> &str {
        "getClusterOverview"
    }

    fn description(&self) -> &str {
        "获取集群总览（服务器总数、在线/告警/离线分布、平均资源水位、TOP 占用主机）；回答整体状况类问题时优先使用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![]
    }

    async fn execute(&self, _arguments: Value) -> FunctionToolResult {
        match self.handler.cluster_overview() {
            Ok(overview) => FunctionToolResult::success(to_json_text(&overview), EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── listAlerts ──────────────────────────────────────────────

/// 查询告警列表工具
pub struct ListAlertsTool {
    handler: Arc<dyn OpsMonitorHandler>,
}

impl ListAlertsTool {
    pub fn new(handler: Arc<dyn OpsMonitorHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ListAlertsTool {
    fn name(&self) -> &str {
        "listAlerts"
    }

    fn description(&self) -> &str {
        "查询告警列表（服务器与数据库数据源），默认仅未恢复告警"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("serverId", "string", Some(false), "按目标过滤（服务器 ID 或数据源 ID）"),
            FunctionToolParam::new(
                "source",
                "string",
                Some(false),
                "按资源类型过滤：server（服务器）/ datasource（数据库数据源），不传查全部",
            ),
            FunctionToolParam::new(
                "level",
                "string",
                Some(false),
                "critical / warning / info",
            ),
            FunctionToolParam::new(
                "includeResolved",
                "boolean",
                Some(false),
                "是否包含已恢复，默认 false",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let server_id = arguments["serverId"].as_str();
        let source = arguments["source"].as_str();
        if let Some(s) = source {
            if !matches!(s, "server" | "datasource") {
                return FunctionToolResult::failure(
                    "error: source 参数非法，仅支持 server / datasource",
                    EXECUTOR_ID,
                );
            }
        }
        let level = arguments["level"].as_str();
        if let Some(l) = level {
            if !matches!(l, "critical" | "warning" | "info") {
                return FunctionToolResult::failure(
                    "error: level 参数非法，仅支持 critical / warning / info",
                    EXECUTOR_ID,
                );
            }
        }
        let include_resolved = arguments["includeResolved"].as_bool().unwrap_or(false);

        match self.handler.list_alerts(server_id, source, level, include_resolved) {
            Ok(alerts) if alerts.is_empty() => {
                FunctionToolResult::success("无匹配告警", EXECUTOR_ID)
            }
            Ok(alerts) => FunctionToolResult::success(to_json_text(&alerts), EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── reportAlert ─────────────────────────────────────────────

/// 巡检上报告警工具
pub struct ReportAlertTool {
    handler: Arc<dyn OpsMonitorHandler>,
}

impl ReportAlertTool {
    pub fn new(handler: Arc<dyn OpsMonitorHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ReportAlertTool {
    fn name(&self) -> &str {
        "reportAlert"
    }

    fn description(&self) -> &str {
        "巡检发现服务/主机异常时上报告警，自动触发原因排查；仅落库一行告警"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("serverId", "string", Some(true), "服务器 ID"),
            FunctionToolParam::new(
                "level",
                "string",
                Some(true),
                "告警等级：critical / warning / info",
            ),
            FunctionToolParam::new(
                "message",
                "string",
                Some(true),
                "告警内容（异常摘要，如「定时巡检发现服务 nginx 状态异常：inactive (dead)」）",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let server_id = match require_str(&arguments, "serverId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let level = match require_str(&arguments, "level", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        if !matches!(level, "critical" | "warning" | "info") {
            return FunctionToolResult::failure(
                "error: level 参数非法，仅支持 critical / warning / info",
                EXECUTOR_ID,
            );
        }
        let message = match require_str(&arguments, "message", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };

        match self.handler.report_alert(server_id, level, message) {
            Ok(alert_id) => FunctionToolResult::success(
                format!("告警已上报（alertId={}），已自动触发原因排查", alert_id),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── 工具构建 ────────────────────────────────────────────────

/// 构建监控告警分类的全部工具；handler 缺失时返回空（分类由外层隐藏）
pub fn build_ops_monitor_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    match &ctx.ops_monitor_handler {
        Some(handler) => vec![
            Arc::new(QueryMetricsTool::new(handler.clone())),
            Arc::new(GetClusterOverviewTool::new(handler.clone())),
            Arc::new(ListAlertsTool::new(handler.clone())),
            Arc::new(ReportAlertTool::new(handler.clone())),
        ],
        None => vec![],
    }
}
