//! 短期记忆整理配置

/// 短期记忆整理配置
///
/// 对应 Java: `ShortTermMemoryOrganizer.Config`
#[derive(Debug, Clone)]
pub struct ShortTermMemoryConfig {
    /// 短期记忆总内容长度上限（估算 token 数，见 [`estimate_tokens`]）；
    /// 应配置为低于所接模型的实际上下文窗口
    pub max_short_term_content_length: usize,
    /// 至少保留的最近交互块数量
    pub min_recent_original_record_count: usize,
    /// 完整保留的最近会话数量
    pub keep_recent_session_count: usize,
    /// 会话数达到5时，移除工具/思考记录的历史会话数量
    pub remove_tool_and_think_session_count_when_five: usize,
    /// 会话数达到8时，移除工具/思考记录的历史会话数量
    pub remove_tool_and_think_session_count_when_eight: usize,
    /// 工具结果和思考记录的最大保留长度：
    /// - 历史会话辅助记录超出时按字符截断（`...(truncated)` 后缀）；
    /// - 循环内摘要将其作为「结果要点」的上限（在 `[循环摘要]` 记录中）。
    pub max_tool_result_and_think_length: usize,
    /// ReAct 循环中当前会话内容长度上限（token 数）；判断时优先使用最近一次模型调用的
    /// 真实 prompt_tokens（含系统提示词与工具定义开销），无真实值时回退到内容估算
    /// （见 [`estimate_tokens`]）。超过后将较早交互块中的工具执行记录**摘要**为
    /// 「工具「X」返回：要点」形式的简短记录
    /// （见 [`crate::util::short_term_memory_organizer::compressor`]）
    pub max_in_loop_content_length: usize,
    /// 是否启用超窗会话的 LLM 摘要层
    ///
    /// 开启后，超出 `keep_recent_session_count` 的最旧历史会话在规则压缩淘汰前，
    /// 按交互块（一次问答含全部工具执行）生成一条摘要记录替代原记录，
    /// 保住语义主干；摘要失败时静默降级为原规则压缩路径。
    pub summary_enabled: bool,
    /// 摘要正文的最大字数
    pub summary_max_length: usize,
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
            summary_enabled: false,
            summary_max_length: 400,
        }
    }
}

/// 估算文本的 token 数（D4：不引入 tiktoken 等重依赖的分段启发式）
///
/// - CJK 字符（汉字、日文假名、韩文音节、CJK 标点、全角符号）按 **1 token/字** 计
///   （主流分词器中文 1 字≈1 token，取保守上界）；
/// - 其余字符（ASCII 英文/数字/符号等）按约 **0.3 token/字** 计（英文约 3~4 字 1 token）。
///
/// 返回值为上限预算用的近似值，精确用量以厂商返回的 usage 为准。
pub fn estimate_tokens(text: &str) -> usize {
    let mut cjk = 0usize;
    let mut other = 0usize;
    for ch in text.chars() {
        if is_cjk_char(ch) {
            cjk += 1;
        } else {
            other += 1;
        }
    }
    cjk + (other * 3).div_ceil(10)
}

/// 判断字符是否属于 CJK 区间（汉字 / 假名 / 韩文音节 / CJK 标点 / 全角符号）
fn is_cjk_char(ch: char) -> bool {
    matches!(ch as u32,
        0x3000..=0x303F   // CJK 标点
        | 0x3040..=0x30FF // 平/片假名
        | 0x3400..=0x4DBF // CJK 扩展 A
        | 0x4E00..=0x9FFF // CJK 统一表意文字
        | 0xAC00..=0xD7AF // 韩文音节
        | 0xF900..=0xFAFF // CJK 兼容表意文字
        | 0xFF00..=0xFFEF // 全角/半角形式
        | 0x20000..=0x2A6DF // CJK 扩展 B
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimate_tokens_empty() {
        assert_eq!(estimate_tokens(""), 0);
    }

    #[test]
    fn estimate_tokens_cjk_counts_one_per_char() {
        // 11 个 CJK 字 + 5 个 ASCII（token）→ 11 + ceil(5*0.3) = 13
        assert_eq!(estimate_tokens("中文场景每个汉字约一个token"), 13);
        assert_eq!(estimate_tokens("你好世界"), 4);
    }

    #[test]
    fn estimate_tokens_ascii_cheaper_than_chars() {
        let text = "a".repeat(100);
        let estimated = estimate_tokens(&text);
        assert_eq!(estimated, 30, "纯 ASCII 约 0.3 token/字");
        assert!(estimated < text.chars().count());
    }

    #[test]
    fn estimate_tokens_mixed_cjk_and_ascii() {
        // 4 个汉字 + 20 个 ASCII → 4 + ceil(20*0.3)=6 → 10
        let text = format!("你好世界{}", "x".repeat(20));
        assert_eq!(estimate_tokens(&text), 10);
    }

    #[test]
    fn estimate_tokens_fullwidth_and_kana_are_cjk() {
        assert_eq!(estimate_tokens("，。！"), 3, "CJK 标点按 1 token/字");
        assert_eq!(estimate_tokens("テスト"), 3, "假名按 1 token/字");
        assert_eq!(estimate_tokens("ＡＢＣ"), 3, "全角字母按 1 token/字");
    }
}
