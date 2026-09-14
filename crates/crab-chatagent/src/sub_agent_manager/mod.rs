//! 子智能体管理器
//!
//! 对应 Java: `agent.handler.SubAgentManager` + `agent.handler.SubAgentManagerDefault`
//!
//! 统一管理各类子智能体处理器，提供统一的访问入口。

pub mod registry;
pub mod router;
pub mod delegation;
pub mod db_handler;
pub mod maintenance;

pub use registry::ActiveSubAgentRegistry;
pub use router::{SubAgentChatRouter, SubAgentChatHandlerImpl};
pub use delegation::ConfiguredDelegationHandler;

use std::collections::HashMap;
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;

use parking_lot::Mutex;
use tokio::task::JoinHandle;
use tracing::info;

use crab_chatmodel::{ChatAiModelConfig, ChatContextManager};
use crab_reactmodel::ToolCategory;

use crate::agent::{ChatAgentOptionBuilder, SubAgentTypeEnum};
use crate::handler::{
    DelegationContext, EmbeddingProvider, HandlerContext, SubAgentChatHandler,
};
use crate::AguiEventHandler;

/// 子智能体单次执行的整体超时时间
pub(super) const SUB_AGENT_TIMEOUT: Duration = Duration::from_secs(300);

/// 最大委派深度（子智能体级数，主智能体不计入）
pub const MAX_DELEGATION_DEPTH: u32 = 3;

/// 委派工具名（ReAct 引擎 Delegate 组判定依据）
pub const CALL_SUB_AGENT_TOOL_NAME: &str = "callSubAgent";

/// 子智能体挂起退出标记
///
/// 子智能体（delegated）遇 ASK 确认或委派下级后挂起退出，同步调用链无法拿到最终结果，
/// 以该标记作为返回值；派生任务的完成回调识别标记后不做完成冒泡，
/// 等待确认重建/下级完成后由恢复路径回落父级。
pub const SUB_AGENT_SUSPENDED_MARKER: &str = "[[SUB_AGENT_SUSPENDED]]";

/// 长期记忆维护子智能体 ID（触发时先维护对话记录节点再进入 ReAct 循环）
const LONG_MEMORY_SUB_AGENT_ID: &str = "long_memory";

/// 后置维护链子智能体（长期记忆 / 本体论 / 技能提炼）
///
/// 会话结束后的后台维护任务，执行过程不推送到对话页面：
/// 构建 ChatAgent 时使用事件丢弃器，既不向前端推送 AGUI 事件，也不落 event_record。
const POST_MAINTENANCE_SUB_AGENT_IDS: [&str; 3] = [
    LONG_MEMORY_SUB_AGENT_ID,
    "ontology",
    "skill_refiner",
];

/// 事件丢弃器：后置维护链子智能体不向对话页面推送 AGUI 事件
pub(super) fn noop_agui_event_handler() -> AguiEventHandler {
    Arc::new(|_| {})
}

pub(super) const SEARCH_CONTEXT_CHAR_BUDGET: usize = 8000;

static SUB_AGENT_PROMPT_CACHE: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();

pub(super) fn sub_agent_prompt_cache() -> &'static Mutex<HashMap<String, Option<String>>> {
    SUB_AGENT_PROMPT_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

// ─── 子智能体管理器 trait ─────────────────────────────────────

/// 子智能体管理器
///
/// 对应 Java: `SubAgentManager`
///
/// 统一管理各类子智能体处理器，提供统一的访问入口。
#[async_trait::async_trait]
pub trait SubAgentManager: Send + Sync {
    /// 获取背景知识检索处理器
    fn search_context_handler(&self) -> Option<Arc<dyn SubAgentChatHandler>>;

    /// 获取长期记忆维护处理器
    fn long_memory_handler(&self) -> Option<Arc<dyn SubAgentChatHandler>>;

    /// 获取本体论维护处理器
    fn ontology_handler(&self) -> Option<Arc<dyn SubAgentChatHandler>>;

    /// 获取技能提炼处理器
    fn skill_refiner_handler(&self) -> Option<Arc<dyn SubAgentChatHandler>>;

    /// 停止所有子智能体正在执行的 ReAct 循环
    fn stop_all_react_loops(&self);

    /// 注册后置维护链任务句柄（新任务注册时中止旧任务，停止时随子智能体一并中止）
    fn register_maintenance_task(&self, _handle: JoinHandle<()>) {}

    /// 按子智能体 ID 路由委派调用
    ///
    /// 内置 ID（search_context/long_memory/ontology）路由到对应处理器；
    /// 数据库 local/virtual 类型按 DB 配置动态构建执行；
    /// 未知 ID 返回明确错误文本。
    ///
    /// `context` 为委派调用上下文（父级会话信息），仅 DB local/virtual 类型的交互式执行消费；
    /// 内置后台处理器忽略该上下文，维持不写 short_term_memory、always-Run 不变。
    async fn chat_with_sub_agent_by_id(
        &self,
        sub_agent_id: &str,
        content: &str,
        context: &DelegationContext,
    ) -> String;

