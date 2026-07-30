//! 子智能体管理器
//!
//! 对应 Java: `agent.handler.SubAgentManager` + `agent.handler.SubAgentManagerDefault`
//!
//! 统一管理各类子智能体处理器，提供统一的访问入口。

use std::collections::HashMap;
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;

use parking_lot::Mutex;
use tokio::task::JoinHandle;
use tracing::{debug, error, info, warn};

use crab_chatmodel::{ChatAiModelConfig, ChatContextManager, FunctionTool};
use crab_reactmodel::{ToolCategory, ToolDefinition};

use crate::agent::{ChatAgent, ChatAgentOption, ChatAgentOptionBuilder, PersonAgentEngineBuilder, ShortTermMemoryMode, SubAgentTypeEnum};
use crate::handler::{
    DelegationContext, EmbeddingProvider, HandlerContext, SubAgentChatHandler, SubAgentInfo,
};
use crate::tools::{CallSubAgentTool, SearchContextTool, SourcedTool, ToolCategoryType};
use crate::AguiEventHandler;

/// 子智能体单次执行的整体超时时间
const SUB_AGENT_TIMEOUT: Duration = Duration::from_secs(300);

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

/// 长期记忆维护最终输出最大长度（对应 Java: `LongMemoryManagerAgent.MAX_OUTPUT_LENGTH`）
const LONG_MEMORY_MAX_OUTPUT_LENGTH: usize = 200;

const SEARCH_CONTEXT_CHAR_BUDGET: usize = 8000;

/// 近重复判定的向量余弦距离阈值（对齐 MemPalace dedup 的 0.15）
const NEAR_DUPLICATE_MAX_DISTANCE: f64 = 0.15;

/// 对当次新增的摘要节点做同父节点向量近重复检测，结果作为上下文注入维护子智能体
fn build_near_duplicate_hint(
    handler_context: &Arc<dyn HandlerContext>,
    new_node_ids: &[String],
) -> String {
    let graph = handler_context.memory_graph_handler();
    let mut pairs = Vec::new();
    for node_id in new_node_ids {
        let base_name = graph
            .get_node_by_id(node_id)
            .map(|n| n.name)
            .unwrap_or_else(|| node_id.clone());
        for dup in graph.near_duplicates(node_id, NEAR_DUPLICATE_MAX_DISTANCE) {
            pairs.push(format!(
                "- 新节点「{}」(id={}) 与既有节点「{}」(id={})，余弦距离 {:.3}",
                base_name, node_id, dup.name, dup.id, dup.distance
            ));
        }
    }
    if pairs.is_empty() {
        return String::new();
    }
    format!(
        "【近重复节点对】（向量余弦距离 < {}，请逐对合并：保留信息更丰富的节点，另一节点用 graphSupersedeNode 替代或 graphLogicDeleteNode 收口，不要物理删除）：\n{}",
        NEAR_DUPLICATE_MAX_DISTANCE,
        pairs.join("\n")
    )
}

static SUB_AGENT_PROMPT_CACHE: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();

fn sub_agent_prompt_cache() -> &'static Mutex<HashMap<String, Option<String>>> {
    SUB_AGENT_PROMPT_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

static ACTIVE_SUB_AGENT_REGISTRY: OnceLock<Arc<ActiveSubAgentRegistry>> = OnceLock::new();

static MAINTENANCE_TASK_SLOT: OnceLock<Arc<Mutex<Option<JoinHandle<()>>>>> = OnceLock::new();

static LONG_MEMORY_SUMMARY_LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();

/// 长期记忆维护「查未摘要记录 → 写摘要图谱 → 标记已摘要」段的全局串行锁
///
/// 维护链中止重启、定时任务、主智能体委派等入口可能并发触发维护，
/// 图谱结构节点（对话记录/工作空间/年/月/日）的创建是先查后建，
/// 不串行化会在并发窗口内重复建点
fn long_memory_summary_lock() -> &'static tokio::sync::Mutex<()> {
    LONG_MEMORY_SUMMARY_LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

/// 全局共享的活跃子智能体注册表（跨请求复用，停止命令据此终止子智能体）
pub fn shared_active_sub_agent_registry() -> Arc<ActiveSubAgentRegistry> {
    ACTIVE_SUB_AGENT_REGISTRY
        .get_or_init(|| Arc::new(ActiveSubAgentRegistry::default()))
        .clone()
}

fn maintenance_task_slot() -> Arc<Mutex<Option<JoinHandle<()>>>> {
    MAINTENANCE_TASK_SLOT
        .get_or_init(|| Arc::new(Mutex::new(None)))
        .clone()
}

/// 停止全部子智能体执行与后置维护链（供停止命令调用）
pub fn stop_all_sub_agents() {
    if let Some(handle) = maintenance_task_slot().lock().take() {
        handle.abort();
    }
    shared_active_sub_agent_registry().stop_all();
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

    /// 获取技能管理处理器
    fn skill_manager_handler(&self) -> Option<Arc<dyn SubAgentChatHandler>>;

    /// 获取长期记忆维护处理器
    fn long_memory_handler(&self) -> Option<Arc<dyn SubAgentChatHandler>>;

    /// 获取本体论维护处理器
    fn ontology_handler(&self) -> Option<Arc<dyn SubAgentChatHandler>>;

    /// 停止所有子智能体正在执行的 ReAct 循环
    fn stop_all_react_loops(&self);

    /// 注册后置维护链任务句柄（新任务注册时中止旧任务，停止时随子智能体一并中止）
    fn register_maintenance_task(&self, _handle: JoinHandle<()>) {}

    /// 按子智能体 ID 路由委派调用
    ///
    /// 内置 ID（search_context/skill_manager/long_memory/ontology）路由到对应处理器；
    /// 数据库 local/virtual 类型按 DB 配置动态构建执行；remote 暂不支持；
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
    /// 内置 ID 与 DB local/virtual 类型通过；未知 ID、remote 类型返回错误文本。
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

// ─── 活跃子智能体注册表 ──────────────────────────────────────

/// 活跃子智能体注册表
///
/// 以弱引用跟踪正在执行的子智能体 ChatAgent，
/// 支持按需停止与执行完毕后的自动清理。
#[derive(Default)]
pub struct ActiveSubAgentRegistry {
    agents: Mutex<Vec<Weak<ChatAgent>>>,
}

impl ActiveSubAgentRegistry {
    pub fn register(&self, agent: &Arc<ChatAgent>) {
        self.agents.lock().push(Arc::downgrade(agent));
    }

    pub fn unregister(&self, agent: &Arc<ChatAgent>) {
        self.agents
            .lock()
            .retain(|weak| weak.upgrade().map_or(false, |a| !Arc::ptr_eq(&a, agent)));
    }

    /// 返回仍存活的子智能体，并清理已释放的弱引用
    pub fn live_agents(&self) -> Vec<Arc<ChatAgent>> {
        let mut guard = self.agents.lock();
        let live: Vec<Arc<ChatAgent>> = guard.iter().filter_map(|w| w.upgrade()).collect();
        guard.retain(|w| w.strong_count() > 0);
        live
    }

    pub fn stop_all(&self) {
        for agent in self.live_agents() {
            agent.stop_react_loop();
        }
    }
}

// ─── 子智能体委派路由器 ──────────────────────────────────────

/// 子智能体委派路由器
///
/// 解决构建顺序的循环依赖：工具分类构建需要先持有 SubAgentChatHandler（注册
/// callSubAgent/searchContext 工具），而 SubAgentManager 的构建又依赖工具分类。
/// 路由器在工具构建前注入，管理器构建完成后经 `set_manager` 完成晚绑定。
#[derive(Default)]
pub struct SubAgentChatRouter {
    manager: OnceLock<Arc<dyn SubAgentManager>>,
}

impl SubAgentChatRouter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_manager(&self, manager: Arc<dyn SubAgentManager>) {
        let _ = self.manager.set(manager);
    }
}

