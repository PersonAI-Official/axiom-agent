//! 聊天智能体
//!
//! 对应 Java: `agent/` 包
//!
//! 实现 ReAct (思考-行动-观察) 架构的聊天智能体，负责：
//! - 构建 ReAct 执行器并驱动循环
//! - 桥接 chatmodel 与 reactmodel
//! - 事件分发（内部事件持久化 + AGUI 事件转发前端）

use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::Mutex;
use tokio::sync::RwLock as TokioRwLock;
use tracing::{debug, error, info};

use crab_chatmodel::{
    AgentUploadFile, ChatAiModelConfig, ChatContextManager, FunctionTool,
};
use crab_reactmodel::{
    ReactFunctionCallText, ReactFunctionCallTextBuilder, ToolCategory, ToolPermissionChecker,
};

use crate::handler::{EmbeddingProvider, HandlerContext, ShortChatRecordSaveDto};
use crate::protocol::AguiEvent;
use crate::util::short_term_memory_organizer::summary::summarize_block;
use crate::util::short_term_memory_organizer::{ShortMemoryRecord, ShortMemorySaveDto};
use crate::util::{quest_log_dir, ShortTermMemoryConfig, ShortTermMemoryOrganizer};

mod builder;
mod context_build;
mod model_adapter;
mod option;
mod runtime;

pub use builder::PersonAgentEngineBuilder;
pub use model_adapter::ReactModelAdapter;
pub use option::{ChatAgentOption, ChatAgentOptionBuilder, SubAgentTypeEnum};
pub use runtime::ChatAgentRuntime;

pub(crate) use model_adapter::HashMapPermissionChecker;

/// 短期记忆压缩互斥锁表（D7）：按 `quest_id:agent_type` 分桶，
/// 串行化压缩任务的「读 → 删 → 重写」整段，避免并发压缩任务交错丢数据
static SHORT_MEMORY_COMPRESS_LOCKS: std::sync::OnceLock<
    Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
> = std::sync::OnceLock::new();

fn short_memory_compress_lock(key: &str) -> Arc<tokio::sync::Mutex<()>> {
    SHORT_MEMORY_COMPRESS_LOCKS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .entry(key.to_string())
        .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
        .clone()
}

// ─── 聊天智能体 ──────────────────────────────────────────────

/// 聊天智能体
///
/// 对应 Java: `ChatAgent`
///
/// 维护一个持久的对话会话，驱动 ReAct 循环，
/// 通过事件监听器将过程和结果推送给前端。
pub struct ChatAgent {
    /// 处理器上下文（记忆、工具、技能等）
    handler_context: Arc<dyn HandlerContext>,
    /// 智能体类型（"main"）
    agent_type: String,
    /// 子智能体标识（子智能体事件携带 subAgent 字段；主智能体为 None）
    sub_agent_ref: Option<crate::handler::SubAgentRef>,
    /// 系统提示词覆盖（内置后台子智能体专属提示词）
    ///
    /// 设置后 `build_system_prompt` 直接返回该内容，
    /// 不再走 `SystemPromptHandler` 的多段组装。
    system_prompt_override: Option<String>,
    /// 子智能体提示词身份（local 子智能体：设置后走 SystemPromptHandler 全量组装的子智能体模式）
    sub_agent_prompt_identity: Option<crate::system_prompt::SubAgentPromptIdentity>,
    /// 提示词组装用的生效权限 map（子智能体模式，与 HashMapPermissionChecker 同源）
    prompt_permission_map: Option<HashMap<String, crab_reactmodel::ToolPermissionType>>,
    /// 工具权限检查器覆盖（子智能体使用，注入后不再读取主智能体的用户权限配置）
    tool_permission_checker: Option<Arc<dyn ToolPermissionChecker>>,
    /// 短期记忆写入模式覆盖（子智能体使用；None 时按 agent_type 推导，兼容既有行为）
    short_term_memory_mode: Option<ShortTermMemoryMode>,
    /// 无状态挂起模式（delegated 子智能体：Ask 工具派发确认事件后直接挂起退出）
    stateless_suspend: bool,
    /// 委派工具名集合（命中即进入 Delegate 组：派生独立任务后本级挂起退出）
    delegate_tool_names: std::collections::HashSet<String>,
    /// 委派调用校验器（派生前过滤，校验失败的调用同步执行且不挂起）
    delegate_validator: Option<crab_reactmodel::DelegateValidator>,
    /// 委派任务完成回调（完成冒泡挂载点）
    delegate_completion_handler: Option<crab_reactmodel::DelegateCompletionHandler>,
    /// 最近一次运行是否以挂起退出结束
    last_run_suspended: std::sync::atomic::AtomicBool,
    /// 工具映射（工具名 -> 工具实例）
    tool_map: HashMap<String, Arc<dyn FunctionTool>>,
    /// 工具分类列表
    tool_categories: Vec<ToolCategory>,
    /// 运行配置
    chat_agent_option: ChatAgentOption,
    /// AI 模型配置
    chat_ai_model_config: ChatAiModelConfig,
    /// AGUI 事件回调（前端消费）
    agui_event_handler: Arc<dyn Fn(AguiEvent) + Send + Sync>,
    /// 活跃的 ReAct 引擎（用于停止和权限解析）
    active_react: Arc<Mutex<Option<Arc<ReactFunctionCallText>>>>,
    /// 初始上下文管理器（由 `answer_ask_user` 重建路径注入）
    ///
    /// `build_react_model` 会优先使用此值；为 `None` 时创建新的 `ChatContextManager::new()`。
    /// 取出后置为 `None`，避免重复使用。
    initial_context_manager: Arc<Mutex<Option<ChatContextManager>>>,
    /// 向量嵌入处理器（背景知识检索：长期记忆向量召回；None 时退化为纯 FTS）
    embedding_provider: Option<Arc<dyn EmbeddingProvider>>,
    /// 默认常驻可见工具名列表（如 askUser 等核心工具），构造时从工具分类索引解析
    default_visible_tool_names: Vec<String>,
    /// 运维会话绑定的目标服务器提示词（注入系统提示词「仅能操作」硬限制段；None 跳过）
    bound_servers_prompt: Option<String>,
    /// 运维会话绑定的目标数据源提示词（同上；None 跳过）
    bound_datasources_prompt: Option<String>,
    /// 运行中追加发送的用户消息队列（对话入口生产；ReAct 循环每轮请求前排空注入上下文，
    /// 运行收尾期间到达的消息由调用方在尾部排空时作为新提问续跑）
    pending_user_messages: crab_reactmodel::PendingUserMessageQueue,
    /// 最近一次运行是否被用户停止（尾部排空据此丢弃存量消息，尊重停止语义）
    last_run_stopped: std::sync::atomic::AtomicBool,
}

