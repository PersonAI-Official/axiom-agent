//! 多媒体生成工具模块
//!
//! 提供图片生成能力，采用异步任务模式：提交生成请求后轮询任务进度直至完成。

use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde_json::Value;

use crate::handler::MultimediaHandler;
use crate::tools::ToolBuildContext;

const EXECUTOR_ID: &str = "multimedia";

/// 构建多媒体生成工具列表
pub fn build_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    let mut tools: Vec<Arc<dyn FunctionTool>> = Vec::new();

    if let Some(ref multimedia_handler) = ctx.multimedia_handler {
        tools.push(Arc::new(GenerateImageTool::new(multimedia_handler.clone())));
    }

    tools
}

// ─── generateImage 工具 ──────────────────────────────────────

pub struct GenerateImageTool {
    handler: Arc<dyn MultimediaHandler>,
}

impl GenerateImageTool {
    pub fn new(handler: Arc<dyn MultimediaHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for GenerateImageTool {
    fn name(&self) -> &str { "generateImage" }
    fn description(&self) -> &str {
        "根据提示词生成图片，返回生成的图片 URL。支持指定尺寸、数量和画质。生成过程为异步任务，工具内部自动轮询等待结果。"
    }
    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("prompt", "string", Some(true), "图片生成提示词，描述想要生成的图片内容"),
            FunctionToolParam::new("size", "string", Some(false), "图片尺寸，如 1024x1024，默认由模型决定"),
            FunctionToolParam::new("n", "number", Some(false), "生成图片数量，默认 1"),
            FunctionToolParam::new("quality", "string", Some(false), "图片质量，如 hd，默认由模型决定"),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let prompt = arguments.get("prompt").and_then(|v| v.as_str()).unwrap_or("");
        if prompt.is_empty() {
            return FunctionToolResult::failure("prompt 不能为空", EXECUTOR_ID);
        }

        let size = arguments.get("size").and_then(|v| v.as_str());
        let n = arguments.get("n").and_then(|v| v.as_i64()).map(|v| v as i32);
        let quality = arguments.get("quality").and_then(|v| v.as_str());

        // 提交生成任务
        let task = match self.handler.generate_image(prompt, size, n, quality) {
            Ok(t) => t,
            Err(e) => {
                return FunctionToolResult::failure(format!("提交图片生成任务失败: {}", e), EXECUTOR_ID);
            }
        };

        let task_id = task.task_id.clone();

        // 轮询任务进度（最多 60 次，每次间隔 3 秒，总计 3 分钟）
        let max_polls = 60;
        let poll_interval = std::time::Duration::from_secs(3);

        for _ in 0..max_polls {
            tokio::time::sleep(poll_interval).await;

            let progress = match self.handler.get_task_progress(&task_id) {
                Ok(p) => p,
                Err(e) => {
                    return FunctionToolResult::failure(
                        format!("查询图片生成任务进度失败: {}", e),
                        EXECUTOR_ID,
                    );
                }
            };

            match progress.status {
                2 => {
                    // 已完成
                    let result_url = progress.result_url.unwrap_or_default();
                    let text = format!(
                        "图片生成完成！\n任务ID: {}\n图片URL: {}",
                        task_id, result_url
                    );
                    return FunctionToolResult::success(text, EXECUTOR_ID);
                }
                3 => {
                    // 失败
                    let err_msg = progress.error_message.unwrap_or_else(|| "未知错误".to_string());
                    return FunctionToolResult::failure(
                        format!("图片生成失败: {}", err_msg),
                        EXECUTOR_ID,
                    );
                }
                _ => {
                    // 0=待处理, 1=处理中，继续轮询
                    continue;
                }
            }
        }

        FunctionToolResult::failure(
            format!("图片生成超时，任务 {} 未在 3 分钟内完成", task_id),
            EXECUTOR_ID,
        )
    }
}