#[async_trait::async_trait]
impl SubAgentChatHandler for SubAgentChatRouter {
    async fn chat_with_sub_agent(&self, sub_agent_id: &str, content: &str) -> String {
        match self.manager.get() {
            Some(manager) => {
                manager
                    .chat_with_sub_agent_by_id(sub_agent_id, content, &DelegationContext::default())
                    .await
            }
            None => "子智能体委派链路未初始化".to_string(),
        }
    }

    async fn chat_with_sub_agent_with_context(
        &self,
        sub_agent_id: &str,
        content: &str,
        context: DelegationContext,
    ) -> String {
        match self.manager.get() {
            Some(manager) => {
                manager
                    .chat_with_sub_agent_by_id(sub_agent_id, content, &context)
                    .await
            }
            None => "子智能体委派链路未初始化".to_string(),
        }
    }

    async fn search_context(&self, task_content: &str) -> String {
        match self.manager.get().and_then(|m| m.search_context_handler()) {
            Some(handler) => handler.search_context(task_content).await,
            None => "子智能体委派链路未初始化".to_string(),
        }
    }

    fn validate_delegation(&self, sub_agent_id: &str) -> Result<(), String> {
        match self.manager.get() {
            Some(manager) => manager.validate_delegation_target(sub_agent_id),
            None => Err("子智能体委派链路未初始化".to_string()),
        }
    }
}

// ─── 子智能体对话处理器实现 ──────────────────────────────────

/// 子智能体对话处理器实现
///
/// 为每个子智能体创建一个专用的 ChatAgent 实例，
/// 使用特定的系统提示词和工具分类。
pub struct SubAgentChatHandlerImpl {
    system_prompt: String,
    sub_agent_id: String,
    sub_agent_name: String,
    /// 写入 event_record 的 agent_type（对应 DB 枚举：search/skill/memory/ontology）
    agent_type: String,
    chat_ai_model_config: ChatAiModelConfig,
    handler_context: Arc<dyn HandlerContext>,
    chat_agent_option: ChatAgentOption,
    allowed_tool_categories: Vec<String>,
    all_tool_categories: Vec<ToolCategory>,
    agui_event_handler: AguiEventHandler,
    active_agents: Arc<ActiveSubAgentRegistry>,
    /// 配置驱动的委派分类（绑定下级 ID 集合的 subAgentWork），仅 DB local 子智能体配置了下级时注入
    delegation_category: Option<ToolCategory>,
    /// 配置驱动的委派 handler（委派即挂起的派生前校验器），与 delegation_category 同时注入
    delegation_handler: Option<Arc<ConfiguredDelegationHandler>>,
    /// 委派调用上下文（父级会话信息）；Some 表示交互式（delegated）子智能体，
    /// None 表示后台子智能体（前置检索、后置维护链）
    delegation_context: Option<DelegationContext>,
    /// 调用标识覆盖（由管理器统一生成，同时作为下级 ref 的 parent_invocation_id）
    invocation_id_override: Option<String>,
    /// 委派任务完成回调（完成冒泡挂载点，由 src-tauri 注入）
    delegate_completion_handler: Option<crab_reactmodel::DelegateCompletionHandler>,
    /// 提示词身份（local/virtual 子智能体：设置后走 SystemPromptHandler 全量组装的子智能体模式，
    /// 不再使用 system_prompt_override 早退路径）
    prompt_identity: Option<crate::system_prompt::SubAgentPromptIdentity>,
    /// 权限继承主智能体（virtual 子智能体无独立 toolPermissions 配置，与主智能体看齐）
    inherit_main_permissions: bool,
}

impl SubAgentChatHandlerImpl {
    pub fn new(
        system_prompt: String,
        sub_agent_id: String,
        sub_agent_name: String,
        agent_type: String,
        chat_ai_model_config: ChatAiModelConfig,
        handler_context: Arc<dyn HandlerContext>,
        chat_agent_option: ChatAgentOption,
        allowed_tool_categories: Vec<String>,
        all_tool_categories: Vec<ToolCategory>,
        agui_event_handler: AguiEventHandler,
        active_agents: Arc<ActiveSubAgentRegistry>,
    ) -> Self {
        Self {
            system_prompt,
            sub_agent_id,
            sub_agent_name,
            agent_type,
            chat_ai_model_config,
            handler_context,
            chat_agent_option,
            allowed_tool_categories,
            all_tool_categories,
            agui_event_handler,
            active_agents,
            delegation_category: None,
            delegation_handler: None,
            delegation_context: None,
            invocation_id_override: None,
            delegate_completion_handler: None,
            prompt_identity: None,
            inherit_main_permissions: false,
        }
    }

    /// 注入提示词身份（local/virtual 子智能体全量组装模式）
    pub fn with_prompt_identity(mut self, identity: crate::system_prompt::SubAgentPromptIdentity) -> Self {
        self.prompt_identity = Some(identity);
        self
    }

    /// 标记权限继承主智能体（virtual 子智能体）
    pub fn with_inherit_main_permissions(mut self) -> Self {
        self.inherit_main_permissions = true;
        self
    }

    /// 注入配置驱动的委派分类（subAgentWork 黑名单例外的唯一入口）
    pub fn with_delegation_category(mut self, category: ToolCategory) -> Self {
        self.delegation_category = Some(category);
        self
    }

    /// 注入配置驱动的委派工具集（分类 + 委派 handler，后者用作派生前校验器）
    pub fn with_delegation_tooling(
        mut self,
        category: ToolCategory,
        delegation_handler: Arc<ConfiguredDelegationHandler>,
    ) -> Self {
        self.delegation_category = Some(category);
        self.delegation_handler = Some(delegation_handler);
        self
    }

    /// 注入委派调用上下文（标记为交互式子智能体并携带父级会话信息）
    pub fn with_delegation_context(mut self, context: DelegationContext) -> Self {
        self.delegation_context = Some(context);
        self
    }

    /// 覆盖调用标识（由管理器统一生成，贯通到下级 ref 的 parent_invocation_id）
    pub fn with_invocation_id(mut self, invocation_id: impl Into<String>) -> Self {
        self.invocation_id_override = Some(invocation_id.into());
        self
    }

    /// 注入委派任务完成回调（完成冒泡挂载点）
    pub fn with_delegate_completion_handler(
        mut self,
        handler: crab_reactmodel::DelegateCompletionHandler,
    ) -> Self {
        self.delegate_completion_handler = Some(handler);
        self
    }

    /// 是否交互式（delegated）子智能体：经委派工具链路调用
    fn is_delegated(&self) -> bool {
        self.delegation_context.is_some()
    }

    /// 构建权限 map：交互式 local 子智能体读自己的 toolPermissions 配置
    /// （ai_agent_config，agent_id = 子智能体 ID，不继承主智能体）；
    /// virtual 子智能体无独立配置，权限与主智能体看齐（agent_id = 主智能体 ID）；
    /// 后台子智能体为空 map（always-Run）
    fn build_permission_map(&self) -> HashMap<String, crab_reactmodel::ToolPermissionType> {
        if !self.is_delegated() {
            return HashMap::new();
        }
        if self.inherit_main_permissions {
            return self
                .handler_context
                .sub_agent_handler()
                .tool_permission_map(self.handler_context.agent_id());
        }
        self.handler_context
            .sub_agent_handler()
            .tool_permission_map(&self.sub_agent_id)
    }

    /// 构建短期记忆写入模式：交互式子智能体写 Child（parent_conversation_id 关联父级会话）；
    /// 后台子智能体 Disabled（不写）
    fn build_short_term_memory_mode(&self) -> ShortTermMemoryMode {
        if self.is_delegated() {
            ShortTermMemoryMode::Child {
                parent_conversation_id: self
                    .delegation_context
                    .as_ref()
                    .and_then(|ctx| ctx.parent_conversation_id.clone()),
            }
        } else {
            ShortTermMemoryMode::Disabled
        }
    }

