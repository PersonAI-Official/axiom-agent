//! 多智能体协同段：build_multi_agent_collaboration_section 等

use super::super::builder::SystemPromptHandler;
use super::super::types::MAX_FULL_SUB_AGENT_LIST_COUNT;
use crate::tools::ToolCategoryType;

impl SystemPromptHandler {
    /// 构建多智能体协同提示词片段
    ///
    /// 主智能体模式：委派工具已注册且 callSubAgent 未禁用时注入；
    /// 子智能体模式：改为子智能体视角的下级委派指引。
    pub(crate) fn build_multi_agent_collaboration_section(&self) -> Option<String> {
        if self.is_sub_agent_mode() {
            return self.build_sub_agent_delegation_section();
        }
        if !self.sub_agent_delegation_enabled || !self.tool_allowed("callSubAgent") {
            return None;
        }
        let has_virtual_sub_agents = self
            .sub_agent_handler
            .as_ref()
            .map(|h| !h.list_sub_agents().is_empty())
            .unwrap_or(false);
        if !has_virtual_sub_agents {
            return Some(
                r#"
## 多智能体协同

- 背景知识检索(search_context)：系统内置子智能体，用专用工具 `searchContext` 直接调用，不能用 `callSubAgent` 调用；只读检索长期记忆与定时任务。
- 当前无虚拟子智能体，不生成 `[多智能体协作|智能体id{xxx}]` 协同流程；需要并行子任务时自行按顺序执行。
                "#
                .to_string(),
            );
        }
        let discover_line = "- 委派前直接从下方子智能体列表中选取职责匹配的智能体；列表已完整给出（`searchContext` 只能检索长期记忆和定时任务，检索不到子智能体，不要用它查子智能体）。";

        // 构建子智能体能力列表
        let sub_agent_capabilities = self.build_sub_agent_capabilities();

        Some(format!(
            r#"
## 多智能体协同

子智能体是拥有特定角色的专用智能体；你负责拆解、分配、跟进、汇总与答复，不代替子智能体执行其职责内的工作。

### 主动委派
- 任务匹配某个子智能体的职责（专业领域、需特定工具组合、可独立完成的子任务）时，用 `callSubAgent` 委派，不全部自己硬做；大任务拆成互不依赖的子任务，分派给多个子智能体并行推进。
- `callSubAgent` 只能调用下方『虚拟子智能体』；『内置子智能体』不走 `callSubAgent`：背景知识检索用专用工具 `searchContext` 直接调用，其余由系统自动触发。
{}
- 委派时把任务背景、目标、约束和已知结论完整写入 content：子智能体看不到你的对话上下文，只凭 content 工作。
- 结果冲突或子智能体不可用时，校验重试或降级处理，并显式说明阻塞原因。
- 单步微任务（一次工具调用即可解决）直接自己做，不委派。
{}
### 协同标记
- 输入开头出现 `[多智能体协作|智能体id{{xxx}}]` 标记时，进入协同流程：加载『子智能体』分类，用 `callSubAgent` 逐一分配子任务。
            "#,
            discover_line,
            sub_agent_capabilities
        ))
    }

    /// 构建子智能体视角的协同段（仅列自己的下级清单与委派指引）
    ///
    /// 出现条件：子智能体模式且委派工具已注册（即配置了下级，与委派工具注入条件一致）；
    /// 查不到名称的下级回退显示裸 ID。
    fn build_sub_agent_delegation_section(&self) -> Option<String> {
        if !self.sub_agent_delegation_enabled || !self.tool_allowed("callSubAgent") {
            return None;
        }
        let identity = self.sub_agent_identity.as_ref()?;
        let handler = self.sub_agent_handler.as_ref()?;
        let children = handler.list_configured_children(&identity.sub_agent_id);
        if children.is_empty() {
            return None;
        }

        let mut lines = String::new();
        for child_id in &children {
            match handler.get_sub_agent(child_id) {
                Some(info) => {
                    let desc = if info.sub_agent_description.is_empty() {
                        &info.sub_agent_role
                    } else {
                        &info.sub_agent_description
                    };
                    lines.push_str(&format!(
                        "- {}({})：{}。工具分类：{}。\n",
                        info.sub_agent_name,
                        info.sub_agent_id,
                        desc,
                        Self::format_tool_categories(&info.tool_categories)
                    ));
                }
                None => {
                    lines.push_str(&format!("- {}\n", child_id));
                }
            }
        }

        Some(format!(
            r#"
## 多智能体协同

你可以用 `callSubAgent` 把可独立完成的子任务委派给以下下级智能体：
{}
- 委派时把任务背景、目标、约束和已知结论完整写入 content：下级看不到你的对话上下文，只凭 content 工作。
- 只能委派以上名单中的智能体，名单外的委派会被拒绝。
- 禁止循环委派：不可委派调用链上的上级智能体。
            "#,
            lines
        ))
    }

