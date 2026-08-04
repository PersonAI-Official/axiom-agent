//! 核心压缩逻辑

use std::collections::BTreeMap;

use crate::util::short_term_memory::CompressibleRecord;

use super::*;

impl ShortTermMemoryOrganizer {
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
}