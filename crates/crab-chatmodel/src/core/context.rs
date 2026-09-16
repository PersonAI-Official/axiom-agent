//! 上下文管理 - 对话历史、会话分组、压缩策略
//!
//! 对应 Java: `ChatContextManager` + `context/` 包

use std::sync::atomic::{AtomicI64, Ordering};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::entity::{AiMessage, AgentUploadFile, UserMessageItem, UserMessageImageUrl};

/// 上下文记录
///
/// 对应 Java: `ContextRecord` record
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContextRecord {
    pub conversation_id: String,
    pub role: String,
    pub content: String,
    pub create_time: DateTime<Utc>,
}

/// 上下文压缩策略接口
///
/// 对应 Java: `ContextCompressor` 接口
pub trait ContextCompressor: Send + Sync {
    /// 压缩上下文
    fn compress(&self, request: &CompressRequest) -> CompressResult;

    /// 拷贝
    fn box_clone(&self) -> Box<dyn ContextCompressor>;
}

/// 压缩请求
#[derive(Debug, Clone)]
pub struct CompressRequest {
    pub current_conversation_id: String,
    pub current_conversation_records: Vec<ContextRecord>,
    pub existing_short_memory_records: Vec<ContextRecord>,
    /// 是否在 ReAct 循环进行中触发（true 时压缩器可对当前会话较早的工具执行记录做摘要/截断）
    pub in_loop: bool,
    /// 最近一次模型调用的真实输入 token 数（prompt_tokens，含系统提示词与工具定义开销）。
    /// 循环内压缩判断优先使用该真实值；无数据时（尚未完成过调用 / 厂商未上报）回退到内容估算
    pub last_call_input_token: Option<i64>,
    /// 最近一次模型调用响应上报的实际模型编码（自动选型时为网关路由结果），
    /// 压缩器据此解析真实上下文窗口；None 时回退到本次运行请求的模型编码
    pub last_call_model: Option<String>,
}

/// 压缩结果
#[derive(Debug, Clone)]
pub struct CompressResult {
    pub records_to_save: Vec<ContextRecord>,
}

/// 默认不压缩实现
///
/// 对应 Java: `NoOpContextCompressor`
#[derive(Debug, Clone)]
pub struct NoOpContextCompressor;

impl ContextCompressor for NoOpContextCompressor {
    fn compress(&self, request: &CompressRequest) -> CompressResult {
        // 直接合并已有短期记忆 + 当前会话记录
        let mut records = request.existing_short_memory_records.clone();
        records.extend(request.current_conversation_records.clone());
        CompressResult {
            records_to_save: records,
        }
    }

    fn box_clone(&self) -> Box<dyn ContextCompressor> {
        Box::new(self.clone())
    }
}

/// 消息条目（消息本体 + 会话分组元数据，单一数据源）
#[derive(Debug, Clone)]
struct ChatEntry {
    message: AiMessage,
    conversation_id: String,
    create_time: DateTime<Utc>,
}

/// 对话上下文管理器
///
/// 对应 Java: `ChatContextManager`
///
/// 管理消息列表、会话分组 (conversationId)、压缩策略
pub struct ChatContextManager {
    /// 消息条目列表（消息与上下文记录共用同一份数据）
    entries: Vec<ChatEntry>,
    /// 压缩器
    compressor: Box<dyn ContextCompressor>,
    /// 当前会话 ID
    current_conversation_id: String,
    /// 记录序号 (确保时间戳单调递增)
    record_sequence: AtomicI64,
    /// 是否启用多模态图片理解（false 时工具图片结果降级为文本提示）
    vision_enabled: bool,
    /// 最近一次模型调用的真实输入 token 数（由引擎在每次模型回答成功后写入），
    /// 供循环内压缩判断使用真实口径
    last_call_input_token: Option<i64>,
    /// 最近一次模型调用响应上报的实际模型编码（与 last_call_input_token 同源写入），
    /// 供压缩器解析真实上下文窗口
    last_call_model: Option<String>,
}

