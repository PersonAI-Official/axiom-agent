//! 技能段：build_skill_user_section、技能详情动态注入 provider 等

use std::collections::HashSet;
use std::sync::Arc;

use crab_chatmodel::AiMessage;
use crab_reactmodel::DynamicSystemPromptProvider;

use crate::handler::{ShortChatRecordVo, SkillHandler};

use super::super::builder::SystemPromptHandler;
use super::super::types::{extract_user_message_text, MAX_FULL_SKILL_LIST_COUNT, MAX_RETRIEVED_SKILL_COUNT, MAX_SKILL_CONTENT_COUNT, SKILL_QUERY_CONTEXT_MESSAGE_COUNT};
use super::super::types::GET_SKILL_TOOL_NAME;

impl SystemPromptHandler {
    pub(crate) fn build_skill_user_section(&self, short_term_memory: &[ShortChatRecordVo], question: Option<&str>) -> Option<String> {
        if !self.tool_allowed("getSkill") {
            return None;
        }

        // 无已安装技能时不注入强制执行块，避免空规则占用上下文并诱导过度检索
        if let Some(handler) = &self.skill_handler {
            if handler.list_all().is_empty() {
                if self.tool_allowed("queryRemoteSkills") {
                    return Some("## 技能使用\n\n当前无已安装技能；需要新能力时可用 `queryRemoteSkills` 搜索远程技能仓库、`installRemoteSkill` 安装。".to_string());
                }
                return None;
            }
        }

        let mut lines: Vec<String> = Vec::new();
        lines.push("- 凡下方技能列表中存在与当前任务相关的技能，必须先获取并按指导执行，不得跳过或用其他工具替代。".to_string());
        if self.tool_allowed("searchSkill") {
            lines.push("- 先 `searchSkill` 检索；命中则 `getSkill`。".to_string());
        } else {
            lines.push("- 先根据下方技能列表判断；命中则 `getSkill`。".to_string());
        }
        let mut resource_line = String::from("- `getSkill` 后 SKILL.md 自动注入上下文");
        if self.tool_allowed("getSkillResource") {
            resource_line.push_str("；额外资源用 `getSkillResource` 读取");
        }
        if self.tool_allowed("loadSkillToFiles") {
            if self.tool_allowed("getSkillResource") {
                resource_line.push_str("，需落地用 `loadSkillToFiles`");
            } else {
                resource_line.push_str("；需落地用 `loadSkillToFiles`");
            }
        }
        resource_line.push('。');
        lines.push(resource_line);
        lines.push("- 不加载无关技能；已加载的不重复获取。".to_string());

        let mut prompt = format!("## 技能使用\n\n{}", lines.join("\n"));

        if let Some(handler) = &self.skill_handler {
            let skills = handler.list_all();
            if skills.len() <= MAX_FULL_SKILL_LIST_COUNT {
                if !skills.is_empty() {
                    prompt.push_str("\n\n### 已注册技能列表\n");
                    for skill in &skills {
                        Self::push_skill_line(&mut prompt, &skill.name, &skill.description);
                    }
                }
            } else {
                // 技能数量超限时按当前请求检索相关技能注入，避免全量列表占用上下文
                let query = Self::build_skill_search_query(short_term_memory, question);
                let mut results = if query.is_empty() {
                    Vec::new()
                } else {
                    let embedding = self.embed_skill_query(&query);
                    handler.search(&query, embedding.as_deref())
                };
                // 检索不到（无检索词或无命中）时回退为最近创建的技能
                if results.is_empty() {
                    results = skills.iter().take(MAX_RETRIEVED_SKILL_COUNT).cloned().collect();
                }
                // 已通过 getSkill 获取详情的技能不重复注入
                let fetched: HashSet<String> = self
                    .extract_skill_names(short_term_memory)
                    .into_iter()
                    .collect();
                results.retain(|s| !fetched.contains(&s.name));
                results.truncate(MAX_RETRIEVED_SKILL_COUNT);

                if results.is_empty() {
                    prompt.push_str(&format!(
                        "\n\n共注册 {} 个技能，未列出与当前请求相关的技能。",
                        skills.len()
                    ));
                } else {
                    prompt.push_str(&format!(
                        "\n\n### 与当前请求相关的技能（共注册 {} 个）\n",
                        skills.len()
                    ));
                    for skill in &results {
                        Self::push_skill_line(&mut prompt, &skill.name, &skill.description);
                    }
                }
                if self.tool_allowed("searchSkill") {
                    prompt.push_str("\n需要其他技能时用 `searchSkill` 检索。");
                }
            }
        }

        Some(prompt)
    }

