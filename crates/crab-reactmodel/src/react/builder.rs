use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crab_chatmodel::FunctionTool;

use crate::event::InternalEventDispatcher;
use crate::tools::{ToolCategory, ToolDefinition, ToolPermissionChecker};

use super::loop_engine::new_uuid;
use super::{
    DelegateCompletionHandler, DelegateValidator, DynamicSystemPromptProvider,
    LoopDetectionConfig, ReactFunctionCallText, ReactModel, ReactModelError, ReactResult,
    ToolResolver,
};

// ─── ReactFunctionCallSupport ───────────────────────────────

/// ReAct 工具支持工具类
///
/// 对应 Java: `ReactFunctionCallSupport`
pub struct ReactFunctionCallSupport;

impl ReactFunctionCallSupport {
    /// 将 FunctionTool 列表包装为 ToolCategory
    ///
    /// 对应 Java: `ReactFunctionCallSupport.wrapFunctionTools()`
    pub fn wrap_function_tools(
        category_id: &str,
        category_name: &str,
        category_desc: &str,
        function_tools: Vec<Arc<dyn FunctionTool>>,
    ) -> Vec<ToolCategory> {
        let category_id = if category_id.trim().is_empty() {
            "defaultTools"
        } else {
            category_id
        };
        let category_name = if category_name.trim().is_empty() {
            category_id
        } else {
            category_name
        };
        let category_desc = if category_desc.trim().is_empty() {
            "默认工具分类"
        } else {
            category_desc
        };

        let mut category = ToolCategory::new(category_id, category_name, category_desc);

        for tool in function_tools {
            let definition = ToolDefinition::new(tool);
            category.tools.push(definition);
        }

        vec![category]
    }

    /// 从工具分类列表构建工具映射
    ///
    /// 对应 Java: `ReactFunctionCallSupport.buildToolMap()`
    pub fn build_tool_map(tool_categories: &[ToolCategory]) -> HashMap<String, Arc<dyn FunctionTool>> {
        let mut tool_map = HashMap::new();
        for category in tool_categories {
            for definition in &category.tools {
                if definition.tool_name.trim().is_empty() {
                    continue;
                }
                tool_map
                    .entry(definition.tool_name.trim().to_string())
                    .or_insert_with(|| definition.tool.clone());
            }
        }
        tool_map
    }
}

// ─── ReactFunctionCallTextBuilder ───────────────────────────

/// ReAct 执行器构建器
///
/// 对应 Java: `ReactFunctionCallTextBuilder`
pub struct ReactFunctionCallTextBuilder {
    max_time: usize,
    system_prompt: Option<String>,
    ai_model: Option<Arc<dyn ReactModel>>,
    tool_categories: Vec<ToolCategory>,
    tool_resolver: Option<ToolResolver>,
    conversation_id: Option<String>,
    agent_id: Option<String>,
    event_dispatcher: Option<Arc<InternalEventDispatcher>>,
    function_tools: Vec<Arc<dyn FunctionTool>>,
    category_id: String,
    category_name: String,
    category_desc: String,
    tool_permission_checker: Option<Arc<dyn ToolPermissionChecker>>,
    delegate_tool_names: HashSet<String>,
    delegate_validator: Option<DelegateValidator>,
    stateless_suspend: bool,
    delegate_completion_handler: Option<DelegateCompletionHandler>,
    /// 默认常驻可见工具名（构造时从工具分类索引解析，无需加载即可调用）
    default_visible_tool_names: Vec<String>,
    /// 动态系统提示词段提供者（可选）
    dynamic_system_prompt_provider: Option<DynamicSystemPromptProvider>,
    /// 运行中追加发送的用户消息队列（可选；为空时执行器自建空队列）
    pending_user_messages: Option<crate::entity::PendingUserMessageQueue>,
    /// 死循环检测配置（阈值、相邻间隔、豁免/重置工具）
    loop_detection: LoopDetectionConfig,
}

