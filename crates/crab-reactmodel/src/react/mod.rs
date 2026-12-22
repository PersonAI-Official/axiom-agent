//! 结构化 ReAct 同步执行器
//!
//! 对应 Java: `core/funtionCall/ReactFunctionCallText` + `ReactFunctionCallTextBuilder`
//! + `core/funtionCall/supper/ReactFunctionCallSupport`

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use tokio::sync::{Mutex, RwLock};
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};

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

    #[error("LLM 陷入死循环: {0}")]
    LoopDetected(String),

    #[error("内部错误: {0}")]
    Internal(String),
}

pub type ReactResult<T> = std::result::Result<T, ReactModelError>;

// ─── ReactModel trait ───────────────────────────────────────

/// ReAct 引擎所需的对话模型接口
///
/// 扩展 `ChatAiModel`，提供模型配置能力 (系统提示词、工具列表、事件分发器等)。
/// 实现方需提供内部可变性 (通过 `tokio::sync::RwLock` / `Mutex`)。
#[async_trait::async_trait]
pub trait ReactModel: Send + Sync {
    /// 设置系统提示词
    async fn set_system(&self, system: String);

    /// 设置事件分发器
    async fn set_event_dispatcher(&self, dispatcher: ChatModelEventDispatcher);

    /// 开启/关闭工具调用
    async fn set_enable_function_call(&self, enable: bool);

    /// 开启/关闭思考链
    async fn set_enable_thinking(&self, enable: bool);

    /// 开启/关闭 JSON 返回
    async fn set_enable_json_return(&self, enable: bool);

    /// 设置持久工具列表
    async fn set_function_tools(&self, tools: Vec<Arc<dyn FunctionTool>>);

    /// 获取临时工具列表
    async fn get_tmp_function_tools(&self) -> Vec<Arc<dyn FunctionTool>>;

    /// 设置临时工具列表
    async fn set_tmp_function_tools(&self, tools: Vec<Arc<dyn FunctionTool>>);

    /// 获取临时工具安装合并锁（避免并行 loadToolCategoryTools 读-改-写数据竞争）
    async fn tmp_tools_merge_lock(&self) -> Arc<Mutex<()>>;

    /// 获取上下文管理器
    async fn context_manager(&self) -> Arc<RwLock<ChatContextManager>>;

    /// 流式发送到 AI
    async fn send_to_ai_stream(&self, conversation_id: &str) -> std::result::Result<AiAnswer, ChatModelError>;

    /// 获取请求体 (用于日志)
    async fn get_request_body(&self) -> String;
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

/// 动态系统提示词段提供者
///
/// 每次向模型发起请求前回调，入参为当前上下文消息快照，
/// 返回追加到系统提示词末尾的动态段（如已获取的技能详情）；None 表示无动态段。
pub type DynamicSystemPromptProvider = Arc<dyn Fn(&[AiMessage]) -> Option<String> + Send + Sync>;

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
    all_tool_map: Arc<HashMap<String, Arc<dyn FunctionTool>>>,
    /// 工具分类索引 (分类ID -> 分类)
    tool_category_map: Arc<HashMap<String, ToolCategory>>,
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
    /// 已确认但暂缓执行的工具调用：同批还有未处理的确认时先入队，
    /// 待同批全部确认/取消完毕后统一执行（与 askUser 批量收集语义一致）
    confirmed_permission_actions: Arc<Mutex<Vec<ToolCallAction>>>,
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
    /// 动态系统提示词段提供者（每次请求模型前回调，注入随上下文变化的提示词段）
    dynamic_system_prompt_provider: Option<DynamicSystemPromptProvider>,
    /// 上次注入的动态段缓存（上下文消息数 + 动态段；未变化时跳过重设系统提示词与全量克隆）
    last_dynamic_section: Mutex<(usize, Option<String>)>,
    /// 停止取消令牌（request_stop 触发，取消在途流式请求与工具任务；每次运行重置）
    stop_token: std::sync::RwLock<CancellationToken>,
    /// 运行中追加发送的用户消息队列（每次向模型发起请求前排空并插入当前会话上下文）
    pending_user_messages: crate::entity::PendingUserMessageQueue,
    /// 死循环检测器（连续相同工具 + 相同参数的重复调用跟踪）
    loop_detector: Mutex<LoopDetector>,
    /// 死循环检测配置（阈值、相邻间隔、豁免/重置工具）
    loop_detection: LoopDetectionConfig,
}

