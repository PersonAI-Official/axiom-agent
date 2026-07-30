//! 工具框架 - 工具分类、定义、权限检查
//!
//! 对应 Java: `tools/` 包 + `handler/ToolOutputListener`

use std::sync::Arc;

use serde_json::Value;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};

// ─── 工具权限 ────────────────────────────────────────────────

/// 工具权限类型枚举
///
/// 对应 Java: `ToolPermissionType`
///
/// 控制智能体对每个工具的使用权限：
/// - `Run` - 直接执行，无需用户确认
/// - `Ask` - 每次执行前需用户确认
/// - `No` - 无权限，工具不加入工具列表
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolPermissionType {
    /// 直接执行
    Run,
    /// 每次询问
    Ask,
    /// 无权限
    No,
}

impl ToolPermissionType {
    /// 权限代码
    pub fn code(&self) -> &'static str {
        match self {
            Self::Run => "run",
            Self::Ask => "ask",
            Self::No => "no",
        }
    }

    /// 显示名称
    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Run => "直接执行",
            Self::Ask => "每次询问",
            Self::No => "无权限",
        }
    }

    /// 根据代码解析权限类型，未匹配时返回 None (调用方按默认 Run 处理)
    ///
    /// 对应 Java: `ToolPermissionType.fromCode(String)`
    pub fn from_code(code: &str) -> Option<Self> {
        match code.trim().to_lowercase().as_str() {
            "run" => Some(Self::Run),
            "ask" => Some(Self::Ask),
            "no" => Some(Self::No),
            _ => None,
        }
    }
}

/// 工具权限检查器接口
///
/// 对应 Java: `ToolPermissionChecker` 函数式接口
///
/// 在 ReAct 循环中执行工具前，通过此接口检查工具权限。
/// 放在 reactmodel 模块以保持与 chatAgent 模块解耦，
/// 由上层实现并注入。
pub trait ToolPermissionChecker: Send + Sync {
    /// 获取指定工具的权限类型
    ///
    /// 返回 None 时按默认 Run 处理
    fn get_permission(&self, tool_name: &str) -> Option<ToolPermissionType>;
}

// ─── 工具输出监听器 ──────────────────────────────────────────

/// 工具输出监听器
///
/// 对应 Java: `ToolOutputListener` 函数式接口
pub trait ToolOutputListener: Send + Sync {
    /// 输出增量
    fn on_output(&self, delta: &str, stream_type: &str);

    /// 后台运行的命令最终完成时回调
    fn on_completed(&self, _output: &str, _success: bool, _error_message: Option<&str>) {}
}

// ─── 工具定义与分类 ──────────────────────────────────────────

/// 工具定义信息
///
/// 对应 Java: `ToolDefinition`
#[derive(Clone)]
pub struct ToolDefinition {
    /// 工具名称
    pub tool_name: String,
    /// 工具描述
    pub desc: String,
    /// 来源技能 ID
    pub source_type_id: Option<String>,
    /// 来源技能名称
    pub source_type_name: Option<String>,
    /// 工具实例
    pub tool: Arc<dyn FunctionTool>,
}

impl ToolDefinition {
    pub fn new(tool: Arc<dyn FunctionTool>) -> Self {
        let name = tool.name().to_string();
        let desc = tool.description().to_string();
        Self {
            tool_name: name,
            desc,
            source_type_id: tool.source_type_id().map(|s| s.to_string()),
            source_type_name: tool.source_type_name().map(|s| s.to_string()),
            tool,
        }
    }
}

/// 工具分类信息
///
/// 对应 Java: `ToolCategory`
#[derive(Clone)]
pub struct ToolCategory {
    /// 分类唯一标识
    pub category_id: String,
    /// 分类名称
    pub name: String,
    /// 分类描述
    pub desc: String,
    /// 分类下的工具列表
    pub tools: Vec<ToolDefinition>,
}

impl ToolCategory {
    pub fn new(category_id: impl Into<String>, name: impl Into<String>, desc: impl Into<String>) -> Self {
        Self {
            category_id: category_id.into(),
            name: name.into(),
            desc: desc.into(),
            tools: Vec::new(),
        }
    }
}

/// 工具调用动作
///
/// 对应 Java: `ToolCallAction`
#[derive(Debug, Clone)]
pub struct ToolCallAction {
    /// 工具调用 ID
    pub tool_call_id: String,
    /// 工具名称
    pub tool_name: String,
    /// 工具参数
    pub tool_params: Value,
    /// 原始动作表达式
    pub raw_expression: String,
}

