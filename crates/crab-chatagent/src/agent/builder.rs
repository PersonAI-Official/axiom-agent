use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::Mutex;

use crab_chatmodel::{ChatAiModelConfig, ChatContextManager, FunctionTool};
use crab_reactmodel::{ToolCategory, ToolPermissionChecker};

use crate::handler::HandlerContext;

use super::{AguiEventHandler, ChatAgent, ChatAgentOption};

// ─── 智能体构建器 ────────────────────────────────────────────

/// 智能体引擎构建器
///
/// 对应 Java: `PersonAgentEngineBuilder`
pub struct PersonAgentEngineBuilder {
    handler_context: Option<Arc<dyn HandlerContext>>,
    chat_agent_option: Option<ChatAgentOption>,
    chat_ai_model_config: Option<ChatAiModelConfig>,
    tool_map: HashMap<String, Arc<dyn FunctionTool>>,
    tool_categories: Vec<ToolCategory>,
    agui_event_handler: Option<AguiEventHandler>,
    agent_type: Option<String>,
    /// 子智能体标识（子智能体事件携带 subAgent 字段）
    sub_agent_ref: Option<crate::handler::SubAgentRef>,
    /// 初始上下文管理器（用于无状态恢复路径注入重建后的上下文）
    context_manager: Option<ChatContextManager>,
    /// 系统提示词覆盖（内置后台子智能体专属提示词，设置后跳过 SystemPromptHandler 组装）
    system_prompt_override: Option<String>,
    /// 子智能体提示词身份（local 子智能体：设置后走 SystemPromptHandler 全量组装的子智能体模式）
    sub_agent_prompt_identity: Option<crate::system_prompt::SubAgentPromptIdentity>,
    /// 提示词组装用的生效权限 map（子智能体模式，与 HashMapPermissionChecker 同源）
    prompt_permission_map: Option<HashMap<String, crab_reactmodel::ToolPermissionType>>,
    /// 工具权限检查器覆盖（子智能体使用，设置后不再读取主智能体的用户权限配置）
    tool_permission_checker: Option<Arc<dyn ToolPermissionChecker>>,
    /// 短期记忆写入模式覆盖（子智能体使用；不设置时按 agent_type 推导）
    short_term_memory_mode: Option<super::ShortTermMemoryMode>,
    /// 无状态挂起模式（delegated 子智能体：Ask 工具派发确认事件后直接挂起退出）
    stateless_suspend: bool,
    /// 委派工具名集合（命中即进入 Delegate 组：派生独立任务后本级挂起退出）
    delegate_tool_names: std::collections::HashSet<String>,
    /// 委派调用校验器（派生前过滤，校验失败的调用同步执行且不挂起）
    delegate_validator: Option<crab_reactmodel::DelegateValidator>,
    /// 委派任务完成回调（完成冒泡挂载点）
    delegate_completion_handler: Option<crab_reactmodel::DelegateCompletionHandler>,
    /// 向量嵌入处理器（背景知识检索的长期记忆向量召回；None 时退化为纯 FTS）
    embedding_provider: Option<Arc<dyn crate::handler::EmbeddingProvider>>,
    /// 默认常驻可见工具名列表（如 askUser 等核心工具），构造时从工具分类索引解析
    default_visible_tool_names: Vec<String>,
    /// 运维会话绑定的目标服务器提示词（None 时跳过注入）
    bound_servers_prompt: Option<String>,
    /// 运维会话绑定的目标数据源提示词（None 时跳过注入）
    bound_datasources_prompt: Option<String>,
    /// 运行中追加发送的用户消息队列（None 时 ChatAgent 自建空队列）
    pending_user_messages: Option<crab_reactmodel::PendingUserMessageQueue>,
}

impl PersonAgentEngineBuilder {
    pub fn new() -> Self {
        Self {
            handler_context: None,
            chat_agent_option: None,
            chat_ai_model_config: None,
            tool_map: HashMap::new(),
            tool_categories: Vec::new(),
            agui_event_handler: None,
            agent_type: None,
            sub_agent_ref: None,
            context_manager: None,
            system_prompt_override: None,
            sub_agent_prompt_identity: None,
            prompt_permission_map: None,
            tool_permission_checker: None,
            short_term_memory_mode: None,
            stateless_suspend: false,
            delegate_tool_names: std::collections::HashSet::new(),
            delegate_validator: None,
            delegate_completion_handler: None,
            embedding_provider: None,
            default_visible_tool_names: Vec::new(),
            bound_servers_prompt: None,
            bound_datasources_prompt: None,
            pending_user_messages: None,
        }
    }

    pub fn handler_context(mut self, ctx: Arc<dyn HandlerContext>) -> Self {
        self.handler_context = Some(ctx);
        self
    }