    /// 校验委派目标是否存在且可委派（委派即挂起的派生前过滤）
    ///
    /// 内置 ID 与 DB local/virtual 类型通过；未知 ID 返回错误文本。
    /// 默认实现不校验（直接通过）。
    fn validate_delegation_target(&self, sub_agent_id: &str) -> Result<(), String> {
        let _ = sub_agent_id;
        Ok(())
    }

    /// 无状态重建 DB local 子智能体并以既有上下文续跑（确认/冒泡恢复路径）
    ///
    /// `context` 携带父级会话信息（parent_conversation_id / parent_invocation_id）；
    /// 调用链的祖先序列与深度在重建时降级为本级重新开始（循环/深度防护对
    /// 重建后的新委派仍生效，链路信息从本级起算）。
    /// 默认实现返回未找到错误文本。
    async fn resume_sub_agent_with_context(
        &self,
        sub_agent_id: &str,
        context_manager: ChatContextManager,
        conversation_id: &str,
        context: DelegationContext,
        invocation_id: Option<String>,
    ) -> String {
        let _ = (context_manager, conversation_id, context, invocation_id);
        format!("子智能体委派失败：未找到 ID 为 {} 的子智能体", sub_agent_id)
    }
}

// ─── 子智能体管理器默认实现 ───────────────────────────────────

/// 子智能体管理器默认实现
///
/// 对应 Java: `SubAgentManagerDefault`
///
/// 统一初始化与管理设计文档中定义的全部子智能体处理器。
pub struct SubAgentManagerDefault {
    pub(super) search_context_handler: Option<Arc<dyn SubAgentChatHandler>>,
    pub(super) long_memory_handler: Option<Arc<dyn SubAgentChatHandler>>,
    pub(super) ontology_handler: Option<Arc<dyn SubAgentChatHandler>>,
    pub(super) skill_refiner_handler: Option<Arc<dyn SubAgentChatHandler>>,
    pub(super) active_agents: Arc<ActiveSubAgentRegistry>,
    pub(super) maintenance_task: Arc<Mutex<Option<JoinHandle<()>>>>,
    pub(super) handler_context: Arc<dyn HandlerContext>,
    pub(super) chat_ai_model_config: ChatAiModelConfig,
    pub(super) agui_event_handler: AguiEventHandler,
    pub(super) all_tool_categories: Vec<ToolCategory>,
    /// 自身 Arc 弱引用（构建后由调用方经 `bind_self` 绑定），
    /// 供配置驱动的委派 handler 回溯到按 ID 路由
    pub(super) self_ref: OnceLock<Weak<SubAgentManagerDefault>>,
    /// 委派任务完成回调（完成冒泡，由 src-tauri 注入并贯通到各级子智能体引擎）
    pub(super) delegate_completion_handler: OnceLock<crab_reactmodel::DelegateCompletionHandler>,
    /// 模型上下文窗口解析器（与主智能体共享，压缩预算 = 真实窗口 × 80%）
    pub(super) context_window_resolver: Arc<dyn crate::util::ModelContextWindowResolver>,
}

impl SubAgentManagerDefault {
    /// 创建子智能体管理器
    pub fn new(
        chat_ai_model_config: &ChatAiModelConfig,
        handler_context: Arc<dyn HandlerContext>,
        embedding_provider: Option<Arc<dyn EmbeddingProvider>>,
        agui_event_handler: AguiEventHandler,
        all_tool_categories: Vec<ToolCategory>,
        context_window_resolver: Arc<dyn crate::util::ModelContextWindowResolver>,
    ) -> Self {
        let main_agent_name = Self::resolve_main_agent_name(handler_context.as_ref());
        let main_agent_description = Self::resolve_main_agent_description(handler_context.as_ref());
        let active_agents = Arc::new(ActiveSubAgentRegistry::default());
        let maintenance_task = Arc::new(Mutex::new(None));

        let search_context_handler = Self::build_search_context_handler(
            chat_ai_model_config,
            handler_context.clone(),
            embedding_provider.clone(),
            &main_agent_name,
            &main_agent_description,
            agui_event_handler.clone(),
            all_tool_categories.clone(),
            active_agents.clone(),
            &context_window_resolver,
        );
        let long_memory_handler = Self::build_long_memory_handler(
            chat_ai_model_config,
            handler_context.clone(),
            embedding_provider.clone(),
            &main_agent_name,
            &main_agent_description,
            all_tool_categories.clone(),
            active_agents.clone(),
            &context_window_resolver,
        );
        let ontology_handler = Self::build_ontology_handler(
            chat_ai_model_config,
            handler_context.clone(),
            embedding_provider,
            &main_agent_name,
            &main_agent_description,
            all_tool_categories.clone(),
            active_agents.clone(),
            &context_window_resolver,
        );
        let skill_refiner_handler = Self::build_skill_refiner_handler(
            chat_ai_model_config,
            handler_context.clone(),
            &main_agent_name,
            &main_agent_description,
            all_tool_categories.clone(),
            active_agents.clone(),
            &context_window_resolver,
        );

        Self {
            search_context_handler,
            long_memory_handler,
            ontology_handler,
            skill_refiner_handler,
            active_agents,
            maintenance_task,
            handler_context,
            chat_ai_model_config: chat_ai_model_config.clone(),
            agui_event_handler,
            all_tool_categories,
            self_ref: OnceLock::new(),
            delegate_completion_handler: OnceLock::new(),
            context_window_resolver,
        }
    }

