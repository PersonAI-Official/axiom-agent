//! 对话模型厂商枚举
//!
//! 对应 Java: `ChatAiModelVendor.java`

/// 对话模型厂商
#[derive(Debug, Clone)]
pub enum ChatAiModelVendor {
    /// OpenAI 标准接口
    OpenAi,
    /// DeepSeek
    DeepSeek,
    /// 豆包 (Doubao / Volcengine Ark)
    Doubao,
    /// 智谱 GLM
    GLM,
    /// Kimi (Moonshot)
    Kimi,
    /// MiniMax
    MiniMax,
    /// 通义千问 (Qwen / Alibaba)
    Qwen,
    /// OpenRouter
    OpenRouter,
    /// 远程服务接口
    ServerRemote,
}

impl ChatAiModelVendor {
    /// 厂商编码
    pub fn code(&self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::DeepSeek => "deepseek",
            Self::Doubao => "doubao",
            Self::GLM => "glm",
            Self::Kimi => "kimi",
            Self::MiniMax => "minimax",
            Self::Qwen => "qwen",
            Self::OpenRouter => "openrouter",
            Self::ServerRemote => "server_remote",
        }
    }

    /// 描述
    pub fn desc(&self) -> &'static str {
        match self {
            Self::OpenAi => "OpenAI标准接口",
            Self::DeepSeek => "DeepSeek",
            Self::Doubao => "豆包(Volcengine Ark)",
            Self::GLM => "智谱GLM",
            Self::Kimi => "Kimi(Moonshot)",
            Self::MiniMax => "MiniMax",
            Self::Qwen => "通义千问(Qwen)",
            Self::OpenRouter => "OpenRouter",
            Self::ServerRemote => "远程服务接口",
        }
    }

    /// 默认 API 地址
    pub fn default_url(&self) -> Option<&'static str> {
        match self {
            Self::DeepSeek => Some("https://api.deepseek.com/v1"),
            Self::Doubao => Some("https://ark.cn-beijing.volces.com/api/v3"),
            Self::GLM => Some("https://open.bigmodel.cn/api/paas/v4"),
            Self::Kimi => Some("https://api.moonshot.cn/v1"),
            Self::MiniMax => Some("https://api.minimax.chat/v1"),
            Self::Qwen => Some("https://dashscope.aliyuncs.com/compatible-mode/v1"),
            Self::OpenRouter => Some("https://openrouter.ai/api/v1"),
            _ => None,
        }
    }

    /// 按 code 查找 (大小写不敏感)
    pub fn get_by_code(code: &str) -> Option<Self> {
        match code.to_lowercase().as_str() {
            "openai" => Some(Self::OpenAi),
            "deepseek" => Some(Self::DeepSeek),
            "doubao" => Some(Self::Doubao),
            "glm" => Some(Self::GLM),
            "kimi" => Some(Self::Kimi),
            "minimax" => Some(Self::MiniMax),
            "qwen" => Some(Self::Qwen),
            "openrouter" => Some(Self::OpenRouter),
            "server_remote" => Some(Self::ServerRemote),
            _ => None,
        }
    }

    /// 是否为 OpenAI 兼容协议厂商
    pub fn is_openai_compatible(&self) -> bool {
        matches!(
            self,
            Self::OpenAi
                | Self::DeepSeek
                | Self::Doubao
                | Self::GLM
                | Self::Kimi
                | Self::MiniMax
                | Self::Qwen
                | Self::OpenRouter
        )
    }
}