/// 短期记忆写入模式
///
/// 决定该智能体的 RunStarted / ToolCompleted / ModelRunFinished 事件
/// 是否写入 `short_term_memory` 以及 `parent_conversation_id` 的取值。
#[derive(Debug, Clone, PartialEq)]
pub enum ShortTermMemoryMode {
    /// 不写 short_term_memory（后台子智能体：前置检索、后置维护链）
    Disabled,
    /// 写入，parent_conversation_id 为 NULL（主智能体）
    Main,
    /// 写入，parent_conversation_id 为父级会话 ID（交互式子智能体）
    Child {
        /// 父级会话 ID（委派工具链路注入；缺失时退化为 NULL）
        parent_conversation_id: Option<String>,
    },
}

/// 推导短期记忆写入范围：(是否写入, parent_conversation_id)
///
/// mode 为 None 时保持既有行为：仅 agent_type == "main" 写入、父会话 ID 为 NULL。
pub(crate) fn resolve_short_memory_scope(
    mode: &Option<ShortTermMemoryMode>,
    agent_type: &str,
) -> (bool, Option<String>) {
    match mode {
        Some(ShortTermMemoryMode::Disabled) => (false, None),
        Some(ShortTermMemoryMode::Main) => (true, None),
        Some(ShortTermMemoryMode::Child { parent_conversation_id }) => {
            (true, parent_conversation_id.clone())
        }
        None => (agent_type == ChatAgent::AGENT_TYPE_MAIN, None),
    }
}

/// AGUI 事件回调类型
pub type AguiEventHandler = Arc<dyn Fn(AguiEvent) + Send + Sync>;

/// 背景知识检索：长期记忆召回条数上限
const BACKGROUND_MEMORY_LIMIT: usize = 5;
/// 背景知识检索：工作空间内容命中条数上限
const BACKGROUND_WORKSPACE_LIMIT: usize = 3;
/// 背景知识检索：单条工作空间片段的字符预算
const BACKGROUND_SNIPPET_CHAR_BUDGET: usize = 500;
/// 背景知识检索：整体时间预算（毫秒）
///
/// 检索串行执行在模型请求之前，直接计入「发送 → 首个 token」的等待：远程 embedding
/// 取查询向量 + 长期记忆召回 + 工作空间扫描，任一段变慢都会顶到用户脸上。故设上限，
/// 超时按「本轮无背景知识」继续（检索本身是增强项，失败在既有实现里同样按空处理）。
const BACKGROUND_KNOWLEDGE_TIMEOUT_MS: u64 = 1500;
/// 背景知识检索：查询向量（embedding）单独的时间预算（毫秒）
///
/// 向量召回是增强项：超时即降级为纯 FTS 召回（既有实现的失败分支），
/// 换掉「为了拿一个向量而让首字多等一次跨境往返」。
const BACKGROUND_EMBED_TIMEOUT_MS: u64 = 600;

/// 主智能体默认常驻可见工具（无需加载即可调用）
pub const MAIN_AGENT_DEFAULT_VISIBLE_TOOLS: &[&str] = &["askUser"];

impl ChatAgent {
    /// 智能体类型常量
    pub const AGENT_TYPE_MAIN: &'static str = "main";

    /// 获取静态工厂构建器
    pub fn builder() -> PersonAgentEngineBuilder {
        PersonAgentEngineBuilder::new()
    }

    /// 运行对话（自动生成 conversationId）
    pub async fn run(&self, question: &str) -> String {
        let conversation_id = uuid::Uuid::new_v4().to_string().replace('-', "");
        self.run_internal(&conversation_id, question, Vec::new()).await
    }

    /// 运行对话（带上传文件，自动生成 conversationId）
    pub async fn run_with_files(&self, question: &str, upload_files: Vec<AgentUploadFile>) -> String {
        let conversation_id = uuid::Uuid::new_v4().to_string().replace('-', "");
        self.run_internal(&conversation_id, question, upload_files).await
    }

    /// 运行对话（指定 conversationId）
    pub async fn run_with_conversation(&self, conversation_id: &str, question: &str) -> String {
        self.run_internal(conversation_id, question, Vec::new()).await
    }

