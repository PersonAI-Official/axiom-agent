//! 嵌入模型配置
//!
//! 对应 Java: `config/EmbeddingConfig.java`

use serde::{Deserialize, Serialize};

/// 嵌入模型配置
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EmbeddingConfig {
    /// 模型厂商编码 ("openai" / "server_remote")
    pub vendor: Option<String>,
    /// 模型编码 (如 "text-embedding-3-large")
    pub model_code: Option<String>,
    /// API 密钥 (直连模式)
    pub api_key: Option<String>,
    /// 向量维度 (可选)
    pub dimension: Option<i32>,
    /// 自定义 API 地址 (可选，覆盖厂商默认 URL)
    pub custom_url: Option<String>,
    /// 远程服务 API 密钥 (SERVER_REMOTE 模式下作为登录 token)
    pub remote_server_api_key: Option<String>,
    /// 远程服务客户端 ID (SERVER_REMOTE 模式)
    pub client_id: Option<String>,
    /// 远程服务公钥 (SERVER_REMOTE 模式)
    pub public_key: Option<String>,
}
