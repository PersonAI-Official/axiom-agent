//! 短期记忆整理器
//!
//! 对应 Java: `agent.util.shortTermMemoryOrganizer.ShortTermMemoryOrganizer`
//!
//! 根据配置整理当前会话原始记录和现有短期记忆，输出整理后的结果。
//! 同时实现 `crab_chatmodel::ContextCompressor`，可直接接入 `ChatContextManager`。

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use crab_chatmodel::context::{CompressRequest, CompressResult, ContextCompressor, ContextRecord};
use crab_chatmodel::entity::{
    AiAnswer, AiMessage, AssistantMessage, ToolResultMessage, ToolsMessage, UserMessage,
    UserMessageItem, UserMessageList,
};

// ─── 配置 ────────────────────────────────────────────────────

/// 短期记忆整理配置
///
/// 对应 Java: `ShortTermMemoryOrganizer.Config`
#[derive(Debug, Clone)]
pub struct ShortTermMemoryConfig {
    /// 短期记忆总内容长度上限（字符数，作为 token 上限的近似）
    pub max_short_term_content_length: usize,
    /// 至少保留的最近交互块数量
    pub min_recent_original_record_count: usize,
    /// 完整保留的最近会话数量
    pub keep_recent_session_count: usize,
    /// 会话数达到5时，移除工具/思考记录的历史会话数量
    pub remove_tool_and_think_session_count_when_five: usize,
    /// 会话数达到8时，移除工具/思考记录的历史会话数量
    pub remove_tool_and_think_session_count_when_eight: usize,
    /// 工具结果和思考记录的最大保留长度
    pub max_tool_result_and_think_length: usize,
    /// ReAct 循环中当前会话内容长度上限（字符数，作为 token 上限的近似），
    /// 超过后在循环内截断较早交互块的工具结果/思考
    pub max_in_loop_content_length: usize,
}

impl Default for ShortTermMemoryConfig {
    fn default() -> Self {
        Self {
            max_short_term_content_length: 10000,
            min_recent_original_record_count: 3,
            keep_recent_session_count: 3,
            remove_tool_and_think_session_count_when_five: 2,
            remove_tool_and_think_session_count_when_eight: 3,
            max_tool_result_and_think_length: 500,
            max_in_loop_content_length: 10000,
        }
    }
}

// ─── 记录 VO ─────────────────────────────────────────────────

/// 短期记忆记录 VO（简化版）
///
/// 对应 Java: `MemoryShortHandler.ChatRecordVo`
#[derive(Debug, Clone, Default)]
pub struct ShortMemoryRecord {
    pub role: String,
    pub content: String,
    pub agent_type: String,
    pub conversation_id: String,
    pub input_token: i64,
    pub output_token: i64,
    pub create_time: i64,
    pub sequence_no: i64,
    pub workspace_id: String,
    pub quest_id: String,
}

/// 短期记忆记录保存 DTO（简化版）
///
/// 对应 Java: `MemoryShortHandler.ChatRecordSaveDto`
#[derive(Debug, Clone, Default)]
pub struct ShortMemorySaveDto {
    pub role: String,
    pub content: String,
    pub agent_type: String,
    pub conversation_id: String,
    pub input_token: i64,
    pub output_token: i64,
    pub create_time: i64,
    pub sequence_no: i64,
    pub workspace_id: String,
    pub quest_id: String,
    pub upload_file_list: Vec<String>,
}

/// 原始记忆记录 VO（简化版）
///
/// 对应 Java: `MemoryOriHandler.ChatRecordVo`
#[derive(Debug, Clone, Default)]
pub struct OriMemoryRecord {
    pub role: String,
    pub content: String,
    pub agent_type: String,
    pub conversation_id: String,
    pub input_token: i64,
    pub output_token: i64,
    pub create_time: i64,
    pub sequence_no: i64,
    pub upload_file_list: Vec<String>,
}

// ─── 整理结果 ────────────────────────────────────────────────

/// 短期记忆整理结果
///
/// 对应 Java: `ShortTermMemoryOrganizeResult`
#[derive(Debug, Clone, Default)]
pub struct ShortTermMemoryOrganizeResult {
    /// 待保存的记录列表
    pub records_to_save: Vec<ShortMemorySaveDto>,
    /// 保留的会话 ID 列表
    pub kept_conversation_ids: Vec<String>,
    /// 被移除的会话 ID 列表
    pub removed_conversation_ids: Vec<String>,
}

// ─── 内部可压缩记录 ──────────────────────────────────────────

/// 压缩过程中使用的内部记录
///
/// 保留原始 `AiMessage`，以便在截断后安全重建 JSON 形式的上下文记录。
#[derive(Debug, Clone)]
pub(crate) struct CompressibleRecord {
    pub role: String,
    /// 从 `AiMessage` 提取的纯文本内容，用于判断和长度计算
    pub content: String,
    pub agent_type: String,
    pub conversation_id: String,
    pub input_token: i64,
    pub output_token: i64,
    pub create_time: i64,
    pub sequence_no: i64,
    pub workspace_id: String,
    pub quest_id: String,
    pub upload_file_list: Vec<String>,
    /// 原始消息对象；为 None 时表示记录来自无法解析的 JSON，直接保留原字符串
    pub original_message: Option<AiMessage>,
}