/// 内部常量
const STOPPED_CONTENT: &str = "用户要求停止，已停止执行";
const INTERNAL_TOOL_SOURCE_ID: &str = "reactFunctionCall";
const INTERNAL_TOOL_SOURCE_NAME: &str = "reactFunctionCall";
const ASK_USER_TOOL_NAME: &str = "askUser";
const MAX_ASYNC_TOOL_EXECUTION_MILLIS: u64 = 10 * 60 * 1000;
const MAX_DELEGATE_EXECUTION_MILLIS: u64 = 30 * 60 * 1000;
/// 循环内压缩上下文的最小消息条数门槛（低于此数量压缩纯属开销）
const COMPRESS_MIN_RECORDS: usize = 20;
/// 死循环检测配置
///
/// 同时适用于 `ReactFunctionCallTextBuilder` 与 `ChatAgentOption`。阈值字段为 0
/// 表示关闭对应能力；非 0 时必须 >= 2。提醒阈值与终止阈值同时开启时要求前者小于后者。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoopDetectionConfig {
    /// 相同工具调用（同参数批次）连续达到该次数时向模型注入提醒；0 关闭
    pub repeat_warn_after: usize,
    /// 相同工具调用（同参数批次）连续达到该次数时主动终止；0 关闭
    pub repeat_stop_after: usize,
    /// 相邻两次相同调用的最大间隔（毫秒），超过则视为新一轮重新计数；0 表示不限制
    pub repeat_max_interval_ms: u64,
    /// 同一工具连续失败达到该次数时向模型注入提醒；0 关闭
    pub failure_warn_after: usize,
    /// 同一工具连续失败达到该次数时主动终止；0 关闭
    pub failure_stop_after: usize,
    /// 对重复链透明的工具名（既不计数也不重置），用于待办等记录类工具
    pub ignore_tools: Vec<String>,
    /// 成功调用后重置重复链且自身不参与重复计数的工具名（失败调用照常计数）
    pub restart_tools: Vec<String>,
}

impl Default for LoopDetectionConfig {
    fn default() -> Self {
        Self {
            repeat_warn_after: 3,
            repeat_stop_after: 5,
            repeat_max_interval_ms: 5_000,
            failure_warn_after: 3,
            failure_stop_after: 5,
            ignore_tools: Vec::new(),
            restart_tools: Vec::new(),
        }
    }
}

impl LoopDetectionConfig {
    /// 校验配置；非法值在构建/加载期直接报错，避免静默改变行为。
    pub fn validate(&self) -> Result<(), String> {
        for (name, value) in [
            ("repeat_warn_after", self.repeat_warn_after),
            ("repeat_stop_after", self.repeat_stop_after),
            ("failure_warn_after", self.failure_warn_after),
            ("failure_stop_after", self.failure_stop_after),
        ] {
            if value == 1 {
                return Err(format!(
                    "loop_detection.{name} 不能为 1（0 表示关闭，非 0 时必须 >= 2）"
                ));
            }
        }
        if self.repeat_warn_after > 0
            && self.repeat_stop_after > 0
            && self.repeat_warn_after >= self.repeat_stop_after
        {
            return Err(format!(
                "loop_detection.repeat_warn_after ({}) 必须小于 repeat_stop_after ({})",
                self.repeat_warn_after, self.repeat_stop_after
            ));
        }
        if self.failure_warn_after > 0
            && self.failure_stop_after > 0
            && self.failure_warn_after >= self.failure_stop_after
        {
            return Err(format!(
                "loop_detection.failure_warn_after ({}) 必须小于 failure_stop_after ({})",
                self.failure_warn_after, self.failure_stop_after
            ));
        }
        Ok(())
    }
}

