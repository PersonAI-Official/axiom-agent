//! 核心实体结构
//!
//! 对应 Java: `core/entity/` 包

use serde::{Deserialize, Serialize};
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

// ─── 工具执行请求/响应 ───────────────────────────────────────

/// 通用工具执行请求
///
/// 对应 Java: `CommonToolRunRequest`
#[derive(Debug, Clone)]
pub struct CommonToolRunRequest {
    /// 请求类型标识
    pub r#type: String,
    /// 工具名称
    pub tool_name: String,
    /// 工具参数
    pub tool_params: Value,
    /// 原始内容
    pub ori_content: String,
    /// 执行 ID
    pub execution_id: String,
}

impl Default for CommonToolRunRequest {
    fn default() -> Self {
        Self {
            r#type: "commonToolRunRequest".to_string(),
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

/// 工具执行请求
///
/// 对应 Java: `ToolRunExecutionRequest`
#[derive(Debug, Clone)]
pub struct ToolRunExecutionRequest {
    /// 执行 ID
    pub id: String,
    /// 内容
    pub content: String,
    /// 工具名称
    pub tool_name: String,
    /// 来源技能 ID
    pub source_skill_id: Option<String>,
    /// 来源技能名称
    pub source_skill_name: Option<String>,
    /// 工具参数
    pub params: Value,
}

impl ToolRunExecutionRequest {
    pub fn new(
        id: impl Into<String>,
        content: impl Into<String>,
        tool_name: impl Into<String>,
        params: Value,
    ) -> Self {
        Self {
            id: id.into(),
            content: content.into(),
            tool_name: tool_name.into(),
            source_skill_id: None,
            source_skill_name: None,
            params,
        }
    }

    pub fn with_source(
        id: impl Into<String>,
        content: impl Into<String>,
        tool_name: impl Into<String>,
        source_skill_id: impl Into<String>,
        source_skill_name: impl Into<String>,
        params: Value,
    ) -> Self {
        Self {
            id: id.into(),
            content: content.into(),
            tool_name: tool_name.into(),
            source_skill_id: Some(source_skill_id.into()),
            source_skill_name: Some(source_skill_name.into()),
            params,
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
    /// 执行结果
    pub result: String,
    /// 是否成功
    pub success: bool,
    /// 执行器 ID
    pub executor_id: Option<String>,
    /// 图片结果（base64 或 data URL）
    pub images: Vec<String>,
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
            result: result.into(),
            success,
            executor_id: None,
            images: Vec::new(),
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
            result: result.into(),
            success,
            executor_id: Some(executor_id.into()),
            images: Vec::new(),
        }
    }

    /// 附带图片结果
    pub fn with_images(mut self, images: Vec<String>) -> Self {
        self.images = images;
        self
    }
}

// ─── A2A 智能体名片 ──────────────────────────────────────────

/// A2A Agent Card (智能体名片)
///
/// 对应 Java: `A2aAgentCard`
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct A2aAgentCard {
    pub id: String,
    pub name: String,
    pub description: String,
    pub url: String,
    pub provider: Option<Provider>,
    pub version: Option<String>,
    pub api_key: Option<String>,
    pub capabilities: Option<Capabilities>,
    pub default_input_modes: Vec<String>,
    pub default_output_modes: Vec<String>,
    pub skills: Vec<AgentSkill>,
}

/// 智能体服务提供方信息
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Provider {
    /// 提供方组织名称
    pub organization: String,
    /// 提供方主页或服务地址
    pub url: String,
}

/// A2A 能力声明
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Capabilities {
    /// 是否支持流式输出
    pub streaming: bool,
    /// 是否支持推送通知
    pub push_notifications: bool,
    /// 是否支持状态变更历史
    pub state_transition_history: bool,
}

/// 智能体技能描述
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AgentSkill {
    /// 技能 ID
    pub id: String,
    /// 技能名称
    pub name: String,
    /// 技能说明
    pub description: String,
    /// 标签
    pub tags: Vec<String>,
    /// 示例输入
    pub examples: Vec<String>,
    /// 输入媒体类型
    pub input_modes: Vec<String>,
    /// 输出媒体类型
    pub output_modes: Vec<String>,
}

impl A2aAgentCard {
    /// 从工具映射构建技能列表
    ///
    /// 对应 Java: `A2aAgentCard.buildAgentSkills(Map<String, FunctionTool>)`
    pub fn build_agent_skills(&mut self, tool_map: &std::collections::HashMap<String, std::sync::Arc<dyn crab_chatmodel::FunctionTool>>) {
        if tool_map.is_empty() {
            return;
        }
        let mut skills = Vec::new();
        for tool in tool_map.values() {
            let name = tool.name();
            if name.is_empty() {
                continue;
            }
            skills.push(AgentSkill {
                id: name.to_string(),
                name: name.to_string(),
                description: tool.description().to_string(),
                tags: Vec::new(),
                examples: Vec::new(),
                input_modes: vec!["text".to_string()],
                output_modes: vec!["text".to_string()],
            });
        }
        self.skills = skills;
    }
}
