//! 短期记忆整理配置

/// 短期记忆整理配置
///
/// 对应 Java: `ShortTermMemoryOrganizer.Config`
#[derive(Debug, Clone)]
pub struct ShortTermMemoryConfig {
    /// 短期记忆总内容长度上限（字符数，作为 token 上限的近似）
    pub max_short_term_content_length: usize,
    /// 至少保留的最近交互块数量
    pub min_recent_original_record_count: usize,
    /// 完整保留的最近会话数量
    pub keep_recent_session_count: usize,
    /// 会话数达到5时，移除工具/思考记录的历史会话数量
    pub remove_tool_and_think_session_count_when_five: usize,
    /// 会话数达到8时，移除工具/思考记录的历史会话数量
    pub remove_tool_and_think_session_count_when_eight: usize,
    /// 工具结果和思考记录的最大保留长度
    pub max_tool_result_and_think_length: usize,
    /// ReAct 循环中当前会话内容长度上限（字符数，作为 token 上限的近似），
    /// 超过后在循环内截断较早交互块的工具结果/思考
    pub max_in_loop_content_length: usize,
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
        }
    }
}