    /// 绑定自身 Arc 弱引用（构建完成后由调用方调用一次），
    /// 未绑定时配置驱动的委派工具不会注入（行为与之前一致）
    pub fn bind_self(self: &Arc<Self>) {
        let _ = self.self_ref.set(Arc::downgrade(self));
    }

    /// 注入委派任务完成回调（完成冒泡，贯通到各级子智能体引擎）
    pub fn set_delegate_completion_handler(
        &self,
        handler: crab_reactmodel::DelegateCompletionHandler,
    ) {
        let _ = self.delegate_completion_handler.set(handler);
    }

    /// 内置子智能体 ID 路由
    pub(super) fn builtin_handler(&self, sub_agent_id: &str) -> Option<Arc<dyn SubAgentChatHandler>> {
        match sub_agent_id {
            "search_context" => self.search_context_handler.clone(),
            "long_memory" => self.long_memory_handler.clone(),
            "ontology" => self.ontology_handler.clone(),
            "skill_refiner" => self.skill_refiner_handler.clone(),
            _ => None,
        }
    }

    fn resolve_main_agent_name(handler_context: &dyn HandlerContext) -> String {
        let name = handler_context
            .agent_config_handler()
            .get_agent_info()
            .agent_name
            .trim()
            .to_string();
        if name.is_empty() { "主智能体".to_string() } else { name }
    }

    fn resolve_main_agent_description(handler_context: &dyn HandlerContext) -> String {
        handler_context
            .agent_config_handler()
            .get_agent_info()
            .description
            .clone()
    }

    /// 构建背景知识检索处理器
    fn build_search_context_handler(
        chat_ai_model_config: &ChatAiModelConfig,
        handler_context: Arc<dyn HandlerContext>,
        _embedding_provider: Option<Arc<dyn EmbeddingProvider>>,
        main_agent_name: &str,
        main_agent_description: &str,
        agui_event_handler: AguiEventHandler,
        all_tool_categories: Vec<ToolCategory>,
        active_agents: Arc<ActiveSubAgentRegistry>,
        context_window_resolver: &Arc<dyn crate::util::ModelContextWindowResolver>,
    ) -> Option<Arc<dyn SubAgentChatHandler>> {
        let prompt = Self::load_sub_agent_prompt_cached("searchContextAgentPrompt")
            .unwrap_or_default();
        let prompt = Self::replace_prompt_vars(&prompt, main_agent_name, main_agent_description);

        let agent_option = ChatAgentOptionBuilder::new()
            .agent_id(handler_context.agent_id())
            .data_dir(handler_context.data_dir())
            .workspace(handler_context.workspace())
            .agent_base_url("http://localhost")
            .agent_apikey("internal")
            .workspace_id(handler_context.workspace_id())
            .quest_id(handler_context.quest_id())
            .react_max_iterations(20)
            .context_window_resolver(context_window_resolver.clone())
            .build()
            .ok()?;

        Some(Arc::new(SubAgentChatHandlerImpl::new(
            prompt,
            "search_context".to_string(),
            "背景知识检索".to_string(),
            "search".to_string(),
            chat_ai_model_config.clone(),
            handler_context,
            agent_option,
            vec![
                "graphRead".to_string(),
            ],
            all_tool_categories,
            agui_event_handler,
            active_agents,
        )))
    }

    /// 构建长期记忆维护处理器
    fn build_long_memory_handler(
        chat_ai_model_config: &ChatAiModelConfig,
        handler_context: Arc<dyn HandlerContext>,
        _embedding_provider: Option<Arc<dyn EmbeddingProvider>>,
        main_agent_name: &str,
        main_agent_description: &str,
        all_tool_categories: Vec<ToolCategory>,
        active_agents: Arc<ActiveSubAgentRegistry>,
        context_window_resolver: &Arc<dyn crate::util::ModelContextWindowResolver>,
    ) -> Option<Arc<dyn SubAgentChatHandler>> {
        let prompt = Self::load_sub_agent_prompt_cached("longMemoryManagerAgentPrompt")
            .unwrap_or_default();
        let prompt = Self::replace_prompt_vars(&prompt, main_agent_name, main_agent_description);

        let agent_option = ChatAgentOptionBuilder::new()
            .agent_id(handler_context.agent_id())
            .data_dir(handler_context.data_dir())
            .workspace(handler_context.workspace())
            .agent_base_url("http://localhost")
            .agent_apikey("internal")
            .workspace_id(handler_context.workspace_id())
            .quest_id(handler_context.quest_id())
            .react_max_iterations(20)
            .context_window_resolver(context_window_resolver.clone())
            .build()
            .ok()?;

        let agui_handle: AguiEventHandler = Arc::new(|_event| {});

        Some(Arc::new(SubAgentChatHandlerImpl::new(
            prompt,
            "long_memory".to_string(),
            "长期记忆维护".to_string(),
            "memory".to_string(),
            chat_ai_model_config.clone(),
            handler_context,
            agent_option,
            vec![
                "graphRead".to_string(),
                "graphWrite".to_string(),
            ],
            all_tool_categories,
            agui_handle,
            active_agents,
        )))
    }