    /// 构建子智能体能力描述
    ///
    /// 列出所有可用子智能体及其工具分类，帮助主智能体准确委派任务；
    /// 同时加载各智能体配置的下级（list_configured_children），展示多级委派链路。
    fn build_sub_agent_capabilities(&self) -> String {
        let mut section = String::new();

        // 内置子智能体（固定列表）
        section.push_str("### 内置子智能体\n");
        section.push_str("- 背景知识检索(search_context)：系统内置子智能体，用专用工具 `searchContext` 直接调用，不能用 `callSubAgent` 调用；只读检索长期记忆与定时任务。工具分类：长期记忆读取、定时任务管理。\n");

        // 虚拟子智能体（来自子智能体注册表）
        section.push_str("\n### 虚拟子智能体\n");
        if let Some(handler) = &self.sub_agent_handler {
            let sub_agents = handler.list_sub_agents();
            if !sub_agents.is_empty() {
                if sub_agents.len() <= MAX_FULL_SUB_AGENT_LIST_COUNT {
                    let name_map: std::collections::HashMap<&str, &str> = sub_agents
                        .iter()
                        .map(|sa| (sa.sub_agent_id.as_str(), sa.sub_agent_name.as_str()))
                        .collect();
                    for sa in &sub_agents {
                        let tool_desc = Self::format_tool_categories(&sa.tool_categories);
                        let children_desc = Self::format_configured_children(
                            &handler.list_configured_children(&sa.sub_agent_id),
                            &name_map,
                        );
                        section.push_str(&format!(
                            "- {}({})：{}。工具分类：{}。{}\n",
                            sa.sub_agent_name,
                            sa.sub_agent_id,
                            if sa.sub_agent_description.is_empty() {
                                &sa.sub_agent_role
                            } else {
                                &sa.sub_agent_description
                            },
                            tool_desc,
                            children_desc
                        ));
                    }
                } else {
                    section.push_str(&format!("共注册 {} 个子智能体，仅列出名称：\n", sub_agents.len()));
                    for sa in &sub_agents {
                        section.push_str(&format!("- {}({})\n", sa.sub_agent_name, sa.sub_agent_id));
                    }
                    section.push_str("需要详细信息时用 `searchContext` 检索具体子智能体。\n");
                }
            } else {
                section.push_str("- 当前无虚拟子智能体。\n");
            }
        } else {
            section.push_str("- 当前无虚拟子智能体。\n");
        }

        section
    }

    /// 将配置的下级子智能体 ID 列表翻译为可读的委派链路描述，未配置时返回空串
    fn format_configured_children(
        children: &[String],
        name_map: &std::collections::HashMap<&str, &str>,
    ) -> String {
        if children.is_empty() {
            return String::new();
        }
        let names = children
            .iter()
            .map(|id| {
                format!(
                    "{}({})",
                    name_map.get(id.as_str()).copied().unwrap_or(id.as_str()),
                    id
                )
            })
            .collect::<Vec<_>>()
            .join("、");
        format!("可委派下级：{}。", names)
    }

    /// 将工具分类编码 JSON 数组翻译为可读的分类名称列表
    ///
    /// 输入形如 `["graphRead","scheduleTaskManager"]`，输出形如"长期记忆读取、定时任务管理"；
    /// 空串/空数组表示未配置（语义为全量），输出"全部工具分类（默认）"。
    fn format_tool_categories(tool_categories_json: &str) -> String {
        let ids: Vec<String> = match serde_json::from_str(tool_categories_json) {
            Ok(serde_json::Value::Array(arr)) => arr
                .into_iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect(),
            _ => return "全部工具分类（默认）".to_string(),
        };
        if ids.is_empty() {
            return "全部工具分类（默认）".to_string();
        }
        ids.iter()
            .map(|id| {
                ToolCategoryType::ALL
                    .iter()
                    .find(|t| t.category_id == id.as_str())
                    .map(|t| t.display_name.to_string())
                    .unwrap_or_else(|| id.clone())
            })
            .collect::<Vec<_>>()
            .join("、")
    }
}