/// 死循环检测器状态
///
/// 跟踪上一批工具调用的签名（工具名 + 参数序列）、连续重复次数与最近调用时间。
#[derive(Default)]
struct LoopDetector {
    /// 上一批调用的签名（工具名 + 参数序列）
    last_signature: Option<Vec<(String, serde_json::Value)>>,
    /// 相同签名的连续批次次数
    repeat_count: usize,
    /// 最近一次调用时间
    last_called_at: Option<std::time::Instant>,
}

impl LoopDetector {
    /// 清空重复链（新一轮运行、续跑、人类追加消息或 restart_tools 成功后）。
    fn reset(&mut self) {
        self.last_signature = None;
        self.repeat_count = 0;
        self.last_called_at = None;
    }

    /// 记录一批工具调用并判定重复状态。
    ///
    /// - `ignore_tools` 从签名中过滤（透明，不影响链）；
    /// - 相同签名且相邻间隔小于阈值时累加计数，超过间隔阈值则视为新一轮；
    /// - 达到 `repeat_stop_after` 返回 `Err`（主动终止）；
    /// - 恰好达到 `repeat_warn_after` 返回 `Ok(Some(提醒文本))`（不终止）。
    fn record(
        &mut self,
        signature: Vec<(String, serde_json::Value)>,
        now: std::time::Instant,
        config: &LoopDetectionConfig,
    ) -> Result<Option<String>, String> {
        if config.repeat_stop_after == 0 && config.repeat_warn_after == 0 {
            return Ok(None);
        }
        // 记录类工具对重复链透明：过滤后再比较，穿插这些调用不会打断/遮蔽循环。
        let signature: Vec<(String, serde_json::Value)> = signature
            .into_iter()
            .filter(|(name, _)| {
                !config
                    .ignore_tools
                    .iter()
                    .any(|ignored| ignored.trim() == name.trim())
            })
            .collect();
        if signature.is_empty() {
            return Ok(None);
        }

        let same_as_last = self
            .last_signature
            .as_ref()
            .map(|last| *last == signature)
            .unwrap_or(false);
        let mut elapsed = std::time::Duration::ZERO;
        if same_as_last {
            elapsed = self
                .last_called_at
                .map(|t| now.duration_since(t))
                .unwrap_or_default();
            let within_interval = config.repeat_max_interval_ms == 0
                || elapsed < std::time::Duration::from_millis(config.repeat_max_interval_ms);
            if within_interval {
                self.repeat_count += 1;
            } else {
                // 慢速重复（如合法轮询）视为新一轮，避免陈旧计数误触发。
                self.repeat_count = 1;
            }
            self.last_called_at = Some(now);
        } else {
            self.repeat_count = 1;
            self.last_signature = Some(signature.clone());
            self.last_called_at = Some(now);
        }

        let (tool_name, _) = &signature[0];
        if config.repeat_stop_after > 0 && self.repeat_count >= config.repeat_stop_after {
            let interval_note = if config.repeat_max_interval_ms > 0 {
                format!(
                    "相邻间隔 {}ms，阈值 {}ms",
                    elapsed.as_millis(),
                    config.repeat_max_interval_ms
                )
            } else {
                format!("相邻间隔 {}ms，未设置间隔阈值", elapsed.as_millis())
            };
            return Err(format!(
                "工具 {} 已使用相同参数连续调用 {} 次（{}），判定 LLM 陷入死循环，已主动停止执行",
                tool_name, self.repeat_count, interval_note
            ));
        }
        if config.repeat_warn_after > 0 && self.repeat_count == config.repeat_warn_after {
            let stop_hint = if config.repeat_stop_after > 0 {
                format!("，继续重复将在第 {} 次主动停止执行", config.repeat_stop_after)
            } else {
                String::new()
            };
            return Ok(Some(format!(
                "检测到重复工具调用：工具 {} 已使用相同参数连续调用 {} 次{}。请先分析上一次工具结果；若任务尚未完成，请尝试不同的方法或参数，或检查前置条件，不要重复完全相同的调用。",
                tool_name, self.repeat_count, stop_hint
            )));
        }
        Ok(None)
    }

