//! 结构化 ReAct 同步执行器
//!
//! 对应 Java: `core/funtionCall/ReactFunctionCallText` + `ReactFunctionCallTextBuilder`
//! + `core/funtionCall/supper/ReactFunctionCallSupport`

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use tokio::sync::{Mutex, RwLock};
use tracing::warn;

use crab_chatmodel::{
    AiAnswer, AiMessage, AgentUploadFile, ChatContextManager, ChatModelError,
    EventDispatcher as ChatModelEventDispatcher, FunctionTool,
};

use crate::adaptor::ChatModelEventAdapter;
use crate::entity::AiResultFunctionCall;
use crate::event::InternalEventDispatcher;
use crate::prompt::ReactFunctionCallTextPrompt;
use crate::protocol::InternalEvent;
use crate::tools::{
    LoadToolCategoryToolsTool, ToolCallAction, ToolCategory, ToolPermissionChecker,
};

mod builder;
mod loop_engine;
mod tool_exec;

pub use builder::{ReactFunctionCallSupport, ReactFunctionCallTextBuilder};

// ─── 错误类型 ────────────────────────────────────────────────

/// ReAct 引擎错误
#[derive(Debug, thiserror::Error)]
pub enum ReactModelError {
    #[error("参数错误: {0}")]
    InvalidArgument(String),

    #[error("模型错误: {0}")]
    Model(#[from] ChatModelError),

    #[error("工具执行错误: {0}")]
    ToolExecution(String),

    #[error("内部错误: {0}")]
    Internal(String),
}

pub type ReactResult<T> = std::result::Result<T, ReactModelError>;

// ─── ReactModel trait ───────────────────────────────────────

/// ReAct 引擎所需的对话模型接口
///
/// 扩展 `ChatAiModel`，提供模型配置能力 (系统提示词、工具列表、事件分发器等)。
/// 实现方需提供内部可变性 (通过 `RwLock` / `Mutex`)。
#[async_trait::async_trait]
pub trait ReactModel: Send + Sync {
    /// 设置系统提示词
    fn set_system(&self, system: String);

    /// 设置事件分发器
    fn set_event_dispatcher(&self, dispatcher: ChatModelEventDispatcher);

    /// 开启/关闭工具调用
    fn set_enable_function_call(&self, enable: bool);

    /// 开启/关闭思考链
    fn set_enable_thinking(&self, enable: bool);

    /// 开启/关闭 JSON 返回
    fn set_enable_json_return(&self, enable: bool);

    /// 设置持久工具列表
    fn set_function_tools(&self, tools: Vec<Arc<dyn FunctionTool>>);

    /// 获取临时工具列表
    fn get_tmp_function_tools(&self) -> Vec<Arc<dyn FunctionTool>>;

    /// 设置临时工具列表
    fn set_tmp_function_tools(&self, tools: Vec<Arc<dyn FunctionTool>>);

    /// 获取临时工具安装合并锁（避免并行 loadToolCategoryTools 读-改-写数据竞争）
    fn tmp_tools_merge_lock(&self) -> Arc<Mutex<()>>;

    /// 获取上下文管理器
    fn context_manager(&self) -> Arc<RwLock<ChatContextManager>>;

    /// 流式发送到 AI
    async fn send_to_ai_stream(&self, conversation_id: &str) -> std::result::Result<AiAnswer, ChatModelError>;

