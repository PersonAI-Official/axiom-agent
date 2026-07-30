use std::sync::Arc;

use tracing::{debug, error, info};

use crab_chatmodel::AgentUploadFile;

use crate::handler::HandlerContext;

use super::ChatAgent;

/// 长期记忆维护子智能体的「无变更」输出契约标记
///
/// 与 `resources/ai/subAgent/longMemoryManagerAgentPrompt.txt` 的输出契约一致：
/// 本次对话无需变更时，子智能体直接输出该固定文本。
const NO_LONG_MEMORY_CHANGE_MARKER: &str = "no long memory change";

/// 技能相关工具名（skillRead / skillWrite / scriptExecute 分类）
///
/// 过渡方案：仅当本轮对话实际出现这些工具调用时才触发技能维护子智能体。
const SKILL_RELATED_TOOL_NAMES: &[&str] = &[
    "searchSkill",
    "getSkill",
    "getSkillResource",
    "loadSkillToFiles",
    "queryRemoteSkills",
    "installRemoteSkill",
    "addSkill",
    "updateSkillInfo",
    "updateSkillContent",
    "updateSkillResource",
    "deleteSkill",
    "runCommand",
    "getCurrentConsoleOutput",
    "stopCurrentCommand",
];

/// 判断子智能体输出是否命中「无变更」契约标记
fn is_no_change_output(output: &str, marker: &str) -> bool {
    output
        .trim()
        .trim_matches('`')
        .trim()
        .to_ascii_lowercase()
        .contains(marker)
}

/// 判断子智能体输出是否为错误文本（子智能体执行链路返回的错误均以「子智能体」开头）
fn is_sub_agent_error_output(output: &str) -> bool {
    output.trim_start().starts_with("子智能体")
}

/// 检测对话记录中是否出现技能相关工具调用（工具结果记录为含 toolName 字段的 JSON）
fn contains_skill_tool_call(contents: &[String]) -> bool {
    contents.iter().any(|content| {
        serde_json::from_str::<serde_json::Value>(content)
            .ok()
            .and_then(|v| v.get("toolName").and_then(|n| n.as_str()).map(|s| s.to_string()))
            .map_or(false, |name| SKILL_RELATED_TOOL_NAMES.contains(&name.as_str()))
    })
}

/// 记录子智能体返回结果：失败 error 级，成功 info 级（长度 + 摘要预览）
fn log_sub_agent_result(task_name: &str, result: &str) {
    if is_sub_agent_error_output(result) {
        error!("{}失败: {}", task_name, result);
    } else {
        let preview: String = result.chars().take(100).collect();
        info!("{}完成，结果长度: {}，摘要: {}", task_name, result.len(), preview);
    }
}

// ─── 智能体运行时 ────────────────────────────────────────────

/// 智能体运行时
///
/// 对应 Java: `ChatAgentRuntime`
///
/// 封装 ChatAgent 的高级运行时功能，包括：
/// - 后置维护链（长期记忆维护、本体论维护、技能维护）
/// - 工具预加载
pub struct ChatAgentRuntime {
    /// 处理器上下文
    handler_context: Arc<dyn HandlerContext>,
    /// 子智能体管理器
    sub_agent_manager: Option<Arc<dyn crate::SubAgentManager>>,
}

impl ChatAgentRuntime {
    /// 创建智能体运行时
    pub fn new(
        handler_context: Arc<dyn HandlerContext>,
        sub_agent_manager: Option<Arc<dyn crate::SubAgentManager>>,
    ) -> Self {
        Self {
            handler_context,
            sub_agent_manager,
        }
    }

    /// 获取子智能体管理器（无状态恢复路径：重建子智能体续跑）
    pub fn sub_agent_manager(&self) -> Option<Arc<dyn crate::SubAgentManager>> {
        self.sub_agent_manager.clone()
    }

    /// 编排完整智能体运行流程
    ///
    /// 对应 Java: `ChatAgentRuntime.runInternal()` 的后半段编排逻辑
    ///
    /// 1. 执行 ReAct 循环
    /// 2. 异步触发后置维护链（长期记忆 -> 本体论 -> 技能维护）
    pub async fn run_agent(
        &self,
        chat_agent: &ChatAgent,
        conversation_id: &str,
        question: &str,
        upload_files: Vec<AgentUploadFile>,
    ) -> String {
        let result = if upload_files.is_empty() {
            chat_agent.run_with_conversation(conversation_id, question).await
        } else {
            chat_agent.run_with_conversation_and_files(conversation_id, question, upload_files).await
        };

        // 挂起退出（委派即挂起 / 无状态确认等待）时任务未完结，
        // 跳过后置维护链；待未决集合清空重建续跑完成后走正常收尾
        if !chat_agent.is_suspended() {
            self.trigger_post_maintenance(conversation_id);
        }

        result
    }

