// ─── 子智能体类型 ────────────────────────────────────────────

/// 子智能体类型
///
/// 对应 Java: `SubAgentTypeEnum`
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubAgentTypeEnum {
    Local,
    Virtual,
}

impl SubAgentTypeEnum {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Virtual => "virtual",
        }
    }

    pub fn from_code(code: &str) -> Self {
        match code.trim().to_lowercase().as_str() {
            "virtual" => Self::Virtual,
            _ => Self::Local,
        }
    }
}

// ─── 智能体运行配置 ──────────────────────────────────────────

use std::sync::Arc;

use crate::usage::UsageLevel;
use crate::util::{FixedModelContextWindowResolver, ModelContextWindowResolver};

/// 智能体运行配置
///
/// 对应 Java: `ChatAgentOption`
#[derive(Debug, Clone)]
pub struct ChatAgentOption {
    /// ReAct 最大迭代次数
    pub react_max_iterations: usize,
    /// 会话历史窗口原始记录最小值
    pub session_min_ori_window_size: usize,
    /// 短期记忆会话个数
    pub session_short_size: usize,
    /// 模型上下文窗口解析器（trait 注入：应用层基于网关模型列表 / 本地模型配置实现，
    /// 压缩触发 = 真实上下文窗口 × 80%，见 `ShortTermMemoryConfig::compress_budget`；
    /// 溢出时引擎还会捕获 context-length 错误做一次压缩重试兜底）
    pub context_window_resolver: Arc<dyn ModelContextWindowResolver>,
    /// 是否启用短期记忆 LLM 摘要层（超出 `session_short_size` 的最旧会话在规则压缩
    /// 淘汰前按交互块生成摘要记录替代；默认关闭）
    pub short_term_summary_enabled: bool,
    /// 工作空间路径
    pub workspace: String,
    /// 数据根目录
    pub data_dir: String,
    /// 智能体 ID
    pub agent_id: String,
    /// 智能体基础 URL
    pub agent_base_url: String,
    /// 智能体 API Key
    pub agent_apikey: String,
    /// 工作空间 ID
    pub workspace_id: String,
    /// 任务 ID
    pub quest_id: String,
    /// 使用等级（system_config 的 usageLevel）：与工具分类裁剪、后台引擎门控同源，
    /// 驱动提示词层按等级注入能力说明并裁剪点名工具（缺省回退初级）
    pub usage_level: UsageLevel,
}

impl Default for ChatAgentOption {
    fn default() -> Self {
        Self {
            react_max_iterations: 50,
            session_min_ori_window_size: 3,
            session_short_size: 12,
            context_window_resolver: Arc::new(FixedModelContextWindowResolver(
                crate::util::FALLBACK_MODEL_CONTEXT_WINDOW,
            )),
            short_term_summary_enabled: false,
            workspace: String::new(),
            data_dir: String::new(),
            agent_id: String::new(),
            agent_base_url: String::new(),
            agent_apikey: String::new(),
            workspace_id: String::new(),
            quest_id: String::new(),
            usage_level: UsageLevel::default(),
        }
    }
}

/// 智能体运行配置构建器
pub struct ChatAgentOptionBuilder {
    option: ChatAgentOption,
}

impl ChatAgentOptionBuilder {
    pub fn new() -> Self {
        Self {
            option: ChatAgentOption::default(),
        }
    }

    pub fn react_max_iterations(mut self, v: usize) -> Self {
        self.option.react_max_iterations = v;
        self
    }

    pub fn session_min_ori_window_size(mut self, v: usize) -> Self {
        self.option.session_min_ori_window_size = v;
        self
    }

    pub fn session_short_size(mut self, v: usize) -> Self {
        self.option.session_short_size = v;
        self
    }

    pub fn context_window_resolver(
        mut self,
        v: Arc<dyn ModelContextWindowResolver>,
    ) -> Self {
        self.option.context_window_resolver = v;
        self
    }

    pub fn short_term_summary_enabled(mut self, v: bool) -> Self {
        self.option.short_term_summary_enabled = v;
        self
    }

    pub fn workspace(mut self, v: impl Into<String>) -> Self {
        self.option.workspace = v.into();
        self
    }

    pub fn data_dir(mut self, v: impl Into<String>) -> Self {
        self.option.data_dir = v.into();
        self
    }

    pub fn agent_id(mut self, v: impl Into<String>) -> Self {
        self.option.agent_id = v.into();
        self
    }

    pub fn agent_base_url(mut self, v: impl Into<String>) -> Self {
        self.option.agent_base_url = v.into();
        self
    }

    pub fn agent_apikey(mut self, v: impl Into<String>) -> Self {
        self.option.agent_apikey = v.into();
        self
    }

    pub fn workspace_id(mut self, v: impl Into<String>) -> Self {
        self.option.workspace_id = v.into();
        self
    }

    pub fn quest_id(mut self, v: impl Into<String>) -> Self {
        self.option.quest_id = v.into();
        self
    }

    pub fn usage_level(mut self, v: UsageLevel) -> Self {
        self.option.usage_level = v;
        self
    }

    pub fn build(self) -> Result<ChatAgentOption, String> {
        if self.option.workspace.is_empty() {
            return Err("workspace 不能为空".to_string());
        }
        if self.option.agent_id.is_empty() {
            return Err("agent_id 不能为空".to_string());
        }
        if self.option.agent_base_url.is_empty() {
            return Err("agent_base_url 不能为空".to_string());
        }
        if self.option.agent_apikey.is_empty() {
            return Err("agent_apikey 不能为空".to_string());
        }
        Ok(self.option)
    }
}

impl Default for ChatAgentOptionBuilder {
    fn default() -> Self {
        Self::new()
    }
}