// ─── 短期记忆整理器 ──────────────────────────────────────────

/// 短期记忆整理器
///
/// 对应 Java: `ShortTermMemoryOrganizer`
///
/// 构造器接收整理配置，调用时传入当前会话原始记录和现有短期记忆，输出整理后的结果。
#[derive(Debug, Clone)]
pub struct ShortTermMemoryOrganizer {
    config: ShortTermMemoryConfig,
}

impl ShortTermMemoryOrganizer {
    /// 创建短期记忆整理器
    pub fn new(config: ShortTermMemoryConfig) -> Self {
        Self { config }
    }

    /// 按配置整理当前会话与历史短期记忆
    ///
    /// # 参数
    /// - `conversation_id` - 当前会话 ID
    /// - `current_conversation_records` - 当前会话的原始记录
    /// - `existing_short_memory_records` - 已存在的短期记忆记录
    ///
    /// # 返回
    /// 整理结果，包含待保存记录、保留会话 ID、被移除会话 ID
    pub fn organize(
        &self,
        conversation_id: &str,
        current_conversation_records: Vec<OriMemoryRecord>,
        existing_short_memory_records: Option<Vec<ShortMemoryRecord>>,
    ) -> ShortTermMemoryOrganizeResult {
        if current_conversation_records.is_empty() && existing_short_memory_records.is_none() {
            return ShortTermMemoryOrganizeResult::default();
        }

        let mut records: Vec<CompressibleRecord> = Vec::new();
        for r in current_conversation_records {
            records.push(self.ori_record_to_compressible(&r));
        }
        if let Some(existing) = existing_short_memory_records {
            for r in existing {
                records.push(self.short_record_to_compressible(&r));
            }
        }

        let original_ids: Vec<String> = self.collect_ordered_conversation_ids(&records);
        let compressed = self.compress_records(conversation_id, records, false);
        let final_conversation_ids: Vec<String> = self.collect_ordered_conversation_ids(&compressed);
        let kept_ids: Vec<String> = original_ids
            .iter()
            .filter(|id| final_conversation_ids.contains(id))
            .cloned()
            .collect();
        let removed_ids: Vec<String> = original_ids
            .into_iter()
            .filter(|id| !final_conversation_ids.contains(id))
            .collect();

        ShortTermMemoryOrganizeResult {
            records_to_save: compressed.into_iter().map(|r| self.to_save_dto(&r)).collect(),
            kept_conversation_ids: kept_ids,
            removed_conversation_ids: removed_ids,
        }
    }

    // ─── ContextCompressor 实现 ───────────────────────────────

    fn context_record_to_compressible(&self, record: &ContextRecord) -> CompressibleRecord {
        let parsed: Option<AiMessage> = serde_json::from_str(&record.content).ok();
        let text_content = parsed.as_ref().map(Self::extract_text_content).unwrap_or_default();
        CompressibleRecord {
            role: record.role.clone(),
            content: text_content,
            agent_type: String::new(),
            conversation_id: record.conversation_id.clone(),
            input_token: 0,
            output_token: 0,
            create_time: record.create_time.timestamp_millis(),
            sequence_no: 0,
            workspace_id: String::new(),
            quest_id: String::new(),
            upload_file_list: Vec::new(),
            original_message: parsed,
        }
    }

    fn compressible_to_context_record(&self, record: &CompressibleRecord) -> ContextRecord {
        let content = match &record.original_message {
            Some(msg) => {
                let mut msg = msg.clone();
                Self::set_message_text_content(&mut msg, &record.content);
                serde_json::to_string(&msg).unwrap_or_else(|_| record.content.clone())
            }
            None => record.content.clone(),
        };
        ContextRecord {
            conversation_id: record.conversation_id.clone(),
            role: record.role.clone(),
            content,
            create_time: DateTime::<Utc>::from_timestamp_millis(record.create_time).unwrap_or_else(Utc::now),
        }
    }

    fn ori_record_to_compressible(&self, record: &OriMemoryRecord) -> CompressibleRecord {
        CompressibleRecord {
            role: record.role.clone(),
            content: record.content.clone(),
            agent_type: record.agent_type.clone(),
            conversation_id: record.conversation_id.clone(),
            input_token: record.input_token,
            output_token: record.output_token,
            create_time: record.create_time,
            sequence_no: record.sequence_no,
            workspace_id: String::new(),
            quest_id: String::new(),
            upload_file_list: record.upload_file_list.clone(),
            original_message: None,
        }
    }

    fn short_record_to_compressible(&self, record: &ShortMemoryRecord) -> CompressibleRecord {
        let original_message = Self::parse_short_memory_content_as_ai_message(&record.role, &record.content);
        let text_content = original_message
            .as_ref()
            .map(Self::extract_text_content)
            .unwrap_or_else(|| record.content.clone());
        CompressibleRecord {
            role: record.role.clone(),
            content: text_content,
            agent_type: record.agent_type.clone(),
            conversation_id: record.conversation_id.clone(),
            input_token: record.input_token,
            output_token: record.output_token,
            create_time: record.create_time,
            sequence_no: record.sequence_no,
            workspace_id: record.workspace_id.clone(),
            quest_id: record.quest_id.clone(),
            upload_file_list: Vec::new(),
            original_message,
        }
    }