    /// 构建本体论维护处理器
    fn build_ontology_handler(
        chat_ai_model_config: &ChatAiModelConfig,
        handler_context: Arc<dyn HandlerContext>,
        _embedding_provider: Option<Arc<dyn EmbeddingProvider>>,
        main_agent_name: &str,
        main_agent_description: &str,
        all_tool_categories: Vec<ToolCategory>,
        active_agents: Arc<ActiveSubAgentRegistry>,
        context_window_resolver: &Arc<dyn crate::util::ModelContextWindowResolver>,
    ) -> Option<Arc<dyn SubAgentChatHandler>> {
        let prompt = Self::load_sub_agent_prompt_cached("ontologyMaintenanceAgentPrompt")
            .unwrap_or_default();
        let prompt = Self::replace_prompt_vars(&prompt, main_agent_name, main_agent_description);

        let agent_option = ChatAgentOptionBuilder::new()
            .agent_id(handler_context.agent_id())
            .data_dir(handler_context.data_dir())
            .workspace(handler_context.workspace())
            .agent_base_url("http://localhost")
            .agent_apikey("internal")
            .workspace_id(handler_context.workspace_id())
            .quest_id(handler_context.quest_id())
            .react_max_iterations(20)
            .context_window_resolver(context_window_resolver.clone())
            .build()
            .ok()?;

        let agui_handle: AguiEventHandler = Arc::new(|_event| {});

        Some(Arc::new(SubAgentChatHandlerImpl::new(
            prompt,
            "ontology".to_string(),
            "本体论维护".to_string(),
            "ontology".to_string(),
            chat_ai_model_config.clone(),
            handler_context,
            agent_option,
            vec![
                "graphRead".to_string(),
                "graphWrite".to_string(),
            ],
            all_tool_categories,
            agui_handle,
            active_agents,
        )))
    }

    /// 构建技能提炼处理器
    fn build_skill_refiner_handler(
        chat_ai_model_config: &ChatAiModelConfig,
        handler_context: Arc<dyn HandlerContext>,
        main_agent_name: &str,
        main_agent_description: &str,
        all_tool_categories: Vec<ToolCategory>,
        active_agents: Arc<ActiveSubAgentRegistry>,
        context_window_resolver: &Arc<dyn crate::util::ModelContextWindowResolver>,
    ) -> Option<Arc<dyn SubAgentChatHandler>> {
        let prompt = Self::load_sub_agent_prompt_cached("skillRefinerAgentPrompt")
            .unwrap_or_default();
        let prompt = Self::replace_prompt_vars(&prompt, main_agent_name, main_agent_description);

        let agent_option = ChatAgentOptionBuilder::new()
            .agent_id(handler_context.agent_id())
            .data_dir(handler_context.data_dir())
            .workspace(handler_context.workspace())
            .agent_base_url("http://localhost")
            .agent_apikey("internal")
            .workspace_id(handler_context.workspace_id())
            .quest_id(handler_context.quest_id())
            .react_max_iterations(20)
            .context_window_resolver(context_window_resolver.clone())
            .build()
            .ok()?;

        let agui_handle: AguiEventHandler = Arc::new(|_event| {});

        Some(Arc::new(SubAgentChatHandlerImpl::new(
            prompt,
            "skill_refiner".to_string(),
            "技能提炼".to_string(),
            "skill_refiner".to_string(),
            chat_ai_model_config.clone(),
            handler_context,
            agent_option,
            vec![
                "skillRead".to_string(),
                "skillWrite".to_string(),
            ],
            all_tool_categories,
            agui_handle,
            active_agents,
        )))
    }

    /// 加载子智能体提示词文件（带缓存：原始文件内容只读一次，变量替换在调用方进行）
    fn load_sub_agent_prompt_cached(name: &str) -> Option<String> {
        if let Some(cached) = sub_agent_prompt_cache().lock().get(name) {
            return cached.clone();
        }
        let content = Self::load_sub_agent_prompt(name);
        sub_agent_prompt_cache()
            .lock()
            .insert(name.to_string(), content.clone());
        content
    }