    /// 构建子智能体 ChatAgent
    ///
    /// 引擎装配统一入口（运行与无状态续跑共用）：工具过滤、权限分流、
    /// 短期记忆写入模式、无状态挂起、Delegate 组与派生前校验、完成冒泡回调。
    fn build_chat_agent(
        &self,
        context_manager: Option<ChatContextManager>,
    ) -> Result<ChatAgent, String> {
        // 过滤工具
        let tool_categories = self.filter_tool_categories();
        let tool_map = self.build_filtered_tool_map(&tool_categories);

        // 构建 ChatAgent
        let agent_option = ChatAgentOption {
            agent_id: format!("{}_{}", self.chat_agent_option.agent_id, self.sub_agent_id),
            react_max_iterations: 20,
            workspace: self.chat_agent_option.workspace.clone(),
            data_dir: self.chat_agent_option.data_dir.clone(),
            agent_base_url: self.chat_agent_option.agent_base_url.clone(),
            agent_apikey: self.chat_agent_option.agent_apikey.clone(),
            workspace_id: self.chat_agent_option.workspace_id.clone(),
            quest_id: self.chat_agent_option.quest_id.clone(),
            ..ChatAgentOption::default()
        };

        let invocation_id = self
            .invocation_id_override
            .clone()
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let mut sub_agent_ref = crate::handler::SubAgentRef::with_invocation_id(
            &self.sub_agent_id,
            &self.sub_agent_name,
            &invocation_id,
        );
        if let Some(parent_invocation_id) = self
            .delegation_context
            .as_ref()
            .and_then(|ctx| ctx.parent_invocation_id.clone())
        {
            sub_agent_ref = sub_agent_ref.with_parent_invocation_id(parent_invocation_id);
        }

        // 权限分流：交互式 local 子智能体读自己的 toolPermissions 配置（Ask 工具暂停等待确认）；
        // virtual 子智能体继承主智能体权限 map；后台子智能体维持空 map always-Run
        let permission_map = self.build_permission_map();

        let engine_builder = PersonAgentEngineBuilder::new()
            .handler_context(self.handler_context.clone())
            .chat_agent_option(agent_option)
            .chat_ai_model_config(self.chat_ai_model_config.clone())
            .tools(tool_map)
            .tool_categories(tool_categories)
            .agui_event_handler(self.agui_event_handler.clone())
            .agent_type(self.agent_type.clone())
            .sub_agent_ref(sub_agent_ref)
            .tool_permission_checker(Arc::new(crate::agent::HashMapPermissionChecker {
                map: permission_map.clone(),
            }));

        // 提示词分流：local/virtual 子智能体注入提示词身份走 SystemPromptHandler 全量组装
        // （提示词权限 map 与 HashMapPermissionChecker 同源）；内置后台子智能体维持 override 早退
        let engine_builder = match &self.prompt_identity {
            Some(identity) => engine_builder
                .sub_agent_prompt_identity(identity.clone())
                .prompt_permission_map(permission_map),
            None => engine_builder.system_prompt_override(self.system_prompt.clone()),
        };

        // 短期记忆写入分流：交互式子智能体写 short_term_memory（parent_conversation_id 关联父级会话）；
        // 后台子智能体不写
        let engine_builder =
            engine_builder.short_term_memory_mode(self.build_short_term_memory_mode());

        // 委派即挂起：交互式子智能体开启无状态挂起（Ask 派发确认事件后直接退出销毁）；
        // 配置了下级的再注入 Delegate 组与派生前校验器
        let engine_builder = if self.is_delegated() {
            engine_builder.stateless_suspend(true)
        } else {
            engine_builder
        };
        let engine_builder = match &self.delegation_handler {
            Some(delegation_handler) => {
                let validator_handler = delegation_handler.clone();
                engine_builder
                    .delegate_tool_names(
                        std::iter::once(CALL_SUB_AGENT_TOOL_NAME.to_string()).collect(),
                    )
                    .delegate_validator(std::sync::Arc::new(
                        move |action: &crab_reactmodel::tools::ToolCallAction| {
                            let target_id = action
                                .tool_params
                                .get("sub_agent_id")
                                .or_else(|| action.tool_params.get("subAgentId"))
                                .and_then(|v| v.as_str())
                                .unwrap_or("");
                            validator_handler.validate_delegation(target_id)
                        },
                    ))
            }
            None => engine_builder,
        };

        // 无状态续跑路径注入重建的上下文管理器
        let mut engine_builder = engine_builder;
        if let Some(cm) = context_manager {
            engine_builder = engine_builder.context_manager(cm);
        }
        // 完成冒泡回调（派生任务结束时结果落父级会话并触发父级重建）
        if let Some(handler) = &self.delegate_completion_handler {
            engine_builder = engine_builder.delegate_completion_handler(handler.clone());
        }

        engine_builder
            .build()
            .map_err(|e| format!("子智能体 {} 构建失败: {}", self.sub_agent_name, e))
    }

    /// 带超时与注册表执行子智能体任务（运行与续跑共用收尾）
    async fn execute_with_timeout<F>(
        &self,
        run: F,
    ) -> Result<String, String>
    where
        F: std::future::Future<Output = String>,
    {
        match tokio::time::timeout(SUB_AGENT_TIMEOUT, run).await {
            Ok(result) => Ok(result),
            Err(_) => {
                let message = format!(
                    "子智能体 {} 执行超时（超过 {} 秒），已中断",
                    self.sub_agent_name,
                    SUB_AGENT_TIMEOUT.as_secs()
                );
                error!("{}", message);
                Err(message)
            }
        }
    }

    async fn run_sub_agent_chat(&self, content: &str) -> String {
        // 专属提示词为空时不再回退主智能体提示词组装，直接跳过本次执行；
        // local 子智能体（prompt_identity 模式）走全量组装，不适用早退校验
        if self.prompt_identity.is_none() {
            if let Err(message) = resolve_system_prompt_override(&self.system_prompt, &self.sub_agent_name) {
                warn!("{}", message);
                return message;
            }
        }
        let conversation_id = uuid::Uuid::new_v4().to_string().replace('-', "");

        let agent = match self.build_chat_agent(None) {
            Ok(a) => a,
            Err(message) => {
                error!("{}", message);
                return message;
            }
        };

        let agent = Arc::new(agent);
        self.active_agents.register(&agent);
        let result = self
            .execute_with_timeout(agent.run_with_conversation(&conversation_id, content))
            .await;
        if result.is_err() {
            agent.stop_react_loop();
        }
        self.active_agents.unregister(&agent);

        // 挂起退出（Ask 确认等待/委派下级）时返回挂起标记：最终结果由确认重建/完成冒泡路径回落父级
        if agent.is_suspended() {
            info!("子智能体 {} 挂起退出，等待确认或下级完成", self.sub_agent_name);
            return SUB_AGENT_SUSPENDED_MARKER.to_string();
        }

        match result {
            Ok(output) => {
                info!("子智能体 {} 执行完成，结果长度: {}", self.sub_agent_name, output.len());
                output
            }
            Err(message) => message,
        }
    }

    /// 无状态重建续跑（确认/冒泡恢复路径）
    ///
    /// 以重建的上下文管理器（含已落库的 tool 结果）与原会话 ID 续跑 ReAct 循环；
    /// 再次挂起时返回挂起标记，由后续确认/冒泡继续驱动。
    pub async fn resume_sub_agent_chat(
        &self,
        context_manager: ChatContextManager,
        conversation_id: &str,
    ) -> String {
        if self.prompt_identity.is_none() {
            if let Err(message) = resolve_system_prompt_override(&self.system_prompt, &self.sub_agent_name) {
                warn!("{}", message);
                return message;
            }
        }

        let agent = match self.build_chat_agent(Some(context_manager)) {
            Ok(a) => a,
            Err(message) => {
                error!("{}", message);
                return message;
            }
        };

        let agent = Arc::new(agent);
        self.active_agents.register(&agent);
        let result = self
            .execute_with_timeout(agent.run_with_existing_context(conversation_id))
            .await;
        if result.is_err() {
            agent.stop_react_loop();
        }
        self.active_agents.unregister(&agent);

        if agent.is_suspended() {
            info!("子智能体 {} 续跑后再次挂起", self.sub_agent_name);
            return SUB_AGENT_SUSPENDED_MARKER.to_string();
        }

        match result {
            Ok(output) => {
                info!("子智能体 {} 续跑完成，结果长度: {}", self.sub_agent_name, output.len());
                output
            }
            Err(message) => message,
        }
    }