    /// 压缩短期记忆记录（公开入口）
    ///
    /// 用于在对话完成后统一压缩 `short_term_memory` 表中的历史记录。
    ///
    /// # 参数
    /// - `current_conversation_id` - 当前（最新）会话 ID，该会话记录将完整保留
    /// - `all_records` - 所有短期记忆记录（包含当前会话与历史会话）
    pub fn organize_short_memory_records(
        &self,
        current_conversation_id: &str,
        all_records: Vec<ShortMemoryRecord>,
    ) -> ShortTermMemoryOrganizeResult {
        if all_records.is_empty() {
            return ShortTermMemoryOrganizeResult::default();
        }

        let records: Vec<CompressibleRecord> = all_records
            .into_iter()
            .map(|r| self.short_record_to_compressible(&r))
            .collect();

        let original_ids: Vec<String> = self.collect_ordered_conversation_ids(&records);
        let compressed = self.compress_records(current_conversation_id, records, false);
        let final_conversation_ids: Vec<String> = self.collect_ordered_conversation_ids(&compressed);

        let kept_ids: Vec<String> = original_ids
            .iter()
            .filter(|id| final_conversation_ids.contains(id))
            .cloned()
            .collect();
        let removed_ids: Vec<String> = original_ids
            .into_iter()
            .filter(|id| !final_conversation_ids.contains(id))
            .collect();

        ShortTermMemoryOrganizeResult {
            records_to_save: compressed.into_iter().map(|r| self.to_save_dto(&r)).collect(),
            kept_conversation_ids: kept_ids,
            removed_conversation_ids: removed_ids,
        }
    }

    fn to_save_dto(&self, record: &CompressibleRecord) -> ShortMemorySaveDto {
        let content = match &record.original_message {
            Some(msg) => {
                let mut msg = msg.clone();
                Self::set_message_text_content(&mut msg, &record.content);
                Self::ai_message_to_short_memory_content(&msg)
            }
            None => record.content.clone(),
        };
        ShortMemorySaveDto {
            role: record.role.clone(),
            content,
            agent_type: record.agent_type.clone(),
            conversation_id: record.conversation_id.clone(),
            input_token: record.input_token,
            output_token: record.output_token,
            create_time: record.create_time,
            sequence_no: record.sequence_no,
            workspace_id: record.workspace_id.clone(),
            quest_id: record.quest_id.clone(),
            upload_file_list: record.upload_file_list.clone(),
        }
    }

    // ─── 核心压缩逻辑 ─────────────────────────────────────────

    pub(crate) fn compress_records(
        &self,
        current_conversation_id: &str,
        records: Vec<CompressibleRecord>,
        in_loop: bool,
    ) -> Vec<CompressibleRecord> {
        if records.is_empty() {
            return Vec::new();
        }

        // 按会话分组；BTreeMap 按会话 ID 稳定排序，每个会话内部再按时间排序
        let mut sessions: BTreeMap<String, Vec<CompressibleRecord>> = BTreeMap::new();
        for mut record in records {
            if record.conversation_id.is_empty() {
                record.conversation_id = current_conversation_id.to_string();
            }
            sessions
                .entry(record.conversation_id.clone())
                .or_default()
                .push(record);
        }

        // 按会话内最早记录时间对会话排序，确保 "最近" 有确定语义
        let mut ordered_sessions: Vec<(String, Vec<CompressibleRecord>)> = sessions.into_iter().collect();
        ordered_sessions.sort_by(|a, b| {
            let a_time = a.1.iter().map(|r| r.create_time).min().unwrap_or(0);
            let b_time = b.1.iter().map(|r| r.create_time).min().unwrap_or(0);
            a_time.cmp(&b_time)
        });

        // 找到当前会话在排序后的位置


        let total_conversation_count = ordered_sessions.len();
        let mut merged: Vec<CompressibleRecord> = Vec::new();

        for (rank, (cid, mut session_records)) in ordered_sessions.into_iter().enumerate() {
            // 会话内部按时间排序
            session_records.sort_by_key(|r| r.create_time);

            let session_rank = rank + 1;
            let is_current = cid == current_conversation_id;

            // 移除较旧会话的上传文件
            if !is_current && session_rank > self.config.min_recent_original_record_count {
                for record in &mut session_records {
                    record.upload_file_list.clear();
                }
            }

            // 循环中压缩：当前会话超阈值时截断较早交互块的工具结果/思考（只截断不删除，
            // 避免破坏 tool_call 与 tool_result 的配对导致 API 报错）
            if is_current && in_loop {
                session_records = self.truncate_current_session_in_loop(session_records);
            }

            // 根据会话数量进行压缩：仅对非当前会话的历史会话处理
            if !is_current {
                let remove_count = if total_conversation_count >= 8 {
                    self.config.remove_tool_and_think_session_count_when_eight
                } else if total_conversation_count >= 5 {
                    self.config.remove_tool_and_think_session_count_when_five
                } else {
                    (total_conversation_count.saturating_sub(self.config.keep_recent_session_count))
                        .max(1)
                };
                let keep_start = total_conversation_count.saturating_sub(self.config.keep_recent_session_count);

                if session_rank <= remove_count {
                    session_records = self.remove_auxiliary_records(session_records);
                } else if session_rank <= keep_start {
                    self.truncate_auxiliary_records(&mut session_records);
                }

                // 仅最近 keep_recent_session_count 个会话保留图片，更早会话的图片降级为文本占位，
                // 避免 base64 图片长期驻留上下文且不计入长度统计
                if session_rank <= keep_start {
                    self.degrade_image_records(&mut session_records);
                }
            }

            merged.extend(session_records);
        }

        // 限制总长度；当前会话始终完整保留
        self.limit_total_length(current_conversation_id, merged)
    }

