use thiserror::Error;

#[derive(Debug, Error)]
pub enum McpError {
    #[error("MCP 服务器连接失败: {0}")]
    Connect(String),

    #[error("MCP 服务器未连接: {0}")]
    NotConnected(String),

    #[error("MCP 工具列表获取失败: {0}")]
    ListTools(String),

    #[error("MCP 工具调用失败: {0}")]
    CallTool(String),

    #[error("MCP 调用超时({0}秒)")]
    Timeout(u64),

    #[error("MCP 配置无效: {0}")]
    InvalidConfig(String),

    #[error("MCP 服务器需要 OAuth 授权: {0}")]
    AuthorizationRequired(String),
}
