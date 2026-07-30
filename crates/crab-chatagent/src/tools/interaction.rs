//! 用户交互工具模块
//!
//! 对应 Java: `tools/instance/interaction/` 和 `tools/instance/multiChannel/` 包
//!
//! 提供向用户提问和多通道消息发送能力。

use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde_json::{Map, Value};

use crate::handler::MultiChannelHandler;
use crate::tools::ToolBuildContext;

const EXECUTOR_ID: &str = "interaction";

// ─── askUser 工具 ────────────────────────────────────────────

/// 询问用户工具
///
/// 当智能体需要向用户提问以获取更多信息时调用，
/// 返回包含问题信息的 JSON 字符串，由调用框架处理并暂停等待用户回答。
pub struct AskUserTool;

impl AskUserTool {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait::async_trait]
impl FunctionTool for AskUserTool {
    fn name(&self) -> &str {
        "askUser"
    }

    fn description(&self) -> &str {
        "当任务处理需要向用户提问以获取必要信息时，向用户提出一个问题并等待回答。调用后你会暂停并等待用户回复，用户回复后继续处理任务。尽可能让用户做选择题而不是输入答案：只要答案可以预判或枚举，必须通过 options 提供选项（建议 2-6 个，覆盖最可能的情况）；仅当答案完全开放、无法预判（如文件路径、自由格式文本）时才不提供 options。一次调用只提一个问题；多个选项用 options 参数承载，多个问题在获得回答后再继续提。"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("question", "string", Some(true), "需要向用户提出的问题"),
            FunctionToolParam::new("reason", "string", Some(false), "需要询问用户的原因说明"),
            FunctionToolParam::new(
                "options",
                "string",
                Some(false),
                "可选答案列表，使用换行符分隔多个选项；只要答案可预判就必须提供，让用户直接选择而非手动输入",
            ),
            FunctionToolParam::new(
                "selectMode",
                "string",
                Some(false),
                "选择模式，取值严格为 single(单选，默认) 或 multi(多选)，不要写成 multiple 等其他形式。多选时用户可选多个选项并附加自定义文本",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let question = arguments
            .get("question")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_default();

        if question.trim().is_empty() {
            return FunctionToolResult::failure("error,问题不能为空", EXECUTOR_ID);
        }

        let reason = arguments
            .get("reason")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());

        let options_str = arguments
            .get("options")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());

        // 归一化选择模式：multi / multiple / multiselect（忽略大小写与 -_ 分隔）视为多选，其余一律按单选处理
        let select_mode_normalized = arguments
            .get("selectMode")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_lowercase().replace(['-', '_', ' '], ""))
            .unwrap_or_default();
        let select_mode = if matches!(
            select_mode_normalized.as_str(),
            "multi" | "multiple" | "multiselect"
        ) {
            "multi"
        } else {
            "single"
        }
        .to_string();

        // 选项非空时按换行符分割为数组
        let options: Vec<Value> = if let Some(ref opts) = options_str {
            if opts.trim().is_empty() {
                Vec::new()
            } else {
                opts.lines().map(|s| Value::String(s.to_string())).collect()
            }
        } else {
            Vec::new()
        };

        // 构建结果 JSON
        let mut result = Map::new();
        result.insert("type".to_string(), Value::String("askUser".to_string()));
        result.insert(
            "reason".to_string(),
            reason.map(Value::String).unwrap_or(Value::Null),
        );
        result.insert("question".to_string(), Value::String(question));
        result.insert("selectMode".to_string(), Value::String(select_mode));
        if !options.is_empty() {
            result.insert("options".to_string(), Value::Array(options));
        }

        let result_str = Value::Object(result).to_string();
        FunctionToolResult::success(result_str, EXECUTOR_ID)
    }
}

// ─── multiChannelChat 工具 ───────────────────────────────────

/// 多通道消息发送工具
///
/// 向指定通道的用户发送消息。
pub struct MultiChannelChatTool {
    handler: Arc<dyn MultiChannelHandler>,
}

impl MultiChannelChatTool {
    pub fn new(handler: Arc<dyn MultiChannelHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for MultiChannelChatTool {
    fn name(&self) -> &str {
        "multiChannelChat"
    }

    fn description(&self) -> &str {
        "通过指定通道向用户发送消息；通道编码：weixin（微信）、wecom（企业微信）、feishu（飞书）；需要主动跨通道触达用户时使用，如定时提醒、任务完成通知"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("channelName", "string", Some(true), "目标通道编码：weixin（微信）/ wecom（企业微信）/ feishu（飞书）"),
            FunctionToolParam::new("content", "string", Some(true), "要发送给该通道用户的消息内容"),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let channel_name = arguments
            .get("channelName")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let content = arguments
            .get("content")
            .and_then(|v| v.as_str())
            .unwrap_or("");

        let success = self.handler.send_message(channel_name, content);
        if success {
            FunctionToolResult::success("已发送消息", EXECUTOR_ID)
        } else {
            FunctionToolResult::failure("发送失败", EXECUTOR_ID)
        }
    }
}

// ─── offerFileDownload 工具 ────────────────────────────────────

/// 文件下载工具
///
/// 当智能体需要向用户提供文件下载时调用，
/// 验证文件存在后返回文件描述信息，前端识别后渲染下载卡片。
pub struct OfferFileDownloadTool;

impl OfferFileDownloadTool {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait::async_trait]
impl FunctionTool for OfferFileDownloadTool {
    fn name(&self) -> &str {
        "offerFileDownload"
    }

    fn description(&self) -> &str {
        "当需要向用户提供一个可下载的文件时调用此工具。传入文件的绝对路径，系统会验证文件存在性并将文件信息展示给用户供其下载。"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "filePath",
            "string",
            Some(true),
            "要提供给用户下载的文件的绝对路径",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let file_path = arguments
            .get("filePath")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();

        if file_path.is_empty() {
            return FunctionToolResult::failure("error: 文件路径不能为空", EXECUTOR_ID);
        }

        let path = std::path::Path::new(&file_path);
        if !path.exists() {
            return FunctionToolResult::failure(
                &format!("error: 文件不存在: {}", file_path),
                EXECUTOR_ID,
            );
        }
        if !path.is_file() {
            return FunctionToolResult::failure(
                &format!("error: 路径不是文件: {}", file_path),
                EXECUTOR_ID,
            );
        }

        let file_name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();

        let file_size = match std::fs::metadata(&file_path) {
            Ok(meta) => meta.len(),
            Err(_) => 0,
        };

        let extension = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();

        let result = serde_json::json!({
            "name": file_name,
            "size": file_size,
            "path": file_path,
            "extension": extension,
        });
        FunctionToolResult::success(result.to_string(), EXECUTOR_ID)
    }
}

// ─── 工具构建 ────────────────────────────────────────────────

/// 构建用户交互分类的全部工具
pub fn build_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    let h = ctx.multi_channel_handler.clone();
    vec![
        Arc::new(AskUserTool::new()),
        Arc::new(MultiChannelChatTool::new(h)),
        Arc::new(OfferFileDownloadTool::new()),
    ]
}
