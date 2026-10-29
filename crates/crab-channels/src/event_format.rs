//! AGUI 事件 -> 渠道文案格式化
//!
//! 将 AI 引擎产生的 [`AguiEvent`] 渲染为适合 IM 渠道展示的文本：
//!
//! - [`EventRenderer`]: 累积式 markdown 渲染器，供支持消息编辑/流式更新的
//!   渠道（飞书卡片、企微 stream）使用，内容随事件增长，渠道节流刷新。
//! - [`MilestoneFormatter`]: 里程碑式纯文本格式化器，供只能发新消息的
//!   渠道（微信）使用，每个工具调用/子智能体切换产生一条短消息。
//!
//! 可见性为 [`EventVisibility::Hidden`] 的事件不下发到渠道。

use std::collections::{HashMap, HashSet};

use crab_chatagent::{AguiEvent, EventVisibility};
use crab_chatagent::protocol::SubAgentRef;

/// 工具结果摘要最大长度
const TOOL_RESULT_MAX: usize = 300;
/// 里程碑消息中工具结果摘要最大长度
const MILESTONE_RESULT_MAX: usize = 100;

/// 截断字符串（按字符数安全截断）
fn truncate(s: &str, max: usize) -> String {
    let trimmed = s.trim();
    if trimmed.chars().count() <= max {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(max).collect();
    out.push_str("...");
    out
}

/// 判断事件是否应对渠道隐藏
fn is_hidden(event: &AguiEvent) -> bool {
    matches!(event.visibility(), Some(EventVisibility::Hidden))
}

// ─── 累积式 markdown 渲染器 ──────────────────────────────────

/// 累积式 markdown 渲染器
///
/// 按事件顺序累积完整 markdown 内容，渠道定时取 [`Self::content`] 快照刷新。
pub struct EventRenderer {
    /// 累积的 markdown 内容
    content: String,
    /// 思考块是否未结束
    reasoning_open: bool,
    /// tool_call_id -> 工具名
    tool_names: HashMap<String, String>,
    /// 已收到流式增量的 message_id（避免 Content 与 Chunk 重复追加）
    streamed_messages: HashSet<String>,
    /// 当前子智能体调用标识（None 表示主智能体）
    current_sub: Option<String>,
}

impl EventRenderer {
    pub fn new() -> Self {
        Self {
            content: String::new(),
            reasoning_open: false,
            tool_names: HashMap::new(),
            streamed_messages: HashSet::new(),
            current_sub: None,
        }
    }

    /// 处理一个 AGUI 事件，返回累积内容是否有变化
    pub fn on_event(&mut self, event: &AguiEvent) -> bool {
        if is_hidden(event) {
            return false;
        }

        match event {
            AguiEvent::ReasoningStart { sub_agent, .. } => {
                self.sync_sub_agent(sub_agent);
                self.content.push_str("\n💭 **思考**\n\n");
                self.reasoning_open = true;
                true
            }
            AguiEvent::ReasoningMessageChunk {
                sub_agent, delta, ..
            } => {
                self.sync_sub_agent(sub_agent);
                if !self.reasoning_open {
                    self.content.push_str("\n💭 **思考**\n\n");
                    self.reasoning_open = true;
                }
                self.content.push_str(delta);
                true
            }
            AguiEvent::ReasoningEnd { .. } => {
                if self.reasoning_open {
                    self.reasoning_open = false;
                    self.content.push_str("\n\n");
                    return true;
                }
                false
            }
            AguiEvent::TextMessageChunk {
                sub_agent,
                message_id,
                delta,
                ..
            } => {
                self.sync_sub_agent(sub_agent);
                self.close_reasoning();
                self.streamed_messages.insert(message_id.clone());
                self.content.push_str(delta);
                true
            }
            AguiEvent::TextMessageContent {
                sub_agent,
                message_id,
                content,
                ..
            } => {
                // 该消息已通过 Chunk 流式追加过，跳过避免重复
                if self.streamed_messages.contains(message_id) {
                    return false;
                }
                self.sync_sub_agent(sub_agent);
                self.close_reasoning();
                self.content.push_str(content);
                true
            }
            AguiEvent::ToolCallStart {
                sub_agent,
                tool_call_id,
                tool_call_name,
                ..
            } => {
                self.sync_sub_agent(sub_agent);
                self.close_reasoning();
                self.tool_names
                    .insert(tool_call_id.clone(), tool_call_name.clone());
                self.content
                    .push_str(&format!("\n\n🔧 **调用工具** `{tool_call_name}`\n"));
                true
            }
            AguiEvent::ToolCallEnd {
                sub_agent,
                tool_call_id,
                result,
                success,
                ..
            } => {
                self.sync_sub_agent(sub_agent);
                self.close_reasoning();
                let name = self
                    .tool_names
                    .get(tool_call_id)
                    .cloned()
                    .unwrap_or_else(|| "工具".to_string());
                let icon = if *success { "✅" } else { "❌" };
                let status = if *success { "完成" } else { "失败" };
                let summary = truncate(result, TOOL_RESULT_MAX);
                if summary.is_empty() {
                    self.content
                        .push_str(&format!("\n{icon} **{name} 执行{status}**\n"));
                } else {
                    self.content.push_str(&format!(
                        "\n{icon} **{name} 执行{status}**\n\n```\n{summary}\n```\n"
                    ));
                }
                true
            }
            AguiEvent::RunError { message, .. } => {
                self.close_reasoning();
                self.content
                    .push_str(&format!("\n\n❌ **运行出错**：{message}\n"));
                true
            }
            AguiEvent::Custom { name, value, .. } => {
                if name == "TOOL_PERMISSION_REQUEST" {
                    let tool_name = value
                        .get("toolName")
                        .and_then(|v| v.as_str())
                        .unwrap_or("未知工具");
                    self.content.push_str(&format!(
                        "\n\n⚠️ 工具 `{tool_name}` 需要权限确认，请在桌面端处理\n"
                    ));
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    /// 当前累积的完整 markdown 内容
    pub fn content(&self) -> String {
        self.content.trim().to_string()
    }

    /// 内容是否为空
    pub fn is_empty(&self) -> bool {
        self.content.trim().is_empty()
    }

    /// 结束未闭合的思考块
    fn close_reasoning(&mut self) {
        if self.reasoning_open {
            self.reasoning_open = false;
            self.content.push_str("\n\n");
        }
    }

    /// 子智能体切换时插入分节标题
    fn sync_sub_agent(&mut self, sub_agent: &Option<SubAgentRef>) {
        let invocation = sub_agent.as_ref().map(|sa| sa.invocation_id.clone());
        if invocation == self.current_sub {
            return;
        }
        self.close_reasoning();
        match &sub_agent {
            Some(sa) => {
                self.content.push_str(&format!(
                    "\n\n---\n\n**🤖 子智能体「{}」**\n\n",
                    sa.sub_agent_name
                ));
            }
            None => {
                // 从子智能体返回主智能体时才提示，开头不输出
                if self.current_sub.is_some() {
                    self.content.push_str("\n\n---\n\n**🤖 主智能体**\n\n");
                }
            }
        }
        self.current_sub = invocation;
    }
}

impl Default for EventRenderer {
    fn default() -> Self {
        Self::new()
    }
}

// ─── 里程碑式纯文本格式化器 ──────────────────────────────────

/// 里程碑式纯文本格式化器
///
/// 为不支持消息编辑的渠道（微信）产生简短的进度消息；
/// 同时累积思考内容，供最终回复附带思考摘要。
pub struct MilestoneFormatter {
    /// tool_call_id -> 工具名
    tool_names: HashMap<String, String>,
    /// 当前子智能体调用标识
    current_sub: Option<String>,
    /// 当前子智能体名称前缀
    sub_prefix: String,
    /// 累积的思考内容
    reasoning: String,
}

impl MilestoneFormatter {
    pub fn new() -> Self {
        Self {
            tool_names: HashMap::new(),
            current_sub: None,
            sub_prefix: String::new(),
            reasoning: String::new(),
        }
    }

    /// 处理一个 AGUI 事件，需要立即发给用户时返回消息文本
    pub fn on_event(&mut self, event: &AguiEvent) -> Option<String> {
        if is_hidden(event) {
            return None;
        }

        match event {
            AguiEvent::ReasoningMessageChunk { delta, .. } => {
                self.reasoning.push_str(delta);
                None
            }
            AguiEvent::ToolCallStart {
                sub_agent,
                tool_call_id,
                tool_call_name,
                ..
            } => {
                let mut prefix = self.sync_sub_agent(sub_agent);
                self.tool_names
                    .insert(tool_call_id.clone(), tool_call_name.clone());
                prefix.push_str(&format!("🔧 调用工具：{tool_call_name}"));
                Some(prefix)
            }
            AguiEvent::ToolCallEnd {
                tool_call_id,
                result,
                success,
                ..
            } => {
                let name = self
                    .tool_names
                    .get(tool_call_id)
                    .cloned()
                    .unwrap_or_else(|| "工具".to_string());
                let icon = if *success { "✅" } else { "❌" };
                let status = if *success { "完成" } else { "失败" };
                let summary = truncate(result, MILESTONE_RESULT_MAX);
                let msg = if summary.is_empty() {
                    format!("{}{icon} {name} 执行{status}", self.sub_prefix)
                } else {
                    format!(
                        "{}{icon} {name} 执行{status}：{summary}",
                        self.sub_prefix
                    )
                };
                Some(msg)
            }
            AguiEvent::RunError { message, .. } => {
                Some(format!("❌ 运行出错：{message}"))
            }
            AguiEvent::Custom { name, value, .. } => {
                if name == "TOOL_PERMISSION_REQUEST" {
                    let tool_name = value
                        .get("toolName")
                        .and_then(|v| v.as_str())
                        .unwrap_or("未知工具");
                    return Some(format!(
                        "⚠️ 工具 {tool_name} 需要权限确认，请在桌面端处理"
                    ));
                }
                None
            }
            _ => None,
        }
    }

    /// 思考内容摘要（无思考内容时返回 None）
    pub fn thinking_summary(&self, max: usize) -> Option<String> {
        let trimmed = self.reasoning.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(truncate(trimmed, max))
        }
    }

    /// 子智能体切换，返回需要插入的前缀文本
    fn sync_sub_agent(&mut self, sub_agent: &Option<SubAgentRef>) -> String {
        let invocation = sub_agent.as_ref().map(|sa| sa.invocation_id.clone());
        if invocation == self.current_sub {
            return String::new();
        }
        self.current_sub = invocation;
        match sub_agent {
            Some(sa) => {
                self.sub_prefix = format!("【{}】", sa.sub_agent_name);
                format!("🤖 进入子智能体「{}」\n", sa.sub_agent_name)
            }
            None => {
                self.sub_prefix = String::new();
                "🤖 返回主智能体\n".to_string()
            }
        }
    }
}

impl Default for MilestoneFormatter {
    fn default() -> Self {
        Self::new()
    }
}

/// 按最大长度拆分长消息（按字符边界安全拆分）
pub fn split_message(text: &str, max: usize) -> Vec<String> {
    if text.chars().count() <= max {
        return vec![text.to_string()];
    }
    let mut parts = Vec::new();
    let mut current = String::new();
    for c in text.chars() {
        if current.chars().count() >= max {
            parts.push(std::mem::take(&mut current));
        }
        current.push(c);
    }
    if !current.is_empty() {
        parts.push(current);
    }
    parts
}

/// 最终回复拼装：思考摘要段（受渠道通用开关控制） + 最终答案
///
/// **渠道通用层**：判定的输入由 [`crate::ChannelDisplayConfig::summary_enabled`] 给出，
/// 具体渠道（今天 weixin）只消费结果。
///
/// - `show_thinking_summary == false`（**默认**）⇒ 只发最终答案，`💭 思考摘要：` 段完全不出现；
/// - `true` ⇒ 与开关引入前的行为**完全一致**（`💭 思考摘要：\n{摘要}\n\n{正文}`）；
/// - 无论开关如何，**正文逐字不变**（`reply.trim()`；空回复回退 `（无回复）`）。
pub fn compose_final_reply(
    reply: &str,
    summary: Option<&str>,
    show_thinking_summary: bool,
) -> String {
    let mut final_msg = String::new();
    if show_thinking_summary {
        if let Some(summary) = summary {
            final_msg.push_str("💭 思考摘要：\n");
            final_msg.push_str(summary);
            final_msg.push_str("\n\n");
        }
    }
    final_msg.push_str(if reply.trim().is_empty() {
        "（无回复）"
    } else {
        reply.trim()
    });
    final_msg
}

/// 该里程碑文本是否属于「工具调用进度」类
///
/// 只认微信侧实际外发的两种进度形态（**按标记包含判断**，因为文本前面可能拼了
/// 子智能体前缀/子智能体切换行，例如 `【巡检】✅ xxx 执行完成：…`、
/// `🤖 进入子智能体「巡检」\n🔧 调用工具：xxx`）：
/// - `🔧 调用工具：{工具名}`
/// - `✅ {工具名} 执行完成[：结果]`
///
/// **刻意不包含** `❌ {工具名} 执行失败：…` 与 `⚠️ 工具 … 需要权限确认…`：
/// 它们是**告警**而非进度，用户需要看到 —— 「展示工具调用过程」关闭时也照发。
pub fn is_tool_progress_message(text: &str) -> bool {
    text.contains("🔧 调用工具：") || (text.contains("✅ ") && text.contains(" 执行完成"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crab_chatagent::AgentPhase;

    // ─── 最终回复组装（渠道通用） ─────────────────────────────

    /// ① 默认关闭（`false`）：回复**不含** `💭 思考摘要` 段
    #[test]
    fn compose_final_reply_hides_summary_when_switch_off() {
        let out = compose_final_reply("最终答案", Some("我思考了一会儿"), false);
        assert_eq!(out, "最终答案");
        assert!(!out.contains("💭"), "关闭时不得出现思考摘要段: {out}");
        assert!(!out.contains("思考摘要"));
    }

    /// ② 开启：与开关引入前的行为**完全一致**（摘要 + 空行 + 正文）
    #[test]
    fn compose_final_reply_matches_legacy_behavior_when_switch_on() {
        assert_eq!(
            compose_final_reply("最终答案", Some("我思考了一会儿"), true),
            "💭 思考摘要：\n我思考了一会儿\n\n最终答案"
        );
        // 无思考内容时不额外插空段（与旧行为一致）
        assert_eq!(compose_final_reply("最终答案", None, true), "最终答案");
    }

    /// ⑤ 关闭时正文**逐字不变**（多行/含空白/空回复回退都不受影响）
    #[test]
    fn compose_final_reply_keeps_body_verbatim_when_switch_off() {
        let body = "第一行\n第二行  带空格\n\n第四行";
        assert_eq!(compose_final_reply(body, Some("思考"), false), body.trim());
        assert_eq!(compose_final_reply("   ", Some("思考"), false), "（无回复）");
        // 开启时与旧行为一致：摘要照发，正文为空才回退「（无回复）」
        assert_eq!(
            compose_final_reply("   ", Some("思考"), true),
            "💭 思考摘要：\n思考\n\n（无回复）"
        );
        // 只有摘要段消失，其余字节完全一致
        let with_summary = compose_final_reply(body, Some("思考"), true);
        assert!(with_summary.ends_with(&compose_final_reply(body, None, true)));
    }

    /// ③ 开关翻转后**下一轮回复**即按新值（同一正文，两次取值只差摘要段）
    #[test]
    fn switch_flip_applies_to_next_reply() {
        let body = "最终答案";
        let off = compose_final_reply(body, Some("思考"), false);
        let on = compose_final_reply(body, Some("思考"), true);
        assert_eq!(off, body);
        assert!(on.starts_with("💭 思考摘要："));
        assert!(on.ends_with(body), "正文必须逐字保留: {on}");
        assert_eq!(compose_final_reply(body, Some("思考"), false), off);
    }

    /// 工具进度判定：只认 🔧/✅（含子智能体前缀/拼接形态）；❌/⚠️/🤖 一律不算
    #[test]
    fn tool_progress_predicate_covers_progress_only() {
        for text in [
            "🔧 调用工具：getCurrentTime",
            "🤖 进入子智能体「巡检」\n🔧 调用工具：getCurrentTime",
            "✅ getCurrentTime 执行完成：[getCurrentTime] 当前时间：2026-10-21 17:06:07",
            "【巡检】✅ getCurrentTime 执行完成：ok",
            // 无结果摘要的收尾形态（`执行完成` 后无冒号）
            "✅ getCurrentTime 执行完成",
        ] {
            assert!(is_tool_progress_message(text), "应判为工具进度: {text}");
        }
        for text in [
            "❌ localRunCommand 执行失败：权限不足",
            "【巡检】❌ localRunCommand 执行失败：权限不足",
            "❌ 运行出错：boom",
            "⚠️ 工具 localRunCommand 需要权限确认，请在桌面端处理",
            "🤖 进入子智能体「巡检」\n",
            "🤖 返回主智能体\n",
            "💭 思考摘要：\n思考\n",
            "普通回复文本",
        ] {
            assert!(!is_tool_progress_message(text), "不应判为工具进度: {text}");
        }
    }

    fn meta() -> (
        String,
        String,
        chrono::DateTime<chrono::Utc>,
        AgentPhase,
        EventVisibility,
        Option<SubAgentRef>,
    ) {
        (
            "conv-1".to_string(),
            "main".to_string(),
            chrono::Utc::now(),
            AgentPhase::Output,
            EventVisibility::Show,
            None,
        )
    }

    fn reasoning_chunk(delta: &str) -> AguiEvent {
        let (c, a, t, _p, v, s) = meta();
        AguiEvent::ReasoningMessageChunk {
            conversation_id: c,
            agent_id: a,
            timestamp: t,
            phase: AgentPhase::Thinking,
            visibility: v,
            sub_agent: s,
            message_id: "m1".to_string(),
            delta: delta.to_string(),
        }
    }

    fn text_chunk(message_id: &str, delta: &str) -> AguiEvent {
        let (c, a, t, p, v, s) = meta();
        AguiEvent::TextMessageChunk {
            conversation_id: c,
            agent_id: a,
            timestamp: t,
            phase: p,
            visibility: v,
            sub_agent: s,
            message_id: message_id.to_string(),
            role: "assistant".to_string(),
            delta: delta.to_string(),
        }
    }

    #[test]
    fn test_renderer_reasoning_then_text() {
        let mut r = EventRenderer::new();
        assert!(r.on_event(&reasoning_chunk("让我想想")));
        assert!(r.on_event(&text_chunk("m2", "你好")));
        let content = r.content();
        assert!(content.contains("💭 **思考**"));
        assert!(content.contains("让我想想"));
        assert!(content.contains("你好"));
    }

    #[test]
    fn test_renderer_skips_content_after_chunk() {
        let mut r = EventRenderer::new();
        r.on_event(&text_chunk("m1", "流式内容"));
        let (c, a, t, p, v, s) = meta();
        let content_event = AguiEvent::TextMessageContent {
            conversation_id: c,
            agent_id: a,
            timestamp: t,
            phase: p,
            visibility: v,
            sub_agent: s,
            message_id: "m1".to_string(),
            content: "流式内容".to_string(),
        };
        // 同一 message_id 已流式追加过，Content 不再重复
        assert!(!r.on_event(&content_event));
        assert_eq!(r.content().matches("流式内容").count(), 1);
    }

    #[test]
    fn test_renderer_tool_call() {
        let mut r = EventRenderer::new();
        let (c, a, t, _p, v, s) = meta();
        r.on_event(&AguiEvent::ToolCallStart {
            conversation_id: c.clone(),
            agent_id: a.clone(),
            timestamp: t,
            phase: AgentPhase::ToolExecution,
            visibility: v.clone(),
            sub_agent: s.clone(),
            tool_call_id: "tc1".to_string(),
            tool_call_name: "localRunCommand".to_string(),
            tool_args: serde_json::json!({}),
        });
        r.on_event(&AguiEvent::ToolCallEnd {
            conversation_id: c,
            agent_id: a,
            timestamp: t,
            phase: AgentPhase::ToolExecution,
            visibility: v,
            sub_agent: s,
            tool_call_id: "tc1".to_string(),
            result: "ok".to_string(),
            success: true,
        });
        let content = r.content();
        assert!(content.contains("🔧 **调用工具** `localRunCommand`"));
        assert!(content.contains("✅ **localRunCommand 执行完成**"));
        assert!(content.contains("ok"));
    }

    #[test]
    fn test_renderer_hidden_event_skipped() {
        let mut r = EventRenderer::new();
        let (c, a, t, p, _v, s) = meta();
        let hidden = AguiEvent::TextMessageChunk {
            conversation_id: c,
            agent_id: a,
            timestamp: t,
            phase: p,
            visibility: EventVisibility::Hidden,
            sub_agent: s,
            message_id: "m1".to_string(),
            role: "assistant".to_string(),
            delta: "秘密".to_string(),
        };
        assert!(!r.on_event(&hidden));
        assert!(r.is_empty());
    }

    #[test]
    fn test_renderer_sub_agent_section() {
        let mut r = EventRenderer::new();
        let sub = SubAgentRef::new("sub-1", "研究助手");
        let (c, a, t, p, v, _) = meta();
        let chunk = AguiEvent::TextMessageChunk {
            conversation_id: c,
            agent_id: a,
            timestamp: t,
            phase: p,
            visibility: v,
            sub_agent: Some(sub),
            message_id: "m1".to_string(),
            role: "assistant".to_string(),
            delta: "子智能体回复".to_string(),
        };
        r.on_event(&chunk);
        let content = r.content();
        assert!(content.contains("子智能体「研究助手」"));
        assert!(content.contains("子智能体回复"));
    }

    #[test]
    fn test_milestone_formatter() {
        let mut f = MilestoneFormatter::new();
        assert!(f.on_event(&reasoning_chunk("思考一下")).is_none());
        let (c, a, t, _p, v, s) = meta();
        let msg = f.on_event(&AguiEvent::ToolCallStart {
            conversation_id: c,
            agent_id: a,
            timestamp: t,
            phase: AgentPhase::ToolExecution,
            visibility: v,
            sub_agent: s,
            tool_call_id: "tc1".to_string(),
            tool_call_name: "readFile".to_string(),
            tool_args: serde_json::json!({}),
        });
        assert_eq!(msg.as_deref(), Some("🔧 调用工具：readFile"));
        assert_eq!(f.thinking_summary(100).as_deref(), Some("思考一下"));
    }

    #[test]
    fn test_split_message() {
        let parts = split_message("一二三四五六七", 3);
        assert_eq!(parts, vec!["一二三", "四五六", "七"]);
        assert_eq!(split_message("短", 10), vec!["短"]);
    }
}