    pub fn chat_agent_option(mut self, opt: ChatAgentOption) -> Self {
        self.chat_agent_option = Some(opt);
        self
    }

    pub fn chat_ai_model_config(mut self, config: ChatAiModelConfig) -> Self {
        self.chat_ai_model_config = Some(config);
        self
    }

    pub fn tool(mut self, name: impl Into<String>, tool: Arc<dyn FunctionTool>) -> Self {
        self.tool_map.insert(name.into(), tool);
        self
    }

    pub fn tools(mut self, tools: HashMap<String, Arc<dyn FunctionTool>>) -> Self {
        self.tool_map = tools;
        self
    }

    pub fn tool_categories(mut self, categories: Vec<ToolCategory>) -> Self {
        self.tool_categories = categories;
        self
    }

    pub fn agui_event_handler(mut self, handler: AguiEventHandler) -> Self {
        self.agui_event_handler = Some(handler);
        self
    }

    pub fn agent_type(mut self, agent_type: impl Into<String>) -> Self {
        self.agent_type = Some(agent_type.into());
        self
    }

    /// 设置子智能体标识（子智能体事件携带 subAgent 字段）
    pub fn sub_agent_ref(mut self, sub_agent_ref: crate::handler::SubAgentRef) -> Self {
        self.sub_agent_ref = Some(sub_agent_ref);
        self
    }

    /// 设置系统提示词覆盖
    ///
    /// 用于内置后台子智能体：设置后 `build_system_prompt` 直接返回该内容，
    /// 跳过 `SystemPromptHandler` 的多段组装（含「多智能体协同」段）。
    pub fn system_prompt_override(mut self, prompt: impl Into<String>) -> Self {
        self.system_prompt_override = Some(prompt.into());
        self
    }

    /// 设置子智能体提示词身份（local 子智能体：走 SystemPromptHandler 全量组装的子智能体模式）
    pub fn sub_agent_prompt_identity(
        mut self,
        identity: crate::system_prompt::SubAgentPromptIdentity,
    ) -> Self {
        self.sub_agent_prompt_identity = Some(identity);
        self
    }

    /// 设置提示词组装用的生效权限 map（子智能体模式，与 HashMapPermissionChecker 同源）
    pub fn prompt_permission_map(
        mut self,
        map: HashMap<String, crab_reactmodel::ToolPermissionType>,
    ) -> Self {
        self.prompt_permission_map = Some(map);
        self
    }

    /// 设置工具权限检查器覆盖
    ///
    /// 用于子智能体：内置子智能体的工具集是系统白名单，全部直接执行，
    /// 与主智能体的用户权限配置（含「每次询问」）无关。
    pub fn tool_permission_checker(mut self, checker: Arc<dyn ToolPermissionChecker>) -> Self {
        self.tool_permission_checker = Some(checker);
        self
    }

    /// 设置短期记忆写入模式
    ///
    /// 用于子智能体：后台子智能体（前置检索/后置维护链）写 Disabled；
    /// 交互式子智能体（委派工具链路）写 Child 并携带父级会话 ID。
    pub fn short_term_memory_mode(mut self, mode: super::ShortTermMemoryMode) -> Self {
        self.short_term_memory_mode = Some(mode);
        self
    }

    /// 开启无状态挂起模式（delegated 子智能体：Ask 工具派发确认事件后直接挂起退出）
    pub fn stateless_suspend(mut self, enabled: bool) -> Self {
        self.stateless_suspend = enabled;
        self
    }

    /// 设置委派工具名集合（如 callSubAgent；命中即 Delegate 组派生 + 挂起退出）
    pub fn delegate_tool_names(mut self, names: std::collections::HashSet<String>) -> Self {
        self.delegate_tool_names = names;
        self
    }

    /// 设置委派调用校验器（派生前过滤，校验失败的调用同步执行且不挂起）
    pub fn delegate_validator(mut self, validator: crab_reactmodel::DelegateValidator) -> Self {
        self.delegate_validator = Some(validator);
        self
    }

    /// 设置委派任务完成回调（完成冒泡挂载点）
    pub fn delegate_completion_handler(
        mut self,
        handler: crab_reactmodel::DelegateCompletionHandler,
    ) -> Self {
        self.delegate_completion_handler = Some(handler);
        self
    }

    /// 注入初始上下文管理器
    ///
    /// 用于 `answer_ask_user` 无状态恢复路径：从 `short_term_memory` 重建上下文后，
    /// 通过此方法注入到 ChatAgent，`build_react_model` 会优先使用它而非创建新的。
    pub fn context_manager(mut self, cm: ChatContextManager) -> Self {
        self.context_manager = Some(cm);
        self
    }