    /// 长期记忆维护（对应 Java: `LongMemoryManagerAgent.execute`）
    ///
    /// 自行查询主智能体未摘要的原始对话记录（忽略传入内容），两阶段执行：
    /// 1. 先维护对话记录节点下的摘要节点（生成抽象文本 + 详细摘要并写入图谱）；
    /// 2. 再通过 ReAct 循环维护用户画像与经验库节点。
    /// 无未摘要记录时返回空字符串。
    async fn run_long_memory_maintenance(&self) -> String {
        let summary_guard = long_memory_summary_lock().lock().await;
        let records = self
            .handler_context
            .memory_ori_handler()
            .get_not_summary_records("main");
        if records.is_empty() {
            debug!("长期记忆维护：无未摘要记录，跳过本次执行");
            return String::new();
        }

        let new_node_ids = crate::util::dialogue_summary::process_batch_summary(
            &self.handler_context,
            &self.chat_ai_model_config,
            &self.sub_agent_name,
            &records,
        )
        .await;
        drop(summary_guard);

        let conversation_text = records
            .iter()
            .map(|r| r.content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let dedup_hint = build_near_duplicate_hint(&self.handler_context, &new_node_ids);
        let input = if dedup_hint.is_empty() {
            conversation_text
        } else {
            format!("{}\n\n{}", conversation_text, dedup_hint)
        };
        let result = self.run_sub_agent_chat(&input).await;

        result
            .trim()
            .chars()
            .take(LONG_MEMORY_MAX_OUTPUT_LENGTH)
            .collect()
    }

    fn filter_tool_categories(&self) -> Vec<crab_reactmodel::ToolCategory> {
        use crate::tools::ToolCategoryType;
        let mut categories: Vec<crab_reactmodel::ToolCategory> = self.all_tool_categories
            .iter()
            .filter(|cat| {
                // 未配置工具分类（空列表）时默认全量，与主智能体一致；配置后按白名单收敛
                (self.allowed_tool_categories.is_empty()
                    || self.allowed_tool_categories.contains(&cat.category_id))
                    && !ToolCategoryType::SUB_AGENT_FORBIDDEN.iter().any(|f| *f == cat.category_id)
            })
            .cloned()
            .collect();
        // 配置驱动的委派例外：仅当 DB local 子智能体配置了下级时，
        // 注入绑定下级 ID 集合的 subAgentWork 分类（SUB_AGENT_FORBIDDEN 黑名单本身不变）
        if let Some(category) = &self.delegation_category {
            categories.push(category.clone());
        }
        categories
    }

    fn build_filtered_tool_map(
        &self,
        tool_categories: &[crab_reactmodel::ToolCategory],
    ) -> HashMap<String, Arc<dyn crab_chatmodel::FunctionTool>> {
        let mut map = HashMap::new();
        for cat in tool_categories {
            for tool_def in &cat.tools {
                map.insert(tool_def.tool.name().to_string(), tool_def.tool.clone());
            }
        }
        map
    }
}

#[async_trait::async_trait]
impl SubAgentChatHandler for SubAgentChatHandlerImpl {
    async fn chat_with_sub_agent(&self, _sub_agent_id: &str, content: &str) -> String {
        if self.sub_agent_id == LONG_MEMORY_SUB_AGENT_ID {
            return self.run_long_memory_maintenance().await;
        }
        self.run_sub_agent_chat(content).await
    }

    async fn search_context(&self, task_content: &str) -> String {
        let result = self.run_sub_agent_chat(task_content).await;
        crate::util::memory_text::truncate_with_hint(
            &result,
            SEARCH_CONTEXT_CHAR_BUDGET,
            crate::util::memory_text::SEARCH_CONTEXT_TRUNCATED_HINT,
        )
    }
}

// ─── 配置驱动的子智能体委派处理器 ─────────────────────────────

/// 配置驱动的子智能体委派处理器
///
/// 绑定 ai_agent_relation 配置的下级 ID 集合与本级调用链上下文：
/// - 集合外 ID 直接返回错误文本；
/// - 目标命中祖先序列（含自身）返回「禁止循环委派」；
/// - 委派深度超过 [`MAX_DELEGATION_DEPTH`] 返回「已达到最大委派深度」；
/// 校验通过的调用经 SubAgentManager 按 ID 路由（内置 ID 与未知 ID 逻辑不变），
/// 并把本级调用链上下文（祖先序列 + 本级 ID、深度 +1、本级 invocationId）贯通给下级。
pub struct ConfiguredDelegationHandler {
    allowed_children: Vec<String>,
    manager: Arc<dyn SubAgentManager>,
    /// 本级调用链上下文（祖先序列含主 agent_id 与本级 ID，深度为本级深度）
    base_context: DelegationContext,
    /// 本级调用的 invocationId（作为下级 ref 的 parent_invocation_id）
    own_invocation_id: Option<String>,
}

impl ConfiguredDelegationHandler {
    pub fn new(
        allowed_children: Vec<String>,
        manager: Arc<dyn SubAgentManager>,
        base_context: DelegationContext,
        own_invocation_id: Option<String>,
    ) -> Self {
        Self {
            allowed_children,
            manager,
            base_context,
            own_invocation_id,
        }
    }
}

#[async_trait::async_trait]
impl SubAgentChatHandler for ConfiguredDelegationHandler {
    async fn chat_with_sub_agent(&self, sub_agent_id: &str, content: &str) -> String {
        self.chat_with_sub_agent_with_context(sub_agent_id, content, DelegationContext::default())
            .await
    }

    async fn chat_with_sub_agent_with_context(
        &self,
        sub_agent_id: &str,
        content: &str,
        context: DelegationContext,
    ) -> String {
        if let Err(message) = self.validate_delegation(sub_agent_id) {
            return message;
        }
        // 出站上下文：父级会话由工具层注入（本级 conversation_id），
        // 祖先序列与深度沿调用链贯通（本级已是最后一环，由管理器侧追加下级 ID 与深度）
        let outbound = DelegationContext {
            parent_conversation_id: context.parent_conversation_id,
            parent_invocation_id: self.own_invocation_id.clone(),
            ancestor_sub_agent_ids: self.base_context.ancestor_sub_agent_ids.clone(),
            depth: self.base_context.depth,
        };
        self.manager
            .chat_with_sub_agent_by_id(sub_agent_id, content, &outbound)
            .await
    }

    async fn search_context(&self, task_content: &str) -> String {
        match self.manager.search_context_handler() {
            Some(handler) => handler.search_context(task_content).await,
            None => "子智能体委派链路未初始化".to_string(),
        }
    }

