//! 核心压缩逻辑与 ContextCompressor 实现

use std::collections::BTreeMap;

use crab_chatmodel::context::{CompressRequest, CompressResult, ContextCompressor};
use crab_chatmodel::entity::AiMessage;

use super::record::CompressibleRecord;
use super::organizer::ShortTermMemoryOrganizer;

/// 搜索类工具名称（结果通常较长，压缩时用占位符替换而非截断）
const SEARCH_TOOL_NAMES: &[&str] = &["searchCode", "grep"];

impl ShortTermMemoryOrganizer {
    // ─── 核心压缩逻辑 ─────────────────────────────────────────

    /// 压缩短期记忆记录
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
        let mut ordered_sessions: Vec<(String, Vec<CompressibleRecord>)> =
            sessions.into_iter().collect();
        ordered_sessions.sort_by(|a, b| {
            let a_time = a.1.iter().map(|r| r.create_time).min().unwrap_or(0);
            let b_time = b.1.iter().map(|r| r.create_time).min().unwrap_or(0);
            a_time.cmp(&b_time)
        });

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
                    (total_conversation_count
                        .saturating_sub(self.config.keep_recent_session_count))
                        .max(1)
                };
                let keep_start = total_conversation_count
                    .saturating_sub(self.config.keep_recent_session_count);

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

    /// 移除辅助记录（工具调用/思考记录）
    fn remove_auxiliary_records(
        &self,
        records: Vec<CompressibleRecord>,
    ) -> Vec<CompressibleRecord> {
        records
            .into_iter()
            .filter(|r| !self.is_auxiliary_record(r))
            .collect()
    }

    /// 截断辅助记录的工具结果/思考内容
    ///
    /// 搜索类工具（searchCode/grep）的超长结果用占位符替换，其余按字符数截断。
    fn truncate_auxiliary_records(&self, records: &mut [CompressibleRecord]) {
        for record in records.iter_mut() {
            if !self.is_auxiliary_record(record) {
                continue;
            }
            let text = &record.content;
            let max_len = self.config.max_tool_result_and_think_length;
            if text.chars().count() <= max_len {
                continue;
            }

            if self.is_search_tool_result(record) {
                let char_count = text.chars().count();
                let tool_name = self.get_tool_name(record).unwrap_or("search");
                record.content = format!(
                    "[{} 工具返回了 {} 字符的结果，已省略]",
                    tool_name, char_count
                );
                continue;
            }

            let suffix = "...(truncated)";
            let keep = max_len.saturating_sub(suffix.chars().count());
            let truncated: String = text.chars().take(keep).collect();
            record.content = format!("{}{}", truncated, suffix);
        }
    }

    /// 判断是否为搜索类工具（searchCode/grep）的结果
    fn is_search_tool_result(&self, record: &CompressibleRecord) -> bool {
        if !record.role.eq_ignore_ascii_case("tool") {
            return false;
        }
        self.get_tool_name(record)
            .map(|name| {
                SEARCH_TOOL_NAMES.iter().any(|t| t.eq_ignore_ascii_case(name))
            })
            .unwrap_or(false)
    }

    /// 获取工具结果记录的工具名称
    fn get_tool_name<'a>(&self, record: &'a CompressibleRecord) -> Option<&'a str> {
        match &record.original_message {
            Some(AiMessage::ToolResult(t)) => t.name.as_deref(),
            _ => None,
        }
    }

    /// 把多模态消息中的图片项替换为文本占位，并同步更新提取的文本内容
    fn degrade_image_records(&self, records: &mut [CompressibleRecord]) {
        for record in records.iter_mut() {
            let removed = match &mut record.original_message {
                Some(AiMessage::UserList(list)) => {
                    let before = list.content.len();
                    list.content
                        .retain(|item| !matches!(item, crab_chatmodel::entity::UserMessageItem::Image { .. }));
                    let removed = before - list.content.len();
                    if removed > 0 {
                        list.content.push(crab_chatmodel::entity::UserMessageItem::Text {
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

    /// 限制总长度，确保不超过 `max_short_term_content_length`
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

            if is_current_block
                || must_keep
                || total_length + block_length <= self.config.max_short_term_content_length
            {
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

    /// 将记录按交互块分组（每次 user 消息开始为一个新块）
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

    /// 判断角色是否为 user
    fn is_user_role(&self, role: &str) -> bool {
        role.eq_ignore_ascii_case("user")
    }

    /// 判断是否为辅助记录（工具调用/思考/tool_result）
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

    /// 按出现顺序收集会话 ID 列表（去重）
    pub(super) fn collect_ordered_conversation_ids(
        &self,
        records: &[CompressibleRecord],
    ) -> Vec<String> {
        let mut ids: Vec<String> = Vec::new();
        for record in records {
            if !record.conversation_id.is_empty() && !ids.contains(&record.conversation_id) {
                ids.push(record.conversation_id.clone());
            }
        }
        ids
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