    /// 获取请求体 (用于日志)
    fn get_request_body(&self) -> String;
}

// ─── 工具解析器类型 ──────────────────────────────────────────

/// 工具解析器: 按名称解析工具
pub type ToolResolver = Arc<dyn Fn(&str) -> Option<Arc<dyn FunctionTool>> + Send + Sync>;

/// 委派调用校验器
///
/// 派生委派任务（Delegate 组）前校验调用合法性（委派范围/循环/深度等）。
/// 返回 `Err` 时该调用不派生、不触发挂起，转按普通工具同步执行，
/// 由工具自身产出错误文本走正常结果落库路径。
pub type DelegateValidator = Arc<dyn Fn(&ToolCallAction) -> Result<(), String> + Send + Sync>;

/// 委派任务完成回调参数
#[derive(Debug, Clone)]
pub struct DelegateCompletion {
    /// 父级会话 ID（发起委派的智能体会话）
    pub parent_conversation_id: String,
    /// 父级会话中该委派调用的 tool_call_id
    pub tool_call_id: String,
    /// 工具名（callSubAgent）
    pub tool_name: String,
    /// 目标子智能体 ID（从工具参数提取，用于完成后清理该下级会话）
    pub sub_agent_id: Option<String>,
    /// 结果文本（成功输出或失败原因；挂起标记文本表示下级已挂起，不应冒泡）
    pub result: String,
    /// 是否执行成功
    pub success: bool,
}

/// 委派任务完成回调
///
/// 派生任务结束（正常/失败）时触发，由上层实现完成冒泡
/// （结果落父级会话 + 未决集合重算 + 父级重建续跑）。
/// crab-reactmodel 不依赖存储，仅回调。
pub type DelegateCompletionHandler = Arc<dyn Fn(DelegateCompletion) + Send + Sync>;

pub use tool_exec::execute_tool_action;

// ─── ReactFunctionCallText ──────────────────────────────────

/// 结构化 ReAct 同步执行器
///
/// 对应 Java: `ReactFunctionCallText`
///
/// 实现 ReAct (Reasoning + Acting) 循环：
/// 1. 思考：调用 AI 模型获取回答
/// 2. 行动：解析 function call，执行工具
/// 3. 观察：将工具结果送回模型
/// 4. 循环直到模型输出最终文本答案或达到最大迭代次数
pub struct ReactFunctionCallText {
    /// 最大迭代次数
    max_time: usize,
    /// 系统提示词
    system_prompt: String,
    /// AI 对话模型
    ai_model: Arc<dyn ReactModel>,
    /// 全部工具索引 (工具名 -> 工具实例)
    all_tool_map: HashMap<String, Arc<dyn FunctionTool>>,
    /// 工具分类索引 (分类ID -> 分类)
    tool_category_map: HashMap<String, ToolCategory>,
    /// 系统提示词提供者
    prompt: ReactFunctionCallTextPrompt,
    /// 已加载工具名集合
    loaded_tool_names: Arc<Mutex<HashSet<String>>>,
    /// "加载分类工具"内置工具
    #[allow(dead_code)]
    load_tool_category_tool: Arc<LoadToolCategoryToolsTool>,
    /// 会话 ID
    conversation_id: String,
    /// 背景知识
    background_know: Arc<RwLock<String>>,
    /// 事件分发器
    event_dispatcher: Arc<InternalEventDispatcher>,
    /// 工具解析器
    tool_resolver: ToolResolver,
    /// 智能体标识
    agent_id: String,
    /// 是否需要中断循环
    external_stop_requested: Arc<AtomicBool>,
    /// 是否已进入等待用户输入状态
    awaiting_user_input: Arc<AtomicBool>,
    /// 工具权限检查器
    tool_permission_checker: Option<Arc<dyn ToolPermissionChecker>>,
    /// 待确认的工具调用 (权限为 ASK 时暂存)
    pending_permission_tool_calls: Arc<Mutex<HashMap<String, ToolCallAction>>>,
    /// 委派工具名集合（命中即进入 Delegate 组，派生独立任务后本级挂起退出）
    delegate_tool_names: HashSet<String>,
    /// 委派调用校验器（派生前过滤；为空表示不校验，全部派生）
    delegate_validator: Option<DelegateValidator>,
    /// 无状态挂起模式：ASK 工具派发确认事件后直接挂起退出，不在内存暂存等待
    ///（delegated 子智能体开启；主智能体关闭，维持内存版确认流程）
    stateless_suspend: bool,
    /// 是否已进入挂起退出状态
    suspended: Arc<AtomicBool>,
    /// 委派任务完成回调（完成冒泡挂载点）
    delegate_completion_handler: Option<DelegateCompletionHandler>,
}

/// 内部常量
const STOPPED_CONTENT: &str = "用户要求停止，已停止执行";
const INTERNAL_TOOL_SOURCE_ID: &str = "reactFunctionCall";
const INTERNAL_TOOL_SOURCE_NAME: &str = "reactFunctionCall";
const ASK_USER_TOOL_NAME: &str = "askUser";
const MAX_ASYNC_TOOL_EXECUTION_MILLIS: u64 = 10 * 60 * 1000;

/// 内部对话 ID 参数名
pub const INTERNAL_CONVERSATION_ID_PARAM: &str = "_conversationId";

impl ReactFunctionCallText {
    /// 创建 ReAct 执行器
    ///
    /// 对应 Java: `ReactFunctionCallText` 构造函数
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        max_time: usize,
        system_prompt: String,
        ai_model: Arc<dyn ReactModel>,
        tool_categories: Vec<ToolCategory>,
        tool_resolver: ToolResolver,
        conversation_id: String,
        agent_id: String,
        event_dispatcher: Arc<InternalEventDispatcher>,
        tool_permission_checker: Option<Arc<dyn ToolPermissionChecker>>,
        delegate_tool_names: HashSet<String>,
        delegate_validator: Option<DelegateValidator>,
        stateless_suspend: bool,
        delegate_completion_handler: Option<DelegateCompletionHandler>,
    ) -> Self {
        assert!(max_time > 0, "maxTime 不能为空且必须大于 0");
        assert!(!system_prompt.is_empty(), "systemPrompt 不能为空");
        assert!(!tool_categories.is_empty(), "toolCategories 不能为空");
        assert!(!conversation_id.is_empty(), "conversationId 不能为空");

        // 配置模型
        ai_model.set_enable_function_call(true);
        ai_model.set_enable_thinking(true);
        ai_model.set_enable_json_return(false);
        ai_model.set_event_dispatcher(ChatModelEventAdapter::wrap(event_dispatcher.clone()));

        // 构建内置工具
        let mut load_tool = LoadToolCategoryToolsTool::new();
        load_tool.set_source_skill(INTERNAL_TOOL_SOURCE_ID, INTERNAL_TOOL_SOURCE_NAME);
        let load_tool_arc = Arc::new(load_tool);

        // 索引工具分类
        let mut all_tool_map: HashMap<String, Arc<dyn FunctionTool>> = HashMap::new();
        let mut tool_category_map: HashMap<String, ToolCategory> = HashMap::new();

        // 先注册内置工具
        all_tool_map.insert(
            load_tool_arc.name().to_string(),
            load_tool_arc.clone(),
        );

        // 索引外部工具分类
        Self::index_tool_categories(&mut all_tool_map, &mut tool_category_map, &tool_categories);

        // 构建提示词（保持输入 tool_categories 的原始顺序，即按使用频率优先级排列）
        let mut sorted_categories: Vec<ToolCategory> = tool_category_map.values().cloned().collect();
        let order_index: HashMap<&str, usize> = tool_categories
            .iter()
            .enumerate()
            .map(|(i, c)| (c.category_id.as_str(), i))
            .collect();
        sorted_categories.sort_by_key(|c| order_index.get(c.category_id.as_str()).copied().unwrap_or(usize::MAX));
        let prompt = ReactFunctionCallTextPrompt::new(&sorted_categories);

        // 收集默认可见工具
        let default_tools: Vec<Arc<dyn FunctionTool>> = vec![load_tool_arc.clone()];
        ai_model.set_function_tools(default_tools.clone());

        // 跨轮次引擎重建后，临时工具与已加载工具名集合会丢失；
        // 从历史消息的 tool_calls 恢复此前使用过的工具（真实定义），
        // 避免请求 tools 缺失历史引用的工具导致 AI 接口拒绝请求。
        let mut loaded_names: HashSet<String> = default_tools
            .iter()
            .map(|t| t.name().trim().to_string())
            .filter(|n| !n.is_empty())
            .collect();
        let mut restored_tmp_tools: Vec<Arc<dyn FunctionTool>> = Vec::new();
        {
            let cm = ai_model.context_manager();
            let referenced_names: HashSet<String> = tokio::task::block_in_place(|| {
                tokio::runtime::Handle::current().block_on(async {
                    let guard = cm.read().await;
                    guard
                        .chat_record_list()
                        .iter()
                        .filter_map(|m| match m {
                            AiMessage::Tools(t) => Some(&t.tool_calls),
                            _ => None,
                        })
                        .flatten()
                        .map(|tc| tc.function.name.trim().to_string())
                        .filter(|n| !n.is_empty())
                        .collect()
                })
            });
            for name in &referenced_names {
                if loaded_names.contains(name) {
                    continue;
                }
                if let Some(tool) = all_tool_map.get(name) {
                    loaded_names.insert(name.clone());
                    restored_tmp_tools.push(tool.clone());
                }
            }
        }
        if !restored_tmp_tools.is_empty() {
            ai_model.set_tmp_function_tools(restored_tmp_tools);
        }

        let loaded_tool_names = Arc::new(Mutex::new(loaded_names));

        Self {
            max_time,
            system_prompt,
            ai_model,
            all_tool_map,
            tool_category_map,
            prompt,
            loaded_tool_names,
            load_tool_category_tool: load_tool_arc,
            conversation_id,
            background_know: Arc::new(RwLock::new(String::new())),
            event_dispatcher,
            tool_resolver,
            agent_id,
            external_stop_requested: Arc::new(AtomicBool::new(false)),
            awaiting_user_input: Arc::new(AtomicBool::new(false)),
            tool_permission_checker,
            pending_permission_tool_calls: Arc::new(Mutex::new(HashMap::new())),
            delegate_tool_names,
            delegate_validator,
            stateless_suspend,
            suspended: Arc::new(AtomicBool::new(false)),
            delegate_completion_handler,
        }
    }

