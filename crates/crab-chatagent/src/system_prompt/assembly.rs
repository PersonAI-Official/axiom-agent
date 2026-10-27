//! 顶层组装：build_system_prompt、build_tool_prompt、append_section 等

use crate::handler::ShortChatRecordVo;

use super::builder::SystemPromptHandler;
use super::types::IDENTITY_SECTION;

impl SystemPromptHandler {
    /// 构建系统提示词
    ///
    /// 对应 Java: `SystemPromptHandler.buildSystemPrompt(...)`
    ///
    /// 将智能体基本信息（名称、角色、描述）、灵魂内容和工具提示词组装为完整的系统提示词。
    ///
    /// `question` 为当前用户消息（可能尚未写入短期记忆），用于技能数量超限时检索相关技能。
    pub fn build_system_prompt(&self, short_term_memory: &[ShortChatRecordVo], question: Option<&str>) -> String {
        let mut prompt = String::new();

        // 固定身份说明（最优先，确保模型首先明确自身身份）
        self.append_section(&mut prompt, Some(IDENTITY_SECTION.to_string()));
        // 名称、角色、描述
        self.append_section(&mut prompt, self.build_agent_info_section());
        // 灵魂内容（子智能体模式用专属提示词替代）
        if let Some(identity) = &self.sub_agent_identity {
            self.append_section(&mut prompt, Some(identity.dedicated_prompt.clone()));
        } else if let Some(handler) = &self.agent_config_handler {
            self.append_section(&mut prompt, Some(handler.get_soul_content()));
        }
        // 工具提示词
        self.append_section(&mut prompt, self.build_tool_prompt(short_term_memory, question));

        prompt
    }

    /// 构建工具提示词
    fn build_tool_prompt(&self, short_term_memory: &[ShortChatRecordVo], question: Option<&str>) -> Option<String> {
        let mut prompt = String::new();
        self.append_section(&mut prompt, self.build_workflow_section());
        self.append_section(&mut prompt, self.build_task_planning_guide_section());
        self.append_section(&mut prompt, self.build_action_guidelines_section());
        self.append_section(&mut prompt, self.build_workspace_env_section());
        self.append_section(&mut prompt, self.build_bound_servers_section());
        self.append_section(&mut prompt, self.build_server_diagnosis_section());
        self.append_section(&mut prompt, self.build_bound_datasources_section());
        self.append_section(&mut prompt, self.build_usage_level_section());
        self.append_section(&mut prompt, self.build_schedule_task_section());
        self.append_section(&mut prompt, self.build_agent_info_management_section());
        self.append_section(&mut prompt, self.build_multi_agent_collaboration_section());
        self.append_section(&mut prompt, self.build_multi_channel_communication_section());
        self.append_section(&mut prompt, self.build_skill_user_section(short_term_memory, question));
        self.append_section(&mut prompt, self.build_output_spec_section());

        if prompt.is_empty() {
            None
        } else {
            Some(prompt)
        }
    }

    /// 追加提示词片段
    fn append_section(&self, prompt: &mut String, section: Option<String>) {
        let Some(section) = section else { return };
        let trimmed = section.trim();
        if trimmed.is_empty() {
            return;
        }
        if !prompt.is_empty() {
            prompt.push_str("\n\n");
        }
        prompt.push_str(trimmed);
    }

    /// 构建智能体基本信息提示词片段（名称、角色、描述）
    fn build_agent_info_section(&self) -> Option<String> {
        // 子智能体模式：人设段改用子智能体自己的名称/角色/描述
        if let Some(identity) = &self.sub_agent_identity {
            let mut parts: Vec<String> = Vec::new();
            if !identity.name.is_empty() {
                parts.push(format!("名字：{}", identity.name));
            }
            if !identity.role.is_empty() {
                parts.push(format!("角色：{}", identity.role));
            }
            if !identity.description.is_empty() {
                parts.push(format!("描述：{}", identity.description));
            }
            return if parts.is_empty() {
                None
            } else {
                Some(format!("{}。", parts.join(" | ")))
            };
        }
        let handler = self.agent_config_handler.as_ref()?;
        let agent_info = match handler.get_agent_info() {
            info if !info.agent_name.is_empty() || !info.role_name.is_empty() || !info.description.is_empty() => info,
            _ => return None,
        };

        let mut parts: Vec<String> = Vec::new();
        if !agent_info.agent_name.is_empty() {
            parts.push(format!("名字：{}", agent_info.agent_name));
        }
        if !agent_info.role_name.is_empty() {
            parts.push(format!("角色：{}", agent_info.role_name));
        }
        if !agent_info.description.is_empty() {
            parts.push(format!("描述：{}", agent_info.description));
        }
        if parts.is_empty() {
            None
        } else {
            Some(format!("{}。", parts.join(" | ")))
        }
    }

    fn build_output_spec_section(&self) -> Option<String> {
        Some(
            r#"
## 输出规范

- 最终回答用 Markdown，长度匹配复杂度；默认不用 echarts/mermaid，用户明确要求，或属于以下场景时才用：架构拓扑/组件关系图、节点超过 5 个的流程图、需要交互探索的多维数据；配色用浅色系。
- 代码位置引用格式 `路径:行号`；代码块注明语言；标题 `#` 后空一格；列表用 `-` 或 `1.`。
- Markdown 表格必须格式标准，否则无法渲染：表头下一行必须是分隔行（如 `| --- | --- |`），且分隔行列数与表头列数完全一致；每行以 `|` 开头、以 `|` 结尾；表体每行单元格数与表头一致；表格前后各留一个空行。
- 用户指定格式时优先满足。
            "#
            .to_string(),
        )
    }
}