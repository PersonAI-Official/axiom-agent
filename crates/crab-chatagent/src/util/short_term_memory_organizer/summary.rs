//! 超窗会话的 LLM 摘要层
//!
//! 规则压缩（删除/截断/整块丢弃）会丢掉被淘汰会话的语义主干；开启摘要层后，
//! 超窗会话在淘汰前按**交互块**（一次问答含全部工具执行）生成一条摘要记录替代原记录。
//!
//! 设计约束：
//! - 仅异步持久化路径（`agent::ChatAgent::compress_short_term_memory_async`）调用，
//!   文本仅在持久化摘要中使用；ReAct 循环内的实时压缩（同步 `ContextCompressor`）
//!   不做 LLM 摘要——那里采用规则摘要（见 `compressor.rs::summarize_current_session_in_loop`），
//!   避免在对话主链路上引入额外的模型往返；
//! - 摘要失败静默降级：该会话回退到原规则压缩路径，不阻塞、不留脏数据；
//! - debug 构建沿用 chatLog 落盘注入（与 `dialogue_summary` 同口径）。

use crab_chatmodel::entity::AiMessage;
use crab_chatmodel::ChatAiModelConfig;

use super::config::ShortTermMemoryConfig;
use super::record::{CompressibleRecord, ShortMemorySaveDto};
use crate::util::dialogue_summary::send_middle_text;

/// 摘要记录 content 前缀（区别于普通 assistant 文本，供恢复/排查识别）
pub(crate) const SUMMARY_CONTENT_PREFIX: &str = "[历史摘要] ";

/// 摘要系统提示
const SUMMARY_SYSTEM_PROMPT: &str =
    "你是一个交互过程凝练助手。你的任务是把「用户提问 + 助手多次工具调用 + 最终回答」的完整交互过程，压缩成一条紧凑、结构完整、脱离上下文仍可读的中文摘要。";

/// 摘要用户提示模板（`{max_len}`：摘要字数上限；`{conversation}`：渲染后的交互片段）
const SUMMARY_USER_PROMPT_TEMPLATE: &str = r#"任务:将下面一段完整的「用户提问 + 助手工具调用」交互过程,凝练为一段摘要。

要求:
1) 中文,仅输出摘要正文:不要标题、不要序号、不要多段、不要"摘要:"前缀;
2) 长度不超过 {max_len} 字;
3) 必须覆盖四类信息,并沿用原文中「信息类型」标签标注:
   - 用户意图:本次提问要解决的问题;
   - 工具执行:助手调用了哪些工具(列出工具名),各工具获取/产出了什么关键结果(数据、事实、文件、结论);
   - 最终结论:助手最终答复的要点;
   - 未决事项:待办、悬而未决的问题(如有);
4) 工具结果是关键信息载体,必须反映在摘要中;但对大段 JSON、列表、代码等机械输出,只概括其意义,不照抄原文;
5) 强制执行指代消解:将"它/该方案/那边/这些"等代词替换为具体实体名,确保摘要脱离交互上下文依然清晰;
6) 强制执行时间归一化:将"昨天/下周/刚才"等相对时间换算为绝对日期(YYYY-MM-DD),参考交互片段中记录的时间戳换算;
7) 忽略寒暄、确认语等与任务无关的内容。

交互片段:
{conversation}"#;

/// 渲染到提示词前，单条记录的最大字符数（长工具结果先规则截断，避免整段原文喂给摘要模型）
const MAX_RECORD_CHARS_IN_PROMPT: usize = 500;

/// 将交互块渲染为提示词片段
///
/// 块内记录按 role 渲染：
/// - user → `[user] 提问`
/// - assistant 工具调用（`AiMessage::Tools`） → `[assistant:tool] 调用「工具名」`
/// - tool → `[tool] 工具返回:结果要点`
/// - assistant 文本 → `[assistant] 最终回答`
///
/// 普通助理式中间文本（`[assistant:think]`）一并保留，保证工具执行上下文完整。
pub(crate) fn render_block_to_text(block: &[CompressibleRecord]) -> String {
    let mut lines: Vec<String> = Vec::new();
    for record in block {
        let text: String = record
            .content
            .chars()
            .take(MAX_RECORD_CHARS_IN_PROMPT)
            .collect();
        if text.is_empty() {
            continue;
        }
        let line = match record.role.to_ascii_lowercase().as_str() {
            "user" => format!("[user] {}", text),
            "tool" => format!("[tool] 工具返回:{}", text),
            "assistant" if is_tool_call(record) => {
                let name = tool_name_of(record).unwrap_or_else(|| "未知工具".to_string());
                format!("[assistant:tool] 调用「{}」,内容:{}", name, text)
            }
            _ => format!("[assistant] {}", text),
        };
        lines.push(line);
    }
    lines.join("\n")
}

/// 判断记录是否为工具调用/工具结果（辅助记录）
fn is_tool_call(record: &CompressibleRecord) -> bool {
    if record.role.eq_ignore_ascii_case("tool") {
        return true;
    }
    if record.role.eq_ignore_ascii_case("assistant") {
        if let Some(AiMessage::Tools(_)) = &record.original_message {
            return true;
        }
        if !record.content.is_empty()
            && record.content.starts_with("{\"")
            && record.content.contains("\"tool_calls\"")
        {
            return true;
        }
    }
    false
}

