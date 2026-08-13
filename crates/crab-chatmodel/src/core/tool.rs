//! 工具/函数调用接口
//!
//! 对应 Java: `tool/` 包

use std::future::Future;
use std::sync::Arc;

/// 工具流式输出发射器
///
/// 参数为 `(输出增量, 流类型)`，流类型约定为 `stdout` / `stderr` / `system`。
/// 由 ReAct 引擎在执行工具前注入任务上下文，工具执行期间通过
/// [`current_tool_output_emitter`] 获取并上报增量输出，
/// 最终以 `TOOL_LOG_CHUNK`（对外 `TOOL_CALL_CHUNK`）事件流式推送给前端。
pub type ToolOutputEmitter = Arc<dyn Fn(&str, &str) + Send + Sync>;

tokio::task_local! {
    static TOOL_OUTPUT_EMITTER: ToolOutputEmitter;
}

/// 获取当前任务上下文中的工具输出发射器，未注入时返回 None
pub fn current_tool_output_emitter() -> Option<ToolOutputEmitter> {
    TOOL_OUTPUT_EMITTER.try_with(|e| e.clone()).ok()
}

/// 在当前任务上下文中注入工具输出发射器并执行 future
///
/// 注入仅对当前异步任务（及其 await 链）生效，
/// 并发执行同一工具时互不影响。
pub async fn scope_tool_output_emitter<F, R>(emitter: ToolOutputEmitter, future: F) -> R
where
    F: Future<Output = R>,
{
    TOOL_OUTPUT_EMITTER.scope(emitter, future).await
}

/// 函数工具接口
///
/// 对应 Java: `FunctionTool` 接口
#[async_trait::async_trait]
pub trait FunctionTool: Send + Sync {
    /// 工具名称
    fn name(&self) -> &str;

    /// 工具描述
    fn description(&self) -> &str;

    /// 工具来源类型 ID (可选)
    fn source_type_id(&self) -> Option<&str> {
        None
    }

    /// 工具来源类型名称 (可选)
    fn source_type_name(&self) -> Option<&str> {
        None
    }

    /// 工具参数定义
    fn parameters(&self) -> Vec<FunctionToolParam>;

    /// 工具开始事件（TOOL_CALL_START）派发前的参数补充钩子
    ///
    /// 在工具执行前调用，返回的 JSON 对象字段会合并进工具参数，
    /// 随 TOOL_CALL_START 的 tool_args 一并推送给前端，并作为执行参数传入
    /// [`FunctionTool::execute`]；默认无补充。耗时操作（如风险评估）应在此完成，
    /// 保证前端在开始事件中即可拿到完整展示信息。
    async fn enrich_start_args(&self, _arguments: &serde_json::Value) -> Option<serde_json::Value> {
        None
    }

    /// 执行工具
    ///
    /// `arguments` 为 AI 解析的参数 JSON
    async fn execute(&self, arguments: serde_json::Value) -> FunctionToolResult;
}

/// 工具参数定义
///
/// 对应 Java: `FunctionToolParam`
#[derive(Debug, Clone)]
pub struct FunctionToolParam {
    pub name: String,
    pub r#type: String,
    pub required: Option<bool>,
    pub description: String,
    pub schema: Option<serde_json::Value>,
    /// 必填字符串参数是否允许空串（默认 false，空串会被参数校验拒绝）
    pub allow_empty: bool,
}

impl FunctionToolParam {
    pub fn new(
        name: impl Into<String>,
        r#type: impl Into<String>,
        required: Option<bool>,
        description: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            r#type: r#type.into(),
            required,
            description: description.into(),
            schema: None,
            allow_empty: false,
        }
    }

    pub fn with_schema(mut self, schema: serde_json::Value) -> Self {
        self.schema = Some(schema);
        self
    }

    /// 允许该必填字符串参数传入空串（如写入空文件内容）
    pub fn with_allow_empty(mut self) -> Self {
        self.allow_empty = true;
        self
    }
}

/// 工具执行结果
///
/// 对应 Java: `FunctionToolResult`
#[derive(Debug, Clone)]
pub struct FunctionToolResult {
    pub result: String,
    pub success: bool,
    pub executor_id: String,
    /// 图片结果（base64 或 data URL），由多模态模型以图片形式消费
    pub images: Vec<String>,
}

impl FunctionToolResult {
    pub fn success(result: impl Into<String>, executor_id: impl Into<String>) -> Self {
        Self {
            result: result.into(),
            success: true,
            executor_id: executor_id.into(),
            images: Vec::new(),
        }
    }

    pub fn failure(result: impl Into<String>, executor_id: impl Into<String>) -> Self {
        Self {
            result: result.into(),
            success: false,
            executor_id: executor_id.into(),
            images: Vec::new(),
        }
    }

    /// 附带图片结果
    pub fn with_images(mut self, images: Vec<String>) -> Self {
        self.images = images;
        self
    }
}
