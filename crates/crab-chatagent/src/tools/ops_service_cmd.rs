//! 服务查询命令工具模块（运维模式）
//!
//! 对应设计文档 §5.2.6，为智能体提供各类常见服务的只读查询命令知识，
//! 命令清单由 src-tauri 从静态 JSON（resources/ai/ops/service_commands.json）读取。

use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde_json::Value;

use crate::handler::OpsServiceCmdHandler;
use crate::tools::{require_str, ToolBuildContext};

/// 执行器标识
const EXECUTOR_ID: &str = "opsServiceCmd";

// ─── getServiceQueryCommands ─────────────────────────────────

/// 获取服务只读查询命令清单工具
pub struct GetServiceQueryCommandsTool {
    handler: Arc<dyn OpsServiceCmdHandler>,
}

impl GetServiceQueryCommandsTool {
    pub fn new(handler: Arc<dyn OpsServiceCmdHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for GetServiceQueryCommandsTool {
    fn name(&self) -> &str {
        "getServiceQueryCommands"
    }

    fn description(&self) -> &str {
        "获取指定服务类型的常用只读查询命令清单（状态/进程/端口/日志/配置校验），按用途分组返回；诊断某服务前先取命令备选，再经 execCommand 逐条执行"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "service",
                "string",
                Some(true),
                "服务类型，如 nginx / mysql / postgresql / redis / docker / k8s / systemd",
            ),
            FunctionToolParam::new(
                "purpose",
                "string",
                Some(false),
                "查询目的过滤，如 status / log / port / config，默认全部",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let service = match require_str(&arguments, "service", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let purpose = arguments["purpose"].as_str();

        match self.handler.get_service_query_commands(service, purpose) {
            Ok(text) => FunctionToolResult::success(text, EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── 工具构建 ────────────────────────────────────────────────

/// 构建服务查询命令分类的全部工具；handler 缺失时返回空（分类由外层隐藏）
pub fn build_ops_service_cmd_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    match &ctx.ops_service_cmd_handler {
        Some(handler) => vec![Arc::new(GetServiceQueryCommandsTool::new(handler.clone()))],
        None => vec![],
    }
}