impl ReactFunctionCallTextBuilder {
    pub fn new() -> Self {
        Self {
            max_time: 5,
            system_prompt: None,
            ai_model: None,
            tool_categories: Vec::new(),
            tool_resolver: None,
            conversation_id: None,
            agent_id: None,
            event_dispatcher: None,
            function_tools: Vec::new(),
            category_id: "defaultTools".to_string(),
            category_name: "defaultTools".to_string(),
            category_desc: "默认工具分类".to_string(),
            tool_permission_checker: None,
            delegate_tool_names: HashSet::new(),
            delegate_validator: None,
            stateless_suspend: false,
            delegate_completion_handler: None,
            default_visible_tool_names: Vec::new(),
            dynamic_system_prompt_provider: None,
            pending_user_messages: None,
            loop_detection: LoopDetectionConfig::default(),
        }
    }

    /// 设置运行中追加发送的用户消息队列（对话入口生产，循环在每轮请求前排空注入上下文）
    pub fn pending_user_messages(mut self, queue: crate::entity::PendingUserMessageQueue) -> Self {
        self.pending_user_messages = Some(queue);
        self
    }

    /// 设置动态系统提示词段提供者（每次请求模型前回调，注入随上下文变化的提示词段）
    pub fn dynamic_system_prompt_provider(mut self, provider: DynamicSystemPromptProvider) -> Self {
        self.dynamic_system_prompt_provider = Some(provider);
        self
    }

    /// 设置默认常驻可见工具（如 askUser 等核心工具），构造时从工具分类索引解析
    pub fn default_visible_tool_names(mut self, tool_names: Vec<String>) -> Self {
        self.default_visible_tool_names = tool_names;
        self
    }

    pub fn max_time(mut self, max_time: usize) -> Self {
        self.max_time = max_time;
        self
    }

    /// 设置死循环检测配置（默认值见 [`LoopDetectionConfig`]）
    pub fn loop_detection(mut self, loop_detection: LoopDetectionConfig) -> Self {
        self.loop_detection = loop_detection;
        self
    }

    pub fn system_prompt(mut self, system_prompt: impl Into<String>) -> Self {
        self.system_prompt = Some(system_prompt.into());
        self
    }

    pub fn ai_model(mut self, ai_model: Arc<dyn ReactModel>) -> Self {
        self.ai_model = Some(ai_model);
        self
    }

    pub fn tool_categories(mut self, tool_categories: Vec<ToolCategory>) -> Self {
        self.tool_categories = tool_categories;
        self
    }

    pub fn tool_resolver(mut self, tool_resolver: ToolResolver) -> Self {
        self.tool_resolver = Some(tool_resolver);
        self
    }

    pub fn conversation_id(mut self, conversation_id: impl Into<String>) -> Self {
        self.conversation_id = Some(conversation_id.into());
        self
    }

    pub fn agent_id(mut self, agent_id: impl Into<String>) -> Self {
        self.agent_id = Some(agent_id.into());
        self
    }

    pub fn event_dispatcher(mut self, event_dispatcher: Arc<InternalEventDispatcher>) -> Self {
        self.event_dispatcher = Some(event_dispatcher);
        self
    }

    pub fn function_tools(mut self, function_tools: Vec<Arc<dyn FunctionTool>>) -> Self {
        self.function_tools = function_tools;
        self
    }

    pub fn tool_category(
        mut self,
        category_id: impl Into<String>,
        category_name: impl Into<String>,
        category_desc: impl Into<String>,
    ) -> Self {
        self.category_id = category_id.into();
        self.category_name = category_name.into();
        self.category_desc = category_desc.into();
        self
    }

    pub fn tool_permission_checker(
        mut self,
        checker: Arc<dyn ToolPermissionChecker>,
    ) -> Self {
        self.tool_permission_checker = Some(checker);
        self
    }

