use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// MCP Server 连接配置
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerConfig {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub transport: McpTransportConfig,
    pub timeout_secs: u64,
}

/// 传输方式配置
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum McpTransportConfig {
    /// 本地子进程，通过标准输入输出通信
    Stdio {
        command: String,
        args: Vec<String>,
        env: HashMap<String, String>,
    },
    /// 远程 Streamable HTTP 服务
    Http {
        url: String,
        headers: HashMap<String, String>,
        /// 是否启用 OAuth 授权
        #[serde(default)]
        oauth: bool,
    },
}