    fn remove_auxiliary_records(
        &self,
        records: Vec<CompressibleRecord>,
    ) -> Vec<CompressibleRecord> {
        records
            .into_iter()
            .filter(|r| !self.is_auxiliary_record(r))
            .collect()
    }

    fn truncate_auxiliary_records(&self, records: &mut [CompressibleRecord]) {
        for record in records.iter_mut() {
            if !self.is_auxiliary_record(record) {
                continue;
            }
            let text = &record.content;
            let max_len = self.config.max_tool_result_and_think_length;
            if text.chars().count() > max_len {
                let suffix = "...(truncated)";
                let keep = max_len.saturating_sub(suffix.chars().count());
                let truncated: String = text.chars().take(keep).collect();
                record.content = format!("{}{}", truncated, suffix);
            }
        }
    }

    /// 把多模态消息中的图片项替换为文本占位，并同步更新提取的文本内容
    fn degrade_image_records(&self, records: &mut [CompressibleRecord]) {
        for record in records.iter_mut() {
            let removed = match &mut record.original_message {
                Some(AiMessage::UserList(list)) => {
                    let before = list.content.len();
                    list.content
                        .retain(|item| !matches!(item, UserMessageItem::Image { .. }));
                    let removed = before - list.content.len();
                    if removed > 0 {
                        list.content.push(UserMessageItem::Text {
                            text: format!("[已省略 {} 张历史图片]", removed),
                        });
                    }
                    removed
                }
                _ => 0,
            };
            if removed > 0 {
                if !record.content.is_empty() {
                    record.content.push('\n');
                }
                record.content.push_str(&format!("[已省略 {} 张历史图片]", removed));
            }
        }
    }

    /// 循环中压缩当前会话：总长度超阈值时，截断较早交互块的工具结果/思考，
    /// 最近 `min_recent_original_record_count` 个块保持完整
    fn truncate_current_session_in_loop(
        &self,
        records: Vec<CompressibleRecord>,
    ) -> Vec<CompressibleRecord> {
        let total_length: usize = records.iter().map(|r| r.content.chars().count()).sum();
        if total_length <= self.config.max_in_loop_content_length {
            return records;
        }

        let blocks = self.split_into_interaction_blocks(&records);
        let keep_from = blocks
            .len()
            .saturating_sub(self.config.min_recent_original_record_count);

        let mut result: Vec<CompressibleRecord> = Vec::new();
        for (idx, mut block) in blocks.into_iter().enumerate() {
            if idx < keep_from {
                self.truncate_auxiliary_records(&mut block);
            }
            result.extend(block);
        }
        result
    }

    fn limit_total_length(
        &self,
        current_conversation_id: &str,
        records: Vec<CompressibleRecord>,
    ) -> Vec<CompressibleRecord> {
        let blocks = self.split_into_interaction_blocks(&records);
        let mut result: Vec<CompressibleRecord> = Vec::new();
        let mut total_length = 0;
        let mut kept_recent_count = 0;

        for block in blocks.into_iter().rev() {
            let block_length: usize = block.iter().map(|r| r.content.chars().count()).sum();
            let must_keep = kept_recent_count < self.config.min_recent_original_record_count;

            // 当前会话的块必须保留
            let is_current_block = block
                .iter()
                .any(|r| r.conversation_id == current_conversation_id);

            if is_current_block || must_keep || total_length + block_length <= self.config.max_short_term_content_length {
                total_length += block_length;
                for record in block.into_iter().rev() {
                    result.insert(0, record);
                }
                if !is_current_block {
                    kept_recent_count += 1;
                }
            }
        }

        result
    }

    fn split_into_interaction_blocks(
        &self,
        records: &[CompressibleRecord],
    ) -> Vec<Vec<CompressibleRecord>> {
        let mut blocks: Vec<Vec<CompressibleRecord>> = Vec::new();
        let mut current_block: Vec<CompressibleRecord> = Vec::new();

        for record in records {
            if self.is_user_role(&record.role) && !current_block.is_empty() {
                blocks.push(current_block);
                current_block = Vec::new();
            }
            current_block.push(record.clone());
        }

        if !current_block.is_empty() {
            blocks.push(current_block);
        }

        blocks
    }