    /// 运行对话（指定 conversationId + 上传文件）
    pub async fn run_with_conversation_and_files(
        &self,
        conversation_id: &str,
        question: &str,
        upload_files: Vec<AgentUploadFile>,
    ) -> String {
        self.run_internal(conversation_id, question, upload_files).await
    }

    /// 停止 ReAct 循环
    pub fn stop_react_loop(&self) {
        let guard = self.active_react.lock();
        if let Some(react) = guard.as_ref() {
            react.request_stop();
            info!("已请求停止 ReAct 循环");
        }
    }

    /// 获取上下文管理器（用于在恢复前添加用户答案）
    pub async fn context_manager(&self) -> Option<Arc<TokioRwLock<ChatContextManager>>> {
        let react = {
            let guard = self.active_react.lock();
            guard.as_ref().cloned()?
        };
        Some(react.context_manager().await)
    }

    /// 检查 ReAct 循环是否正在等待用户输入（askUser 暂停状态）
    pub fn is_awaiting_user_input(&self) -> bool {
        let guard = self.active_react.lock();
        guard.as_ref().map_or(false, |r| r.is_awaiting_user_input())
    }

    /// 按名称获取工具实例（无状态确认重建路径执行已确认的工具调用）
    pub fn get_tool(&self, name: &str) -> Option<Arc<dyn FunctionTool>> {
        self.tool_map.get(name).cloned()
    }

