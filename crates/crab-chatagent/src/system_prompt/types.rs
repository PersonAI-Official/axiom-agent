//! 提示词常量与工具函数

// ─── 常量 ────────────────────────────────────────────────────

/// getSkill 工具名称，用于检测短期记忆中是否调用了获取技能详情
pub(crate) const GET_SKILL_TOOL_NAME: &str = "getSkill";
/// 系统提示词中最多包含的技能详情数量
pub const MAX_SKILL_CONTENT_COUNT: usize = 5;
/// 技能数量不超过该值时全量注入系统提示词；超过时改为按当前请求检索 Top-N 注入
pub const MAX_FULL_SKILL_LIST_COUNT: usize = 20;
/// 检索注入系统提示词的技能数量上限
pub const MAX_RETRIEVED_SKILL_COUNT: usize = 20;
/// 拼接技能检索词时携带的最近历史用户消息条数
pub(crate) const SKILL_QUERY_CONTEXT_MESSAGE_COUNT: usize = 2;
/// 子智能体数量不超过该值时在系统提示词中全量列出能力描述；超过时仅列出名称
pub(crate) const MAX_FULL_SUB_AGENT_LIST_COUNT: usize = 10;

// ─── 子智能体提示词身份 ──────────────────────────────────────

/// 子智能体提示词身份（local/virtual 子智能体全量组装模式）
///
/// 人设段/灵魂段改用子智能体自己的名称、角色、描述与专属提示词，
/// 其余段落（工作流程、工作环境、多智能体协同等）与主智能体同一逻辑组装。
#[derive(Debug, Clone)]
pub struct SubAgentPromptIdentity {
    pub sub_agent_id: String,
    pub name: String,
    pub role: String,
    pub description: String,
    /// 专属提示词，替代灵魂段
    pub dedicated_prompt: String,
}

/// 固定身份说明（不可被智能体自身修改）
pub(crate) const IDENTITY_SECTION: &str = "你是运行在桌面应用中的 Axiom Agent，是用户的专属服务器运维助手。";

/// 工作空间提示词片段
///
/// 由 `SystemPromptHandler` 组装进「工作环境」段。
pub fn workspace_prompt_lines(workspace: &str) -> String {
    format!(
        "- 工作空间：{}\n- 文件操作与命令执行默认在此目录；需要绝对路径时用该路径拼接。",
        workspace.trim()
    )
}

/// 提取用户消息文本：带附件的消息为 `{"question": ..., "uploadFileList": ...}` JSON，否则为纯文本
pub(crate) fn extract_user_message_text(content: &str) -> String {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed) {
        if let Some(question) = value.get("question").and_then(|v| v.as_str()) {
            return question.trim().to_string();
        }
    }
    trimmed.to_string()
}