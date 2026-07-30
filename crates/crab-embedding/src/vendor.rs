//! 嵌入模型厂商枚举
//!
//! 对应 Java: `vendor/EmbeddingVendor.java`

/// 嵌入模型厂商
#[derive(Debug, Clone)]
pub enum EmbeddingVendor {
    /// OpenAI 标准嵌入接口
    OpenAi,
    /// 远程服务嵌入接口
    ServerRemote,
}

impl EmbeddingVendor {
    /// 厂商编码
    pub fn code(&self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::ServerRemote => "server_remote",
        }
    }

    /// 描述
    pub fn desc(&self) -> &'static str {
        match self {
            Self::OpenAi => "OpenAI标准嵌入接口",
            Self::ServerRemote => "远程服务嵌入接口",
        }
    }

    /// 嵌入 API 地址
    pub fn embedding_url(&self) -> Option<&'static str> {
        match self {
            Self::OpenAi => Some("https://api.openai.com/v1/embeddings"),
            Self::ServerRemote => None,
        }
    }

    /// 默认模型
    pub fn default_model(&self) -> Option<&'static str> {
        match self {
            Self::OpenAi => Some("text-embedding-3-large"),
            Self::ServerRemote => None,
        }
    }

    /// 按 code 查找 (大小写不敏感)
    pub fn get_by_code(code: &str) -> Option<Self> {
        match code.to_lowercase().as_str() {
            "openai" => Some(Self::OpenAi),
            "server_remote" => Some(Self::ServerRemote),
            _ => None,
        }
    }
}
