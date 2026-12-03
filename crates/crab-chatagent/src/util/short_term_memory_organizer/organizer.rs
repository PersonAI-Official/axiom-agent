//! 短期记忆整理器

use chrono::{DateTime, Utc};
use crab_chatmodel::context::ContextRecord;
use crab_chatmodel::entity::AiMessage;

use super::config::ShortTermMemoryConfig;
use super::record::{
    CompressibleRecord, OriMemoryRecord, ShortMemoryRecord, ShortMemorySaveDto,
    ShortTermMemoryOrganizeResult,
};

/// 短期记忆整理器
///
/// 对应 Java: `ShortTermMemoryOrganizer`
///
/// 构造器接收整理配置，调用时传入当前会话原始记录和现有短期记忆，输出整理后的结果。
#[derive(Debug, Clone)]
pub struct ShortTermMemoryOrganizer {
    pub(super) config: ShortTermMemoryConfig,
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
        let compressed = self.compress_records(conversation_id, records, false, None, None);
        let final_conversation_ids: Vec<String> =
            self.collect_ordered_conversation_ids(&compressed);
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
            records_to_save: compressed
                .into_iter()
                .map(|r| self.to_save_dto(&r))
                .collect(),
            kept_conversation_ids: kept_ids,
            removed_conversation_ids: removed_ids,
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
        let compressed = self.compress_records(current_conversation_id, records, false, None, None);
        let final_conversation_ids: Vec<String> =
            self.collect_ordered_conversation_ids(&compressed);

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
            records_to_save: compressed
                .into_iter()
                .map(|r| self.to_save_dto(&r))
                .collect(),
            kept_conversation_ids: kept_ids,
            removed_conversation_ids: removed_ids,
        }
    }

    // ─── 记录转换 ─────────────────────────────────────────────

    /// 将 `ContextRecord` 转换为 `CompressibleRecord`
    pub(super) fn context_record_to_compressible(
        &self,
        record: &ContextRecord,
    ) -> CompressibleRecord {
        let parsed: Option<AiMessage> = serde_json::from_str(&record.content).ok();
        let text_content = parsed
            .as_ref()
            .map(Self::extract_text_content)
            .unwrap_or_default();
        let image_dimensions = parsed
            .as_ref()
            .map(Self::extract_image_dimensions)
            .unwrap_or_default();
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
            image_dimensions,
        }
    }

    /// 将 `CompressibleRecord` 转换回 `ContextRecord`
    pub(super) fn compressible_to_context_record(
        &self,
        record: &CompressibleRecord,
    ) -> ContextRecord {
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
            create_time: DateTime::<Utc>::from_timestamp_millis(record.create_time)
                .unwrap_or_else(Utc::now),
        }
    }

    /// 将 `OriMemoryRecord` 转换为 `CompressibleRecord`
    pub(crate) fn ori_record_to_compressible(
        &self,
        record: &OriMemoryRecord,
    ) -> CompressibleRecord {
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
            image_dimensions: Vec::new(),
        }
    }

    /// 将 `ShortMemoryRecord` 转换为 `CompressibleRecord`
    pub(crate) fn short_record_to_compressible(
        &self,
        record: &ShortMemoryRecord,
    ) -> CompressibleRecord {
        let original_message =
            Self::parse_short_memory_content_as_ai_message(&record.role, &record.content);
        let text_content = original_message
            .as_ref()
            .map(Self::extract_text_content)
            .unwrap_or_else(|| record.content.clone());
        let image_dimensions = original_message
            .as_ref()
            .map(Self::extract_image_dimensions)
            .unwrap_or_default();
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
            image_dimensions,
        }
    }

    /// 将 `CompressibleRecord` 转换为待保存的 `ShortMemorySaveDto`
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
}