    /// 设置背景知识
    pub async fn set_background_know(&self, background_know: String) {
        *self.background_know.write().await = background_know;
    }

    /// 初始化运行时系统提示词
    ///
    /// 在调用 `resume_react_loop` 前调用，确保 AI 模型有正确的系统提示词
    /// （soul + 工具分类模板）。`run_react` 内部会自动设置，但
    /// `run_with_existing_context` 跳过了 `run_react`，需手动调用此方法。
    pub fn init_runtime_system_prompt(&self) {
        let prompt_template = self.prompt.prompt();
        let runtime_prompt = self.build_runtime_system_prompt(prompt_template);
        let runtime_prompt = loop_engine::compress_whitespace(&runtime_prompt);
        self.ai_model.set_system(runtime_prompt);
    }

    /// 预加载工具分类
    ///
    /// 对应 Java: `ReactFunctionCallText.preloadToolCategories(List<String>)`
    pub async fn preload_tool_categories(&self, category_ids: &[String]) {
        for category_id in category_ids {
            if category_id.trim().is_empty() {
                continue;
            }
            if let Err(e) = self.handle_load_tool_category_tools(category_id).await {
                warn!("预加载工具分类失败: {}", e);
            }
        }
    }

    /// 请求停止
    ///
    /// 对应 Java: `ReactFunctionCallText.requestStop()`
    pub fn request_stop(&self) {
        self.external_stop_requested.store(true, Ordering::Relaxed);
    }