    /// 加载子智能体提示词文件
    fn load_sub_agent_prompt(name: &str) -> Option<String> {
        // 尝试从 resources/ai/subAgent/ 目录加载
        let paths = [
            format!("resources/ai/subAgent/{}.txt", name),
        ];
        for path in &paths {
            if let Ok(content) = std::fs::read_to_string(path) {
                return Some(content);
            }
        }
        // 尝试从 exe 所在目录加载（打包后环境）
        if let Ok(exe) = std::env::current_exe() {
            if let Some(exe_dir) = exe.parent() {
                let path = exe_dir.join(format!("resources/ai/subAgent/{}.txt", name));
                if let Ok(content) = std::fs::read_to_string(&path) {
                    return Some(content);
                }
            }
        }
        // 尝试从 CARGO_MANIFEST_DIR 的父目录加载
        if let Ok(manifest_dir) = std::env::var("CARGO_MANIFEST_DIR") {
            let base = std::path::Path::new(&manifest_dir).parent()?;
            let path = base.join(format!("resources/ai/subAgent/{}.txt", name));
            if let Ok(content) = std::fs::read_to_string(&path) {
                return Some(content);
            }
        }
        // 尝试从 CARGO_MANIFEST_DIR 的祖父目录（workspace 根）加载
        if let Ok(manifest_dir) = std::env::var("CARGO_MANIFEST_DIR") {
            if let Some(base) = std::path::Path::new(&manifest_dir).parent().and_then(|p| p.parent()) {
                let path = base.join(format!("resources/ai/subAgent/{}.txt", name));
                if let Ok(content) = std::fs::read_to_string(&path) {
                    return Some(content);
                }
            }
        }
        // 尝试从当前工作目录加载
        if let Ok(cwd) = std::env::current_dir() {
            let path = cwd.join(format!("resources/ai/subAgent/{}.txt", name));
            if let Ok(content) = std::fs::read_to_string(&path) {
                return Some(content);
            }
        }
        None
    }

    /// 替换提示词中的变量
    fn replace_prompt_vars(prompt: &str, main_agent_name: &str, main_agent_description: &str) -> String {
        prompt
            .replace("${mainAgentName}", main_agent_name)
            .replace("${mainAgentDescription}", main_agent_description)
    }
}

#[async_trait::async_trait]
impl SubAgentManager for SubAgentManagerDefault {
    fn search_context_handler(&self) -> Option<Arc<dyn SubAgentChatHandler>> {
        self.search_context_handler.clone()
    }

    fn long_memory_handler(&self) -> Option<Arc<dyn SubAgentChatHandler>> {
        self.long_memory_handler.clone()
    }

    fn ontology_handler(&self) -> Option<Arc<dyn SubAgentChatHandler>> {
        self.ontology_handler.clone()
    }

    fn skill_refiner_handler(&self) -> Option<Arc<dyn SubAgentChatHandler>> {
        self.skill_refiner_handler.clone()
    }

    fn stop_all_react_loops(&self) {
        if let Some(handle) = self.maintenance_task.lock().take() {
            handle.abort();
            info!("已中止后置维护链任务");
        }
        self.active_agents.stop_all();
        info!("已请求停止所有子智能体 ReAct 循环");
    }

    fn register_maintenance_task(&self, handle: JoinHandle<()>) {
        if let Some(previous) = self.maintenance_task.lock().replace(handle) {
            previous.abort();
        }
    }

    async fn chat_with_sub_agent_by_id(
        &self,
        sub_agent_id: &str,
        content: &str,
        context: &DelegationContext,
    ) -> String {
        if let Some(handler) = self.builtin_handler(sub_agent_id) {
            return handler.chat_with_sub_agent(sub_agent_id, content).await;
        }
        let info = match self.handler_context.sub_agent_handler().get_sub_agent(sub_agent_id) {
            Some(info) => info,
            None => {
                return format!("子智能体委派失败：未找到 ID 为 {} 的子智能体", sub_agent_id);
            }
        };
        self.run_db_sub_agent(&info, content, context).await
    }

    fn validate_delegation_target(&self, sub_agent_id: &str) -> Result<(), String> {
        if self.builtin_handler(sub_agent_id).is_some() {
            return Ok(());
        }
        match self.handler_context.sub_agent_handler().get_sub_agent(sub_agent_id) {
            None => Err(format!(
                "子智能体委派失败：未找到 ID 为 {} 的子智能体",
                sub_agent_id
            )),
            Some(info) => match SubAgentTypeEnum::from_code(&info.r#type) {
                // local 子智能体即 ai_agent，仅允许委派当前智能体配置的下级
                SubAgentTypeEnum::Local => {
                    let children = self
                        .handler_context
                        .sub_agent_handler()
                        .list_configured_children(self.handler_context.agent_id());
                    if children.iter().any(|c| c == sub_agent_id) {
                        Ok(())
                    } else {
                        Err(format!(
                            "子智能体 {} 未配置为当前智能体的下级，不可委派",
                            info.sub_agent_name
                        ))
                    }
                }
                // virtual 子智能体由当前智能体经 addVirtualSubAgent 创建，直接放行
                SubAgentTypeEnum::Virtual => Ok(()),
            },
        }
    }

