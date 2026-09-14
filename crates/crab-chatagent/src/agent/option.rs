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

/// 智能体运行配置
///
/// 对应 Java: `ChatAgentOption`
#[derive(Debug, Clone)]
pub struct ChatAgentOption {
    /// ReAct 最大迭代次数
    pub react_max_iterations: usize,
    /// 会话历史窗口原始记录最小值
    pub session_min_ori_window_size: usize,
    /// 会话最大 token 数（估算口径：CJK 1 token/字、ASCII 约 0.3 token/字，
    /// 见 `util::estimate_tokens`；应配置为低于所接模型的实际上下文窗口，
    /// 溢出时引擎还会捕获 context-length 错误做一次压缩重试兜底）
    pub session_max_window_token: usize,
    /// 短期记忆会话个数
    pub session_short_size: usize,
    /// ReAct 循环中上下文最大 token 数（循环内压缩阈值；判断时优先使用最近一次模型调用的
    /// 真实 prompt_tokens——含系统提示词与工具定义开销，无真实值时回退到内容估算，
    /// 估算口径同 session_max_window_token）
    pub react_max_loop_token: usize,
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
}

impl Default for ChatAgentOption {
    fn default() -> Self {
        Self {
            react_max_iterations: 50,
            session_min_ori_window_size: 3,
            session_max_window_token: 200000,
            session_short_size: 12,
            react_max_loop_token: 10000,
            short_term_summary_enabled: false,
            workspace: String::new(),
            data_dir: String::new(),
            agent_id: String::new(),
            agent_base_url: String::new(),
            agent_apikey: String::new(),
            workspace_id: String::new(),
            quest_id: String::new(),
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

    pub fn session_max_window_token(mut self, v: usize) -> Self {
        self.option.session_max_window_token = v;
        self
    }

    pub fn session_short_size(mut self, v: usize) -> Self {
        self.option.session_short_size = v;
        self
    }

    pub fn react_max_loop_token(mut self, v: usize) -> Self {
        self.option.react_max_loop_token = v;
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
