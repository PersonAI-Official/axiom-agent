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

1. 你只能调用当前 function calling 列表中已可见（已加载）的工具；严禁调用列表之外的任何工具，即使其名称出现在下方分类清单中。不得凭空捏造工具名或参数。
2. 下方“可用工具分类”已列出全部工具分类与说明，仅用于了解可用能力，不会自动加载。
3. 如需使用某个分类下的工具，先调用 loadToolCategoryTools 加载该分类下工具。
4. 收到工具加载成功结果后，再继续调用目标工具。
5. 加载为会话级一次生效：同一分类加载一次即可，重复加载会自动跳过已加载工具；加载成功后当前会话后续回合可直接调用，无需重新加载。
6. 调用 loadToolCategoryTools 之前，先回顾本次会话中该分类是否已加载成功过：凡是已加载过的分类，禁止再次调用 loadToolCategoryTools，直接调用其下的目标工具即可。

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
            let name = Self::sanitize_inline(&category.name);
            // 与 index_tool_categories 一致：category_id 为空时回退 name 作标识
            let category_id = {
                let id = Self::sanitize_inline(&category.category_id);
                if id.is_empty() { name.clone() } else { id }
            };
            if name.is_empty() || category_id.is_empty() {
                continue;
            }

            if !sb.is_empty() {
                sb.push('\n');
            }
            sb.push_str("- **");
            sb.push_str(&name);
            sb.push_str("**(`");
            sb.push_str(&category_id);
            sb.push_str("`)");

            let desc = Self::sanitize_inline(&category.desc);
            if !desc.is_empty() {
                sb.push_str("：");
                sb.push_str(&desc);
            }
        }

        if sb.is_empty() {
            "- 暂无可用工具分类".to_string()
        } else {
            sb
        }
    }

    /// 净化拼入提示词的低信任文本：去除换行与控制字符并折叠空白，
    /// 避免破坏提示词结构
    fn sanitize_inline(text: &str) -> String {
        text.chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// 获取 ReAct Function Call 文本执行器的系统提示词
    ///
    /// 对应 Java: `ReactFunctionCallTextPrompt.getPrompt()`
    pub fn prompt(&self) -> &str {
        &self.prompt
    }
}