    async fn resume_sub_agent_with_context(
        &self,
        sub_agent_id: &str,
        context_manager: ChatContextManager,
        conversation_id: &str,
        context: DelegationContext,
        invocation_id: Option<String>,
    ) -> String {
        let info = match self.handler_context.sub_agent_handler().get_sub_agent(sub_agent_id) {
            Some(info) => info,
            None => {
                return format!("子智能体委派失败：未找到 ID 为 {} 的子智能体", sub_agent_id);
            }
        };
        // 重建调用链上下文：祖先序列降级为 [主 agent_id, 本级 ID]，深度按 1 级起算
        let child_context = DelegationContext {
            parent_conversation_id: context.parent_conversation_id.clone(),
            parent_invocation_id: context.parent_invocation_id.clone(),
            ancestor_sub_agent_ids: vec![
                self.handler_context.agent_id().to_string(),
                info.sub_agent_id.clone(),
            ],
            depth: 1,
        };
        let invocation_id = invocation_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let handler = match self.build_db_handler(&info, child_context, invocation_id) {
            Ok(h) => h,
            Err(message) => return message,
        };
        handler.resume_sub_agent_chat(context_manager, conversation_id).await
    }
}

/// 校验子智能体专属提示词：为空时返回错误文本，调用方据此跳过本次执行
pub(super) fn resolve_system_prompt_override(system_prompt: &str, sub_agent_name: &str) -> Result<(), String> {
    if system_prompt.trim().is_empty() {
        Err(format!(
            "子智能体 {} 专属提示词为空，跳过本次执行",
            sub_agent_name
        ))
    } else {
        Ok(())
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
    use crab_reactmodel::ToolPermissionType;
    use crate::agent::{ChatAgent, ChatAgentOption, PersonAgentEngineBuilder};
    use crate::handler::{
        AgentConfigHandler, MemoryGraphHandler, MemoryOriHandler, MemoryOrganization,
        MemoryShortHandler, ScheduleHandler, SubAgentHandler, ToolLocalExecHandler,
    };
    use crate::SubAgentInfo;

    #[test]
    fn empty_system_prompt_returns_error() {
        let result = resolve_system_prompt_override("", "长期记忆维护");
        assert_eq!(
            result.unwrap_err(),
            "子智能体 长期记忆维护 专属提示词为空，跳过本次执行"
        );
    }

    #[test]
    fn whitespace_only_system_prompt_returns_error() {
        assert!(resolve_system_prompt_override("  \n\t ", "long_memory").is_err());
    }

    #[test]
    fn non_empty_system_prompt_passes() {
        assert!(resolve_system_prompt_override("你是子智能体", "长期记忆维护").is_ok());
    }

    pub(super) struct MockSubAgentHandler {
        pub(super) records: Vec<SubAgentInfo>,
        pub(super) children: Vec<String>,
        pub(super) sub_permission_map: HashMap<String, ToolPermissionType>,
        pub(super) main_permission_map: HashMap<String, ToolPermissionType>,
    }

    impl SubAgentHandler for MockSubAgentHandler {
        fn list_sub_agents(&self) -> Vec<SubAgentInfo> { self.records.clone() }
        fn get_sub_agent(&self, id: &str) -> Option<SubAgentInfo> {
            self.records.iter().find(|r| r.sub_agent_id == id).cloned()
        }
        fn list_configured_children(&self, _source_agent_id: &str) -> Vec<String> {
            self.children.clone()
        }
        fn add_virtual_sub_agent(&self, _info: SubAgentInfo) -> String { "id".to_string() }
        fn delete_virtual_sub_agent(&self, _id: &str) -> bool { true }
        fn tool_permission_map(
            &self,
            sub_agent_id: &str,
        ) -> HashMap<String, ToolPermissionType> {
            if sub_agent_id == "agent-1" {
                self.main_permission_map.clone()
            } else {
                self.sub_permission_map.clone()
            }
        }
    }

    #[derive(Default)]
    pub(super) struct MockHandlerContext {
        pub(super) sub_agent_handler: MockSubAgentHandler,
        pub(super) permission_map: HashMap<String, ToolPermissionType>,
    }

    impl Default for MockSubAgentHandler {
        fn default() -> Self {
            Self {
                records: vec![],
                children: vec![],
                sub_permission_map: HashMap::new(),
                main_permission_map: HashMap::new(),
            }
        }
    }

    impl HandlerContext for MockHandlerContext {
        fn agent_id(&self) -> &str { "agent-1" }
        fn data_dir(&self) -> &str { "" }
        fn workspace_id(&self) -> &str { "ws-1" }
        fn workspace(&self) -> &str { "/tmp/ws" }
        fn quest_id(&self) -> &str { "quest-1" }
        fn memory_graph_handler(&self) -> &dyn MemoryGraphHandler { unimplemented!() }
        fn memory_ori_handler(&self) -> &dyn MemoryOriHandler { unimplemented!() }
        fn memory_short_handler(&self) -> &dyn MemoryShortHandler { unimplemented!() }
        fn local_tool_exec_handler(&self) -> &dyn ToolLocalExecHandler { unimplemented!() }
        fn multi_channel_handler(&self) -> &dyn crate::handler::MultiChannelHandler { unimplemented!() }
        fn schedule_handler(&self) -> &dyn ScheduleHandler { unimplemented!() }
        fn sub_agent_handler(&self) -> &dyn SubAgentHandler { &self.sub_agent_handler }
        fn skill_handler(&self) -> &dyn crate::handler::SkillHandler { unimplemented!() }
        fn todo_handler(&self) -> &dyn crate::handler::TodoHandler { unimplemented!() }
        fn agent_config_handler(&self) -> &dyn AgentConfigHandler { unimplemented!() }
        fn agent_config_handler_arc(&self) -> Arc<dyn AgentConfigHandler> { unimplemented!() }
        fn sub_agent_handler_arc(&self) -> Arc<dyn SubAgentHandler> { unimplemented!() }
        fn skill_handler_arc(&self) -> Arc<dyn crate::handler::SkillHandler> { unimplemented!() }
        fn tool_permission_map(&self) -> &HashMap<String, ToolPermissionType> { &self.permission_map }
        fn search_client(&self) -> Option<&dyn crate::handler::SearchClient> { None }
        fn memory_organization(&self) -> &dyn MemoryOrganization { unimplemented!() }
        fn set_memory_organization(&self, _org: Box<dyn MemoryOrganization>) { unimplemented!() }
        fn shared_sequence(&self) -> &AtomicI64 { unimplemented!() }
    }

    pub(super) struct MockChatHandler;

    #[async_trait::async_trait]
    impl SubAgentChatHandler for MockChatHandler {
        async fn chat_with_sub_agent(&self, _sub_agent_id: &str, _content: &str) -> String {
            "builtin-reply".to_string()
        }
        async fn search_context(&self, _task_content: &str) -> String {
            "builtin-context".to_string()
        }
    }

    pub(super) fn build_test_manager() -> SubAgentManagerDefault {
        build_test_manager_with_records(vec![])
    }

    pub(super) fn build_test_manager_with_records(records: Vec<SubAgentInfo>) -> SubAgentManagerDefault {
        build_test_manager_with_records_and_children(records, vec![])
    }

    pub(super) fn build_test_manager_with_records_and_children(
        records: Vec<SubAgentInfo>,
        children: Vec<String>,
    ) -> SubAgentManagerDefault {
        SubAgentManagerDefault {
            search_context_handler: None,
            long_memory_handler: None,
            ontology_handler: None,
            skill_refiner_handler: None,
            active_agents: Arc::new(ActiveSubAgentRegistry::default()),
            maintenance_task: Arc::new(Mutex::new(None)),
            handler_context: Arc::new(MockHandlerContext {
                sub_agent_handler: MockSubAgentHandler {
                    records,
                    children,
                    ..Default::default()
                },
                permission_map: HashMap::new(),
            }),
            chat_ai_model_config: ChatAiModelConfig::default(),
            agui_event_handler: Arc::new(|_| {}),
            all_tool_categories: vec![],
            self_ref: OnceLock::new(),
            delegate_completion_handler: OnceLock::new(),
            context_window_resolver: Arc::new(crate::util::FixedModelContextWindowResolver(
                crate::util::FALLBACK_MODEL_CONTEXT_WINDOW,
            )),
        }
    }

    #[tokio::test]
    async fn register_maintenance_task_aborts_previous_and_stop_aborts_current() {
        let manager = build_test_manager();

        let flag_a = Arc::new(AtomicBool::new(false));
        manager.register_maintenance_task(spawn_flag_task(flag_a.clone()));
        let flag_b = Arc::new(AtomicBool::new(false));
        manager.register_maintenance_task(spawn_flag_task(flag_b.clone()));
        tokio::task::yield_now().await;
        assert!(flag_a.load(Ordering::SeqCst));
        assert!(!flag_b.load(Ordering::SeqCst));

        manager.stop_all_react_loops();
        tokio::task::yield_now().await;
        assert!(flag_b.load(Ordering::SeqCst));
    }

    #[test]
    fn prompt_cache_loads_real_prompt_and_reuses_it() {
        let name = "longMemoryManagerAgentPrompt";
        let first = SubAgentManagerDefault::load_sub_agent_prompt_cached(name);
        assert!(
            first.as_deref().map_or(false, |c| c.contains("no long memory change")),
            "提示词文件应能通过路径回退加载"
        );
        assert!(sub_agent_prompt_cache().lock().contains_key(name));
        let second = SubAgentManagerDefault::load_sub_agent_prompt_cached(name);
        assert_eq!(first, second);
    }

    #[tokio::test]
    async fn chat_by_id_routes_to_builtin_handler() {
        let mut manager = build_test_manager();
        manager.ontology_handler = Some(Arc::new(MockChatHandler));
        let reply = manager
            .chat_with_sub_agent_by_id("ontology", "task", &DelegationContext::default())
            .await;
        assert_eq!(reply, "builtin-reply");
    }

    #[tokio::test]
    async fn chat_by_id_unknown_id_returns_error() {
        let manager = build_test_manager();
        let reply = manager
            .chat_with_sub_agent_by_id("no-such-agent", "task", &DelegationContext::default())
            .await;
        assert!(reply.starts_with("子智能体"));
        assert!(reply.contains("no-such-agent"));
    }

    #[tokio::test]
    async fn chat_by_id_db_local_with_empty_prompt_skips_early_exit() {
        let manager = build_test_manager_with_records(vec![SubAgentInfo {
            sub_agent_id: "local-1".to_string(),
            sub_agent_name: "本地智能体".to_string(),
            r#type: "local".to_string(),
            tool_categories: "[\"graphRead\"]".to_string(),
            system_prompt: None,
            ..Default::default()
        }]);
        let reply = manager
            .chat_with_sub_agent_by_id("local-1", "task", &DelegationContext::default())
            .await;
        assert!(!reply.contains("专属提示词为空"));
    }

    #[tokio::test]
    async fn chat_by_id_virtual_type_runs_db_build() {
        let manager = build_test_manager_with_records(vec![SubAgentInfo {
            sub_agent_id: "virtual-1".to_string(),
            sub_agent_name: "临时智能体".to_string(),
            r#type: "virtual".to_string(),
            tool_categories: "[\"graphRead\"]".to_string(),
            system_prompt: None,
            ..Default::default()
        }]);
        let reply = manager
            .chat_with_sub_agent_by_id("virtual-1", "task", &DelegationContext::default())
            .await;
        assert!(!reply.contains("暂不支持"), "virtual 类型应走 DB 构建执行路径");
        assert!(!reply.contains("专属提示词为空"), "virtual 无专属提示词不应早退");
    }

    #[tokio::test]
    async fn validate_delegation_target_checks_existence_and_type() {
        let manager = build_test_manager_with_records_and_children(
            vec![
                SubAgentInfo {
                    sub_agent_id: "local-1".to_string(),
                    sub_agent_name: "本地智能体".to_string(),
                    r#type: "local".to_string(),
                    ..Default::default()
                },
                SubAgentInfo {
                    sub_agent_id: "local-2".to_string(),
                    sub_agent_name: "未配置下级".to_string(),
                    r#type: "local".to_string(),
                    ..Default::default()
                },
            ],
            vec!["local-1".to_string()],
        );
        assert!(manager.validate_delegation_target("local-1").is_ok());
        assert!(
            manager.validate_delegation_target("local-2").unwrap_err().contains("未配置为当前智能体的下级"),
            "local 类型但未配置为下级时应拒绝委派"
        );
        assert!(manager.validate_delegation_target("no-such").unwrap_err().contains("未找到"));
    }

    #[tokio::test]
    async fn validate_delegation_target_allows_virtual() {
        let manager = build_test_manager_with_records(vec![SubAgentInfo {
            sub_agent_id: "virtual-1".to_string(),
            sub_agent_name: "临时智能体".to_string(),
            r#type: "virtual".to_string(),
            ..Default::default()
        }]);
        assert!(manager.validate_delegation_target("virtual-1").is_ok());
    }

    #[tokio::test]
    async fn validate_delegation_target_allows_builtin_ids() {
        let mut manager = build_test_manager();
        manager.ontology_handler = Some(Arc::new(MockChatHandler));
        assert!(manager.validate_delegation_target("ontology").is_ok());
    }

    #[test]
    fn chat_agent_suspended_flag_defaults_false_and_markable() {
        let agent = build_test_agent();
        assert!(!agent.is_suspended(), "挂起标志默认应为 false");
        agent.mark_suspended_for_test();
        assert!(agent.is_suspended(), "挂起退出后应可读取出挂起标志");
    }

    struct DropFlag(Arc<AtomicBool>);

    impl Drop for DropFlag {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    fn spawn_flag_task(flag: Arc<AtomicBool>) -> JoinHandle<()> {
        let guard = DropFlag(flag);
        tokio::spawn(async move {
            let _guard = guard;
            std::future::pending::<()>().await;
        })
    }

    fn build_test_agent() -> Arc<ChatAgent> {
        let config = ChatAiModelConfig {
            api_key: Some("key".to_string()),
            model_url: Some("http://localhost".to_string()),
            model_code: Some("model".to_string()),
            ..Default::default()
        };
        let agui_handler: AguiEventHandler = Arc::new(|_| {});
        let agent = PersonAgentEngineBuilder::new()
            .handler_context(Arc::new(MockHandlerContext::default()))
            .chat_agent_option(ChatAgentOption::default())
            .chat_ai_model_config(config)
            .agui_event_handler(agui_handler)
            .build()
            .expect("构建测试智能体失败");
        Arc::new(agent)
    }
}