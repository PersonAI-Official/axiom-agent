//! 短期记忆整理器
//!
//! 对应 Java: `agent.util.shortTermMemoryOrganizer.ShortTermMemoryOrganizer`
//!
//! 根据配置整理当前会话原始记录和现有短期记忆，输出整理后的结果。
//! 同时实现 `crab_chatmodel::ContextCompressor`，可直接接入 `ChatContextManager`。

pub mod compress;
pub mod convert;

#[allow(unused_imports)]
pub use compress::*;
#[allow(unused_imports)]
pub use convert::*;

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

    // ─── ContextCompressor 辅助 ───────────────────────────────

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

#[cfg(test)]
mod tests;