    /// 是否正在等待用户输入
    pub fn is_awaiting_user_input(&self) -> bool {
        self.awaiting_user_input.load(Ordering::Relaxed)
    }

    /// 是否已进入挂起退出状态（委派即挂起 / 无状态权限确认等待）
    pub fn is_suspended(&self) -> bool {
        self.suspended.load(Ordering::Relaxed)
    }

    /// 获取上下文管理器
    pub fn context_manager(&self) -> Arc<tokio::sync::RwLock<crab_chatmodel::ChatContextManager>> {
        self.ai_model.context_manager()
    }

    /// 获取待确认的工具调用
    ///
    /// 对应 Java: `ReactFunctionCallText.getPendingPermissionToolCall(String)`
    pub async fn get_pending_permission_tool_call(&self, tool_call_id: &str) -> Option<ToolCallAction> {
        let map = self.pending_permission_tool_calls.lock().await;
        map.get(tool_call_id).cloned()
    }

    /// 清除所有待确认的工具调用
    pub async fn clear_pending_permission_tool_calls(&self) {
        self.pending_permission_tool_calls.lock().await.clear();
    }

    /// 解析待确认的工具权限调用
    ///
    /// 对应 Java: `ReactFunctionCallText.resolvePendingPermissionToolCall(String, boolean)`
    pub async fn resolve_pending_permission_tool_call(
        &self,
        tool_call_id: &str,
        confirmed: bool,
    ) -> Option<String> {
        let action = {
            let mut map = self.pending_permission_tool_calls.lock().await;
            map.remove(tool_call_id)
        }?;

        if !confirmed {
            let cm = self.ai_model.context_manager();
            cm.write().await.add_tool_result_message(
                tool_call_id,
                "用户拒绝执行该工具",
                None,
            );
            return Some("用户拒绝执行该工具".to_string());
        }

        let results = self.execute_actions_async(vec![action.clone()]).await;
        if let Some(first) = results.first() {
            if !first.images.is_empty() {
                let cm = self.ai_model.context_manager();
                cm.write()
                    .await
                    .add_tool_result_images(&first.tool_name, &first.images);
            }
            let cm = self.ai_model.context_manager();
            cm.write().await.add_tool_result_message(
                &action.tool_call_id,
                &first.result,
                Some(&first.tool_name),
            );
            Some(first.result.clone())
        } else {
            let cm = self.ai_model.context_manager();
            cm.write().await.add_tool_result_message(
                &action.tool_call_id,
                "工具执行完成，无返回结果",
                None,
            );
            Some("工具执行完成，无返回结果".to_string())
        }
    }