    /// 触发后置维护链
    ///
    /// 对应 Java: `ChatAgentRuntime.triggerPostMaintenance()`
    ///
    /// 任务完成后异步触发：长期记忆维护 -> 本体论维护 -> 技能维护。
    /// 不阻塞主流程返回，失败仅记录日志。
    pub fn trigger_post_maintenance(&self, conversation_id: &str) {
        let sub_agent_manager = match &self.sub_agent_manager {
            Some(sm) => Arc::clone(sm),
            None => return,
        };
        let _agent_id = self.handler_context.agent_id().to_string();
        let _workspace_id = self.handler_context.workspace_id().to_string();
        let _quest_id = self.handler_context.quest_id().to_string();
        let cid = conversation_id.to_string();
        let handler_context = self.handler_context.clone();
        let manager_in_task = Arc::clone(&sub_agent_manager);

        let handle = tokio::spawn(async move {
            // 加载对话记录文本
            let record_contents: Vec<String> = {
                let records = handler_context
                    .memory_ori_handler()
                    .get_by_conversation_id("main", &cid);
                // content 已经在 handler 中解析为可读格式，直接提取
                records.iter().map(|r| r.content.clone()).collect()
            };
            let conversation_text = if record_contents.is_empty() {
                format!("会话 {} 的对话记录", cid)
            } else {
                record_contents.join("\n")
            };

            // 长期记忆维护
            let long_memory_summary = if let Some(handler) = manager_in_task.long_memory_handler() {
                let result = handler.chat_with_sub_agent("long_memory", &conversation_text).await;
                log_sub_agent_result("长期记忆维护", &result);
                Some(result)
            } else {
                None
            };

            // 本体论维护（输入为长期记忆维护的变更摘要；命中「无变更」契约标记或执行失败时跳过）
            if let Some(handler) = manager_in_task.ontology_handler() {
                let ontology_input = match &long_memory_summary {
                    Some(summary) if summary.trim().is_empty() => {
                        info!("长期记忆维护无输出（无未摘要记录），跳过本体论维护");
                        None
                    }
                    Some(summary) if is_no_change_output(summary, NO_LONG_MEMORY_CHANGE_MARKER) => {
                        info!("长期记忆无变更（{}），跳过本体论维护", NO_LONG_MEMORY_CHANGE_MARKER);
                        None
                    }
                    Some(summary) if is_sub_agent_error_output(summary) => {
                        error!("长期记忆维护失败，跳过本体论维护: {}", summary);
                        None
                    }
                    Some(summary) => Some(summary.clone()),
                    None => Some(conversation_text.clone()),
                };
                if let Some(input) = ontology_input {
                    let result = handler.chat_with_sub_agent("ontology", &input).await;
                    log_sub_agent_result("本体论维护", &result);
                }
            }

            // 技能维护（接收原始对话记录作为输入；本轮无技能相关工具调用时跳过）
            if let Some(handler) = manager_in_task.skill_manager_handler() {
                if !record_contents.is_empty() && !contains_skill_tool_call(&record_contents) {
                    debug!("本轮对话无技能相关工具调用，跳过技能维护");
                } else {
                    let result = handler.chat_with_sub_agent("skill_manager", &conversation_text).await;
                    log_sub_agent_result("技能维护", &result);
                }
            }
        });
        sub_agent_manager.register_maintenance_task(handle);
    }

    /// 预加载已使用的工具分类
    ///
    /// 对应 Java: `ChatAgentRuntime.loadLoadedTools()`
    pub fn preload_loaded_tools(&self, short_term_memory: &[crate::handler::ShortChatRecordVo]) -> Vec<String> {
        let mut tool_category_ids = std::collections::HashSet::new();

        for record in short_term_memory {
            if record.role == "tool" {
                // 尝试从工具结果中提取工具分类信息
                if let Ok(value) = serde_json::from_str::<serde_json::Value>(&record.content) {
                    if let Some(source_type) = value.get("source_type_id").and_then(|v| v.as_str()) {
                        tool_category_ids.insert(source_type.to_string());
                    }
                }
            }
        }

        tool_category_ids.into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_change_marker_exact_match() {
        assert!(is_no_change_output("no long memory change", NO_LONG_MEMORY_CHANGE_MARKER));
    }

    #[test]
    fn no_change_marker_tolerates_backticks_and_case() {
        assert!(is_no_change_output("`no long memory change`", NO_LONG_MEMORY_CHANGE_MARKER));
        assert!(is_no_change_output("  No Long Memory Change  ", NO_LONG_MEMORY_CHANGE_MARKER));
    }

    #[test]
    fn no_change_marker_embedded_in_text() {
        assert!(is_no_change_output(
            "本次对话无长期价值信息，no long memory change",
            NO_LONG_MEMORY_CHANGE_MARKER
        ));
    }

    #[test]
    fn real_summary_does_not_match_no_change_marker() {
        assert!(!is_no_change_output(
            "我新增了用户画像节点「偏好 Rust」，并沉淀了一条排错经验。",
            NO_LONG_MEMORY_CHANGE_MARKER
        ));
    }

    #[test]
    fn sub_agent_error_output_detected() {
        assert!(is_sub_agent_error_output("子智能体构建模型失败: api_key 不能为空"));
        assert!(is_sub_agent_error_output("子智能体 xxx 专属提示词为空，跳过本次执行"));
        assert!(!is_sub_agent_error_output("我更新了 FactMemory 下的两个节点。"));
    }

    fn tool_result_content(tool_name: &str) -> String {
        serde_json::json!({
            "toolCallId": "call-1",
            "toolName": tool_name,
            "result": "ok",
        })
        .to_string()
    }

    #[test]
    fn skill_tool_call_detected() {
        let contents = vec![
            "{\"question\":\"你好\"}".to_string(),
            tool_result_content("runCommand"),
        ];
        assert!(contains_skill_tool_call(&contents));
    }

    #[test]
    fn skill_read_tool_call_detected() {
        let contents = vec![tool_result_content("getSkill")];
        assert!(contains_skill_tool_call(&contents));
    }

    #[test]
    fn non_skill_tool_call_not_detected() {
        let contents = vec![
            tool_result_content("readFileRange"),
            tool_result_content("searchWeb"),
            "not json".to_string(),
        ];
        assert!(!contains_skill_tool_call(&contents));
    }

    #[test]
    fn empty_contents_not_detected() {
        assert!(!contains_skill_tool_call(&[]));
    }
}
