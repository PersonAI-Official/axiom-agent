//! ReAct Function Call 系统提示词提供者
//!
//! 对应 Java: `core/funtionCall/supper/ReactFunctionCallTextPrompt`
//!
//! 基于当前会话的工具分类列表实例化构建系统提示词，
//! 将分类信息直接写入提示词，无需在运行时查询工具分类。

use crate::tools::ToolCategory;

/// ReAct Function Call 文本执行器的系统提示词提供者
///
/// 对应 Java: `ReactFunctionCallTextPrompt`
pub struct ReactFunctionCallTextPrompt {
    prompt: String,
}

/// 提示词模板
const PROMPT_TEMPLATE: &str = "

---

你需要使用外部能力时，必须通过原生 Function Calling 发起，不要在文本中伪造工具调用；任务完成、不再需要调用工具时，直接输出最终文本答案。

## 工具使用规则

1. 你当前只能直接调用已可见的工具。
2. 下方\"可用工具分类\"已列出全部工具分类与说明。
3. 如需使用某个分类下的工具，先调用 loadToolCategoryTools 加载该分类下工具。
4. 收到工具加载成功结果后，再继续调用目标工具。

## 可用工具分类

";

impl ReactFunctionCallTextPrompt {
    /// 基于工具分类列表构建系统提示词
    ///
    /// 对应 Java: `ReactFunctionCallTextPrompt(List<ToolCategory>)`
    pub fn new(tool_categories: &[ToolCategory]) -> Self {
        let prompt = format!("{}{}", PROMPT_TEMPLATE, Self::build_categories_section(tool_categories));
        Self { prompt }
    }

    /// 构建分类信息段落
    fn build_categories_section(tool_categories: &[ToolCategory]) -> String {
        if tool_categories.is_empty() {
            return "- 暂无可用工具分类".to_string();
        }

        let mut sb = String::new();
        for category in tool_categories {
            let name = category.name.trim();
            let category_id = category.category_id.trim();
            if name.is_empty() || category_id.is_empty() {
                continue;
            }

            if !sb.is_empty() {
                sb.push('\n');
            }
            sb.push_str("- **");
            sb.push_str(name);
            sb.push_str("**(`");
            sb.push_str(category_id);
            sb.push_str("`)");

            let desc = category.desc.trim();
            if !desc.is_empty() {
                sb.push_str("：");
                sb.push_str(desc);
            }
        }

        if sb.is_empty() {
            "- 暂无可用工具分类".to_string()
        } else {
            sb
        }
    }

    /// 获取 ReAct Function Call 文本执行器的系统提示词
    ///
    /// 对应 Java: `ReactFunctionCallTextPrompt.getPrompt()`
    pub fn prompt(&self) -> &str {
        &self.prompt
    }
}