    /// 运行 ReAct 循环
    ///
    /// 对应 Java: `ReactFunctionCallText.runReact(String, List<AgentUploadFileBo>)`
    pub async fn run_react(
        &self,
        question: &str,
        upload_file_list: Vec<AgentUploadFile>,
    ) -> ReactResult<AiResultFunctionCall> {
        self.external_stop_requested.store(false, Ordering::Relaxed);
        self.awaiting_user_input.store(false, Ordering::Relaxed);
        self.suspended.store(false, Ordering::Relaxed);
        self.clear_pending_permission_tool_calls().await;

        let prompt_template = self.prompt.prompt();
        let runtime_prompt = self.build_runtime_system_prompt(prompt_template);
        // 缩减上下文大小：折叠多余换行与空白
        let runtime_prompt = loop_engine::compress_whitespace(&runtime_prompt);

        self.ai_model.set_system(runtime_prompt);

        let result = self.send_structured_agent(question, upload_file_list).await;

        self.external_stop_requested.store(false, Ordering::Relaxed);
        result
    }

    /// 恢复 ReAct 循环（askUser / 权限确认后继续）
    ///
    /// 对应 Java: `ReactFunctionCallText.resumeReactLoop()`
    ///
    /// 在 askUser 或权限确认暂停后，上下文已更新（用户答案/工具结果已加入），
    /// 调用此方法继续执行 ReAct 循环。
    pub async fn resume_react_loop(&self) -> ReactResult<AiResultFunctionCall> {
        self.awaiting_user_input.store(false, Ordering::Relaxed);
        self.external_stop_requested.store(false, Ordering::Relaxed);
        self.suspended.store(false, Ordering::Relaxed);

        let mut ai_result = AiResultFunctionCall::default();

        // 请求下一轮 AI 回答（上下文已包含用户答案/工具结果）
        let ai_answer = self
            .request_next_ai_answer(None, true)
            .await;

        // 继续 process_structured_loop
        self.process_structured_loop(ai_answer, &mut ai_result).await;

        // 处理循环结束后的状态
        if self.is_stop_requested() {
            self.finalize_stopped_result(&mut ai_result);
            ai_result.body_json = Some(self.ai_model.get_request_body());
        } else if ai_result.content.is_empty() && !ai_result.awaiting_user_input && !ai_result.suspended {
            ai_result.content = "恢复执行完成".to_string();
        }

        // 派发 RunFinished 事件（与初次运行路径一致：askUser 暂停也派发，
        // result 携带 awaitingUserInput=true，前端据此结束流并允许继续提交；
        // 仅挂起退出时不派发，等待无状态重建续跑）
        if !ai_result.suspended {
            let finished_msg_id = loop_engine::new_uuid();
            self.event_dispatcher.dispatch(&InternalEvent::run_finished(
                &self.conversation_id,
                &finished_msg_id,
                ai_result.clone(),
            ));
        }

        self.external_stop_requested.store(false, Ordering::Relaxed);
        Ok(ai_result)
    }

    /// 构建运行时系统提示词
    ///
    /// 对应 Java: `ReactFunctionCallText.buildRuntimeSystemPrompt()`
    fn build_runtime_system_prompt(&self, prompt_template: &str) -> String {
        let mut builder = String::new();
        builder.push_str(&self.system_prompt);
        if !prompt_template.is_empty() {
            builder.push_str("\n\n");
            builder.push_str(prompt_template);
        }
        builder
    }

    /// 索引工具分类
    ///
    /// 对应 Java: `ReactFunctionCallText.indexToolCategories()`
    fn index_tool_categories(
        all_tool_map: &mut HashMap<String, Arc<dyn FunctionTool>>,
        tool_category_map: &mut HashMap<String, ToolCategory>,
        tool_categories: &[ToolCategory],
    ) {
        for category in tool_categories {
            let category_id = if !category.category_id.trim().is_empty() {
                category.category_id.trim().to_string()
            } else if !category.name.trim().is_empty() {
                category.name.trim().to_string()
            } else {
                continue;
            };

            if tool_category_map.contains_key(&category_id) {
                panic!("工具分类 ID 重复: {}", category_id);
            }

            tool_category_map.insert(category_id.clone(), category.clone());

            for definition in &category.tools {
                let tool_name = definition.tool_name.trim();
                if tool_name.is_empty() {
                    continue;
                }
                if all_tool_map.contains_key(tool_name) {
                    panic!("工具名称重复: name={}, categoryId={}", tool_name, category_id);
                }
                all_tool_map.insert(tool_name.to_string(), definition.tool.clone());
            }
        }
    }

    /// 是否请求停止
    pub(super) fn is_stop_requested(&self) -> bool {
        self.external_stop_requested.load(Ordering::Relaxed)
    }

    /// 填充停止结果
    pub(super) fn finalize_stopped_result(&self, ai_result: &mut AiResultFunctionCall) {
        ai_result.content = STOPPED_CONTENT.to_string();
        ai_result.stopped_by_user = true;
    }
}
