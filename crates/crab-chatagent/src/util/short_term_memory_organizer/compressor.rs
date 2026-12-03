//! 核心压缩逻辑与 ContextCompressor 实现

use std::collections::BTreeMap;

use crab_chatmodel::context::{CompressRequest, CompressResult, ContextCompressor};
use crab_chatmodel::entity::AiMessage;

use super::record::{CompressibleRecord, ShortMemoryRecord};
use super::image_tokens::is_claude_family_model;

/// 循环内摘要记录的内容前缀
///
/// 循环中压缩把较早交互块的工具执行记录从「字符截断」升级为「规则摘要」，
/// 生成「工具「X」返回：要点」形式的简短记录；此前缀用于与原文、异步历史摘要
/// （`[历史摘要]`）区分，便于排查与测试。
pub(crate) const LOOP_SUMMARY_PREFIX: &str = "[循环摘要] ";

/// 超窗会话切分结果（供 LLM 摘要层消费）
///
/// 元组三项见 [`ShortTermMemoryOrganizer::expired_session_split`] 的返回说明。
pub(crate) type ExpiredSessionSplit = (
    Vec<(String, Vec<Vec<CompressibleRecord>>)>,
    Vec<ShortMemoryRecord>,
    Vec<ShortMemoryRecord>,
);
use super::organizer::ShortTermMemoryOrganizer;

/// 搜索类工具名称（结果通常较长，历史会话压缩时用占位符替换而非截断；
/// 本项目仍提供 localSearchCode/localGrep 工具，保留该占位策略）
const SEARCH_TOOL_NAMES: &[&str] = &["localSearchCode", "localGrep"];

impl ShortTermMemoryOrganizer {
    // ─── 核心压缩逻辑 ─────────────────────────────────────────

    /// 压缩短期记忆记录
    pub(crate) fn compress_records(
        &self,
        current_conversation_id: &str,
        records: Vec<CompressibleRecord>,
        in_loop: bool,
        last_call_input_token: Option<i64>,
        last_call_model: Option<&str>,
    ) -> Vec<CompressibleRecord> {
        if records.is_empty() {
            return Vec::new();
        }

        // 压缩预算 = 真实上下文窗口 × 触发占比（真实窗口由实际上报模型解析，
        // 自动选型时为网关路由结果；解析失败回退保守默认窗口）
        let budget = self.config.compress_budget(last_call_model);
        // 图片像素 token 的模型家族口径：按最近一次调用上报的模型编码判定
        let claude_family = is_claude_family_model(last_call_model);

        // 按会话分组排序："最近" 有确定语义（会话按最早记录时间排序，会话内按时间排序）
        let ordered_sessions = self.group_and_order_sessions(current_conversation_id, records);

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

            // 循环中压缩：当前会话超阈值时，将较早交互块的工具执行记录**摘要**为
            // 「工具「X」返回：要点」形式的简短记录；只替换文本不删除记录，
            // 避免破坏 tool_call 与 tool_result 的配对导致 API 报错
            if is_current && in_loop {
                session_records = self.summarize_current_session_in_loop(
                    session_records,
                    last_call_input_token,
                    budget,
                    claude_family,
                );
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
                let keep_start =
                    total_conversation_count.saturating_sub(self.config.keep_recent_session_count);

                if session_rank <= remove_count {
                    session_records = self.remove_auxiliary_records(session_records);
                } else if session_rank <= keep_start {
                    self.truncate_auxiliary_records(&mut session_records);
                }

                // 仅最近 keep_recent_session_count 个会话保留图片，更早会话的图片降级为文本
                // 占位（图片像素 token 同步清零，避免已移除的图片继续计入估算）
                if session_rank <= keep_start {
                    self.degrade_image_records(&mut session_records);
                }
            }

            merged.extend(session_records);
        }

