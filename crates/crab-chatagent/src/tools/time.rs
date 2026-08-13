//! 时间工具模块
//!
//! 提供获取当前时间的能力，避免在系统提示词中注入时间导致前缀缓存失效。

use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde_json::Value;

use crate::tools::ToolBuildContext;

const EXECUTOR_ID: &str = "getCurrentTime";

// ─── getCurrentTime 工具 ─────────────────────────────────────

/// 获取当前时间工具
///
/// 返回本地当前时间，格式为 `YYYY-MM-DD HH:MM:SS`（年月日时分秒）。
pub struct GetCurrentTimeTool;

impl GetCurrentTimeTool {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait::async_trait]
impl FunctionTool for GetCurrentTimeTool {
    fn name(&self) -> &str {
        "getCurrentTime"
    }

    fn description(&self) -> &str {
        "获取当前本地时间，返回年月日时分秒（格式：YYYY-MM-DD HH:MM:SS）；需要知道当前日期或时间时使用，如定时任务规划、截止时间计算"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![]
    }

    async fn execute(&self, _arguments: Value) -> FunctionToolResult {
        let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
        FunctionToolResult::success(format!("当前时间：{}", now), EXECUTOR_ID)
    }
}

// ─── 工具构建 ────────────────────────────────────────────────

/// 构建时间分类的全部工具
pub fn build_tools(_ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    vec![Arc::new(GetCurrentTimeTool::new())]
}

// ─── 单元测试 ────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn returns_current_time_in_expected_format() {
        let tool = GetCurrentTimeTool::new();
        let result = tool.execute(Value::Null).await;
        assert!(result.success);
        let time_part = result.result.trim_start_matches("当前时间：");
        // 格式：YYYY-MM-DD HH:MM:SS
        let parsed = chrono::NaiveDateTime::parse_from_str(time_part, "%Y-%m-%d %H:%M:%S");
        assert!(parsed.is_ok(), "时间格式不符合预期: {}", time_part);
    }

    #[tokio::test]
    async fn time_is_close_to_now() {
        let tool = GetCurrentTimeTool::new();
        let before = chrono::Local::now().naive_local();
        let result = tool.execute(Value::Null).await;
        let after = chrono::Local::now().naive_local();
        let time_part = result.result.trim_start_matches("当前时间：");
        let parsed = chrono::NaiveDateTime::parse_from_str(time_part, "%Y-%m-%d %H:%M:%S").unwrap();
        assert!(parsed >= before - chrono::Duration::seconds(1));
        assert!(parsed <= after + chrono::Duration::seconds(1));
    }
}