/// 提取工具的调用名（仅对工具调用记录有效）
fn tool_name_of(record: &CompressibleRecord) -> Option<String> {
    if let Some(AiMessage::Tools(t)) = &record.original_message {
        return t.tool_calls.first().map(|call| call.function.name.clone());
    }
    None
}

/// 清洗摘要输出：去换行、去多余空白、限长
pub(crate) fn normalize_summary_text(content: &str, max_len: usize) -> String {
    let cleaned: String = content.split_whitespace().collect::<Vec<_>>().join(" ");
    cleaned
        .chars()
        .take(max_len)
        .collect::<String>()
        .trim()
        .to_string()
}

/// 为一个交互块生成摘要记录
///
/// 返回 `Ok(SummaryRecord)` 或 `Err(消息)`；调用方对 Err 块回退到原规则压缩路径。
pub(crate) async fn summarize_block(
    config: &ShortTermMemoryConfig,
    model_config: &ChatAiModelConfig,
    agent_name: &str,
    conversation_id: &str,
    block: &[CompressibleRecord],
    chat_log_dir: Option<&str>,
) -> Result<ShortMemorySaveDto, String> {
    if block.is_empty() {
        return Err("空交互块，跳过摘要".to_string());
    }

    let conversation_text = render_block_to_text(block);
    let prompt = SUMMARY_USER_PROMPT_TEMPLATE
        .replace("{max_len}", &config.summary_max_length.to_string())
        .replace("{conversation}", &conversation_text);

    let summary = send_middle_text(
        model_config,
        agent_name,
        SUMMARY_SYSTEM_PROMPT,
        &prompt,
        &format!("summary-{}", conversation_id),
        chat_log_dir,
    )
    .await?;

    let summary = normalize_summary_text(&summary, config.summary_max_length);
    if summary.is_empty() {
        return Err("摘要为空".to_string());
    }

    // 时间/序号取块内最大值：摘要块在恢复排序时落在该会话原位置之后
    let max_time = block.iter().map(|r| r.create_time).max().unwrap_or(0);
    let max_seq = block.iter().map(|r| r.sequence_no).max().unwrap_or(0);
    let agent_type = block
        .iter()
        .find(|r| !r.agent_type.is_empty())
        .map(|r| r.agent_type.clone())
        .unwrap_or_default();

    Ok(ShortMemorySaveDto {
        role: "assistant".to_string(),
        content: format!("{}{}", SUMMARY_CONTENT_PREFIX, summary),
        agent_type,
        conversation_id: conversation_id.to_string(),
        input_token: 0,
        output_token: 0,
        create_time: max_time,
        sequence_no: max_seq,
        workspace_id: String::new(),
        quest_id: String::new(),
        upload_file_list: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_record(role: &str, content: &str, seq: i64, time: i64) -> CompressibleRecord {
        CompressibleRecord {
            role: role.to_string(),
            content: content.to_string(),
            agent_type: "main".to_string(),
            conversation_id: "cid".to_string(),
            input_token: 0,
            output_token: 0,
            create_time: time,
            sequence_no: seq,
            workspace_id: String::new(),
            quest_id: String::new(),
            upload_file_list: Vec::new(),
            original_message: None,
            image_dimensions: Vec::new(),
        }
    }

    #[test]
    fn render_block_marks_roles() {
        let block = vec![
            make_record("user", "查一下上海天气", 1, 100),
            make_record("tool", "晴,28度,西南风3级", 2, 102),
            make_record("assistant", "上海今天晴,28度", 3, 103),
        ];
        let text = render_block_to_text(&block);
        assert!(text.contains("[user] 查一下上海天气"));
        assert!(text.contains("[assistant] 上海今天晴,28度"));
        // 无 tool_call 标记时 assistant 归为普通回答；tool 角色行仅当 role 为 tool 才标记
    }

    #[test]
    fn render_block_truncates_long_record() {
        let long = "长".repeat(2000);
        let block = vec![make_record("tool", &long, 1, 100)];
        let text = render_block_to_text(&block);
        // 单条 500 字截断
        assert!(text.chars().count() < 600);
        assert!(text.starts_with("[tool] "));
    }

    #[test]
    fn normalize_summary_joins_lines_and_limits() {
        let input = "第一行摘要\n第二行 细节\r\n第三行";
        let normalized = normalize_summary_text(input, 10);
        assert!(!normalized.contains('\n'));
        assert!(normalized.chars().count() <= 10);
    }

    #[test]
    fn summary_dto_carries_prefix_and_meta() {
        let block = vec![
            make_record("user", "q", 5, 1000),
            make_record("assistant", "探", 6, 1010),
        ];
        // 只验证字段映射逻辑（不真正调用模型）
        let max_time = block.iter().map(|r| r.create_time).max();
        assert_eq!(max_time, Some(1010));
        assert_eq!(
            normalize_summary_text(&format!("{}{}", SUMMARY_CONTENT_PREFIX, "摘要内容"), 100),
            "[历史摘要] 摘要内容"
        );
    }
}
