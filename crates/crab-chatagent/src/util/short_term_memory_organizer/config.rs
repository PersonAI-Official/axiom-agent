//! 短期记忆整理配置

use std::sync::Arc;

/// 模型上下文窗口解析器：按模型编码解析真实上下文窗口（token 数）
///
/// 实现由应用层（src-tauri）注入，通常基于网关模型列表 / 本地模型配置的缓存；
/// 引擎层不直接访问网络或数据库（trait 注入解耦约定）。
pub trait ModelContextWindowResolver: std::fmt::Debug + Send + Sync {
    /// 解析模型上下文窗口；`model_code` 为 None 表示自动选型且尚无响应上报实际模型，
    /// 实现应给出覆盖全部候选的保守值（如候选最小窗口）；无法解析时返回 None
    fn resolve(&self, model_code: Option<&str>) -> Option<usize>;
}

/// 固定窗口解析器：忽略模型编码恒返回同一窗口（测试与缺省兜底用）
#[derive(Debug, Clone, Copy)]
pub struct FixedModelContextWindowResolver(pub usize);

impl ModelContextWindowResolver for FixedModelContextWindowResolver {
    fn resolve(&self, _model_code: Option<&str>) -> Option<usize> {
        Some(self.0)
    }
}

/// 解析器无数据时的兜底上下文窗口（token）：取主流模型的保守下界，
/// 溢出时引擎另有 context-length 错误压缩重试兜底
pub const FALLBACK_MODEL_CONTEXT_WINDOW: usize = 128_000;

/// 默认压缩触发占比：真实用量达到真实上下文窗口的 80% 即触发压缩
pub const DEFAULT_COMPRESS_TRIGGER_RATIO: f64 = 0.8;

/// 短期记忆整理配置
///
/// 对应 Java: `ShortTermMemoryOrganizer.Config`
#[derive(Debug, Clone)]
pub struct ShortTermMemoryConfig {
    /// 模型上下文窗口解析器：压缩预算 = 真实上下文窗口 × `compress_trigger_ratio`；
    /// 模型编码优先取响应实际上报（`CompressRequest.last_call_model`，
    /// 自动选型时为网关路由结果），其次 `requested_model_code`，
    /// 解析失败回退 [`FALLBACK_MODEL_CONTEXT_WINDOW`]
    pub context_window_resolver: Arc<dyn ModelContextWindowResolver>,
    /// 本次运行显式请求的模型编码（自动选型为 None）
    pub requested_model_code: Option<String>,
    /// 压缩触发占比（相对真实上下文窗口，默认 [`DEFAULT_COMPRESS_TRIGGER_RATIO`]）
    pub compress_trigger_ratio: f64,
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
    /// 是否启用超窗会话的 LLM 摘要层
    ///
    /// 开启后，超出 `keep_recent_session_count` 的最旧历史会话在规则压缩淘汰前，
    /// 按交互块（一次问答含全部工具执行）生成一条摘要记录替代原记录，
    /// 保住语义主干；摘要失败时静默降级为原规则压缩路径。
    pub summary_enabled: bool,
    /// 摘要正文的最大字数
    pub summary_max_length: usize,
}

impl ShortTermMemoryConfig {
    /// 计算当前压缩预算（token 数）= 真实上下文窗口 × 触发占比；
    /// 窗口解析失败时回退 [`FALLBACK_MODEL_CONTEXT_WINDOW`]
    pub(crate) fn compress_budget(&self, last_call_model: Option<&str>) -> usize {
        let model = last_call_model.or(self.requested_model_code.as_deref());
        let window = self
            .context_window_resolver
            .resolve(model)
            .unwrap_or(FALLBACK_MODEL_CONTEXT_WINDOW);
        (window as f64 * self.compress_trigger_ratio) as usize
    }
}

impl Default for ShortTermMemoryConfig {
    fn default() -> Self {
        Self {
            context_window_resolver: Arc::new(FixedModelContextWindowResolver(
                FALLBACK_MODEL_CONTEXT_WINDOW,
            )),
            requested_model_code: None,
            compress_trigger_ratio: DEFAULT_COMPRESS_TRIGGER_RATIO,
            min_recent_original_record_count: 3,
            keep_recent_session_count: 3,
            remove_tool_and_think_session_count_when_five: 2,
            remove_tool_and_think_session_count_when_eight: 3,
            max_tool_result_and_think_length: 500,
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