impl ToolCallAction {
    pub fn new(
        tool_call_id: impl Into<String>,
        tool_name: impl Into<String>,
        tool_params: Value,
        raw_expression: impl Into<String>,
    ) -> Self {
        Self {
            tool_call_id: tool_call_id.into(),
            tool_name: tool_name.into(),
            tool_params,
            raw_expression: raw_expression.into(),
        }
    }
}

// ─── 技能初始化 ──────────────────────────────────────────────

/// 技能初始化信息
///
/// 对应 Java: `SkillInit`
#[derive(Debug, Clone)]
pub struct SkillInit {
    /// 技能唯一标识
    pub skill_id: String,
    /// 技能名称
    pub name: String,
    /// 技能描述
    pub description: String,
    /// 技能主体内容
    pub skill_content: String,
    /// 技能附带资源
    pub resources: Vec<SkillResourceInit>,
}

/// 技能资源初始化信息
///
/// 对应 Java: `SkillResourceInit`
#[derive(Debug, Clone)]
pub struct SkillResourceInit {
    /// 资源唯一标识
    pub resource_id: String,
    /// 资源相对路径
    pub path_name: String,
    /// 资源内容
    pub content: String,
}

// ─── 抽象工具基类 ────────────────────────────────────────────

/// 抽象函数工具基类
///
/// 对应 Java: `AbstractFunctionTool`
///
/// 提供工具名称、描述、参数定义的默认实现。
/// 子类通过 [`AbstractFunctionTool::add_parameter`] 添加参数。
pub struct AbstractFunctionTool {
    name: String,
    description: String,
    parameters: Vec<FunctionToolParam>,
    source_type_id: Option<String>,
    source_type_name: Option<String>,
    tool_output_listener: Option<Arc<dyn ToolOutputListener>>,
}

impl AbstractFunctionTool {
    /// 创建工具
    pub fn new(name: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            parameters: Vec::new(),
            source_type_id: None,
            source_type_name: None,
            tool_output_listener: None,
        }
    }

    /// 设置来源技能
    pub fn set_source_skill(&mut self, source_skill_id: &str, source_skill_name: &str) {
        self.source_type_id = Some(source_skill_id.to_string());
        self.source_type_name = Some(source_skill_name.to_string());
    }

    /// 添加参数定义
    pub fn add_parameter(
        &mut self,
        name: &str,
        type_name: &str,
        required: bool,
        description: &str,
    ) {
        self.parameters.push(FunctionToolParam::new(
            name,
            type_name,
            Some(required),
            description,
        ));
    }

    /// 设置工具输出监听器
    pub fn set_output_listener(&mut self, listener: Arc<dyn ToolOutputListener>) {
        self.tool_output_listener = Some(listener);
    }

    /// 获取工具输出监听器
    pub fn output_listener(&self) -> Option<&Arc<dyn ToolOutputListener>> {
        self.tool_output_listener.as_ref()
    }

    /// 工具名称
    pub fn name(&self) -> &str {
        &self.name
    }

    /// 工具描述
    pub fn description(&self) -> &str {
        &self.description
    }

    /// 工具参数
    pub fn parameters(&self) -> &[FunctionToolParam] {
        &self.parameters
    }
}

// ─── 内置工具 ────────────────────────────────────────────────

/// "加载分类工具"内置工具
///
/// 对应 Java: `LoadToolCategoryToolsTool`
pub struct LoadToolCategoryToolsTool {
    source_type_id: Option<String>,
    source_type_name: Option<String>,
}

impl LoadToolCategoryToolsTool {
    pub const FUNCTION_NAME: &'static str = "loadToolCategoryTools";

    pub fn new() -> Self {
        Self {
            source_type_id: None,
            source_type_name: None,
        }
    }

    /// 设置来源技能
    pub fn set_source_skill(&mut self, source_skill_id: &str, source_skill_name: &str) {
        self.source_type_id = Some(source_skill_id.to_string());
        self.source_type_name = Some(source_skill_name.to_string());
    }
}

impl Default for LoadToolCategoryToolsTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait::async_trait]
impl FunctionTool for LoadToolCategoryToolsTool {
    fn name(&self) -> &str {
        Self::FUNCTION_NAME
    }

    fn description(&self) -> &str {
        "按分类加载该分类下所有工具到当前会话的 function call 可见列表"
    }

    fn source_type_id(&self) -> Option<&str> {
        self.source_type_id.as_deref()
    }

    fn source_type_name(&self) -> Option<&str> {
        self.source_type_name.as_deref()
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "categoryId",
            "string",
            Some(true),
            "通过分类ID加载工具集到function call上下文",
        )]
    }

    async fn execute(&self, _arguments: Value) -> FunctionToolResult {
        FunctionToolResult::failure(
            format!("{} 由 ReactFunctionCallText 内部处理", Self::FUNCTION_NAME),
            "reactmodel",
        )
    }
}