    /// 设置委派工具名集合（如 callSubAgent）
    ///
    /// 命中的工具调用进入 Delegate 组：派生独立任务执行，本级循环挂起退出。
    pub fn delegate_tool_names(mut self, names: HashSet<String>) -> Self {
        self.delegate_tool_names = names;
        self
    }

    /// 设置委派调用校验器（派生前过滤，校验失败的调用同步执行且不挂起）
    pub fn delegate_validator(mut self, validator: DelegateValidator) -> Self {
        self.delegate_validator = Some(validator);
        self
    }

    /// 开启无状态挂起模式：ASK 工具派发确认事件后直接挂起退出
    pub fn stateless_suspend(mut self, enabled: bool) -> Self {
        self.stateless_suspend = enabled;
        self
    }

    /// 设置委派任务完成回调（完成冒泡挂载点：结果落父级会话 + 父级重建）
    pub fn delegate_completion_handler(mut self, handler: DelegateCompletionHandler) -> Self {
        self.delegate_completion_handler = Some(handler);
        self
    }

    /// 构建执行器
    ///
    /// 对应 Java: `ReactFunctionCallTextBuilder.build()`
    ///
    /// `tool_categories` 与 `function_tools` 同时提供时合并（function_tools 包装为
    /// 一个分类追加）；同名工具/同 ID 分类冲突经 `ReactFunctionCallText::new` 报错。
    pub async fn build(self) -> ReactResult<ReactFunctionCallText> {
        let mut resolved_categories = self.tool_categories;
        if !self.function_tools.is_empty() {
            let wrapped = ReactFunctionCallSupport::wrap_function_tools(
                &self.category_id,
                &self.category_name,
                &self.category_desc,
                self.function_tools,
            );
            if resolved_categories
                .iter()
                .any(|c| c.category_id == wrapped[0].category_id || c.name == wrapped[0].name)
            {
                return Err(ReactModelError::InvalidArgument(format!(
                    "function_tools 包装分类与已有分类 ID 冲突: {}",
                    wrapped[0].category_id
                )));
            }
            resolved_categories.extend(wrapped);
        }
        if resolved_categories.is_empty() {
            return Err(ReactModelError::InvalidArgument(
                "tool_categories 不能为空".to_string(),
            ));
        }

        let tool_resolver = self.tool_resolver.unwrap_or_else(|| {
            let tool_map = ReactFunctionCallSupport::build_tool_map(&resolved_categories);
            Arc::new(move |name: &str| tool_map.get(name).cloned())
        });

        let event_dispatcher = self
            .event_dispatcher
            .unwrap_or_else(|| Arc::new(InternalEventDispatcher::new()));

        let conversation_id = self.conversation_id.unwrap_or_else(|| {
            format!("react-function-call-text-{}", new_uuid())
        });

        let ai_model = self
            .ai_model
            .ok_or_else(|| ReactModelError::InvalidArgument("ai_model 不能为空".to_string()))?;
        let system_prompt = self
            .system_prompt
            .ok_or_else(|| ReactModelError::InvalidArgument("system_prompt 不能为空".to_string()))?;

        ReactFunctionCallText::new(
            self.max_time,
            system_prompt,
            ai_model,
            resolved_categories,
            tool_resolver,
            conversation_id,
            self.agent_id
                .filter(|id| !id.trim().is_empty())
                .unwrap_or_else(|| format!("react-agent-{}", new_uuid())),
            event_dispatcher,
            self.tool_permission_checker,
            self.delegate_tool_names,
            self.delegate_validator,
            self.stateless_suspend,
            self.delegate_completion_handler,
            self.default_visible_tool_names,
            self.dynamic_system_prompt_provider,
            self.pending_user_messages,
            self.loop_detection,
        )
        .await
    }
}

impl Default for ReactFunctionCallTextBuilder {
    fn default() -> Self {
        Self::new()
    }
}