    /// 从短期记忆列表中提取通过 getSkill 工具调用的技能名称集合
    ///
    /// 短期记忆中 assistant 记录的内容为 `AiAnswer` 的 JSON 序列化结果（外部标签枚举），
    /// 工具调用回答形如 `{"Tools": {"tool_calls": [{"function": {"name": ..., "arguments": ...}}]}}`。
    pub fn extract_skill_names(&self, short_term_memory: &[ShortChatRecordVo]) -> Vec<String> {
        let mut skill_names = Vec::new();
        let mut seen = std::collections::HashSet::new();
        if short_term_memory.is_empty() {
            return skill_names;
        }

        // 倒序遍历，优先保留最近访问的技能
        'outer: for vo in short_term_memory.iter().rev() {
            // 仅 assistant 记录的内容是 AiAnswer JSON，其余角色跳过
            if vo.role != "assistant" {
                continue;
            }
            let content = vo.content.trim();
            if content.is_empty() {
                continue;
            }

            // 解析 AiAnswer JSON，整体解析失败（如被截断的记录）时跳过
            let payload: serde_json::Value = match serde_json::from_str(content) {
                Ok(v) => v,
                Err(err) => {
                    tracing::warn!(
                        "短期记忆 assistant 记录内容解析失败，跳过技能名称提取: id={}, error={}",
                        vo.id,
                        err
                    );
                    continue;
                }
            };

            let tool_calls = match payload
                .get("Tools")
                .and_then(|v| v.get("tool_calls"))
                .and_then(|v| v.as_array())
            {
                Some(arr) if !arr.is_empty() => arr,
                _ => continue,
            };

            for tool_call in tool_calls {
                let function = match tool_call.get("function") {
                    Some(f) => f,
                    None => continue,
                };
                let tool_name = function.get("name").and_then(|v| v.as_str());
                if tool_name != Some(GET_SKILL_TOOL_NAME) {
                    continue;
                }
                let arguments_str = match function.get("arguments").and_then(|v| v.as_str()) {
                    Some(s) if !s.trim().is_empty() => s,
                    _ => continue,
                };
                let arguments: serde_json::Value = match serde_json::from_str(arguments_str) {
                    Ok(v) => v,
                    Err(_) => continue,
                };
                if let Some(skill_name) = arguments.get("name").and_then(|v| v.as_str()) {
                    if !skill_name.is_empty() && seen.insert(skill_name.to_string()) {
                        skill_names.push(skill_name.to_string());
                        if skill_names.len() >= MAX_SKILL_CONTENT_COUNT {
                            break 'outer;
                        }
                    }
                }
            }
        }
        skill_names
    }

    /// 追加一行技能条目（名称 + 描述）
    fn push_skill_line(prompt: &mut String, name: &str, description: &str) {
        prompt.push_str("- **");
        prompt.push_str(name);
        prompt.push_str("**: ");
        prompt.push_str(description);
        prompt.push('\n');
    }

    /// 生成技能检索词的查询向量，未配置或生成失败时返回 None（退化为纯分词检索）
    fn embed_skill_query(&self, query: &str) -> Option<Vec<f32>> {
        let provider = self.embedding_provider.as_ref()?;
        match tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(provider.embed(query))
        }) {
            Ok(v) => Some(v),
            Err(e) => {
                tracing::warn!("技能检索查询向量生成失败，降级为纯分词检索: {}", e);
                None
            }
        }
    }

    /// 构建技能检索词：当前用户消息 + 最近若干条历史用户消息
    fn build_skill_search_query(
        short_term_memory: &[ShortChatRecordVo],
        question: Option<&str>,
    ) -> String {
        let mut parts: Vec<String> = Vec::new();
        if let Some(q) = question.map(str::trim).filter(|q| !q.is_empty()) {
            parts.push(q.to_string());
        }
        let mut count = 0;
        for vo in short_term_memory.iter().rev() {
            if count >= SKILL_QUERY_CONTEXT_MESSAGE_COUNT {
                break;
            }
            if vo.role != "user" {
                continue;
            }
            let text = extract_user_message_text(&vo.content);
            if !text.is_empty() {
                parts.push(text);
                count += 1;
            }
        }
        parts.join("\n")
    }
}

