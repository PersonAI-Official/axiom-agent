use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde_json::Value;

use crate::handler::ToolLocalExecHandler;

use super::EXECUTOR_ID;

/// 获取密钥列表工具
///
/// 获取密钥列表（仅 ID、名称、描述，不包含实际密钥值）。
pub struct GetSecretKeyListTool {
    handler: Arc<dyn ToolLocalExecHandler>,
}

impl GetSecretKeyListTool {
    pub fn new(handler: Arc<dyn ToolLocalExecHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for GetSecretKeyListTool {
    fn name(&self) -> &str {
        "getSecretKeyList"
    }

    fn description(&self) -> &str {
        "获取密钥列表（仅 ID、名称、描述），不包含密钥值"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![]
    }

    async fn execute(&self, _arguments: Value) -> FunctionToolResult {
        let keys = self.handler.secret_key_list();
        let output = keys
            .iter()
            .map(|k| {
                let desc = k.description.as_deref().unwrap_or("");
                format!("{}: {} ({})", k.id, k.name, desc)
            })
            .collect::<Vec<_>>()
            .join("\n");

        FunctionToolResult::success(output, EXECUTOR_ID)
    }
}