    /// 工具结果返回后调用：命中 `restart_tools` 的成功调用会重置重复链并返回 `true`。
    fn note_results(
        &mut self,
        results: &[crate::entity::ToolRunResultExecutionRequest],
        restart_tools: &[String],
    ) -> bool {
        let should_restart = results.iter().any(|result| {
            result.success()
                && restart_tools
                    .iter()
                    .any(|tool| tool.trim() == result.tool_name.trim())
        });
        if should_restart {
            self.reset();
        }
        should_restart
    }
}

/// 内部对话 ID 参数名
pub const INTERNAL_CONVERSATION_ID_PARAM: &str = "_conversationId";

impl ReactFunctionCallText {
    /// 创建 ReAct 执行器
    ///
    /// 对应 Java: `ReactFunctionCallText` 构造函数
    #[allow(clippy::too_many_arguments)]
    pub async fn new(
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
        default_visible_tool_names: Vec<String>,
        dynamic_system_prompt_provider: Option<DynamicSystemPromptProvider>,
        pending_user_messages: Option<crate::entity::PendingUserMessageQueue>,
        loop_detection: LoopDetectionConfig,
    ) -> ReactResult<Self> {
        if max_time == 0 {
            return Err(ReactModelError::InvalidArgument("max_time 必须大于 0".to_string()));
        }
        if system_prompt.is_empty() {
            return Err(ReactModelError::InvalidArgument("system_prompt 不能为空".to_string()));
        }
        if tool_categories.is_empty() {
            return Err(ReactModelError::InvalidArgument("tool_categories 不能为空".to_string()));
        }
        if conversation_id.is_empty() {
            return Err(ReactModelError::InvalidArgument("conversation_id 不能为空".to_string()));
        }
        if let Err(message) = loop_detection.validate() {
            return Err(ReactModelError::InvalidArgument(message));
        }

        // 配置模型
        ai_model.set_enable_function_call(true).await;
        ai_model.set_enable_thinking(true).await;
        ai_model.set_enable_json_return(false).await;
        ai_model.set_event_dispatcher(ChatModelEventAdapter::wrap(event_dispatcher.clone())).await;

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
        Self::index_tool_categories(&mut all_tool_map, &mut tool_category_map, &tool_categories)?;

        // 构建提示词（保持输入 tool_categories 的原始顺序，即按使用频率优先级排列；
        // 与 index_tool_categories 一致：category_id 为空时回退 name，两者皆空的分类跳过）
        let prompt_categories: Vec<ToolCategory> = tool_categories
            .iter()
            .filter(|c| !c.category_id.trim().is_empty() || !c.name.trim().is_empty())
            .cloned()
            .collect();
        let prompt = ReactFunctionCallTextPrompt::new(&prompt_categories);

        // 收集默认可见工具：内置 loadToolCategoryTools + 构建方指定的常驻核心工具（如 askUser）
        let mut default_tools: Vec<Arc<dyn FunctionTool>> = vec![load_tool_arc.clone()];
        for tool_name in &default_visible_tool_names {
            let normalized = tool_name.trim();
            if normalized.is_empty() {
                continue;
            }
            match all_tool_map.get(normalized) {
                Some(tool) => default_tools.push(tool.clone()),
                None => warn!(
                    "默认可见工具未在工具分类索引中，已跳过: name={}",
                    normalized
                ),
            }
        }
        ai_model.set_function_tools(default_tools.clone()).await;

        let loaded_tool_names = Arc::new(Mutex::new(
            default_tools
                .iter()
                .map(|t| t.name().trim().to_string())
                .collect::<HashSet<String>>(),
        ));

        Ok(Self {
            max_time,
            system_prompt,
            ai_model,
            all_tool_map: Arc::new(all_tool_map),
            tool_category_map: Arc::new(tool_category_map),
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
            confirmed_permission_actions: Arc::new(Mutex::new(Vec::new())),
            delegate_tool_names,
            delegate_validator,
            stateless_suspend,
            suspended: Arc::new(AtomicBool::new(false)),
            delegate_completion_handler,
            dynamic_system_prompt_provider,
            last_dynamic_section: Mutex::new((0, None)),
            stop_token: std::sync::RwLock::new(CancellationToken::new()),
            pending_user_messages: pending_user_messages
                .unwrap_or_else(crate::entity::new_pending_user_message_queue),
            loop_detector: Mutex::new(LoopDetector::default()),
            loop_detection,
        })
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
    pub async fn init_runtime_system_prompt(&self) {
        let prompt_template = self.prompt.prompt();
        let runtime_prompt = self.build_runtime_system_prompt(prompt_template);
        let runtime_prompt = loop_engine::compress_whitespace(&runtime_prompt);
        self.ai_model.set_system(runtime_prompt).await;
    }

    /// 从上下文历史恢复此前通过 loadToolCategoryTools 加载的工具分类
    ///
    /// 无状态恢复路径（answer_ask_user 续跑 / 新问题重建 ChatAgent）会重建模型
    /// 与执行器，tmp_function_tools 与 loaded_tool_names 随之丢失，导致模型看
    /// 不到已加载工具的 schema、只能猜测参数。这里扫描上下文中的
    /// loadToolCategoryTools 调用记录，把对应分类工具重新安装到
    /// tmp_function_tools（重复安装由 loaded_tool_names 去重，幂等）。
    pub async fn restore_loaded_tool_categories(&self) {
        let cm = self.ai_model.context_manager().await;
        let category_ids: Vec<String> = {
            let guard = cm.read().await;
            let mut seen = HashSet::new();
            let mut ids = Vec::new();
            for message in guard.chat_record_list() {
                let AiMessage::Tools(tools_msg) = message else {
                    continue;
                };
                for call in &tools_msg.tool_calls {
                    if call.function.name.trim() != LoadToolCategoryToolsTool::FUNCTION_NAME {
                        continue;
                    }
                    let Ok(args) =
                        serde_json::from_str::<serde_json::Value>(&call.function.arguments)
                    else {
                        continue;
                    };
                    let Some(category_id) = args.get("categoryId").and_then(|v| v.as_str()) else {
                        continue;
                    };
                    let category_id = category_id.trim();
                    if !category_id.is_empty() && seen.insert(category_id.to_string()) {
                        ids.push(category_id.to_string());
                    }
                }
            }
            ids
        };
        if category_ids.is_empty() {
            return;
        }
        debug!(
            "[restore_loaded_tool_categories] 从上下文恢复已加载分类: {:?}",
            category_ids
        );
        for category_id in category_ids {
            let response = tool_exec::handle_load_tool_category_tools_static(
                &self.tool_category_map,
                &self.ai_model,
                &self.loaded_tool_names,
                &category_id,
            )
            .await;
            if !response.success {
                warn!(
                    "[restore_loaded_tool_categories] 恢复分类失败: categoryId={}, err={}",
                    category_id, response.result
                );
            }
        }
    }

    /// 请求停止
    ///
    /// 对应 Java: `ReactFunctionCallText.requestStop()`
    pub fn request_stop(&self) {
        self.external_stop_requested.store(true, Ordering::Relaxed);
        if let Ok(token) = self.stop_token.read() {
            token.cancel();
        }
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
    pub async fn context_manager(&self) -> Arc<tokio::sync::RwLock<crab_chatmodel::ChatContextManager>> {
        self.ai_model.context_manager().await
    }

    /// 获取待确认的工具调用
    ///
    /// 对应 Java: `ReactFunctionCallText.getPendingPermissionToolCall(String)`
    pub async fn get_pending_permission_tool_call(&self, tool_call_id: &str) -> Option<ToolCallAction> {
        let map = self.pending_permission_tool_calls.lock().await;
        map.get(tool_call_id).cloned()
    }

    /// 清除所有待确认的工具调用
    ///
    /// 清空时为每个悬空的 tool_call_id 补一条取消占位的工具结果消息，
    /// 保证上下文中 assistant tool_calls 消息与 tool 结果消息配对完整；
    /// 已确认但未及执行的调用同样视为取消（不再执行）
    pub async fn clear_pending_permission_tool_calls(&self) {
        let pending: Vec<ToolCallAction> = {
            let mut map = self.pending_permission_tool_calls.lock().await;
            let mut confirmed = self.confirmed_permission_actions.lock().await;
            let mut all: Vec<ToolCallAction> = map.drain().map(|(_, action)| action).collect();
            all.append(&mut confirmed);
            all
        };
        if pending.is_empty() {
            return;
        }
        let cm = self.ai_model.context_manager().await;
        let mut guard = cm.write().await;
        for action in pending {
            guard.add_tool_result_message(
                &action.tool_call_id,
                "用户发起新问题，已取消该工具调用",
                Some(&action.tool_name),
            );
        }
    }

    /// 同批待确认的工具调用是否已全部决策（待确认集合为空）
    ///
    /// 调用方据此判断是否可以恢复 ReAct 循环：全部决策收集完毕才 resume；
    /// 已确认暂存的工具调用不在此判断内，由 resume 路径统一执行
    /// （见 [`Self::resume_react_loop`] 开头的 flush）
    pub async fn pending_permission_all_resolved(&self) -> bool {
        self.pending_permission_tool_calls.lock().await.is_empty()
    }

    /// 统一执行已确认暂存的工具调用（同批决策全部收集完毕后由 resume 路径触发，
    /// 不在确认请求内同步执行，避免确认接口阻塞在工具执行/二次确认等待上），
    /// 结果逐个写入上下文；返回合并的结果文本，无存量的已确认调用时返回 None
    ///
    /// pub 供上层 ChatAgent 在销毁-重建恢复（answer_ask_user）前冲刷队列：
    /// 重建会弃用当前 ReAct 引擎，已确认未执行的调用随之丢失，必须先执行落库
    pub async fn flush_confirmed_permission_actions(&self) -> Option<String> {
        let actions: Vec<ToolCallAction> = {
            let mut confirmed = self.confirmed_permission_actions.lock().await;
            std::mem::take(&mut *confirmed)
        };
        if actions.is_empty() {
            return None;
        }
        let cm = self.ai_model.context_manager().await;
        let results = self.execute_actions_async(actions).await;
        let mut texts = Vec::with_capacity(results.len());
        {
            let mut guard = cm.write().await;
            for result in &results {
                guard.add_tool_result_message(&result.id, result.result(), Some(&result.tool_name));
                if !result.images().is_empty() {
                    guard.add_tool_result_images(&result.tool_name, result.images());
                }
                texts.push(result.result().to_string());
            }
        }
        if texts.is_empty() {
            Some("工具执行完成，无返回结果".to_string())
        } else {
            Some(texts.join("\n"))
        }
    }

    /// 解析待确认的工具权限调用
    ///
    /// 对应 Java: `ReactFunctionCallText.resolvePendingPermissionToolCall(String, boolean)`
    ///
    /// 拒绝时 `reason` 作为取消原因写入工具结果文案（空则默认"用户取消执行"）；
    /// 确认时不立即执行，先暂存到已确认队列，待同批其他待确认调用全部
    /// 确认/取消完毕后由 resume 路径统一执行（与 askUser 批量收集语义一致；
    /// 不在确认请求内同步执行，避免确认接口阻塞在工具执行/二次确认等待上）；
    /// 返回工具结果文本与被弹出的工具调用（供调用方落执行记录）
    pub async fn resolve_pending_permission_tool_call(
        &self,
        tool_call_id: &str,
        confirmed: bool,
        reason: Option<&str>,
    ) -> Option<(String, ToolCallAction)> {
        let action = {
            let mut map = self.pending_permission_tool_calls.lock().await;
            let action = map.remove(tool_call_id)?;
            if confirmed {
                let mut confirmed_queue = self.confirmed_permission_actions.lock().await;
                confirmed_queue.push(action.clone());
            }
            action
        };

        let cm = self.ai_model.context_manager().await;

        if !confirmed {
            let reason = reason
                .map(|r| r.trim())
                .filter(|r| !r.is_empty())
                .unwrap_or("用户取消执行");
            let text = format!("用户取消执行该工具。取消原因：{}", reason);
            cm.write().await.add_tool_result_message(
                tool_call_id,
                &text,
                None,
            );
            return Some((text, action));
        }

        Some((
            "已确认执行，待同批全部确认收集完毕后统一执行".to_string(),
            action,
        ))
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
        self.reset_cancel_token();
        self.clear_pending_permission_tool_calls().await;
        self.loop_detector.lock().await.reset();
        // 重建后的执行器丢失已加载分类工具，先从上下文历史恢复再发起请求
        self.restore_loaded_tool_categories().await;

        let prompt_template = self.prompt.prompt();
        let runtime_prompt = self.build_runtime_system_prompt(prompt_template);
        // 缩减上下文大小：折叠多余换行与空白
        let runtime_prompt = loop_engine::compress_whitespace(&runtime_prompt);

        self.ai_model.set_system(runtime_prompt).await;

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
        self.reset_cancel_token();
        // 用户/确认交互是新的上下文起点，重新开始重复与失败计数
        self.loop_detector.lock().await.reset();
        // 无状态重建续跑时已加载分类工具丢失，先从上下文历史恢复
        self.restore_loaded_tool_categories().await;

        // 权限确认恢复：统一执行已确认暂存的工具调用（确认时只记录决策、不在确认请求内执行，
        // 避免确认接口阻塞在工具执行/二次确认等待上），结果写入上下文后再请求下一轮 AI
        self.flush_confirmed_permission_actions().await;

        let mut ai_result = AiResultFunctionCall::default();

        // 请求下一轮 AI 回答（上下文已包含用户答案/工具结果）
        let ai_answer = match self.request_next_ai_answer(None).await {
            Ok(answer) => answer,
            Err(e) => {
                if self.is_stop_requested() {
                    self.finalize_stopped_result(&mut ai_result);
                    ai_result.body_json = Some(self.ai_model.get_request_body().await);
                    return Ok(ai_result);
                }
                self.dispatch_run_error(&e);
                return Err(e);
            }
        };

        // 继续 process_structured_loop
        if let Err(e) = self.process_structured_loop(ai_answer, &mut ai_result).await {
            if self.is_stop_requested() {
                self.finalize_stopped_result(&mut ai_result);
                ai_result.body_json = Some(self.ai_model.get_request_body().await);
                return Ok(ai_result);
            }
            self.dispatch_run_error(&e);
            return Err(e);
        }

        // 处理循环结束后的状态
        if self.is_stop_requested() {
            self.finalize_stopped_result(&mut ai_result);
            ai_result.body_json = Some(self.ai_model.get_request_body().await);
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

    /// 刷新动态系统提示词段
    ///
    /// 每次向模型发起请求前调用：将当前上下文消息快照交给 provider，
    /// 返回段与上次注入一致时跳过，否则以"基础提示词 + 工具分类模板 + 动态段"
    /// 重设系统提示词，使动态段（如已获取的技能详情）在下一轮请求生效。
    /// 上下文消息数未变化时直接跳过，避免每轮全量克隆消息历史。
    async fn refresh_dynamic_system_prompt(&self) {
        let Some(provider) = &self.dynamic_system_prompt_provider else {
            return;
        };
        let cm = self.ai_model.context_manager().await;
        let (count, messages) = {
            let guard = cm.read().await;
            let count = guard.context_record_count();
            let cache = self.last_dynamic_section.lock().await;
            if cache.0 == count {
                return;
            }
            drop(cache);
            let messages: Vec<AiMessage> = guard.chat_record_list().into_iter().cloned().collect();
            (count, messages)
        };
        let section = provider(&messages).filter(|s| !s.trim().is_empty());
        let mut cache = self.last_dynamic_section.lock().await;
        cache.0 = count;
        if cache.1 == section {
            return;
        }
        let prompt_template = self.prompt.prompt();
        let mut runtime_prompt = self.build_runtime_system_prompt(prompt_template);
        if let Some(ref section) = section {
            runtime_prompt.push_str("\n\n");
            runtime_prompt.push_str(section.trim());
        }
        let runtime_prompt = loop_engine::compress_whitespace(&runtime_prompt);
        self.ai_model.set_system(runtime_prompt).await;
        cache.1 = section;
    }

    /// 索引工具分类
    ///
    /// 对应 Java: `ReactFunctionCallText.indexToolCategories()`
    fn index_tool_categories(
        all_tool_map: &mut HashMap<String, Arc<dyn FunctionTool>>,
        tool_category_map: &mut HashMap<String, ToolCategory>,
        tool_categories: &[ToolCategory],
    ) -> ReactResult<()> {
        for category in tool_categories {
            let category_id = if !category.category_id.trim().is_empty() {
                category.category_id.trim().to_string()
            } else if !category.name.trim().is_empty() {
                category.name.trim().to_string()
            } else {
                continue;
            };

            if tool_category_map.contains_key(&category_id) {
                return Err(ReactModelError::InvalidArgument(format!(
                    "工具分类 ID 重复: {}",
                    category_id
                )));
            }

            tool_category_map.insert(category_id.clone(), category.clone());

            for definition in &category.tools {
                let tool_name = definition.tool_name.trim();
                if tool_name.is_empty() {
                    continue;
                }
                if all_tool_map.contains_key(tool_name) {
                    return Err(ReactModelError::InvalidArgument(format!(
                        "工具名称重复: name={}, categoryId={}",
                        tool_name, category_id
                    )));
                }
                all_tool_map.insert(tool_name.to_string(), definition.tool.clone());
            }
        }
        Ok(())
    }

    /// 是否请求停止
    pub(super) fn is_stop_requested(&self) -> bool {
        self.external_stop_requested.load(Ordering::Relaxed)
    }

    /// 获取当前停止取消令牌的克隆（锁不可用时返回全新未取消令牌，退化为仅标志位停止）
    pub(super) fn cancel_token(&self) -> CancellationToken {
        self.stop_token
            .read()
            .map(|token| token.clone())
            .unwrap_or_else(|_| CancellationToken::new())
    }

    /// 重置停止取消令牌（每次运行开始时调用，配合 external_stop_requested 复位）
    fn reset_cancel_token(&self) {
        if let Ok(mut token) = self.stop_token.write() {
            *token = CancellationToken::new();
        }
    }

    /// 派发运行失败事件（统一 run_error 出口，避免同一次运行重复派发）
    pub(super) fn dispatch_run_error(&self, e: &ReactModelError) {
        let error_msg = e.to_string();
        tracing::error!("ReAct 执行失败: {}", error_msg);
        let error_id = loop_engine::new_uuid();
        self.event_dispatcher.dispatch(&InternalEvent::run_error(
            &self.conversation_id,
            &error_id,
            error_msg,
            Some("reActLoop".to_string()),
        ));
    }

    /// 填充停止结果
    pub(super) fn finalize_stopped_result(&self, ai_result: &mut AiResultFunctionCall) {
        ai_result.content = STOPPED_CONTENT.to_string();
        ai_result.stopped_by_user = true;
    }
}
