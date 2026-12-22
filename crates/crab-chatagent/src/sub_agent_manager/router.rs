//! 子智能体委派路由器与对话处理器实现

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use tracing::{error, info, warn};

use crab_chatmodel::{ChatAiModelConfig, ChatContextManager};
use crab_reactmodel::ToolCategory;

use crate::agent::{ChatAgent, ChatAgentOption, PersonAgentEngineBuilder, ShortTermMemoryMode};
use crate::handler::{DelegationContext, HandlerContext, SubAgentChatHandler};
use crate::sub_agent_manager::{
    ActiveSubAgentRegistry, ConfiguredDelegationHandler, SubAgentManager,
    CALL_SUB_AGENT_TOOL_NAME, POST_MAINTENANCE_SUB_AGENT_IDS, SUB_AGENT_SUSPENDED_MARKER, SUB_AGENT_TIMEOUT,
    noop_agui_event_handler, resolve_system_prompt_override,
};
use crate::sub_agent_manager::maintenance::build_near_duplicate_hint;
use crate::AguiEventHandler;

/// 拼接当前会话基准头（长期记忆维护输入用）
///
/// 告知维护智能体当前会话 ID 与绑定的主机资源，使其在沉淀经验/事实节点时
/// 能在 attributes 中标注 serverIds 出处，支撑检索侧的资源隔离
fn session_scope_header(handler_context: &dyn HandlerContext) -> String {
    let quest_id = handler_context.quest_id();
    let server_ids = handler_context.get_session_server_ids(quest_id);
    if server_ids.is_empty() {
        return String::new();
    }
    format!(
        "【当前会话基准】会话ID: {}；绑定主机资源 serverIds: [{}]。\n\
         沉淀经验/事实节点时，请在 attributes 的 serverIds 字段中带上适用主机的资源 ID；\
         确属跨主机通用的经验可不带。\n\n",
        quest_id,
        server_ids.join(",")
    )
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
    pub(super) system_prompt: String,
    pub(super) sub_agent_id: String,
    pub(super) sub_agent_name: String,
    /// 写入 event_record 的 agent_type（对应 DB 枚举：search/memory/ontology）
    pub(super) agent_type: String,
    pub(super) chat_ai_model_config: ChatAiModelConfig,
    pub(super) handler_context: Arc<dyn HandlerContext>,
    pub(super) chat_agent_option: ChatAgentOption,
    pub(super) allowed_tool_categories: Vec<String>,
    pub(super) all_tool_categories: Vec<ToolCategory>,
    pub(super) agui_event_handler: AguiEventHandler,
    pub(super) active_agents: Arc<ActiveSubAgentRegistry>,
    /// 配置驱动的委派分类（绑定下级 ID 集合的 subAgentWork），仅 DB local 子智能体配置了下级时注入
    pub(super) delegation_category: Option<ToolCategory>,
    /// 配置驱动的委派 handler（委派即挂起的派生前校验器），与 delegation_category 同时注入
    pub(super) delegation_handler: Option<Arc<ConfiguredDelegationHandler>>,
    /// 委派调用上下文（父级会话信息）；Some 表示交互式（delegated）子智能体，
    /// None 表示后台子智能体（前置检索、后置维护链）
    pub(super) delegation_context: Option<DelegationContext>,
    /// 调用标识覆盖（由管理器统一生成，同时作为下级 ref 的 parent_invocation_id）
    pub(super) invocation_id_override: Option<String>,
    /// 委派任务完成回调（完成冒泡挂载点，由 src-tauri 注入）
    pub(super) delegate_completion_handler: Option<crab_reactmodel::DelegateCompletionHandler>,
    /// 提示词身份（local/virtual 子智能体：设置后走 SystemPromptHandler 全量组装的子智能体模式，
    /// 不再使用 system_prompt_override 早退路径）
    pub(super) prompt_identity: Option<crate::system_prompt::SubAgentPromptIdentity>,
    /// 权限继承主智能体（virtual 子智能体无独立 toolPermissions 配置，与主智能体看齐）
    pub(super) inherit_main_permissions: bool,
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
    pub(super) fn build_permission_map(&self) -> HashMap<String, crab_reactmodel::ToolPermissionType> {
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
    pub(super) fn build_short_term_memory_mode(&self) -> ShortTermMemoryMode {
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
            loop_detection: self.chat_agent_option.loop_detection.clone(),
            workspace: self.chat_agent_option.workspace.clone(),
            data_dir: self.chat_agent_option.data_dir.clone(),
            agent_base_url: self.chat_agent_option.agent_base_url.clone(),
            agent_apikey: self.chat_agent_option.agent_apikey.clone(),
            workspace_id: self.chat_agent_option.workspace_id.clone(),
            quest_id: self.chat_agent_option.quest_id.clone(),
            // 使用等级与主智能体同源：提示词层按等级裁剪段落与点名工具
            usage_level: self.chat_agent_option.usage_level,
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
            .agui_event_handler(if POST_MAINTENANCE_SUB_AGENT_IDS.contains(&self.sub_agent_id.as_str()) {
                // 后置维护链（长期记忆/本体论/技能提炼）是会话结束后的后台任务，
                // 事件不推送对话页面、不落 event_record
                noop_agui_event_handler()
            } else {
                self.agui_event_handler.clone()
            })
            .agent_type(self.agent_type.clone())
            .sub_agent_ref(sub_agent_ref)
            .tool_permission_checker(Arc::new(crate::agent::HashMapPermissionChecker {
                map: permission_map.clone(),
                // 子智能体不承载 ops 内部确认工具的门槛降级，保守维持 Ask
                confirm_levels: HashMap::new(),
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

    pub(super) async fn run_sub_agent_chat(&self, content: &str) -> String {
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
    pub(super) async fn run_long_memory_maintenance(&self) -> String {
        use std::sync::OnceLock;
        use tracing::debug;

        static LONG_MEMORY_SUMMARY_LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();

        /// 长期记忆维护「查未摘要记录 → 写摘要图谱 → 标记已摘要」段的全局串行锁
        ///
        /// 维护链中止重启、定时任务、主智能体委派等入口可能并发触发维护，
        /// 图谱结构节点（对话记录/工作空间/年/月/日）的创建是先查后建，
        /// 不串行化会在并发窗口内重复建点
        fn long_memory_summary_lock() -> &'static tokio::sync::Mutex<()> {
            LONG_MEMORY_SUMMARY_LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
        }

        const LONG_MEMORY_MAX_OUTPUT_LENGTH: usize = 200;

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
        let session_header = session_scope_header(self.handler_context.as_ref());
        let input = match (!session_header.is_empty(), dedup_hint.is_empty()) {
            (false, true) => conversation_text,
            (false, false) => format!("{}\n\n{}", conversation_text, dedup_hint),
            (true, true) => format!("{}{}", session_header, conversation_text),
            (true, false) => format!(
                "{}{}\n\n{}",
                session_header, conversation_text, dedup_hint
            ),
        };
        let result = self.run_sub_agent_chat(&input).await;

        result
            .trim()
            .chars()
            .take(LONG_MEMORY_MAX_OUTPUT_LENGTH)
            .collect()
    }

    pub(super) fn filter_tool_categories(&self) -> Vec<crab_reactmodel::ToolCategory> {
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
        if self.sub_agent_id == "long_memory" {
            return self.run_long_memory_maintenance().await;
        }
        self.run_sub_agent_chat(content).await
    }

    async fn search_context(&self, task_content: &str) -> String {
        let result = self.run_sub_agent_chat(task_content).await;
        crate::util::memory_text::truncate_with_hint(
            &result,
            crate::sub_agent_manager::SEARCH_CONTEXT_CHAR_BUDGET,
            crate::util::memory_text::SEARCH_CONTEXT_TRUNCATED_HINT,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Arc;
    use crab_chatmodel::ChatAiModelConfig;
    use crate::agent::{ChatAgentOption, ShortTermMemoryMode};
    use crate::handler::{DelegationContext, SubAgentChatHandler};
    use crate::sub_agent_manager::ActiveSubAgentRegistry;
    use crate::sub_agent_manager::tests::{MockHandlerContext, MockChatHandler, build_test_manager};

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
            load_notice: None,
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
            load_notice: None,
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
            load_notice: None,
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
        sub_permission_map.insert("graphAddNode".to_string(), crab_reactmodel::ToolPermissionType::Ask);
        let handler = build_local_handler(
            Arc::new(MockHandlerContext {
                sub_agent_handler: crate::sub_agent_manager::tests::MockSubAgentHandler {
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
            Some(&crab_reactmodel::ToolPermissionType::Ask),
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
        main_permission_map.insert("graphAddNode".to_string(), crab_reactmodel::ToolPermissionType::No);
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
        main_permission_map.insert("graphAddNode".to_string(), crab_reactmodel::ToolPermissionType::Ask);
        let mut sub_permission_map = HashMap::new();
        sub_permission_map.insert("graphAddNode".to_string(), crab_reactmodel::ToolPermissionType::No);
        let handler = build_local_handler(
            Arc::new(MockHandlerContext {
                sub_agent_handler: crate::sub_agent_manager::tests::MockSubAgentHandler {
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
            Some(&crab_reactmodel::ToolPermissionType::Ask),
            "virtual 子智能体权限应与主智能体看齐，忽略自身（不存在的）配置"
        );
    }
}