    /// 最近一次运行是否以挂起退出结束（委派即挂起 / 无状态确认等待）
    ///
    /// 挂起时本级对象随即销毁：调用方应跳过后置维护链与上下文压缩，
    /// 主智能体还需从 chat_agent_registry 注销。
    pub fn is_suspended(&self) -> bool {
        self.last_run_suspended.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// 最近一次运行是否被用户停止
    pub fn is_last_run_stopped_by_user(&self) -> bool {
        self.last_run_stopped.load(std::sync::atomic::Ordering::Relaxed)
    }

    #[cfg(test)]
    pub(crate) fn mark_suspended_for_test(&self) {
        self.last_run_suspended.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    /// 恢复 ReAct 循环（askUser / 权限确认后继续）
    ///
    /// 对应 Java: `ChatAgent.resumeReactLoop()`
    pub async fn resume(&self) -> String {
        let react = {
            let guard = self.active_react.lock();
            match guard.as_ref() {
                Some(r) => r.clone(),
                None => {
                    error!("恢复失败: 无活跃的 ReAct 引擎");
                    return "恢复失败: 无活跃的 ReAct 引擎".to_string();
                }
            }
        };

        let result = react.resume_react_loop().await;
        let awaiting_user_input = result.as_ref().map(|r| r.awaiting_user_input).unwrap_or(false);

        // 运行结束后清除活跃引擎引用（仅在非等待用户输入状态时清除）
        if !awaiting_user_input {
            let mut guard = self.active_react.lock();
            *guard = None;
        }

        match result {
            Ok(ai_result) => {
                if ai_result.awaiting_user_input {
                    debug!("ReAct 循环再次暂停，等待用户输入");
                }
                ai_result.content
            }
            Err(e) => {
                error!("ReAct 恢复循环错误: {}", e);
                // 出错时也清除活跃引擎引用
                let mut guard = self.active_react.lock();
                *guard = None;
                format!("恢复执行错误: {}", e)
            }
        }
    }

    /// 解析待确认的工具权限调用
    pub async fn resolve_pending_permission_tool_call(
        &self,
        tool_call_id: &str,
        confirmed: bool,
        reason: Option<&str>,
    ) -> Option<(String, crab_reactmodel::tools::ToolCallAction)> {
        let react = {
            let guard = self.active_react.lock();
            guard.as_ref().cloned()?
        };
        react
            .resolve_pending_permission_tool_call(tool_call_id, confirmed, reason)
            .await
    }

    /// 同批待确认的工具调用是否已全部处理完（全部确认收集完毕才允许恢复循环）
    pub async fn pending_permission_all_resolved(&self) -> bool {
        let react = {
            let guard = self.active_react.lock();
            guard.as_ref().cloned()
        };
        match react {
            Some(react) => react.pending_permission_all_resolved().await,
            None => true,
        }
    }

    /// 统一执行已确认暂存的工具调用（结果写入上下文并经 ToolCompleted 事件落库）
    ///
    /// 供 answer_ask_user 有状态恢复路径在销毁-重建前调用：重建会弃用当前
    /// ReAct 引擎，队列中已确认未执行的调用（如同批 askUser 回答后才确认的
    /// 权限工具）随之丢失，必须先冲刷执行落库。无存量时返回 None。
    pub async fn flush_confirmed_permission_actions(&self) -> Option<String> {
        let react = {
            let guard = self.active_react.lock();
            guard.as_ref().cloned()?
        };
        react.flush_confirmed_permission_actions().await
    }

    /// 构建背景知识（主智能体收到用户问题后的前置检索）
    ///
    /// 并发检索长期记忆（分词 + 向量混合召回）和工作空间内容（语义搜索），
    /// 等待两路全部完成后拼装为一段文本，由 ReAct 循环作为 assistant 消息
    /// 注入到用户问题之前。检索结果均为空时返回空串（循环侧跳过注入）。
    ///
    /// 调用点在 `RUN_STARTED` 之前、模型请求之前，属「发送 → 首个 token」的关键路径，
    /// 因此整体带时间预算：超时按「无背景知识」继续本轮，宁可少一段参考也不让用户空转
    /// （下一轮检索仍会正常参与）。
    async fn build_background_knowledge(&self, question: &str) -> String {
        match tokio::time::timeout(
            std::time::Duration::from_millis(BACKGROUND_KNOWLEDGE_TIMEOUT_MS),
            self.build_background_knowledge_inner(question),
        )
        .await
        {
            Ok(text) => text,
            Err(_) => {
                debug!(
                    "背景知识检索超出 {}ms 时间预算，本轮跳过注入（不阻塞首个 token）",
                    BACKGROUND_KNOWLEDGE_TIMEOUT_MS
                );
                String::new()
            }
        }
    }

    /// 背景知识检索实现（受 [`BACKGROUND_KNOWLEDGE_TIMEOUT_MS`] 时间预算约束）
    async fn build_background_knowledge_inner(&self, question: &str) -> String {
        if question.trim().is_empty() {
            return String::new();
        }

        // 查询向量：长期记忆向量召回使用。生成失败**或超时**都降级为纯 FTS 召回——
        // 这是一次远程 embedding 往返（网关/自建服务），放在模型请求之前会直接顶到
        // 用户可见的等待上，故只给它一个短预算；语义召回让位给「先出字」
        let query_embedding = match &self.embedding_provider {
            Some(provider) => match tokio::time::timeout(
                std::time::Duration::from_millis(BACKGROUND_EMBED_TIMEOUT_MS),
                provider.embed(question),
            )
            .await
            {
                Ok(Ok(v)) => Some(v),
                Ok(Err(e)) => {
                    debug!("背景知识检索：查询向量生成失败，降级为纯 FTS: {}", e);
                    None
                }
                Err(_) => {
                    debug!(
                        "背景知识检索：查询向量生成超出 {}ms，降级为纯 FTS 召回",
                        BACKGROUND_EMBED_TIMEOUT_MS
                    );
                    None
                }
            },
            None => None,
        };

        // 两路检索并发执行，等待全部完成后再汇总
        let memory_task = {
            let handler_context = self.handler_context.clone();
            let question = question.to_string();
            let query_embedding = query_embedding.clone();
            tokio::spawn(async move {
                handler_context.memory_graph_handler().query_nodes(
                    &crate::handler::GraphQueryDto {
                        parent_id: None,
                        query: Some(question),
                        query_embedding,
                        limit: Some(BACKGROUND_MEMORY_LIMIT),
                        expand_neighbors: None,
                        include_expired: None,
                        as_of: None,
                        server_ids: None,
                    },
                )
            })
        };
        let workspace_task = {
            let handler_context = self.handler_context.clone();
            let question = question.to_string();
            tokio::spawn(async move {
                handler_context
                    .local_tool_exec_handler()
                    .search_code(&question, handler_context.workspace())
                    .into_iter()
                    .take(BACKGROUND_WORKSPACE_LIMIT)
                    .collect::<Vec<_>>()
            })
        };
        let (memory_nodes, workspace_results) = tokio::join!(memory_task, workspace_task);
        let memory_nodes = memory_nodes.unwrap_or_else(|e| {
            debug!("背景知识检索：长期记忆召回任务失败: {}", e);
            Vec::new()
        });
        let workspace_results = workspace_results.unwrap_or_else(|e| {
            debug!("背景知识检索：工作空间检索任务失败: {}", e);
            Vec::new()
        });

        if memory_nodes.is_empty() && workspace_results.is_empty() {
            return String::new();
        }

        let mut output = String::from("背景知识：");
        if !memory_nodes.is_empty() {
            output.push_str("\n【长期记忆】");
            for node in &memory_nodes {
                output.push_str(&format!("\n- {}：{}", node.name, node.content));
            }
        }
        if !workspace_results.is_empty() {
            output.push_str("\n【工作空间内容】");
            for result in &workspace_results {
                let snippet: String = result
                    .snippet
                    .chars()
                    .take(BACKGROUND_SNIPPET_CHAR_BUDGET)
                    .collect();
                output.push_str(&format!(
                    "\n- {}:{}-{}\n{}",
                    result.file_path, result.line_start, result.line_end, snippet
                ));
            }
        }
        output
    }

    /// 内部运行方法
    ///
    /// 对应 Java: `ChatAgentRuntime.runInternal()`
    async fn run_internal(
        &self,
        conversation_id: &str,
        question: &str,
        upload_files: Vec<AgentUploadFile>,
    ) -> String {
        // 1. 构建 AI 模型
        let model = match self.build_react_model(conversation_id) {
            Ok(m) => m,
            Err(e) => {
                error!("构建 AI 模型失败: {}", e);
                return format!("构建 AI 模型失败: {}", e);
            }
        };

        // 2. 构建事件分发器
        let dispatcher = self.build_event_dispatcher(conversation_id);

        // 3. 构建工具解析器
        let tool_map = self.tool_map.clone();
        let tool_resolver = Arc::new(move |name: &str| tool_map.get(name).cloned())
            as Arc<dyn Fn(&str) -> Option<Arc<dyn FunctionTool>> + Send + Sync>;

        // 4. 构建权限检查器（子智能体注入的覆盖值优先，否则继承用户权限配置）
        let checker = select_permission_checker(
            &self.tool_permission_checker,
            self.handler_context.tool_permission_map().clone(),
            self.handler_context.tool_confirm_levels().cloned().unwrap_or_default(),
        );

        // 5. 构建 ReAct 执行器
        let mut react_builder = ReactFunctionCallTextBuilder::new()
            .max_time(self.chat_agent_option.react_max_iterations)
            .loop_detection(self.chat_agent_option.loop_detection.clone())
            .system_prompt(self.build_system_prompt(Some(question)))
            .ai_model(model)
            .tool_categories(self.tool_categories.clone())
            .tool_resolver(tool_resolver)
            .conversation_id(conversation_id)
            .agent_id(self.chat_agent_option.agent_id.clone())
            .event_dispatcher(dispatcher)
            .tool_permission_checker(checker)
            .default_visible_tool_names(self.default_visible_tool_names.clone())
            .stateless_suspend(self.stateless_suspend)
            .delegate_tool_names(self.delegate_tool_names.clone())
            .pending_user_messages(self.pending_user_messages.clone());
        if let Some(validator) = &self.delegate_validator {
            react_builder = react_builder.delegate_validator(validator.clone());
        }
        if let Some(handler) = &self.delegate_completion_handler {
            react_builder = react_builder.delegate_completion_handler(handler.clone());
        }
        let react = react_builder.build().await;

        let react = match react {
            Ok(r) => Arc::new(r),
            Err(e) => {
                error!("构建 ReAct 执行器失败: {}", e);
                return format!("构建 ReAct 执行器失败: {}", e);
            }
        };

        // 6. 存储活跃引擎引用（供停止/权限解析使用）
        {
            let mut guard = self.active_react.lock();
            *guard = Some(react.clone());
        }

        // 6.5 检索背景知识（仅主智能体）：长期记忆 + 工作空间内容，
        // 作为 assistant 消息注入到用户问题之前，ReAct 循环内不再重复设置
        if self.agent_type == Self::AGENT_TYPE_MAIN {
            let background_know = self.build_background_knowledge(question).await;
            if !background_know.trim().is_empty() {
                react.set_background_know(background_know).await;
            }
        }

        // 7. 执行 ReAct 循环
        let result = react.run_react(question, upload_files).await;

        // 7.5 运行结束后压缩上下文与短期记忆表
        // （askUser 暂停 / 挂起退出时跳过，避免恢复路径丢失上下文与未决记录）
        let awaiting_user_input = result.as_ref().map(|r| r.awaiting_user_input).unwrap_or(false);
        let suspended = result.as_ref().map(|r| r.suspended).unwrap_or(false);
        self.last_run_suspended
            .store(suspended, std::sync::atomic::Ordering::Relaxed);
        // 记录停止标记：尾部排空据此丢弃存量队列消息（停止语义优先于续跑）
        let stopped = result.as_ref().map(|r| r.stopped_by_user).unwrap_or(false);
        self.last_run_stopped
            .store(stopped, std::sync::atomic::Ordering::Relaxed);
        if !awaiting_user_input && !suspended {
            let before = react.context_manager().await.read().await.context_record_count();
            react.context_manager().await.write().await.compress_context();
            let after = react.context_manager().await.read().await.context_record_count();
            info!(
                "上下文压缩完成: conversation_id={}, before={}, after={}",
                conversation_id, before, after
            );
            self.compress_short_term_memory_async(conversation_id);
        }

        // 8. 清除活跃引擎引用（仅在非等待用户输入状态时清除）
        // - askUser / 权限确认暂停时保留，供 answer_ask_user / confirm_tool_executions 有状态恢复
        if !awaiting_user_input {
            let mut guard = self.active_react.lock();
            *guard = None;
        }

        match result {
            Ok(ai_result) => {
                if ai_result.awaiting_user_input {
                    debug!("ReAct 循环暂停，等待用户输入");
                }
                ai_result.content
            }
            Err(e) => {
                error!("ReAct 循环错误: {}", e);
                format!("执行错误: {}", e)
            }
        }
    }

    /// 从已重建的上下文继续 ReAct 循环
    ///
    /// 对应 `answer_ask_user` 无状态恢复路径：调用方通过构建器注入
    /// `context_manager`（含从 `short_term_memory` 重建的消息 + 用户答案），
    /// 本方法跳过 `send_structured_agent`，直接走 `resume_react_loop`。
    ///
    /// 与 `run_internal` 的区别：
    /// - 不注入 `background_know`
    /// - 不添加新 user 消息
    /// - 不派发 `RunStarted` 事件（避免重复持久化）
    /// - 不触发后置维护链
    /// - 直接走 `resume_react_loop` 路径
    pub async fn run_with_existing_context(&self, conversation_id: &str) -> String {
        // 1. 构建 AI 模型（context_manager 已通过构建器注入，build_react_model 会取用）
        let model = match self.build_react_model(conversation_id) {
            Ok(m) => m,
            Err(e) => {
                error!("[run_with_existing_context] 构建 AI 模型失败: {}", e);
                return format!("构建 AI 模型失败: {}", e);
            }
        };

        // 2. 构建事件分发器
        let dispatcher = self.build_event_dispatcher(conversation_id);

        // 3. 构建工具解析器
        let tool_map = self.tool_map.clone();
        let tool_resolver = Arc::new(move |name: &str| tool_map.get(name).cloned())
            as Arc<dyn Fn(&str) -> Option<Arc<dyn FunctionTool>> + Send + Sync>;

        // 4. 构建权限检查器（子智能体注入的覆盖值优先，否则继承用户权限配置）
        let checker = select_permission_checker(
            &self.tool_permission_checker,
            self.handler_context.tool_permission_map().clone(),
            self.handler_context.tool_confirm_levels().cloned().unwrap_or_default(),
        );

        // 5. 构建 ReAct 执行器
        let mut react_builder = ReactFunctionCallTextBuilder::new()
            .max_time(self.chat_agent_option.react_max_iterations)
            .loop_detection(self.chat_agent_option.loop_detection.clone())
            .system_prompt(self.build_system_prompt(None))
            .ai_model(model)
            .tool_categories(self.tool_categories.clone())
            .tool_resolver(tool_resolver)
            .conversation_id(conversation_id)
            .agent_id(self.chat_agent_option.agent_id.clone())
            .event_dispatcher(dispatcher)
            .tool_permission_checker(checker)
            .default_visible_tool_names(self.default_visible_tool_names.clone())
            .stateless_suspend(self.stateless_suspend)
            .delegate_tool_names(self.delegate_tool_names.clone())
            .pending_user_messages(self.pending_user_messages.clone());
        if let Some(validator) = &self.delegate_validator {
            react_builder = react_builder.delegate_validator(validator.clone());
        }
        if let Some(handler) = &self.delegate_completion_handler {
            react_builder = react_builder.delegate_completion_handler(handler.clone());
        }
        let react = react_builder.build().await;

        let react = match react {
            Ok(r) => Arc::new(r),
            Err(e) => {
                error!("[run_with_existing_context] 构建 ReAct 执行器失败: {}", e);
                return format!("构建 ReAct 执行器失败: {}", e);
            }
        };

        // 6. 初始化系统提示词（run_react 内部会设置，但 resume_react_loop 不会）
        react.init_runtime_system_prompt().await;

        // 7. 存储活跃引擎引用
        {
            let mut guard = self.active_react.lock();
            *guard = Some(react.clone());
        }

        // 8. 直接调用 resume_react_loop（跳过 send_structured_agent）
        let result = react.resume_react_loop().await;

        // 8.5 运行结束后压缩上下文与短期记忆表（askUser 暂停 / 挂起退出时跳过）
        let awaiting_user_input = result.as_ref().map(|r| r.awaiting_user_input).unwrap_or(false);
        let suspended = result.as_ref().map(|r| r.suspended).unwrap_or(false);
        self.last_run_suspended
            .store(suspended, std::sync::atomic::Ordering::Relaxed);
        if !awaiting_user_input && !suspended {
            let before = react.context_manager().await.read().await.context_record_count();
            react.context_manager().await.write().await.compress_context();
            let after = react.context_manager().await.read().await.context_record_count();
            info!(
                "[run_with_existing_context] 上下文压缩完成: conversation_id={}, before={}, after={}",
                conversation_id, before, after
            );
            self.compress_short_term_memory_async(conversation_id);
        }

        // 9. 清除活跃引擎引用（仅在非等待用户输入状态时清除）
        if !awaiting_user_input {
            let mut guard = self.active_react.lock();
            *guard = None;
        }

        match result {
            Ok(ai_result) => {
                if ai_result.awaiting_user_input {
                    debug!("[run_with_existing_context] ReAct 循环再次暂停，等待用户输入");
                }
                ai_result.content
            }
            Err(e) => {
                error!("[run_with_existing_context] ReAct 恢复循环错误: {}", e);
                format!("恢复执行错误: {}", e)
            }
        }
    }

    /// 异步压缩短期记忆表并更新数据库
    ///
    /// 读取当前智能体类型的全部短期记忆，用 `ShortTermMemoryOrganizer` 压缩后
    /// 删除旧记录并写入压缩结果。失败仅记录日志，不影响主流程。
    ///
    /// 并发安全（D7）：
    /// - 同一 quest + agent_type 的压缩任务经互斥锁串行化，避免读-删-写交错；
    /// - 删除只覆盖本次读到的会话 ID 集合，压缩期间由并发对话写入的新会话记录不受影响。
    pub fn compress_short_term_memory_async(&self, conversation_id: &str) {
        // 仅主会话做短期记忆压缩：后台子智能体不写表（records 为空本就早退）；
        // 交互式子智能体的行是销毁-重建素材且需保留 parent_conversation_id，不做压缩改写
        let (write_short_memory, parent_conversation_id) =
            resolve_short_memory_scope(&self.short_term_memory_mode, &self.agent_type);
        if !write_short_memory || parent_conversation_id.is_some() {
            return;
        }

        let handler_context = self.handler_context.clone();
        let agent_type = self.agent_type.clone();
        let conversation_id = conversation_id.to_string();
        let chat_agent_option = self.chat_agent_option.clone();
        let chat_ai_model_config = self.chat_ai_model_config.clone();

        tokio::spawn(async move {
            // 压缩互斥锁：同一 quest + agent_type 的压缩任务串行执行
            let lock_key = format!("{}:{}", handler_context.quest_id(), agent_type);
            let compress_lock = short_memory_compress_lock(&lock_key);
            let _compress_guard = compress_lock.lock().await;

            let memory_short = handler_context.memory_short_handler();
            let records = memory_short.get_short_term_memory_list(Some(&agent_type));

            if records.is_empty() {
                return;
            }

            // 本次读到的会话 ID 集合：删除阶段只覆盖该集合，
            // 读与删之间由并发对话写入的新会话记录不在集合内，得以保留
            let mut read_conversation_ids: Vec<String> = Vec::new();
            for r in &records {
                if !r.conversation_id.is_empty()
                    && !read_conversation_ids.contains(&r.conversation_id)
                {
                    read_conversation_ids.push(r.conversation_id.clone());
                }
            }

            let short_records: Vec<ShortMemoryRecord> = records
                .into_iter()
                .map(|r| ShortMemoryRecord {
                    role: r.role,
                    content: r.content,
                    agent_type: r.agent_type,
                    conversation_id: r.conversation_id,
                    input_token: r.input_token.unwrap_or(0),
                    output_token: r.output_token.unwrap_or(0),
                    create_time: r.create_time.timestamp_millis(),
                    sequence_no: r.sequence_no,
                    workspace_id: r.workspace_id.unwrap_or_default(),
                    quest_id: r.quest_id.unwrap_or_default(),
                })
                .collect();

            let config = ShortTermMemoryConfig {
                context_window_resolver: chat_agent_option.context_window_resolver.clone(),
                requested_model_code: chat_ai_model_config
                    .model_code
                    .as_deref()
                    .map(str::trim)
                    .filter(|m| !m.is_empty() && *m != crab_chatmodel::AUTO_MODEL_PLACEHOLDER)
                    .map(|m| m.to_string()),
                min_recent_original_record_count: chat_agent_option.session_min_ori_window_size,
                keep_recent_session_count: chat_agent_option.session_short_size,
                summary_enabled: chat_agent_option.short_term_summary_enabled,
                ..ShortTermMemoryConfig::default()
            };
            let organizer = ShortTermMemoryOrganizer::new(config.clone());

            // LLM 摘要层（可选）：将超窗会话按交互块生成摘要记录替代原记录，
            // 保住规则压缩淘汰时丢失的语义主干（含工具执行过程）。
            // - 默认关闭，由 `short_term_summary_enabled` 开启；
            // - 摘要失败时该会话回退到原规则压缩路径，绝不阻塞主流程；
            // - 顺序调用 low 档模型，避免并发打爆模型配额。
            let mut summary_dtos: Vec<ShortMemorySaveDto> = Vec::new();
            let remaining_records = if config.summary_enabled {
                let (expired_blocks, expired_records, remaining_records) =
                    organizer.expired_session_split(&conversation_id, short_records);
                let chat_log_dir = if cfg!(debug_assertions) {
                    Some(
                        quest_log_dir(
                            handler_context.data_dir(),
                            "chatLog",
                            handler_context.quest_id(),
                        )
                        .to_string_lossy()
                        .into_owned(),
                    )
                } else {
                    None
                };

                let mut remaining = remaining_records;
                let mut restored_cids: Vec<String> = Vec::new();
                for (session_cid, blocks) in &expired_blocks {
                    let mut failed = false;
                    for block in blocks {
                        match summarize_block(
                            &config,
                            &chat_ai_model_config,
                            &agent_type,
                            session_cid,
                            block,
                            chat_log_dir.as_deref(),
                        )
                        .await
                        {
                            Ok(dto) => summary_dtos.push(dto),
                            Err(e) => {
                                tracing::warn!(
                                    "短期记忆 LLM 摘要失败，会话回退规则压缩: cid={}, err={}",
                                    session_cid,
                                    e
                                );
                                failed = true;
                                break;
                            }
                        }
                    }
                    if failed {
                        restored_cids.push(session_cid.clone());
                    }
                }
                if !restored_cids.is_empty() {
                    remaining.extend(
                        expired_records
                            .into_iter()
                            .filter(|r| restored_cids.contains(&r.conversation_id)),
                    );
                }
                remaining
            } else {
                short_records
            };

            let result =
                organizer.organize_short_memory_records(&conversation_id, remaining_records);

            memory_short.delete_by_conversation_ids(&agent_type, &read_conversation_ids);

            let mut dtos: Vec<ShortChatRecordSaveDto> = result
                .records_to_save
                .into_iter()
                .map(|r| ShortChatRecordSaveDto {
                    role: r.role,
                    content: r.content,
                    agent_type: r.agent_type,
                    conversation_id: r.conversation_id,
                    parent_conversation_id: None,
                    input_token: Some(r.input_token),
                    output_token: Some(r.output_token),
                    cached_input_token: Some(0),
                    upload_file_list: Vec::new(),
                    create_time: chrono::DateTime::<chrono::Utc>::from_timestamp_millis(
                        r.create_time,
                    )
                    .unwrap_or_else(chrono::Utc::now),
                    sequence_no: r.sequence_no,
                    workspace_id: Some(r.workspace_id).filter(|s| !s.is_empty()),
                    quest_id: Some(r.quest_id).filter(|s| !s.is_empty()),
                })
                .collect();

            dtos.extend(summary_dtos.into_iter().map(|r| ShortChatRecordSaveDto {
                role: r.role,
                content: r.content,
                agent_type: r.agent_type,
                conversation_id: r.conversation_id,
                parent_conversation_id: None,
                input_token: Some(r.input_token),
                output_token: Some(r.output_token),
                cached_input_token: Some(0),
                upload_file_list: Vec::new(),
                create_time: chrono::DateTime::<chrono::Utc>::from_timestamp_millis(r.create_time)
                    .unwrap_or_else(chrono::Utc::now),
                sequence_no: r.sequence_no,
                workspace_id: Some(r.workspace_id).filter(|s| !s.is_empty()),
                quest_id: Some(r.quest_id).filter(|s| !s.is_empty()),
            }));

            memory_short.save_instance_memory(&dtos);

            info!(
                "短期记忆表压缩完成: conversation_id={}, kept_conversations={}, removed_conversations={}, records={}",
                conversation_id,
                result.kept_conversation_ids.len(),
                result.removed_conversation_ids.len(),
                dtos.len()
            );
        });
    }
}

/// 选择工具权限检查器：注入的覆盖值优先（子智能体），否则按用户权限配置构建
fn select_permission_checker(
    override_checker: &Option<Arc<dyn ToolPermissionChecker>>,
    permission_map: HashMap<String, crab_reactmodel::ToolPermissionType>,
    confirm_levels: HashMap<String, String>,
) -> Arc<dyn ToolPermissionChecker> {
    override_checker.clone().unwrap_or_else(|| {
        Arc::new(HashMapPermissionChecker {
            map: permission_map,
            confirm_levels,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crab_reactmodel::ToolPermissionType;

    #[test]
    fn override_checker_ignores_user_permission_map() {
        let mut map = HashMap::new();
        map.insert("graphAddNode".to_string(), ToolPermissionType::Ask);
        let override_checker: Arc<dyn ToolPermissionChecker> =
            Arc::new(HashMapPermissionChecker {
                map: HashMap::new(),
                confirm_levels: HashMap::new(),
            });

        let checker = select_permission_checker(&Some(override_checker), map, HashMap::new());
        assert_eq!(checker.get_permission("graphAddNode"), None);
    }

    #[test]
    fn fallback_checker_uses_user_permission_map() {
        let mut map = HashMap::new();
        map.insert("graphAddNode".to_string(), ToolPermissionType::Ask);

        let checker = select_permission_checker(&None, map, HashMap::new());
        // 用户权限 map 命中（graphAddNode 非豁免工具）
        assert_eq!(
            checker.get_permission("graphAddNode"),
            Some(ToolPermissionType::Ask)
        );
    }

    fn gate_checker(confirm_level: &str) -> HashMapPermissionChecker {
        let mut map = HashMap::new();
        map.insert("remoteWriteFile".to_string(), ToolPermissionType::Ask);
        let mut confirm_levels = HashMap::new();
        confirm_levels.insert("remoteWriteFile".to_string(), confirm_level.to_string());
        HashMapPermissionChecker { map, confirm_levels }
    }

    #[test]
    fn decide_with_params_downgrades_ask_below_threshold() {
        let checker = gate_checker("high");
        for risk in ["safe", "low", "medium"] {
            let params = serde_json::json!({"riskLevel": risk});
            assert_eq!(
                checker.decide_with_params("remoteWriteFile", &params),
                Some(ToolPermissionType::Run),
                "risk={risk} 低于 high 门槛应降级为 Run"
            );
        }
        for risk in ["high", "critical"] {
            let params = serde_json::json!({"riskLevel": risk});
            assert_eq!(
                checker.decide_with_params("remoteWriteFile", &params),
                Some(ToolPermissionType::Ask),
                "risk={risk} 达到 high 门槛应保持 Ask"
            );
        }
    }

    #[test]
    fn decide_with_params_keeps_ask_when_risk_missing() {
        let checker = gate_checker("low");
        // 预评估失败/无 enrich：保守保持 Ask
        assert_eq!(
            checker.decide_with_params("remoteWriteFile", &serde_json::json!({})),
            Some(ToolPermissionType::Ask)
        );
        assert_eq!(
            checker.decide_with_params("remoteWriteFile", &serde_json::json!({"riskLevel": "unknown"})),
            Some(ToolPermissionType::Ask)
        );
    }

    #[test]
    fn decide_with_params_auto_threshold_runs_directly() {
        let checker = gate_checker("auto");
        let params = serde_json::json!({"riskLevel": "critical"});
        assert_eq!(
            checker.decide_with_params("remoteWriteFile", &params),
            Some(ToolPermissionType::Run)
        );
    }

    #[test]
    fn decide_with_params_ignores_tools_without_confirm_level() {
        let checker = gate_checker("low");
        // 非门槛工具保持原权限判定
        assert_eq!(
            checker.decide_with_params("graphAddNode", &serde_json::json!({"riskLevel": "safe"})),
            None
        );
        // Run 权限的工具不进入门槛判定
        let mut map = HashMap::new();
        map.insert("remoteWriteFile".to_string(), ToolPermissionType::Run);
        let mut confirm_levels = HashMap::new();
        confirm_levels.insert("remoteWriteFile".to_string(), "high".to_string());
        let checker = HashMapPermissionChecker { map, confirm_levels };
        assert_eq!(
            checker.decide_with_params("remoteWriteFile", &serde_json::json!({"riskLevel": "critical"})),
            Some(ToolPermissionType::Run)
        );
    }

    #[test]
    fn short_memory_scope_default_main_writes_without_parent() {
        assert_eq!(resolve_short_memory_scope(&None, "main"), (true, None));
    }

    #[test]
    fn short_memory_scope_default_sub_agent_skips() {
        assert_eq!(resolve_short_memory_scope(&None, "local"), (false, None));
        assert_eq!(resolve_short_memory_scope(&None, "search"), (false, None));
    }

    #[test]
    fn short_memory_scope_explicit_modes() {
        assert_eq!(
            resolve_short_memory_scope(&Some(ShortTermMemoryMode::Disabled), "main"),
            (false, None)
        );
        assert_eq!(
            resolve_short_memory_scope(&Some(ShortTermMemoryMode::Main), "local"),
            (true, None)
        );
        assert_eq!(
            resolve_short_memory_scope(
                &Some(ShortTermMemoryMode::Child {
                    parent_conversation_id: Some("conv-p".to_string()),
                }),
                "local",
            ),
            (true, Some("conv-p".to_string()))
        );
    }
}