        // 限制总长度（含当前会话，D6：当前会话超限同样截断，尾部优先）
        self.limit_total_length(merged, budget, claude_family)
    }

    /// 按会话分组排序
    ///
    /// 用 `BTreeMap` 按会话 ID 稳定分组，会话整体按会话内最早记录时间升序排列
    /// （配合下游 rank 语义："最旧" 排前面）；空会话 ID 回落为当前会话 ID。
    fn group_and_order_sessions(
        &self,
        current_conversation_id: &str,
        records: Vec<CompressibleRecord>,
    ) -> Vec<(String, Vec<CompressibleRecord>)> {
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

        let mut ordered_sessions: Vec<(String, Vec<CompressibleRecord>)> =
            sessions.into_iter().collect();
        ordered_sessions.sort_by(|a, b| {
            let a_time = a.1.iter().map(|r| r.create_time).min().unwrap_or(0);
            let b_time = b.1.iter().map(|r| r.create_time).min().unwrap_or(0);
            a_time.cmp(&b_time)
        });
        ordered_sessions
    }

    /// 拆出超窗会话（LLM 摘要层候选）
    ///
    /// 超出保留窗口（`keep_recent_session_count`）的最旧历史会话在规则压缩淘汰前，
    /// 先按交互块切分出来交给摘要（一次问答含全部工具执行作为一个摘要单元）。
    /// 判定口径与 [`Self::compress_records`] 的会话排序完全一致。
    ///
    /// # 返回
    /// - `expired_blocks`: 每超窗会话 `(会话ID, 交互块列表)`，块内记录已按时间排序；
    /// - `expired_records`: 超窗会话的原始短记忆记录（摘要失败时恢复用）；
    /// - `remaining_records`: 其余记录，继续走规则压缩。
    pub(crate) fn expired_session_split(
        &self,
        current_conversation_id: &str,
        records: Vec<ShortMemoryRecord>,
    ) -> ExpiredSessionSplit {
        // 按会话分组：同时保留原始短记录（恢复用）与压缩记录（摘要输入）
        let mut sessions: BTreeMap<String, Vec<(ShortMemoryRecord, CompressibleRecord)>> =
            BTreeMap::new();
        for record in records {
            let mut cid = record.conversation_id.clone();
            if cid.is_empty() {
                cid = current_conversation_id.to_string();
            }
            let compressible = self.short_record_to_compressible(&record);
            sessions
                .entry(cid)
                .or_default()
                .push((record, compressible));
        }

        let mut ordered_sessions: Vec<(String, Vec<(ShortMemoryRecord, CompressibleRecord)>)> =
            sessions.into_iter().collect();
        ordered_sessions.sort_by(|a, b| {
            let a_time = a.1.iter().map(|(_, c)| c.create_time).min().unwrap_or(0);
            let b_time = b.1.iter().map(|(_, c)| c.create_time).min().unwrap_or(0);
            a_time.cmp(&b_time)
        });

        let mut expired_blocks: Vec<(String, Vec<Vec<CompressibleRecord>>)> = Vec::new();
        let mut expired_records: Vec<ShortMemoryRecord> = Vec::new();
        let mut remaining_records: Vec<ShortMemoryRecord> = Vec::new();

        // 与 `compress_records` 一致的裁剪口径：最旧的 total - keep_recent_session_count 个
        // 历史会话是规则压缩的淘汰目标，也是摘要层候选；当前会话与最近保留窗口内的会话不摘要。
        let total = ordered_sessions.len();
        let keep_start = total.saturating_sub(self.config.keep_recent_session_count);

        for (rank, (cid, session)) in ordered_sessions.into_iter().enumerate() {
            let session_rank = rank + 1;
            let is_current = cid == current_conversation_id;

            let mut shorts: Vec<ShortMemoryRecord> =
                session.iter().map(|(s, _)| s.clone()).collect();
            shorts.sort_by_key(|s| s.create_time);
            let mut compressibles: Vec<CompressibleRecord> =
                session.into_iter().map(|(_, c)| c).collect();
            compressibles.sort_by_key(|c| c.create_time);

            if !is_current && session_rank <= keep_start {
                expired_records.extend(shorts);
                let blocks = self.split_into_interaction_blocks(&compressibles);
                expired_blocks.push((cid, blocks));
            } else {
                remaining_records.extend(shorts);
            }
        }

        (expired_blocks, expired_records, remaining_records)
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
    /// 搜索类工具（localSearchCode/localGrep）的超长结果用占位符替换，其余按字符数截断。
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
                let tool_name = Self::record_tool_name(record).unwrap_or_else(|| "search".to_string());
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

    /// 判断是否为搜索类工具（localSearchCode/localGrep）的结果
    fn is_search_tool_result(&self, record: &CompressibleRecord) -> bool {
        if !record.role.eq_ignore_ascii_case("tool") {
            return false;
        }
        Self::record_tool_name(record)
            .map(|name| SEARCH_TOOL_NAMES.iter().any(|t| t.eq_ignore_ascii_case(&name)))
            .unwrap_or(false)
    }

    /// 提取记录的工具名（tool 结果取 `ToolResultMessage.name`，
    /// 工具调用取 `tool_calls[0].function.name`）
    fn record_tool_name(record: &CompressibleRecord) -> Option<String> {
        match &record.original_message {
            Some(AiMessage::ToolResult(t)) => t.name.clone(),
            Some(AiMessage::Tools(t)) => {
                t.tool_calls.first().map(|call| call.function.name.clone())
            }
            _ => None,
        }
    }

    /// 把多模态消息中的图片项替换为文本占位，并同步更新提取的文本内容与图片尺寸
    fn degrade_image_records(&self, records: &mut [CompressibleRecord]) {
        for record in records.iter_mut() {
            let removed = match &mut record.original_message {
                Some(AiMessage::UserList(list)) => {
                    let before = list.content.len();
                    list.content.retain(|item| {
                        !matches!(item, crab_chatmodel::entity::UserMessageItem::Image { .. })
                    });
                    let removed = before - list.content.len();
                    if removed > 0 {
                        list.content
                            .push(crab_chatmodel::entity::UserMessageItem::Text {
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
                record
                    .content
                    .push_str(&format!("[已省略 {} 张历史图片]", removed));
                // 图片项已移除，像素 token 同步归零（占位文本走文本估算，避免双计）
                record.image_dimensions.clear();
            }
        }
    }

    /// 循环中压缩当前会话：超预算（真实上下文窗口 × 触发占比）时，将较早交互块中的
    /// 工具执行记录**摘要**为「工具「X」返回：要点」形式的简短记录，
    /// 最近 `min_recent_original_record_count` 个交互块保持完整。
    ///
    /// 只替换记录文本（`tool_call`/`tool_result` 的消息结构、顺序与配对保持不变，
    /// 通过 `set_message_text_content` 重建消息时仍是合法 JSON），不删除任何记录；
    /// 相比直接截断，摘要保留「工具名 + 结果要点」的语义主干。
    fn summarize_current_session_in_loop(
        &self,
        records: Vec<CompressibleRecord>,
        last_call_input_token: Option<i64>,
        budget: usize,
        claude_family: bool,
    ) -> Vec<CompressibleRecord> {
        let total_length: usize =
            records.iter().map(|r| r.estimated_tokens(claude_family)).sum();
        // 真实口径优先：最近一次调用的 prompt_tokens 含系统提示词与工具定义开销，
        // 估算口径只覆盖消息内容；任一超预算即触发摘要，避免真实上下文先撑爆而估算尚未触发
        let real_exceeds = last_call_input_token
            .map(|t| t > budget as i64)
            .unwrap_or(false);
        if !real_exceeds && total_length <= budget {
            return records;
        }

        let blocks = self.split_into_interaction_blocks(&records);
        let keep_from = blocks
            .len()
            .saturating_sub(self.config.min_recent_original_record_count);

        let mut result: Vec<CompressibleRecord> = Vec::new();
        for (idx, mut block) in blocks.into_iter().enumerate() {
            if idx < keep_from {
                self.summarize_auxiliary_records(&mut block);
            }
            result.extend(block);
        }
        result
    }

    /// 摘要交互块内的辅助记录（工具调用/工具结果）
    ///
    /// - 工具结果：替换为「`[循环摘要] `工具「{name}」返回：{要点}」；
    /// - 工具调用：替换为「`[循环摘要] `已调用工具「{name}」」；
    /// - 其余记录（user 提问 / assistant 文本）是必要信息，保留原文。
    ///
    /// 对块内**所有**辅助记录统一摘要（短结果同样规范化），使读数可预期；
    /// 要点长度上限复用 `max_tool_result_and_think_length`。
    fn summarize_auxiliary_records(&self, records: &mut [CompressibleRecord]) {
        let max_len = self.config.max_tool_result_and_think_length;
        for record in records.iter_mut() {
            if !self.is_auxiliary_record(record) {
                continue;
            }
            let name = Self::record_tool_name(record);
            if record.role.eq_ignore_ascii_case("tool") {
                let points = extract_result_key_points(&record.content, max_len);
                record.content = match name {
                    Some(n) => format!("{}工具「{}」返回：{}", LOOP_SUMMARY_PREFIX, n, points),
                    None => format!("{}工具返回：{}", LOOP_SUMMARY_PREFIX, points),
                };
            } else {
                record.content = match name {
                    Some(n) => format!("{}已调用工具「{}」", LOOP_SUMMARY_PREFIX, n),
                    None => format!("{}已调用工具", LOOP_SUMMARY_PREFIX),
                };
            }
        }
    }

    /// 限制总长度（估算 token 数），确保不超过压缩预算（真实上下文窗口 × 触发占比）
    ///
    /// 从最新交互块向最旧迭代：最近 `min_recent_original_record_count` 个块无条件保留，
    /// 其余块按预算容纳；当前会话不再豁免（D6），超限时最旧的块（整块含 user/assistant/
    /// tool 配对，整块丢弃不破坏 tool_call 配对）被截断。
    fn limit_total_length(
        &self,
        records: Vec<CompressibleRecord>,
        budget: usize,
        claude_family: bool,
    ) -> Vec<CompressibleRecord> {
        let blocks = self.split_into_interaction_blocks(&records);
        let mut result: Vec<CompressibleRecord> = Vec::new();
        let mut total_length = 0;
        let mut kept_recent_count = 0;

        for block in blocks.into_iter().rev() {
            let block_length: usize =
                block.iter().map(|r| r.estimated_tokens(claude_family)).sum();
            let must_keep = kept_recent_count < self.config.min_recent_original_record_count;

            if must_keep || total_length + block_length <= budget {
                total_length += block_length;
                for record in block.into_iter().rev() {
                    result.insert(0, record);
                }
                kept_recent_count += 1;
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

/// 从工具结果文本中抽取「关键要点」用于循环内摘要
///
/// - 可解析的 JSON（对象/数组）：递归收集其中的字符串值（跳过键名与嵌套结构
///   开销），按出现顺序去重后用「；」拼接——结果通常是唯一的有效载荷字段；
/// - 其余文本：合并空白与空行；
/// - 最终超过 `max_len` 个字符时截断并追加省略号。
fn extract_result_key_points(text: &str, max_len: usize) -> String {
    let base: String = {
        let trimmed = text.trim();
        if trimmed.starts_with('{') || trimmed.starts_with('[') {
            match serde_json::from_str::<serde_json::Value>(trimmed) {
                Ok(value) => {
                    let mut strings: Vec<String> = Vec::new();
                    collect_json_strings(&value, &mut strings, 0);
                    let mut seen = std::collections::HashSet::new();
                    strings.retain(|s| {
                        let trimmed = s.trim();
                        !trimmed.is_empty() && seen.insert(trimmed.to_string())
                    });
                    strings.join("；")
                }
                Err(_) => compact_whitespace(text),
            }
        } else {
            compact_whitespace(text)
        }
    };

    if base.chars().count() <= max_len {
        base
    } else {
        let kept: String = base.chars().take(max_len).collect();
        format!("{}…", kept)
    }
}

/// 递归收集 JSON 中的字符串值（限制深度与数量，防止大结果爆栈/爆内存）
fn collect_json_strings(value: &serde_json::Value, out: &mut Vec<String>, depth: usize) {
    if depth > 6 || out.len() >= 64 {
        return;
    }
    match value {
        serde_json::Value::String(s) => out.push(s.clone()),
        serde_json::Value::Array(items) => {
            for item in items {
                collect_json_strings(item, out, depth + 1);
            }
        }
        serde_json::Value::Object(map) => {
            for v in map.values() {
                collect_json_strings(v, out, depth + 1);
            }
        }
        _ => {}
    }
}

/// 合并空白字符与空行（回车/换行/多空格归并为单空格）
fn compact_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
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

        let compressed = self.compress_records(
            &request.current_conversation_id,
            records,
            request.in_loop,
            request.last_call_input_token,
            request.last_call_model.as_deref(),
        );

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
