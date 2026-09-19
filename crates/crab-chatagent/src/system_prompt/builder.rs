//! SystemPromptHandler 结构体定义、构造方法与 Builder 方法

use std::collections::HashMap;
use std::sync::Arc;

use crab_reactmodel::ToolPermissionType;

use crate::handler::{AgentConfigHandler, EmbeddingProvider, SkillHandler, SubAgentHandler};
use crate::usage::UsageLevel;
use super::types::SubAgentPromptIdentity;

/// 系统提示词处理器
///
/// 对应 Java: `SystemPromptHandler`
///
/// 负责组装智能体的系统提示词，包括智能体基本信息（名称、角色、描述）、灵魂内容、工作环境、
/// 工具提示词以及技能使用说明。提示词中点名的工具按权限配置过滤，
/// 权限为 No 的工具不出现在提示词中。
pub struct SystemPromptHandler {
    pub(super) agent_config_handler: Option<Arc<dyn AgentConfigHandler>>,
    pub(super) skill_handler: Option<Arc<dyn SkillHandler>>,
    pub(super) workspace: Option<String>,
    pub(super) permission_map: Option<HashMap<String, ToolPermissionType>>,
    /// 向量嵌入处理器（技能混合检索的查询向量；None 时退化为纯分词检索）
    pub(super) embedding_provider: Option<Arc<dyn EmbeddingProvider>>,
    /// 运维会话绑定的目标服务器提示词（None 时跳过「目标服务器」段）
    pub(super) bound_servers_prompt: Option<String>,
    /// 运维会话绑定的目标数据源提示词（None 时跳过「目标数据源」段）
    pub(super) bound_datasources_prompt: Option<String>,
    /// 子智能体处理器（多智能体协同段的子智能体清单来源）
    pub(super) sub_agent_handler: Option<Arc<dyn SubAgentHandler>>,
    /// 委派工具（callSubAgent/searchContext）是否已注册可用
    pub(super) sub_agent_delegation_enabled: bool,
    /// 子智能体身份（设置后进入子智能体组装模式：人设/灵魂段替换、协同段按子智能体视角裁剪）
    pub(super) sub_agent_identity: Option<SubAgentPromptIdentity>,
    /// 实际注册工具集（子智能体模式裁剪提示词中点名的工具；主智能体为 None 不裁剪）
    pub(super) available_tools: Option<std::collections::HashSet<String>>,
    /// askUser 工具是否已注册可用（false 时提示词不添加任何 askUser 相关描述）
    pub(super) ask_user_enabled: bool,
    /// 使用等级（system_config 的 usageLevel）：裁剪提示词中按等级门控的段落与点名工具，
    /// 与工具分类裁剪（tools::build_tool_categories）、后台引擎门控共用同一等级
    pub(super) usage_level: UsageLevel,
}

impl SystemPromptHandler {
    /// 创建系统提示词处理器
    pub fn new(
        agent_config_handler: Option<Arc<dyn AgentConfigHandler>>,
        skill_handler: Option<Arc<dyn SkillHandler>>,
        workspace: Option<String>,
        permission_map: Option<HashMap<String, ToolPermissionType>>,
    ) -> Self {
        Self {
            agent_config_handler,
            skill_handler,
            workspace,
            permission_map,
            embedding_provider: None,
            bound_servers_prompt: None,
            bound_datasources_prompt: None,
            sub_agent_handler: None,
            sub_agent_delegation_enabled: false,
            sub_agent_identity: None,
            available_tools: None,
            ask_user_enabled: true,
            usage_level: UsageLevel::default(),
        }
    }

    /// 设置向量嵌入处理器（技能混合检索的查询向量来源）
    pub fn with_embedding_provider(mut self, provider: Option<Arc<dyn EmbeddingProvider>>) -> Self {
        self.embedding_provider = provider;
        self
    }

    /// 设置运维会话绑定的目标服务器提示词（驱动时由 src-tauri 侧注入）
    pub fn with_bound_servers_prompt(mut self, prompt: Option<String>) -> Self {
        self.bound_servers_prompt = prompt;
        self
    }

    /// 设置运维会话绑定的目标数据源提示词（驱动时由 src-tauri 侧注入）
    pub fn with_bound_datasources_prompt(mut self, prompt: Option<String>) -> Self {
        self.bound_datasources_prompt = prompt;
        self
    }

    /// 设置子智能体处理器（多智能体协同段的子智能体清单来源）
    pub fn with_sub_agent_handler(mut self, handler: Option<Arc<dyn SubAgentHandler>>) -> Self {
        self.sub_agent_handler = handler;
        self
    }

    /// 设置子智能体委派工具（callSubAgent/searchContext）是否已注册可用
    ///
    /// 仅当委派工具真实注册到工具集时才为 true；
    /// 为 false 时「多智能体协同」段不进入系统提示词，避免诱导模型幻觉调用未注册的工具。
    pub fn with_sub_agent_delegation_enabled(mut self, enabled: bool) -> Self {
        self.sub_agent_delegation_enabled = enabled;
        self
    }

    /// 设置子智能体身份（进入子智能体组装模式）
    pub fn with_sub_agent_identity(mut self, identity: SubAgentPromptIdentity) -> Self {
        self.sub_agent_identity = Some(identity);
        self
    }

    /// 设置实际注册工具集（子智能体模式裁剪提示词中点名的工具）
    pub fn with_available_tools(mut self, tools: std::collections::HashSet<String>) -> Self {
        self.available_tools = Some(tools);
        self
    }

    /// 设置 askUser 工具是否已注册（未注册时提示词不添加 askUser 相关描述）
    pub fn with_ask_user_enabled(mut self, enabled: bool) -> Self {
        self.ask_user_enabled = enabled;
        self
    }

    /// 设置使用等级（与工具分类裁剪、后台引擎门控同源；缺省回退初级）
    pub fn with_usage_level(mut self, level: UsageLevel) -> Self {
        self.usage_level = level;
        self
    }

    /// 是否子智能体组装模式
    pub(super) fn is_sub_agent_mode(&self) -> bool {
        self.sub_agent_identity.is_some()
    }

    /// searchContext 工具是否实际可用：委派工具已注册且未被权限禁用
    pub(super) fn search_context_available(&self) -> bool {
        self.sub_agent_delegation_enabled && self.tool_allowed("searchContext")
    }

    /// askUser 工具是否可用：已注册且未被权限禁用（未注册时提示词不提 askUser）
    pub(super) fn ask_user_available(&self) -> bool {
        self.ask_user_enabled && self.tool_allowed("askUser")
    }

    /// 判断工具是否可用：未配置权限或权限不是 No 即视为可用；
    /// 子智能体模式附加要求工具在实际注册工具集中
    pub(super) fn tool_allowed(&self, tool_name: &str) -> bool {
        if let Some(tools) = &self.available_tools {
            if !tools.contains(tool_name) {
                return false;
            }
        }
        if crate::tools::PERMISSION_EXEMPT_TOOLS.contains(&tool_name) {
            return true;
        }
        self.permission_map
            .as_ref()
            .and_then(|m| m.get(tool_name))
            != Some(&ToolPermissionType::No)
    }
}