    /// 设置向量嵌入处理器（主智能体背景知识检索的长期记忆向量召回）
    pub fn embedding_provider(
        mut self,
        provider: Arc<dyn crate::handler::EmbeddingProvider>,
    ) -> Self {
        self.embedding_provider = Some(provider);
        self
    }

    /// 设置默认常驻可见工具名列表（如 askUser 等核心工具），构造时从工具分类索引解析
    pub fn default_visible_tool_names(mut self, tool_names: Vec<String>) -> Self {
        self.default_visible_tool_names = tool_names;
        self
    }

    /// 设置运维会话绑定的目标服务器提示词（注入系统提示词「仅能操作」硬限制段）
    pub fn bound_servers_prompt(mut self, prompt: String) -> Self {
        self.bound_servers_prompt = Some(prompt);
        self
    }

    /// 设置运维会话绑定的目标数据源提示词（注入系统提示词「仅能操作」硬限制段）
    pub fn bound_datasources_prompt(mut self, prompt: String) -> Self {
        self.bound_datasources_prompt = Some(prompt);
        self
    }

    /// 设置运行中追加发送的用户消息队列（对话入口生产，与 ReAct 循环共享；
    /// 不设置时 ChatAgent 自建空队列，追加发送特性不生效）
    pub fn pending_user_messages(
        mut self,
        queue: crab_reactmodel::PendingUserMessageQueue,
    ) -> Self {
        self.pending_user_messages = Some(queue);
        self
    }

    /// 构建智能体
    ///
    /// 对应 Java: `PersonAgentEngineBuilder.build()`
    pub fn build(self) -> Result<ChatAgent, String> {
        let handler_context = self.handler_context
            .ok_or("handler_context 不能为空")?;
        let chat_agent_option = self.chat_agent_option
            .ok_or("chat_agent_option 不能为空")?;
        let chat_ai_model_config = self.chat_ai_model_config
            .ok_or("chat_ai_model_config 不能为空")?;
        let agui_event_handler = self.agui_event_handler
            .ok_or("agui_event_handler 不能为空")?;

        // 校验模型配置
        let vendor = chat_ai_model_config.vendor.as_deref().unwrap_or("openai");
        if vendor.eq_ignore_ascii_case("server_remote") {
            if chat_ai_model_config.remote_server_api_key.is_none() {
                return Err("server_remote 模式下 remote_server_api_key 不能为空".to_string());
            }
            if chat_ai_model_config.client_id.is_none() {
                return Err("server_remote 模式下 client_id 不能为空".to_string());
            }
            if chat_ai_model_config.public_key.is_none() {
                return Err("server_remote 模式下 public_key 不能为空".to_string());
            }
        } else {
            if chat_ai_model_config.api_key.is_none() {
                return Err("openai 模式下 api_key 不能为空".to_string());
            }
        }
        if chat_ai_model_config.model_url.is_none() {
            return Err("model_url 不能为空".to_string());
        }
        if chat_ai_model_config.model_code.is_none() {
            return Err("model_code 不能为空".to_string());
        }

        // 校验工具分类
        if chat_agent_option.react_max_iterations == 0 {
            return Err("react_max_iterations 必须大于 0".to_string());
        }

        Ok(ChatAgent {
            handler_context,
            agent_type: self.agent_type.unwrap_or_else(|| ChatAgent::AGENT_TYPE_MAIN.to_string()),
            sub_agent_ref: self.sub_agent_ref,
            system_prompt_override: self.system_prompt_override,
            sub_agent_prompt_identity: self.sub_agent_prompt_identity,
            prompt_permission_map: self.prompt_permission_map,
            tool_permission_checker: self.tool_permission_checker,
            short_term_memory_mode: self.short_term_memory_mode,
            stateless_suspend: self.stateless_suspend,
            delegate_tool_names: self.delegate_tool_names,
            delegate_validator: self.delegate_validator,
            delegate_completion_handler: self.delegate_completion_handler,
            last_run_suspended: std::sync::atomic::AtomicBool::new(false),
            tool_map: self.tool_map,
            tool_categories: self.tool_categories,
            chat_agent_option,
            chat_ai_model_config,
            agui_event_handler,
            active_react: Arc::new(Mutex::new(None)),
            initial_context_manager: Arc::new(Mutex::new(self.context_manager)),
            embedding_provider: self.embedding_provider,
            default_visible_tool_names: self.default_visible_tool_names,
            bound_servers_prompt: self.bound_servers_prompt,
            bound_datasources_prompt: self.bound_datasources_prompt,
            pending_user_messages: self
                .pending_user_messages
                .unwrap_or_else(crab_reactmodel::new_pending_user_message_queue),
            last_run_stopped: std::sync::atomic::AtomicBool::new(false),
        })
    }
}

impl Default for PersonAgentEngineBuilder {
    fn default() -> Self {
        Self::new()
    }
}