    fn is_user_role(&self, role: &str) -> bool {
        role.eq_ignore_ascii_case("user")
    }

    fn is_auxiliary_record(&self, record: &CompressibleRecord) -> bool {
        if record.role.eq_ignore_ascii_case("tool") {
            return true;
        }
        if record.role.eq_ignore_ascii_case("assistant") {
            if let Some(AiMessage::Tools(_)) = &record.original_message {
                return true;
            }
            // 兼容没有 original_message 的情况：如果内容是工具调用 JSON，也视为辅助记录
            if !record.content.is_empty()
                && record.content.starts_with("{\"")
                && record.content.contains("\"tool_calls\"")
            {
                return true;
            }
        }
        false
    }

    fn collect_ordered_conversation_ids(&self, records: &[CompressibleRecord]) -> Vec<String> {
        let mut ids: Vec<String> = Vec::new();
        for record in records {
            if !record.conversation_id.is_empty() && !ids.contains(&record.conversation_id) {
                ids.push(record.conversation_id.clone());
            }
        }
        ids
    }

    // ─── AiMessage 工具函数 ───────────────────────────────────

    fn extract_text_content(message: &AiMessage) -> String {
        match message {
            AiMessage::User(u) => u.content.clone(),
            AiMessage::Assistant(a) => a.content.clone(),
            AiMessage::Tools(t) => t.content.clone(),
            AiMessage::ToolResult(t) => t.content.clone(),
            AiMessage::UserList(list) => list
                .content
                .iter()
                .filter_map(|item| match item {
                    UserMessageItem::Text { text } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n"),
        }
    }

    fn set_message_text_content(message: &mut AiMessage, content: &str) {
        match message {
            AiMessage::User(u) => u.content = content.to_string(),
            AiMessage::Assistant(a) => a.content = content.to_string(),
            AiMessage::Tools(t) => t.content = content.to_string(),
            AiMessage::ToolResult(t) => t.content = content.to_string(),
            AiMessage::UserList(list) => {
                // 简单策略：第一个文本项替换，其余清空
                let mut first = true;
                for item in &mut list.content {
                    if let UserMessageItem::Text { text } = item {
                        if first {
                            *text = content.to_string();
                            first = false;
                        } else {
                            text.clear();
                        }
                    }
                }
            }
        }
    }

    /// 把短期记忆表中的 content 解析为 `AiMessage`
    ///
    /// 短期记忆表存储格式：
    /// - user: 纯文本或 `{"question":"...","uploadFileList":[...]}`
    /// - assistant: `serde_json::to_string(AiAnswer)` 的结果
    /// - tool: `{"toolCallId":"...","toolName":"...","result":"..."}`
    pub(crate) fn parse_short_memory_content_as_ai_message(role: &str, content: &str) -> Option<AiMessage> {
        match role {
            "user" => {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(content) {
                    if let Some(obj) = v.as_object() {
                        if obj.contains_key("question") && obj.contains_key("uploadFileList") {
                            let question = obj["question"].as_str().unwrap_or_default().to_string();
                            let mut items: Vec<UserMessageItem> = Vec::new();
                            if !question.is_empty() {
                                items.push(UserMessageItem::Text { text: question });
                            }
                            return Some(AiMessage::UserList(UserMessageList {
                                role: "user".into(),
                                content: items,
                            }));
                        }
                    }
                }
                Some(AiMessage::User(UserMessage::new(content)))
            }
            "assistant" => {
                let answer: AiAnswer = serde_json::from_str(content).ok()?;
                Some(match answer {
                    AiAnswer::Text(t) => AiMessage::Assistant(AssistantMessage {
                        role: "assistant".into(),
                        content: t.content,
                        reasoning_content: t.reasoning_content,
                    }),
                    AiAnswer::Tools(t) => AiMessage::Tools(ToolsMessage {
                        role: "assistant".into(),
                        content: t.content,
                        reasoning_content: t.reasoning_content,
                        tool_calls: t.tool_calls,
                    }),
                })
            }
            "tool" => {
                let json: serde_json::Value = serde_json::from_str(content).ok()?;
                let tool_call_id = json["toolCallId"].as_str().unwrap_or_default().to_string();
                let tool_name = json["toolName"].as_str().unwrap_or_default().to_string();
                let result = json["result"].as_str().unwrap_or_default().to_string();
                Some(AiMessage::ToolResult(ToolResultMessage {
                    role: "tool".into(),
                    name: Some(tool_name),
                    tool_call_id,
                    content: result,
                }))
            }
            _ => None,
        }
    }

    /// 把 `AiMessage` 转换回短期记忆表 content 格式
    fn ai_message_to_short_memory_content(message: &AiMessage) -> String {
        match message {
            AiMessage::User(u) => u.content.clone(),
            AiMessage::UserList(list) => {
                let question = list
                    .content
                    .iter()
                    .filter_map(|item| match item {
                        UserMessageItem::Text { text } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                let upload_files: Vec<serde_json::Value> = list
                    .content
                    .iter()
                    .filter_map(|item| match item {
                        UserMessageItem::Image { image_url } => Some(serde_json::json!({
                            "url": image_url.url,
                            "name": "",
                        })),
                        _ => None,
                    })
                    .collect();
                serde_json::json!({
                    "question": question,
                    "uploadFileList": upload_files,
                })
                .to_string()
            }
            AiMessage::Assistant(a) => serde_json::to_string(&AiAnswer::Text(
                crab_chatmodel::entity::AiTextAnswer {
                    content: a.content.clone(),
                    reasoning_content: a.reasoning_content.clone(),
                    input_token: None,
                    output_token: None,
                    cached_input_token: None,
                },
            ))
            .unwrap_or_default(),
            AiMessage::Tools(t) => serde_json::to_string(&AiAnswer::Tools(
                crab_chatmodel::entity::AiToolsAnswer {
                    content: t.content.clone(),
                    reasoning_content: t.reasoning_content.clone(),
                    tool_calls: t.tool_calls.clone(),
                    input_token: None,
                    output_token: None,
                    cached_input_token: None,
                },
            ))
            .unwrap_or_default(),
            AiMessage::ToolResult(t) => serde_json::json!({
                "toolCallId": t.tool_call_id,
                "toolName": t.name.as_deref().unwrap_or(""),
                "result": t.content,
            })
            .to_string(),
        }
    }
}

impl ContextCompressor for ShortTermMemoryOrganizer {
    fn compress(&self, request: &CompressRequest) -> CompressResult {
        let mut records: Vec<CompressibleRecord> = Vec::new();
        for r in &request.existing_short_memory_records {
            records.push(self.context_record_to_compressible(r));
        }
        for r in &request.current_conversation_records {
            records.push(self.context_record_to_compressible(r));
        }

        let compressed =
            self.compress_records(&request.current_conversation_id, records, request.in_loop);

        CompressResult {
            records_to_save: compressed
                .into_iter()
                .map(|r| self.compressible_to_context_record(&r))
                .collect(),
        }
    }

    fn box_clone(&self) -> Box<dyn ContextCompressor> {
        Box::new(self.clone())
    }
}

// ─── 测试 ────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    fn default_config() -> ShortTermMemoryConfig {
        ShortTermMemoryConfig::default()
    }

    fn make_user_message(cid: &str, text: &str, offset_seconds: i64) -> ContextRecord {
        let msg = AiMessage::User(crab_chatmodel::entity::UserMessage::new(text));
        ContextRecord {
            conversation_id: cid.to_string(),
            role: "user".to_string(),
            content: serde_json::to_string(&msg).unwrap(),
            create_time: Utc::now() + Duration::seconds(offset_seconds),
        }
    }

    fn make_assistant_message(cid: &str, text: &str, offset_seconds: i64) -> ContextRecord {
        let msg = AiMessage::Assistant(crab_chatmodel::entity::AssistantMessage::new(text));
        ContextRecord {
            conversation_id: cid.to_string(),
            role: "assistant".to_string(),
            content: serde_json::to_string(&msg).unwrap(),
            create_time: Utc::now() + Duration::seconds(offset_seconds),
        }
    }

    fn make_tool_result(cid: &str, text: &str, offset_seconds: i64) -> ContextRecord {
        let msg = AiMessage::ToolResult(crab_chatmodel::entity::ToolResultMessage::new("call_1", text));
        ContextRecord {
            conversation_id: cid.to_string(),
            role: "tool".to_string(),
            content: serde_json::to_string(&msg).unwrap(),
            create_time: Utc::now() + Duration::seconds(offset_seconds),
        }
    }

    fn make_image_message(cid: &str, text: &str, offset_seconds: i64) -> ContextRecord {
        let msg = AiMessage::UserList(UserMessageList {
            role: "user".into(),
            content: vec![
                UserMessageItem::Text {
                    text: text.to_string(),
                },
                UserMessageItem::Image {
                    image_url: crab_chatmodel::entity::UserMessageImageUrl {
                        url: "data:image/png;base64,aGVsbG8=".to_string(),
                    },
                },
            ],
        });
        ContextRecord {
            conversation_id: cid.to_string(),
            role: "user".to_string(),
            content: serde_json::to_string(&msg).unwrap(),
            create_time: Utc::now() + Duration::seconds(offset_seconds),
        }
    }

    #[test]
    fn test_compressor_empty() {
        let organizer = ShortTermMemoryOrganizer::new(default_config());
        let request = CompressRequest {
            current_conversation_id: "ctx-1".to_string(),
            current_conversation_records: Vec::new(),
            existing_short_memory_records: Vec::new(),
            in_loop: false,
        };
        let result = organizer.compress(&request);
        assert!(result.records_to_save.is_empty());
    }

    #[test]
    fn test_compressor_keeps_current_conversation() {
        let organizer = ShortTermMemoryOrganizer::new(default_config());
        let current = vec![
            make_user_message("ctx-2", "current question", 10),
            make_assistant_message("ctx-2", "current answer", 11),
        ];
        let existing = vec![
            make_user_message("ctx-1", "old question", 0),
            make_assistant_message("ctx-1", "old answer", 1),
        ];
        let request = CompressRequest {
            current_conversation_id: "ctx-2".to_string(),
            current_conversation_records: current,
            existing_short_memory_records: existing,
            in_loop: false,
        };
        let result = organizer.compress(&request);
        assert_eq!(result.records_to_save.len(), 4);
    }

    #[test]
    fn test_compressor_removes_old_tool_results() {
        let config = ShortTermMemoryConfig {
            keep_recent_session_count: 1,
            ..default_config()
        };
        let organizer = ShortTermMemoryOrganizer::new(config);

        let mut existing = vec![
            make_user_message("ctx-1", "old question", 0),
            make_assistant_message("ctx-1", "old answer", 1),
        ];
        existing.push(make_tool_result("ctx-1", "long tool output here", 2));

        let current = vec![
            make_user_message("ctx-2", "current question", 10),
            make_assistant_message("ctx-2", "current answer", 11),
        ];

        let request = CompressRequest {
            current_conversation_id: "ctx-2".to_string(),
            current_conversation_records: current,
            existing_short_memory_records: existing,
            in_loop: false,
        };
        let result = organizer.compress(&request);
        let roles: Vec<&str> = result.records_to_save.iter().map(|r| r.role.as_str()).collect();
        assert!(!roles.contains(&"tool"), "旧会话的工具结果应被移除");
    }

    #[test]
    fn test_compressor_does_not_remove_user_messages() {
        let config = ShortTermMemoryConfig {
            keep_recent_session_count: 0,
            ..default_config()
        };
        let organizer = ShortTermMemoryOrganizer::new(config);

        let existing = vec![
            make_user_message("ctx-1", "my tool_calls example", 0),
            make_assistant_message("ctx-1", "reply", 1),
        ];
        let current = vec![
            make_user_message("ctx-2", "current", 10),
        ];

        let request = CompressRequest {
            current_conversation_id: "ctx-2".to_string(),
            current_conversation_records: current,
            existing_short_memory_records: existing,
            in_loop: false,
        };
        let result = organizer.compress(&request);
        let contents: Vec<String> = result
            .records_to_save
            .iter()
            .map(|r| r.content.clone())
            .collect();
        assert!(contents.iter().any(|c| c.contains("tool_calls example")));
    }

    #[test]
    fn test_truncate_chinese_characters() {
        let config = ShortTermMemoryConfig {
            max_tool_result_and_think_length: 10,
            keep_recent_session_count: 0,
            ..default_config()
        };
        let organizer = ShortTermMemoryOrganizer::new(config);

        let long_chinese = "这是一个非常非常长的中文字符串用于测试截断逻辑";
        let tool = make_tool_result("ctx-1", long_chinese, 0);
        let request = CompressRequest {
            current_conversation_id: "ctx-1".to_string(),
            current_conversation_records: vec![tool],
            existing_short_memory_records: Vec::new(),
            in_loop: false,
        };
        let result = organizer.compress(&request);
        assert_eq!(result.records_to_save.len(), 1);
        // 验证 JSON 仍可反序列化
        let parsed: Result<AiMessage, _> = serde_json::from_str(&result.records_to_save[0].content);
        assert!(parsed.is_ok(), "截断后必须是合法 JSON");
    }

    #[test]
    fn test_session_order_by_time() {
        let organizer = ShortTermMemoryOrganizer::new(default_config());
        let existing = vec![
            make_user_message("ctx-later", "later", 100),
            make_assistant_message("ctx-later", "later answer", 101),
        ];
        let current = vec![
            make_user_message("ctx-earlier", "earlier", 0),
            make_assistant_message("ctx-earlier", "earlier answer", 1),
        ];
        let request = CompressRequest {
            current_conversation_id: "ctx-earlier".to_string(),
            current_conversation_records: current,
            existing_short_memory_records: existing,
            in_loop: false,
        };
        let result = organizer.compress(&request);
        let ids: Vec<&str> = result
            .records_to_save
            .iter()
            .map(|r| r.conversation_id.as_str())
            .collect();
        // 由于 ctx-earlier 时间更早且是当前会话，结果中应先出现 ctx-earlier 再出现 ctx-later
        let first_ctx = ids.iter().find(|&&id| id == "ctx-earlier" || id == "ctx-later");
        assert_eq!(first_ctx, Some(&"ctx-earlier"));
    }

    #[test]
    fn test_degrades_images_in_old_sessions() {
        let config = ShortTermMemoryConfig {
            keep_recent_session_count: 2,
            ..default_config()
        };
        let organizer = ShortTermMemoryOrganizer::new(config);

        // 三个会话：ctx-1 超出保留窗口（图片降级），ctx-2 在保留窗口内（图片保留），ctx-3 当前会话（图片保留）
        let existing = vec![
            make_image_message("ctx-1", "old with image", 0),
            make_assistant_message("ctx-1", "old answer", 1),
            make_image_message("ctx-2", "recent with image", 10),
            make_assistant_message("ctx-2", "recent answer", 11),
        ];
        let current = vec![
            make_image_message("ctx-3", "current with image", 20),
            make_assistant_message("ctx-3", "current answer", 21),
        ];

        let request = CompressRequest {
            current_conversation_id: "ctx-3".to_string(),
            current_conversation_records: current,
            existing_short_memory_records: existing,
            in_loop: false,
        };
        let result = organizer.compress(&request);

        let find_user = |cid: &str| {
            result
                .records_to_save
                .iter()
                .find(|r| r.conversation_id == cid && r.role == "user")
                .unwrap()
                .content
                .clone()
        };

        let old = find_user("ctx-1");
        assert!(!old.contains("base64"), "超出保留窗口的会话图片应被降级");
        assert!(old.contains("已省略 1 张历史图片"));
        assert!(serde_json::from_str::<AiMessage>(&old).is_ok(), "降级后必须是合法 JSON");

        for cid in ["ctx-2", "ctx-3"] {
            let content = find_user(cid);
            assert!(content.contains("base64"), "保留窗口内的会话图片应保持不变: {}", cid);
        }
    }

    #[test]
    fn test_box_clone() {
        let organizer = ShortTermMemoryOrganizer::new(default_config());
        let cloned = organizer.box_clone();
        let request = CompressRequest {
            current_conversation_id: "ctx-1".to_string(),
            current_conversation_records: vec![make_user_message("ctx-1", "hello", 0)],
            existing_short_memory_records: Vec::new(),
            in_loop: false,
        };
        let r1 = organizer.compress(&request);
        let r2 = cloned.compress(&request);
        assert_eq!(r1.records_to_save.len(), r2.records_to_save.len());
    }

    #[test]
    fn test_in_loop_truncates_old_blocks_in_current_conversation() {
        let config = ShortTermMemoryConfig {
            max_in_loop_content_length: 50,
            max_tool_result_and_think_length: 20,
            min_recent_original_record_count: 1,
            ..default_config()
        };
        let organizer = ShortTermMemoryOrganizer::new(config);

        let long_tool_output = "x".repeat(100);
        let current = vec![
            make_user_message("ctx-1", "question one", 0),
            make_tool_result("ctx-1", &long_tool_output, 1),
            make_assistant_message("ctx-1", "answer one", 2),
            make_user_message("ctx-1", "question two", 3),
            make_tool_result("ctx-1", &long_tool_output, 4),
            make_assistant_message("ctx-1", "answer two", 5),
        ];

        let request = CompressRequest {
            current_conversation_id: "ctx-1".to_string(),
            current_conversation_records: current,
            existing_short_memory_records: Vec::new(),
            in_loop: true,
        };
        let result = organizer.compress(&request);
        assert_eq!(result.records_to_save.len(), 6, "循环内只截断不删除");

        let tool_records: Vec<&ContextRecord> = result
            .records_to_save
            .iter()
            .filter(|r| r.role == "tool")
            .collect();
        assert_eq!(tool_records.len(), 2);
        // 较早交互块的工具结果被截断
        assert!(tool_records[0].content.contains("...(truncated)"));
        assert!(!tool_records[0].content.contains(&"x".repeat(100)));
        // 最近交互块的工具结果完整保留
        assert!(!tool_records[1].content.contains("...(truncated)"));
        assert!(tool_records[1].content.contains(&"x".repeat(100)));
        // 截断后所有记录仍是合法 JSON
        for r in &result.records_to_save {
            assert!(serde_json::from_str::<AiMessage>(&r.content).is_ok());
        }
    }

    #[test]
    fn test_in_loop_keeps_current_conversation_below_threshold() {
        let organizer = ShortTermMemoryOrganizer::new(default_config());
        let current = vec![
            make_user_message("ctx-1", "q", 0),
            make_tool_result("ctx-1", "short output", 1),
            make_assistant_message("ctx-1", "a", 2),
        ];
        let request = CompressRequest {
            current_conversation_id: "ctx-1".to_string(),
            current_conversation_records: current,
            existing_short_memory_records: Vec::new(),
            in_loop: true,
        };
        let result = organizer.compress(&request);
        assert!(
            !result
                .records_to_save
                .iter()
                .any(|r| r.content.contains("...(truncated)")),
            "未超阈值时当前会话应保持原样"
        );
    }

    #[test]
    fn test_after_loop_keeps_current_conversation_fully() {
        let config = ShortTermMemoryConfig {
            max_short_term_content_length: 50,
            max_tool_result_and_think_length: 20,
            ..default_config()
        };
        let organizer = ShortTermMemoryOrganizer::new(config);

        let long_tool_output = "x".repeat(100);
        let current = vec![
            make_user_message("ctx-1", "question", 0),
            make_tool_result("ctx-1", &long_tool_output, 1),
            make_assistant_message("ctx-1", "answer", 2),
        ];
        let request = CompressRequest {
            current_conversation_id: "ctx-1".to_string(),
            current_conversation_records: current,
            existing_short_memory_records: Vec::new(),
            in_loop: false,
        };
        let result = organizer.compress(&request);
        assert!(
            !result
                .records_to_save
                .iter()
                .any(|r| r.content.contains("...(truncated)")),
            "结束后压缩应保持当前会话完整"
        );
    }
}