/// 按技能名列表组装"## 已获取的技能详情"提示词片段
///
/// 技能已删除时跳过；全部不可用时返回 None。
fn build_skill_content_text(skill_handler: &dyn SkillHandler, skill_names: &[String]) -> Option<String> {
    let mut section = String::new();
    for skill_name in skill_names {
        let skill = match skill_handler.get_by_name(skill_name) {
            Some(s) => s,
            None => continue,
        };

        if !section.is_empty() {
            section.push_str("\n\n");
        }
        section.push_str("### 技能：");
        section.push_str(&skill.name);
        section.push('\n');
        section.push_str("ID：");
        section.push_str(&skill.id);
        section.push('\n');
        if !skill.description.is_empty() {
            section.push_str("描述：");
            section.push_str(&skill.description);
            section.push('\n');
        }
        if !skill.content.is_empty() {
            section.push_str(&skill.content);
        }
    }

    if section.is_empty() {
        return None;
    }
    Some(format!("## 已获取的技能详情\n\n{}", section))
}

/// 从上下文消息快照中提取通过 getSkill 工具调用的技能名称集合
///
/// assistant 工具调用消息为结构化的 `AiMessage::Tools`，直接读取
/// `function.name` / `function.arguments`；倒序遍历，优先保留最近访问的技能。
fn extract_skill_names_from_messages(messages: &[AiMessage]) -> Vec<String> {
    let mut skill_names = Vec::new();
    let mut seen = HashSet::new();
    for msg in messages.iter().rev() {
        let AiMessage::Tools(tools_msg) = msg else {
            continue;
        };
        for tool_call in &tools_msg.tool_calls {
            if tool_call.function.name != GET_SKILL_TOOL_NAME {
                continue;
            }
            let arguments: serde_json::Value =
                match serde_json::from_str(&tool_call.function.arguments) {
                    Ok(v) => v,
                    Err(_) => continue,
                };
            if let Some(skill_name) = arguments.get("name").and_then(|v| v.as_str()) {
                if !skill_name.is_empty() && seen.insert(skill_name.to_string()) {
                    skill_names.push(skill_name.to_string());
                    if skill_names.len() >= MAX_SKILL_CONTENT_COUNT {
                        return skill_names;
                    }
                }
            }
        }
    }
    skill_names
}

/// 构建技能详情动态系统提示词 provider
///
/// 每次向模型发起请求前扫描实时上下文消息快照，命中 getSkill 调用时
/// 组装对应技能正文段追加到系统提示词末尾（下一轮请求生效）。
pub fn build_skill_content_provider(skill_handler: Arc<dyn SkillHandler>) -> DynamicSystemPromptProvider {
    Arc::new(move |messages: &[AiMessage]| {
        let skill_names = extract_skill_names_from_messages(messages);
        if skill_names.is_empty() {
            return None;
        }
        build_skill_content_text(skill_handler.as_ref(), &skill_names)
    })
}