impl ChatContextManager {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            compressor: Box::new(NoOpContextCompressor),
            current_conversation_id: format!("ctx-{}", uuid::Uuid::new_v4()),
            record_sequence: AtomicI64::new(0),
            vision_enabled: true,
            last_call_input_token: None,
            last_call_model: None,
        }
    }

    /// 从已有消息列表创建
    pub fn from_messages(messages: Vec<AiMessage>) -> Self {
        let mut manager = Self::new();
        let conversation_id = manager.current_conversation_id.clone();
        manager.entries = messages
            .into_iter()
            .map(|message| ChatEntry {
                message,
                conversation_id: conversation_id.clone(),
                create_time: Utc::now(),
            })
            .collect();
        manager
    }

    /// 从已有消息列表创建并指定 conversation_id
    ///
    /// 与 `from_messages` 不同，此方法会：
    /// - 保留传入的 conversation_id（而非生成新的随机 UUID）
    /// - 同步填充上下文记录，保证 `compress_context` 可用
    pub fn from_messages_with_conversation(
        messages: Vec<AiMessage>,
        conversation_id: &str,
    ) -> Self {
        let mut manager = Self::new();
        manager.current_conversation_id = conversation_id.to_string();
        manager.entries = messages
            .into_iter()
            .map(|message| ChatEntry {
                message,
                conversation_id: conversation_id.to_string(),
                create_time: Utc::now(),
            })
            .collect();
        manager
    }

    /// 从已有上下文记录创建并指定当前 conversation_id
    ///
    /// 用于把历史短期记忆（含多个 conversation_id）加载到上下文管理器。
    /// 条目保持原记录的 conversation_id 与 create_time，消息按记录顺序重建。
    /// 后续 `compress_context` 会把 `current_conversation_id`
    /// 之外的记录视为历史会话进行压缩。
    pub fn from_context_records(
        records: Vec<ContextRecord>,
        current_conversation_id: &str,
    ) -> Self {
        let mut manager = Self::new();
        manager.current_conversation_id = current_conversation_id.to_string();
        manager.entries = records
            .into_iter()
            .filter_map(|record| {
                serde_json::from_str::<AiMessage>(&record.content)
                    .ok()
                    .map(|message| ChatEntry {
                        message,
                        conversation_id: record.conversation_id,
                        create_time: record.create_time,
                    })
            })
            .collect();
        manager
    }

    /// 获取当前会话 ID
    pub fn current_conversation_id(&self) -> &str {
        &self.current_conversation_id
    }

    /// 获取消息列表
    pub fn chat_record_list(&self) -> Vec<&AiMessage> {
        self.entries.iter().map(|e| &e.message).collect()
    }

    /// 获取上下文记录列表（按需序列化）
    pub fn context_record_list(&self) -> Vec<ContextRecord> {
        self.entries.iter().map(Self::entry_to_record).collect()
    }

    /// 获取上下文记录数量
    pub fn context_record_count(&self) -> usize {
        self.entries.len()
    }

    /// 设置压缩器
    pub fn set_compressor(&mut self, compressor: Box<dyn ContextCompressor>) {
        self.compressor = compressor;
    }

    /// 设置是否启用多模态图片理解
    pub fn set_vision_enabled(&mut self, vision_enabled: bool) {
        self.vision_enabled = vision_enabled;
    }

    /// 记录最近一次模型调用的真实输入 token 数（prompt_tokens）
    pub fn set_last_call_input_token(&mut self, input_token: i64) {
        self.last_call_input_token = Some(input_token);
    }

    /// 记录最近一次模型调用响应上报的实际模型编码（自动选型时为网关路由结果）
    pub fn set_last_call_model(&mut self, model: &str) {
        self.last_call_model = Some(model.to_string());
    }

    // ─── 消息添加 ────────────────────────────────────────────

    /// 添加用户文本消息 (开始新会话)
    pub fn add_user_message(&mut self, content: &str) {
        self.start_new_conversation();
        self.add_user_message_to_current(content);
    }

    /// 添加带附件的用户消息 (开始新会话)
    pub fn add_user_message_with_files(
        &mut self,
        content: &str,
        files: &[AgentUploadFile],
    ) {
        self.start_new_conversation();

        if files.is_empty() {
            self.add_user_message_to_current(content);
            return;
        }

        let items = self.build_user_message_items(content, files);
        let msg = AiMessage::UserList(crate::entity::UserMessageList {
            role: "user".into(),
            content: items,
        });
        self.add_message(msg, true);
    }

    /// 添加用户消息到当前会话 (不新建会话)
    pub fn add_user_message_to_current(&mut self, content: &str) {
        let msg = AiMessage::user(content);
        self.add_message(msg, false);
    }

    /// 添加带附件的用户消息到当前会话 (不新建会话)
    ///
    /// 用于 ReAct 循环运行中追加发送的用户消息：插入当前会话上下文，
    /// 不像 `add_user_message_with_files` 那样开启新会话分组。
    pub fn add_user_message_with_files_to_current(
        &mut self,
        content: &str,
        files: &[AgentUploadFile],
    ) {
        if files.is_empty() {
            self.add_user_message_to_current(content);
            return;
        }

        let items = self.build_user_message_items(content, files);
        let msg = AiMessage::UserList(crate::entity::UserMessageList {
            role: "user".into(),
            content: items,
        });
        self.add_message(msg, false);
    }

    /// 添加助手回复
    pub fn add_assistant_message(&mut self, content: &str, reasoning_content: Option<&str>) {
        let msg = AiMessage::Assistant(crate::entity::AssistantMessage {
            role: "assistant".into(),
            content: content.to_string(),
            reasoning_content: reasoning_content.map(|s| s.to_string()),
        });
        self.add_message(msg, false);
    }

    /// 添加助手工具调用请求
    pub fn add_assistant_tool_call_message(
        &mut self,
        content: &str,
        tool_calls: Vec<crate::entity::ToolCall>,
        reasoning_content: Option<&str>,
    ) {
        let msg = AiMessage::Tools(crate::entity::ToolsMessage {
            role: "assistant".into(),
            content: content.to_string(),
            reasoning_content: reasoning_content.map(|s| s.to_string()),
            tool_calls,
        });
        self.add_message(msg, false);
    }

    /// 添加工具执行结果
    pub fn add_tool_result_message(
        &mut self,
        tool_call_id: &str,
        content: &str,
        name: Option<&str>,
    ) {
        let msg = AiMessage::ToolResult(crate::entity::ToolResultMessage {
            role: "tool".into(),
            name: name.map(|s| s.to_string()),
            tool_call_id: tool_call_id.to_string(),
            content: content.to_string(),
        });
        self.add_message(msg, false);
    }

    /// 添加工具图片结果（多模态用户消息，供视觉模型消费）
    ///
    /// `images` 接受 base64 串或完整 URL/data URL；base64 统一按 PNG 包装为 data URL
    pub fn add_tool_result_images(&mut self, tool_name: &str, images: &[String]) {
        if images.is_empty() {
            return;
        }
        if !self.vision_enabled {
            let msg = AiMessage::user(format!(
                "工具 {} 返回了 {} 张图片，[图片内容已省略：当前模型不支持多模态图片理解]",
                tool_name,
                images.len()
            ));
            self.add_message(msg, false);
            return;
        }
        let mut items = vec![UserMessageItem::Text {
            text: format!("以下是工具 {} 返回的图片内容", tool_name),
        }];
        for image in images {
            let url = normalize_image_url(image);
            if url.is_empty() {
                continue;
            }
            items.push(UserMessageItem::Image {
                image_url: UserMessageImageUrl { url },
            });
        }
        if items.len() <= 1 {
            return;
        }
        let msg = AiMessage::UserList(crate::entity::UserMessageList {
            role: "user".into(),
            content: items,
        });
        self.add_message(msg, false);
    }

    // ─── 上下文管理 ──────────────────────────────────────────

    /// 压缩上下文（ReAct 循环结束后调用；当前会话同样受总长度预算约束，
    /// 超限时由压缩器按尾部优先截断最旧交互块，仅保底最近若干块）
    pub fn compress_context(&mut self) {
        self.compress_context_with_mode(false);
    }

    /// 循环中压缩上下文（ReAct 循环进行中调用，压缩器可对当前会话较早的
    /// 工具执行记录做摘要/截断）
    pub fn compress_context_in_loop(&mut self) {
        self.compress_context_with_mode(true);
    }

    fn compress_context_with_mode(&mut self, in_loop: bool) {
        let records = self.context_record_list();

        let current_records: Vec<ContextRecord> = records
            .iter()
            .filter(|r| r.conversation_id == self.current_conversation_id)
            .cloned()
            .collect();

        let existing_records: Vec<ContextRecord> = records
            .iter()
            .filter(|r| r.conversation_id != self.current_conversation_id)
            .cloned()
            .collect();

        let request = CompressRequest {
            current_conversation_id: self.current_conversation_id.clone(),
            current_conversation_records: current_records,
            existing_short_memory_records: existing_records,
            in_loop,
            last_call_input_token: self.last_call_input_token,
            last_call_model: self.last_call_model.clone(),
        };

        let result = self.compressor.compress(&request);
        self.entries = result
            .records_to_save
            .into_iter()
            .filter_map(|record| {
                serde_json::from_str::<AiMessage>(&record.content)
                    .ok()
                    .map(|message| ChatEntry {
                        message,
                        conversation_id: record.conversation_id,
                        create_time: record.create_time,
                    })
            })
            .collect();
    }

    /// 截断消息条目到指定长度（用于请求失败时回滚本轮写入的消息）
    pub fn truncate_records(&mut self, len: usize) {
        self.entries.truncate(len);
    }

    /// 深拷贝
    pub fn copy(&self) -> Self {
        Self {
            entries: self.entries.clone(),
            compressor: self.compressor.box_clone(),
            current_conversation_id: self.current_conversation_id.clone(),
            record_sequence: AtomicI64::new(self.record_sequence.load(Ordering::Relaxed)),
            vision_enabled: self.vision_enabled,
            last_call_input_token: self.last_call_input_token,
            last_call_model: self.last_call_model.clone(),
        }
    }

    // ─── 内部方法 ────────────────────────────────────────────

    /// 开始新会话
    fn start_new_conversation(&mut self) {
        self.current_conversation_id = format!("ctx-{}", uuid::Uuid::new_v4());
    }

    /// 添加消息 (内部)
    fn add_message(&mut self, msg: AiMessage, start_new_conversation: bool) {
        if start_new_conversation {
            self.start_new_conversation();
        }

        let timestamp = self.next_timestamp();

        self.entries.push(ChatEntry {
            message: msg,
            conversation_id: self.current_conversation_id.clone(),
            create_time: timestamp,
        });
    }

    /// 生成单调递增的时间戳
    fn next_timestamp(&self) -> DateTime<Utc> {
        let seq = self.record_sequence.fetch_add(1, Ordering::Relaxed);
        let base = Utc::now().timestamp_millis();
        DateTime::<Utc>::from_timestamp_millis(base + seq)
            .unwrap_or_else(Utc::now)
    }

    /// 条目序列化为上下文记录
    fn entry_to_record(entry: &ChatEntry) -> ContextRecord {
        ContextRecord {
            conversation_id: entry.conversation_id.clone(),
            role: entry.message.role().to_string(),
            content: serde_json::to_string(&entry.message).unwrap_or_default(),
            create_time: entry.create_time,
        }
    }

    /// 构建多模态用户消息内容
    fn build_user_message_items(
        &self,
        content: &str,
        files: &[AgentUploadFile],
    ) -> Vec<UserMessageItem> {
        let mut items = Vec::new();

        // 文本内容
        if !content.is_empty() {
            items.push(UserMessageItem::Text {
                text: content.to_string(),
            });
        }

        // 文件附件
        for file in files {
            if let Some(ref url) = file.url {
                // 有 URL 的文件 -> 图片项
                items.push(UserMessageItem::Image {
                    image_url: UserMessageImageUrl { url: url.clone() },
                });
            } else if let Some(ref file_content) = file.content {
                // 有 content 的文件 -> 文本项
                items.push(UserMessageItem::Text {
                    text: format!("[附件内容|{}]\n{}", file.name, file_content),
                });
            }
        }

        items
    }
}

impl Default for ChatContextManager {
    fn default() -> Self {
        Self::new()
    }
}

/// 规范化图片为可发送的 URL：已是 URL/data URL 则原样返回，否则按 PNG base64 包装
fn normalize_image_url(image: &str) -> String {
    let trimmed = image.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.starts_with("data:") || trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("data:image/png;base64,{}", trimmed)
    }
}

/// 消息角色常量
pub mod message_role {
    pub const ROLE_USER: &str = "user";
    pub const ROLE_ASSISTANT: &str = "assistant";
    pub const ROLE_TOOL: &str = "tool";

    /// 标准化角色名
    pub fn normalize_role(role: &str) -> &str {
        match role.to_lowercase().as_str() {
            "thought" => ROLE_ASSISTANT,
            "tool_call" => ROLE_TOOL,
            _ => role,
        }
    }

    pub fn is_ai_role(role: &str) -> bool {
        role.eq_ignore_ascii_case(ROLE_ASSISTANT)
    }

    pub fn is_user_role(role: &str) -> bool {
        role.eq_ignore_ascii_case(ROLE_USER)
    }
}

#[cfg(test)]
#[path = "context_tests.rs"]
mod tests;
