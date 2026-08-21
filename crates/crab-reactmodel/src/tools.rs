//! 工具框架 - 工具分类、定义、权限检查
//!
//! 对应 Java: `tools/` 包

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

    /// 参数感知的权限决策（默认等价 [`get_permission`]，忽略参数）。
    ///
    /// 引擎对判为 Ask 的工具先做参数补充（enrich，如注入风险等级 riskLevel），
    /// 再以补充后的参数调用本方法：实现方可据此做动态门槛判定
    /// （如「风险等级 < 确认等级 → 降级为 Run 直接执行」）。
    fn decide_with_params(&self, tool_name: &str, _params: &Value) -> Option<ToolPermissionType> {
        self.get_permission(tool_name)
    }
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
    /// 加载该分类工具时随成功结果一并返回给模型的提示内容（如使用限制说明）
    pub load_notice: Option<String>,
    /// 分类下的工具列表
    pub tools: Vec<ToolDefinition>,
}

impl ToolCategory {
    pub fn new(category_id: impl Into<String>, name: impl Into<String>, desc: impl Into<String>) -> Self {
        Self {
            category_id: category_id.into(),
            name: name.into(),
            desc: desc.into(),
            load_notice: None,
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
    /// 参数 JSON 解析失败原因（模型输出的 arguments 非法时填充，执行期作为失败结果反馈）
    pub parse_error: Option<String>,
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
            parse_error: None,
        }
    }

    pub fn with_parse_error(mut self, parse_error: impl Into<String>) -> Self {
        self.parse_error = Some(parse_error.into());
        self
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
            format!(
                "{} 由 ReAct 引擎内部拦截处理，不应被直接调用",
                Self::FUNCTION_NAME
            ),
            "reactmodel",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct StubChecker {
        permission: Option<ToolPermissionType>,
    }

    impl ToolPermissionChecker for StubChecker {
        fn get_permission(&self, _tool_name: &str) -> Option<ToolPermissionType> {
            self.permission.clone()
        }
    }

    /// decide_with_params 默认实现等价 get_permission（忽略参数）
    #[test]
    fn decide_with_params_defaults_to_get_permission() {
        for permission in [
            Some(ToolPermissionType::Run),
            Some(ToolPermissionType::Ask),
            Some(ToolPermissionType::No),
            None,
        ] {
            let checker = StubChecker {
                permission: permission.clone(),
            };
            let params = serde_json::json!({"riskLevel": "high"});
            assert_eq!(
                checker.decide_with_params("anyTool", &params),
                checker.get_permission("anyTool"),
                "permission: {:?}",
                permission
            );
        }
    }
}
