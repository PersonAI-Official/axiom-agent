//! 记录 VO / DTO 定义

use crab_chatmodel::entity::AiMessage;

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
    /// 多模态消息中每张图片解析出的像素尺寸（按出现顺序）；None 表示无法解析
    /// （`http(s)://` 外链 / 截断 / 非位图格式），估算时按保底预留 1500 计
    pub image_dimensions: Vec<Option<(u32, u32)>>,
}

impl CompressibleRecord {
    /// 记录的估算 token 数 = 文本内容估算 + 图片像素 token
    pub(crate) fn estimated_tokens(&self, claude_family: bool) -> usize {
        super::config::estimate_tokens(&self.content)
            + super::image_tokens::image_tokens_for(&self.image_dimensions, claude_family)
    }
}
