//! MCP 处理器模块
//!
//! 提供 MCP (Model Context Protocol) 外部服务器的工具发现与调用能力。
//! 由上层模块（src-tauri）提供具体实现并注入。

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// MCP Server 元信息
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerMeta {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
}

/// MCP 工具元信息
#[derive(Debug, Clone)]
pub struct McpToolMeta {
    /// 远端原始工具名
    pub name: String,
    pub description: Option<String>,
    /// MCP inputSchema（JSON Schema object）
    pub input_schema: Value,
}

/// MCP 处理器
///
/// 列表方法读取连接缓存，为同步方法（供同步的工具分类构建使用）；
/// 工具调用为异步方法。
#[async_trait::async_trait]
pub trait McpHandler: Send + Sync {
    /// 列出当前已连接的 MCP Server
    fn list_connected_servers(&self) -> Vec<McpServerMeta>;

    /// 列出指定 Server 的工具（连接时拉取并缓存）
    fn list_server_tools(&self, server_id: &str) -> Vec<McpToolMeta>;

    /// 调用远端工具，返回文本结果
    async fn call_tool(
        &self,
        server_id: &str,
        tool_name: &str,
        arguments: Value,
    ) -> Result<String, String>;
}