    fn validate_delegation(&self, sub_agent_id: &str) -> Result<(), String> {
        if self
            .base_context
            .ancestor_sub_agent_ids
            .iter()
            .any(|id| id == sub_agent_id)
        {
            return Err(format!(
                "子智能体委派失败：禁止循环委派 ID 为 {} 的子智能体",
                sub_agent_id
            ));
        }
        if self.base_context.depth + 1 > MAX_DELEGATION_DEPTH {
            return Err(format!(
                "子智能体委派失败：已达到最大委派深度 {}",
                MAX_DELEGATION_DEPTH
            ));
        }
        if !self.allowed_children.iter().any(|id| id == sub_agent_id) {
            return Err(format!(
                "子智能体委派失败：无权委派 ID 为 {} 的子智能体",
                sub_agent_id
            ));
        }
        self.manager.validate_delegation_target(sub_agent_id)
    }
}

// ─── 子智能体管理器默认实现 ───────────────────────────────────

/// 子智能体管理器默认实现
///
/// 对应 Java: `SubAgentManagerDefault`
///
/// 统一初始化与管理设计文档中定义的全部子智能体处理器。
pub struct SubAgentManagerDefault {
    search_context_handler: Option<Arc<dyn SubAgentChatHandler>>,
    skill_manager_handler: Option<Arc<dyn SubAgentChatHandler>>,
    long_memory_handler: Option<Arc<dyn SubAgentChatHandler>>,
    ontology_handler: Option<Arc<dyn SubAgentChatHandler>>,
    active_agents: Arc<ActiveSubAgentRegistry>,
    maintenance_task: Arc<Mutex<Option<JoinHandle<()>>>>,
    handler_context: Arc<dyn HandlerContext>,
    chat_ai_model_config: ChatAiModelConfig,
    agui_event_handler: AguiEventHandler,
    all_tool_categories: Vec<ToolCategory>,
    /// 自身 Arc 弱引用（构建后由调用方经 `bind_self` 绑定），
    /// 供配置驱动的委派 handler 回溯到按 ID 路由
    self_ref: OnceLock<Weak<SubAgentManagerDefault>>,
    /// 委派任务完成回调（完成冒泡，由 src-tauri 注入并贯通到各级子智能体引擎）
    delegate_completion_handler: OnceLock<crab_reactmodel::DelegateCompletionHandler>,
}

impl SubAgentManagerDefault {
    /// 创建子智能体管理器
    pub fn new(
        chat_ai_model_config: &ChatAiModelConfig,
        handler_context: Arc<dyn HandlerContext>,
        embedding_provider: Option<Arc<dyn EmbeddingProvider>>,
        agui_event_handler: AguiEventHandler,
        all_tool_categories: Vec<ToolCategory>,
    ) -> Self {
        let main_agent_name = Self::resolve_main_agent_name(handler_context.as_ref());
        let main_agent_description = Self::resolve_main_agent_description(handler_context.as_ref());
        let active_agents = shared_active_sub_agent_registry();

        let search_context_handler = Self::build_search_context_handler(
            chat_ai_model_config,
            handler_context.clone(),
            embedding_provider.clone(),
            &main_agent_name,
            &main_agent_description,
            agui_event_handler.clone(),
            all_tool_categories.clone(),
            active_agents.clone(),
        );
        let skill_manager_handler = Self::build_skill_manager_handler(
            chat_ai_model_config,
            handler_context.clone(),
            embedding_provider.clone(),
            &main_agent_name,
            &main_agent_description,
            agui_event_handler.clone(),
            all_tool_categories.clone(),
            active_agents.clone(),
        );
        let long_memory_handler = Self::build_long_memory_handler(
            chat_ai_model_config,
            handler_context.clone(),
            embedding_provider.clone(),
            &main_agent_name,
            &main_agent_description,
            all_tool_categories.clone(),
            active_agents.clone(),
        );
        let ontology_handler = Self::build_ontology_handler(
            chat_ai_model_config,
            handler_context.clone(),
            embedding_provider,
            &main_agent_name,
            &main_agent_description,
            all_tool_categories.clone(),
            active_agents.clone(),
        );

        Self {
            search_context_handler,
            skill_manager_handler,
            long_memory_handler,
            ontology_handler,
            active_agents,
            maintenance_task: maintenance_task_slot(),
            handler_context,
            chat_ai_model_config: chat_ai_model_config.clone(),
            agui_event_handler,
            all_tool_categories,
            self_ref: OnceLock::new(),
            delegate_completion_handler: OnceLock::new(),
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

    /// 构建绑定配置下级 ID 集合与本级调用链上下文的 subAgentWork 分类及委派 handler
    ///
    /// 返回 None 表示不注入委派工具：未配置下级、或管理器尚未绑定自身 Arc。
    fn build_delegation_tooling(
        &self,
        children: Vec<String>,
        base_context: DelegationContext,
        own_invocation_id: Option<String>,
    ) -> Option<(ToolCategory, Arc<ConfiguredDelegationHandler>)> {
        if children.is_empty() {
            return None;
        }
        let manager = self
            .self_ref
            .get()
            .and_then(|w| w.upgrade())
            .map(|m| m as Arc<dyn SubAgentManager>)?;
        let handler = Arc::new(ConfiguredDelegationHandler::new(
            children,
            manager,
            base_context,
            own_invocation_id,
        ));
        let chat_handler: Arc<dyn SubAgentChatHandler> = handler.clone();
        let tools: Vec<Arc<dyn FunctionTool>> = vec![
            Arc::new(CallSubAgentTool::new(chat_handler.clone())),
            Arc::new(SearchContextTool::new(chat_handler)),
        ];
        let category_type = ToolCategoryType::SUB_AGENT_WORK;
        let definitions = tools
            .into_iter()
            .map(|tool| {
                let sourced = Arc::new(SourcedTool::new(
                    tool,
                    category_type.category_id,
                    category_type.display_name,
                )) as Arc<dyn FunctionTool>;
                ToolDefinition::new(sourced)
            })
            .collect();
        Some((
            ToolCategory {
                category_id: category_type.category_id.to_string(),
                name: category_type.display_name.to_string(),
                desc: category_type.description.to_string(),
                tools: definitions,
            },
            handler,
        ))
    }

    /// 内置子智能体 ID 路由
    fn builtin_handler(&self, sub_agent_id: &str) -> Option<Arc<dyn SubAgentChatHandler>> {
        match sub_agent_id {
            "search_context" => self.search_context_handler.clone(),
            "skill_manager" => self.skill_manager_handler.clone(),
            "long_memory" => self.long_memory_handler.clone(),
            "ontology" => self.ontology_handler.clone(),
            _ => None,
        }
    }

    /// 构建 DB 子智能体处理器（local/virtual 共用，运行与无状态续跑共用）
    ///
    /// 包含：工具分类解析、配置下级查询与委派工具集注入、
    /// 委派上下文/调用标识/完成回调贯通；virtual 子智能体标记权限继承主智能体。
    fn build_db_handler(
        &self,
        info: &SubAgentInfo,
        child_context: DelegationContext,
        invocation_id: String,
    ) -> Result<SubAgentChatHandlerImpl, String> {
        let agent_option = ChatAgentOptionBuilder::new()
            .agent_id(self.handler_context.agent_id())
            .data_dir(self.handler_context.data_dir())
            .workspace(self.handler_context.workspace())
            .agent_base_url("http://localhost")
            .agent_apikey("internal")
            .workspace_id(self.handler_context.workspace_id())
            .quest_id(self.handler_context.quest_id())
            .react_max_iterations(20)
            .build()
            .map_err(|e| format!("子智能体 {} 配置构建失败: {}", info.sub_agent_name, e))?;
        let allowed_tool_categories: Vec<String> =
            serde_json::from_str(&info.tool_categories).unwrap_or_default();

        // 配置驱动的委派例外：仅当该 local 子智能体在 ai_agent_relation 中配置了下级时，
        // 才为其注入绑定下级 ID 集合的 subAgentWork 分类
        let children = self
            .handler_context
            .sub_agent_handler()
            .list_configured_children(&info.sub_agent_id);
        let delegation_tooling = self.build_delegation_tooling(
            children,
            child_context.clone(),
            Some(invocation_id.clone()),
        );
        let mut handler = SubAgentChatHandlerImpl::new(
            info.system_prompt.clone().unwrap_or_default(),
            info.sub_agent_id.clone(),
            info.sub_agent_name.clone(),
            info.r#type.clone(),
            self.chat_ai_model_config.clone(),
            self.handler_context.clone(),
            agent_option,
            allowed_tool_categories,
            self.all_tool_categories.clone(),
            self.agui_event_handler.clone(),
            self.active_agents.clone(),
        )
        .with_delegation_context(child_context)
        .with_invocation_id(invocation_id)
        .with_prompt_identity(crate::system_prompt::SubAgentPromptIdentity {
            sub_agent_id: info.sub_agent_id.clone(),
            name: info.sub_agent_name.clone(),
            role: info.sub_agent_role.clone(),
            description: info.sub_agent_description.clone(),
            dedicated_prompt: info.system_prompt.clone().unwrap_or_default(),
        });
        if info.r#type == "virtual" {
            handler = handler.with_inherit_main_permissions();
        }
        if let Some((category, delegation_handler)) = delegation_tooling {
            handler = handler.with_delegation_tooling(category, delegation_handler);
        }
        if let Some(completion_handler) = self.delegate_completion_handler.get() {
            handler = handler.with_delegate_completion_handler(completion_handler.clone());
        }
        Ok(handler)
    }

    /// 按 DB 记录动态构建并执行 local/virtual 类型子智能体（委派工具链路，交互式执行）
    async fn run_db_sub_agent(
        &self,
        info: &SubAgentInfo,
        content: &str,
        context: &DelegationContext,
    ) -> String {
        // 调用链上下文：祖先序列追加本级 ID（首环追加主 agent_id），深度 +1
        let mut ancestors = context.ancestor_sub_agent_ids.clone();
        if ancestors.is_empty() {
            ancestors.push(self.handler_context.agent_id().to_string());
        }
        ancestors.push(info.sub_agent_id.clone());
        let child_context = DelegationContext {
            parent_conversation_id: context.parent_conversation_id.clone(),
            parent_invocation_id: context.parent_invocation_id.clone(),
            ancestor_sub_agent_ids: ancestors,
            depth: context.depth + 1,
        };

        // 本级调用标识：同时用于事件 ref 与下级 ref 的 parent_invocation_id
        let invocation_id = uuid::Uuid::new_v4().to_string();

        let handler = match self.build_db_handler(info, child_context, invocation_id) {
            Ok(h) => h,
            Err(message) => return message,
        };
        handler.chat_with_sub_agent(&info.sub_agent_id, content).await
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
                "skillRead".to_string(),
                "todoItemManager".to_string(),
                "scheduleTaskManager".to_string(),
                "localFile".to_string(),
            ],
            all_tool_categories,
            agui_event_handler,
            active_agents,
        )))
    }

    /// 构建技能管理处理器
    fn build_skill_manager_handler(
        chat_ai_model_config: &ChatAiModelConfig,
        handler_context: Arc<dyn HandlerContext>,
        _embedding_provider: Option<Arc<dyn EmbeddingProvider>>,
        main_agent_name: &str,
        main_agent_description: &str,
        agui_event_handler: AguiEventHandler,
        all_tool_categories: Vec<ToolCategory>,
        active_agents: Arc<ActiveSubAgentRegistry>,
    ) -> Option<Arc<dyn SubAgentChatHandler>> {
        let prompt = Self::load_sub_agent_prompt_cached("skillManagerAgentPrompt")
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
            .build()
            .ok()?;

        Some(Arc::new(SubAgentChatHandlerImpl::new(
            prompt,
            "skill_manager".to_string(),
            "技能管理".to_string(),
            "skill".to_string(),
            chat_ai_model_config.clone(),
            handler_context,
            agent_option,
            vec![
                "skillRead".to_string(),
                "skillWrite".to_string(),
                "scriptExecute".to_string(),
                "localFile".to_string(),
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

    fn skill_manager_handler(&self) -> Option<Arc<dyn SubAgentChatHandler>> {
        self.skill_manager_handler.clone()
    }

    fn long_memory_handler(&self) -> Option<Arc<dyn SubAgentChatHandler>> {
        self.long_memory_handler.clone()
    }

    fn ontology_handler(&self) -> Option<Arc<dyn SubAgentChatHandler>> {
        self.ontology_handler.clone()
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
        match SubAgentTypeEnum::from_code(&info.r#type) {
            SubAgentTypeEnum::Local | SubAgentTypeEnum::Virtual => {
                self.run_db_sub_agent(&info, content, context).await
            }
            _ => format!(
                "子智能体 {}（类型 {}）暂不支持委派执行",
                info.sub_agent_name, info.r#type
            ),
        }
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
                // local 子智能体即 ai_agent，仅允许委派当前智能体在 ai_agent_relation 中配置的下级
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
                _ => Err(format!(
                    "子智能体 {}（类型 {}）暂不支持委派执行",
                    info.sub_agent_name, info.r#type
                )),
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
        if !matches!(
            SubAgentTypeEnum::from_code(&info.r#type),
            SubAgentTypeEnum::Local | SubAgentTypeEnum::Virtual
        ) {
            return format!(
                "子智能体 {}（类型 {}）暂不支持委派执行",
                info.sub_agent_name, info.r#type
            );
        }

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
fn resolve_system_prompt_override(system_prompt: &str, sub_agent_name: &str) -> Result<(), String> {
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
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
    use crab_reactmodel::ToolPermissionType;
    use crate::handler::{
        AgentConfigHandler, MemoryGraphHandler, MemoryOriHandler, MemoryOrganization,
        MemoryShortHandler, MultiChannelHandler, ScheduleHandler, SearchClient, SkillHandler,
        SubAgentHandler, TodoHandler, ToolLocalExecHandler,
    };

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
        assert!(resolve_system_prompt_override("  \n\t ", "skill_manager").is_err());
    }

    #[test]
    fn non_empty_system_prompt_passes() {
        assert!(resolve_system_prompt_override("你是子智能体", "长期记忆维护").is_ok());
    }

    struct MockSubAgentHandler {
        records: Vec<SubAgentInfo>,
        children: Vec<String>,
        sub_permission_map: HashMap<String, ToolPermissionType>,
        main_permission_map: HashMap<String, ToolPermissionType>,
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
        fn get_sub_agent_skill(&self, _id: &str) -> Option<String> { None }
        fn get_sub_agent_impression(&self, _id: &str) -> Option<String> { None }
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
    struct MockHandlerContext {
        sub_agent_handler: MockSubAgentHandler,
        permission_map: HashMap<String, ToolPermissionType>,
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
        fn multi_channel_handler(&self) -> &dyn MultiChannelHandler { unimplemented!() }
        fn schedule_handler(&self) -> &dyn ScheduleHandler { unimplemented!() }
        fn skill_handler(&self) -> &dyn SkillHandler { unimplemented!() }
        fn sub_agent_handler(&self) -> &dyn SubAgentHandler { &self.sub_agent_handler }
        fn todo_handler(&self) -> &dyn TodoHandler { unimplemented!() }
        fn agent_config_handler(&self) -> &dyn AgentConfigHandler { unimplemented!() }
        fn agent_config_handler_arc(&self) -> Arc<dyn AgentConfigHandler> { unimplemented!() }
        fn skill_handler_arc(&self) -> Arc<dyn SkillHandler> { unimplemented!() }
        fn sub_agent_handler_arc(&self) -> Arc<dyn SubAgentHandler> { unimplemented!() }
        fn tool_permission_map(&self) -> &HashMap<String, ToolPermissionType> { &self.permission_map }
        fn search_client(&self) -> Option<&dyn SearchClient> { None }
        fn memory_organization(&self) -> &dyn MemoryOrganization { unimplemented!() }
        fn set_memory_organization(&self, _org: Box<dyn MemoryOrganization>) { unimplemented!() }
        fn shared_sequence(&self) -> &AtomicI64 { unimplemented!() }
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

    #[test]
    fn registry_register_and_unregister() {
        let registry = ActiveSubAgentRegistry::default();
        let agent_a = build_test_agent();
        let agent_b = build_test_agent();
        registry.register(&agent_a);
        registry.register(&agent_b);
        assert_eq!(registry.live_agents().len(), 2);

        registry.unregister(&agent_a);
        let live = registry.live_agents();
        assert_eq!(live.len(), 1);
        assert!(Arc::ptr_eq(&live[0], &agent_b));
    }

    #[test]
    fn registry_purges_dropped_agents() {
        let registry = ActiveSubAgentRegistry::default();
        let agent = build_test_agent();
        registry.register(&agent);
        drop(agent);
        assert!(registry.live_agents().is_empty());
    }

    #[test]
    fn registry_stop_all_runs_with_mixed_agents() {
        let registry = ActiveSubAgentRegistry::default();
        let live = build_test_agent();
        let dropped = build_test_agent();
        registry.register(&live);
        registry.register(&dropped);
        drop(dropped);
        registry.stop_all();
        assert_eq!(registry.live_agents().len(), 1);
        assert!(Arc::ptr_eq(&registry.live_agents()[0], &live));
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

    fn build_test_manager() -> SubAgentManagerDefault {
        build_test_manager_with_records(vec![])
    }

    fn build_test_manager_with_records(records: Vec<SubAgentInfo>) -> SubAgentManagerDefault {
        build_test_manager_with_records_and_children(records, vec![])
    }

    fn build_test_manager_with_records_and_children(
        records: Vec<SubAgentInfo>,
        children: Vec<String>,
    ) -> SubAgentManagerDefault {
        SubAgentManagerDefault {
            search_context_handler: None,
            skill_manager_handler: None,
            long_memory_handler: None,
            ontology_handler: None,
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

    struct MockChatHandler;

    #[async_trait::async_trait]
    impl SubAgentChatHandler for MockChatHandler {
        async fn chat_with_sub_agent(&self, _sub_agent_id: &str, _content: &str) -> String {
            "builtin-reply".to_string()
        }
        async fn search_context(&self, _task_content: &str) -> String {
            "builtin-context".to_string()
        }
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
    async fn chat_by_id_remote_type_returns_unsupported() {
        let manager = build_test_manager_with_records(vec![SubAgentInfo {
            sub_agent_id: "remote-1".to_string(),
            sub_agent_name: "远程智能体".to_string(),
            r#type: "remote".to_string(),
            ..Default::default()
        }]);
        let reply = manager
            .chat_with_sub_agent_by_id("remote-1", "task", &DelegationContext::default())
            .await;
        assert!(reply.starts_with("子智能体"));
        assert!(reply.contains("暂不支持"));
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
    async fn router_without_manager_returns_uninitialized_error() {
        let router = SubAgentChatRouter::new();
        let reply = router.chat_with_sub_agent("search_context", "task").await;
        assert!(reply.starts_with("子智能体"));
        assert!(reply.contains("未初始化"));
    }

    #[tokio::test]
    async fn router_delegates_after_manager_bound() {
        let router = SubAgentChatRouter::new();
        let mut manager = build_test_manager();
        manager.search_context_handler = Some(Arc::new(MockChatHandler));
        router.set_manager(Arc::new(manager));
        let reply = router.chat_with_sub_agent("search_context", "task").await;
        assert_eq!(reply, "builtin-reply");
        let context = router.search_context("task").await;
        assert_eq!(context, "builtin-context");
    }

    #[test]
    fn sub_agent_tool_filter_excludes_sub_agent_work() {
        let category = |id: &str| crab_reactmodel::ToolCategory {
            category_id: id.to_string(),
            name: id.to_string(),
            desc: String::new(),
            tools: vec![],
        };
        let handler = SubAgentChatHandlerImpl::new(
            "提示词".to_string(),
            "local-1".to_string(),
            "本地智能体".to_string(),
            "local".to_string(),
            ChatAiModelConfig::default(),
            Arc::new(MockHandlerContext::default()),
            ChatAgentOption::default(),
            vec!["graphRead".to_string(), "subAgentWork".to_string()],
            vec![category("graphRead"), category("subAgentWork")],
            Arc::new(|_| {}),
            Arc::new(ActiveSubAgentRegistry::default()),
        );
        let filtered = handler.filter_tool_categories();
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].category_id, "graphRead");
    }

    #[test]
    fn sub_agent_tool_filter_empty_allowed_means_all_except_forbidden() {
        let category = |id: &str| crab_reactmodel::ToolCategory {
            category_id: id.to_string(),
            name: id.to_string(),
            desc: String::new(),
            tools: vec![],
        };
        let handler = SubAgentChatHandlerImpl::new(
            "提示词".to_string(),
            "local-1".to_string(),
            "本地智能体".to_string(),
            "local".to_string(),
            ChatAiModelConfig::default(),
            Arc::new(MockHandlerContext::default()),
            ChatAgentOption::default(),
            vec![],
            vec![category("graphRead"), category("localFile"), category("subAgentWork")],
            Arc::new(|_| {}),
            Arc::new(ActiveSubAgentRegistry::default()),
        );
        let filtered = handler.filter_tool_categories();
        let ids: Vec<&str> = filtered.iter().map(|c| c.category_id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["graphRead", "localFile"],
            "未配置工具分类时应默认全量（减去 SUB_AGENT_FORBIDDEN 黑名单）"
        );
    }

    #[test]
    fn sub_agent_tool_filter_injects_delegation_category_when_configured() {
        let category = |id: &str| crab_reactmodel::ToolCategory {
            category_id: id.to_string(),
            name: id.to_string(),
            desc: String::new(),
            tools: vec![],
        };
        let handler = SubAgentChatHandlerImpl::new(
            "提示词".to_string(),
            "local-1".to_string(),
            "本地智能体".to_string(),
            "local".to_string(),
            ChatAiModelConfig::default(),
            Arc::new(MockHandlerContext::default()),
            ChatAgentOption::default(),
            vec!["graphRead".to_string()],
            vec![category("graphRead"), category("subAgentWork")],
            Arc::new(|_| {}),
            Arc::new(ActiveSubAgentRegistry::default()),
        )
        .with_delegation_category(category("subAgentWork"));
        let filtered = handler.filter_tool_categories();
        let ids: Vec<&str> = filtered.iter().map(|c| c.category_id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["graphRead", "subAgentWork"],
            "配置了下级的 local 子智能体应在黑名单过滤后额外注入 subAgentWork 分类"
        );
    }

    struct MockManager;

    #[async_trait::async_trait]
    impl SubAgentManager for MockManager {
        fn search_context_handler(&self) -> Option<Arc<dyn SubAgentChatHandler>> { None }
        fn skill_manager_handler(&self) -> Option<Arc<dyn SubAgentChatHandler>> { None }
        fn long_memory_handler(&self) -> Option<Arc<dyn SubAgentChatHandler>> { None }
        fn ontology_handler(&self) -> Option<Arc<dyn SubAgentChatHandler>> { None }
        fn stop_all_react_loops(&self) {}
        async fn chat_with_sub_agent_by_id(
            &self,
            sub_agent_id: &str,
            _content: &str,
            _context: &DelegationContext,
        ) -> String {
            format!("routed:{}", sub_agent_id)
        }
    }

    fn make_delegation_handler(children: Vec<&str>) -> ConfiguredDelegationHandler {
        ConfiguredDelegationHandler::new(
            children.into_iter().map(String::from).collect(),
            Arc::new(MockManager),
            DelegationContext::default(),
            None,
        )
    }

    #[tokio::test]
    async fn delegation_handler_allows_configured_child() {
        let handler = make_delegation_handler(vec!["child-a"]);
        let reply = handler.chat_with_sub_agent("child-a", "task").await;
        assert_eq!(reply, "routed:child-a");
    }

    #[tokio::test]
    async fn delegation_handler_rejects_unconfigured_id() {
        let handler = make_delegation_handler(vec!["child-a"]);
        let reply = handler.chat_with_sub_agent("child-b", "task").await;
        assert!(reply.contains("无权委派"));
        assert!(reply.contains("child-b"));
    }

    #[tokio::test]
    async fn delegation_handler_rejects_cyclic_delegation() {
        let handler = ConfiguredDelegationHandler::new(
            vec!["child-a".to_string()],
            Arc::new(MockManager),
            DelegationContext {
                ancestor_sub_agent_ids: vec!["main".to_string(), "agent-a".to_string()],
                depth: 1,
                ..Default::default()
            },
            None,
        );
        let reply = handler.chat_with_sub_agent("agent-a", "task").await;
        assert!(reply.contains("禁止循环委派"));
        assert!(reply.contains("agent-a"));
        let reply = handler.chat_with_sub_agent("main", "task").await;
        assert!(reply.contains("禁止循环委派"));
    }

    #[tokio::test]
    async fn delegation_handler_rejects_when_max_depth_exceeded() {
        let handler = ConfiguredDelegationHandler::new(
            vec!["child-a".to_string()],
            Arc::new(MockManager),
            DelegationContext {
                ancestor_sub_agent_ids: vec!["main".to_string(), "a".to_string(), "b".to_string(), "c".to_string()],
                depth: MAX_DELEGATION_DEPTH,
                ..Default::default()
            },
            None,
        );
        let reply = handler.chat_with_sub_agent("child-a", "task").await;
        assert!(reply.contains("已达到最大委派深度"));
    }

    #[tokio::test]
    async fn delegation_handler_at_boundary_depth_still_allows() {
        let handler = ConfiguredDelegationHandler::new(
            vec!["child-a".to_string()],
            Arc::new(MockManager),
            DelegationContext {
                ancestor_sub_agent_ids: vec!["main".to_string(), "a".to_string(), "b".to_string()],
                depth: MAX_DELEGATION_DEPTH - 1,
                ..Default::default()
            },
            None,
        );
        let reply = handler.chat_with_sub_agent("child-a", "task").await;
        assert_eq!(reply, "routed:child-a");
    }

    #[tokio::test]
    async fn delegation_handler_search_context_without_builtin_returns_uninitialized() {
        let handler = make_delegation_handler(vec![]);
        let reply = handler.search_context("task").await;
        assert!(reply.contains("未初始化"));
    }

    #[test]
    fn build_delegation_category_returns_none_without_children() {
        let manager = build_test_manager();
        assert!(manager
            .build_delegation_tooling(vec![], DelegationContext::default(), None)
            .is_none());
    }

    #[test]
    fn build_delegation_category_returns_none_without_bind_self() {
        let manager = build_test_manager();
        assert!(manager
            .build_delegation_tooling(
                vec!["child-a".to_string()],
                DelegationContext::default(),
                None,
            )
            .is_none());
    }

    #[test]
    fn build_delegation_category_builds_scoped_tools_after_bind_self() {
        let manager = Arc::new(build_test_manager());
        manager.bind_self();
        let (category, _handler) = manager
            .build_delegation_tooling(
                vec!["child-a".to_string()],
                DelegationContext::default(),
                None,
            )
            .expect("bind_self 后应能构建委派分类");
        assert_eq!(category.category_id, "subAgentWork");
        let names: Vec<&str> = category.tools.iter().map(|t| t.tool_name.as_str()).collect();
        assert_eq!(names, vec!["callSubAgent", "searchContext"]);
    }

    fn build_local_handler(
        handler_context: Arc<MockHandlerContext>,
        delegation_context: Option<DelegationContext>,
    ) -> SubAgentChatHandlerImpl {
        let handler = SubAgentChatHandlerImpl::new(
            "提示词".to_string(),
            "local-1".to_string(),
            "本地智能体".to_string(),
            "local".to_string(),
            ChatAiModelConfig::default(),
            handler_context,
            ChatAgentOption::default(),
            vec![],
            vec![],
            Arc::new(|_| {}),
            Arc::new(ActiveSubAgentRegistry::default()),
        );
        match delegation_context {
            Some(ctx) => handler.with_delegation_context(ctx),
            None => handler,
        }
    }

    #[test]
    fn background_sub_agent_uses_empty_permission_map_and_disabled_memory() {
        let handler = build_local_handler(Arc::new(MockHandlerContext::default()), None);
        assert!(handler.build_permission_map().is_empty(), "后台子智能体应为空 map always-Run");
        assert_eq!(
            handler.build_short_term_memory_mode(),
            ShortTermMemoryMode::Disabled,
            "后台子智能体不应写 short_term_memory"
        );
    }

    #[test]
    fn delegated_sub_agent_reads_own_permission_map_and_child_memory_mode() {
        let mut sub_permission_map = HashMap::new();
        sub_permission_map.insert("graphAddNode".to_string(), ToolPermissionType::Ask);
        let handler = build_local_handler(
            Arc::new(MockHandlerContext {
                sub_agent_handler: MockSubAgentHandler {
                    sub_permission_map,
                    ..Default::default()
                },
                ..Default::default()
            }),
            Some(DelegationContext {
                parent_conversation_id: Some("conv-parent".to_string()),
                parent_invocation_id: None,
                ..Default::default()
            }),
        );
        assert_eq!(
            handler.build_permission_map().get("graphAddNode"),
            Some(&ToolPermissionType::Ask),
            "交互式子智能体应读自己的 toolPermissions 配置"
        );
        assert_eq!(
            handler.build_short_term_memory_mode(),
            ShortTermMemoryMode::Child {
                parent_conversation_id: Some("conv-parent".to_string()),
            },
            "交互式子智能体应以 Child 模式写 short_term_memory"
        );
    }

    #[test]
    fn delegated_sub_agent_permission_map_ignores_main_agent_config() {
        let mut main_permission_map = HashMap::new();
        main_permission_map.insert("graphAddNode".to_string(), ToolPermissionType::No);
        let handler = build_local_handler(
            Arc::new(MockHandlerContext {
                permission_map: main_permission_map,
                ..Default::default()
            }),
            Some(DelegationContext::default()),
        );
        assert!(
            handler.build_permission_map().get("graphAddNode").is_none(),
            "主智能体权限 map 中的 No/Ask 不再传导给子智能体"
        );
    }

    #[test]
    fn delegated_virtual_sub_agent_inherits_main_permission_map() {
        let mut main_permission_map = HashMap::new();
        main_permission_map.insert("graphAddNode".to_string(), ToolPermissionType::Ask);
        let mut sub_permission_map = HashMap::new();
        sub_permission_map.insert("graphAddNode".to_string(), ToolPermissionType::No);
        let handler = build_local_handler(
            Arc::new(MockHandlerContext {
                sub_agent_handler: MockSubAgentHandler {
                    main_permission_map,
                    sub_permission_map,
                    ..Default::default()
                },
                ..Default::default()
            }),
            Some(DelegationContext::default()),
        )
        .with_inherit_main_permissions();
        assert_eq!(
            handler.build_permission_map().get("graphAddNode"),
            Some(&ToolPermissionType::Ask),
            "virtual 子智能体权限应与主智能体看齐，忽略自身（不存在的）配置"
        );
    }

    struct CtxCapturingManager {
        captured: Arc<Mutex<Option<DelegationContext>>>,
    }

    #[async_trait::async_trait]
    impl SubAgentManager for CtxCapturingManager {
        fn search_context_handler(&self) -> Option<Arc<dyn SubAgentChatHandler>> { None }
        fn skill_manager_handler(&self) -> Option<Arc<dyn SubAgentChatHandler>> { None }
        fn long_memory_handler(&self) -> Option<Arc<dyn SubAgentChatHandler>> { None }
        fn ontology_handler(&self) -> Option<Arc<dyn SubAgentChatHandler>> { None }
        fn stop_all_react_loops(&self) {}
        async fn chat_with_sub_agent_by_id(
            &self,
            _sub_agent_id: &str,
            _content: &str,
            context: &DelegationContext,
        ) -> String {
            *self.captured.lock() = Some(context.clone());
            "routed".to_string()
        }
    }

    #[tokio::test]
    async fn delegation_handler_with_context_passes_parent_conversation_id() {
        let captured = Arc::new(Mutex::new(None));
        let handler = ConfiguredDelegationHandler::new(
            vec!["child-a".to_string()],
            Arc::new(CtxCapturingManager {
                captured: captured.clone(),
            }),
            DelegationContext {
                ancestor_sub_agent_ids: vec!["main".to_string(), "agent-a".to_string()],
                depth: 1,
                ..Default::default()
            },
            Some("inv-a".to_string()),
        );
        let reply = handler
            .chat_with_sub_agent_with_context(
                "child-a",
                "task",
                DelegationContext {
                    parent_conversation_id: Some("conv-a".to_string()),
                    ..Default::default()
                },
            )
            .await;
        assert_eq!(reply, "routed");
        let ctx = captured.lock().take().expect("应捕获委派上下文");
        assert_eq!(ctx.parent_conversation_id.as_deref(), Some("conv-a"));
        assert_eq!(ctx.parent_invocation_id.as_deref(), Some("inv-a"));
        assert_eq!(ctx.ancestor_sub_agent_ids, vec!["main".to_string(), "agent-a".to_string()]);
        assert_eq!(ctx.depth, 1);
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
                SubAgentInfo {
                    sub_agent_id: "remote-1".to_string(),
                    sub_agent_name: "远程智能体".to_string(),
                    r#type: "remote".to_string(),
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
        assert!(manager.validate_delegation_target("remote-1").unwrap_err().contains("暂不支持"));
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
}
