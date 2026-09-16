//! 核心实体结构
//!
//! 对应 Java: `core/entity/` 包

use serde_json::Value;

use crab_chatmodel::AgentUploadFile;

// ─── ReAct 执行结果 ──────────────────────────────────────────

/// ReAct 函数调用执行结果
///
/// 对应 Java: `AiResultFunctionCall`
#[derive(Debug, Clone, Default)]
pub struct AiResultFunctionCall {
    /// 最终文本内容
    pub content: String,
    /// 推理内容
    pub thought_content: Option<String>,
    /// 请求体 JSON (调试用)
    pub body_json: Option<String>,
    /// 是否被用户停止
    pub stopped_by_user: bool,
    /// 是否因 askUser 工具进入等待用户回答状态
    pub awaiting_user_input: bool,
    /// 是否因委派/权限确认进入挂起退出状态（销毁-重建模型，对象随即销毁）
    pub suspended: bool,
    /// 输入 token 数
    pub input_token: Option<i64>,
    /// 输出 token 数
    pub output_token: Option<i64>,
    /// 缓存命中输入 token 数
    pub cached_input_token: Option<i64>,
}

// ─── 运行中追加发送的用户消息 ─────────────────────────────────

/// 运行中追加发送的用户消息（排队等待 ReAct 循环在下一轮请求前插入上下文）
///
/// 对应场景：用户无需等待本次运行结束即可继续发送消息，
/// 新消息先入队，由 ReAct 循环在每次向模型发起请求前排空并插入当前会话上下文。
#[derive(Debug, Clone, Default)]
pub struct PendingUserMessage {
    /// 消息文本
    pub content: String,
    /// 上传文件列表
    pub files: Vec<AgentUploadFile>,
}

/// 运行中用户消息队列（生产侧：对话命令入口；消费侧：ReAct 循环/运行尾部排空）
pub type PendingUserMessageQueue =
    std::sync::Arc<tokio::sync::Mutex<std::collections::VecDeque<PendingUserMessage>>>;

/// 创建空的运行中用户消息队列
pub fn new_pending_user_message_queue() -> PendingUserMessageQueue {
    std::sync::Arc::new(tokio::sync::Mutex::new(std::collections::VecDeque::new()))
}

// ─── 工具执行请求/响应 ───────────────────────────────────────

/// 通用工具执行请求
///
/// 对应 Java: `CommonToolRunRequest`
#[derive(Debug, Clone)]
pub struct CommonToolRunRequest {
    /// 工具名称
    pub tool_name: String,
    /// 工具参数
    pub tool_params: Value,
    /// 原始内容
    pub ori_content: String,
    /// 执行 ID
    pub execution_id: String,
}

impl CommonToolRunRequest {
    /// 请求类型标识 (对应 Java 端固定字段值)
    pub const REQUEST_TYPE: &'static str = "commonToolRunRequest";
}

impl Default for CommonToolRunRequest {
    fn default() -> Self {
        Self {
            tool_name: String::new(),
            tool_params: Value::Object(Default::default()),
            ori_content: String::new(),
            execution_id: String::new(),
        }
    }
}

/// 通用工具执行响应
///
/// 对应 Java: `CommonToolRunResponse`
#[derive(Debug, Clone)]
pub struct CommonToolRunResponse {
    /// 执行结果
    pub result: String,
    /// 是否成功
    pub success: bool,
    /// 执行器 ID
    pub executor_id: Option<String>,
    /// 图片结果（base64 或 data URL）
    pub images: Vec<String>,
}

impl CommonToolRunResponse {
    pub fn new(result: impl Into<String>, success: bool) -> Self {
        Self {
            result: result.into(),
            success,
            executor_id: None,
            images: Vec::new(),
        }
    }

    pub fn with_executor(
        result: impl Into<String>,
        success: bool,
        executor_id: impl Into<String>,
    ) -> Self {
        Self {
            result: result.into(),
            success,
            executor_id: Some(executor_id.into()),
            images: Vec::new(),
        }
    }

    /// 成功响应
    pub fn success(result: impl Into<String>) -> Self {
        Self::new(result, true)
    }

    /// 错误响应
    pub fn error(error_message: impl Into<String>) -> Self {
        Self::new(error_message, false)
    }

    /// 附带图片结果
    pub fn with_images(mut self, images: Vec<String>) -> Self {
        self.images = images;
        self
    }
}

/// 问题开始执行请求
///
/// 对应 Java: `QuestionStartExecutionRequest`
#[derive(Debug, Clone)]
pub struct QuestionStartExecutionRequest {
    /// 用户问题
    pub question: String,
    /// 上传文件列表
    pub upload_file_list: Vec<AgentUploadFile>,
}

impl QuestionStartExecutionRequest {
    pub fn new(question: impl Into<String>, upload_file_list: Vec<AgentUploadFile>) -> Self {
        Self {
            question: question.into(),
            upload_file_list,
        }
    }
}

/// 工具执行结果请求
///
/// 对应 Java: `ToolRunResultExecutionRequest`
#[derive(Debug, Clone)]
pub struct ToolRunResultExecutionRequest {
    /// 执行 ID
    pub id: String,
    /// 工具名称
    pub tool_name: String,
    /// 工具参数
    pub params: Value,
    /// 执行响应 (结果/成功标志/执行器/图片)
    pub response: CommonToolRunResponse,
}

impl ToolRunResultExecutionRequest {
    pub fn new(
        id: impl Into<String>,
        tool_name: impl Into<String>,
        params: Value,
        result: impl Into<String>,
        success: bool,
    ) -> Self {
        Self {
            id: id.into(),
            tool_name: tool_name.into(),
            params,
            response: CommonToolRunResponse::new(result, success),
        }
    }

    pub fn with_executor(
        id: impl Into<String>,
        tool_name: impl Into<String>,
        params: Value,
        result: impl Into<String>,
        success: bool,
        executor_id: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            tool_name: tool_name.into(),
            params,
            response: CommonToolRunResponse::with_executor(result, success, executor_id),
        }
    }

    /// 附带图片结果
    pub fn with_images(mut self, images: Vec<String>) -> Self {
        self.response = self.response.with_images(images);
        self
    }

    /// 执行结果文本
    pub fn result(&self) -> &str {
        &self.response.result
    }

    /// 是否成功
    pub fn success(&self) -> bool {
        self.response.success
    }

    /// 图片结果
    pub fn images(&self) -> &[String] {
        &self.response.images
    }
}

