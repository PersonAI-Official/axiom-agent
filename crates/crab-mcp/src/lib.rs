//! # crab-mcp
//!
//! MCP (Model Context Protocol) 客户端运行时。
//!
//! 作为 MCP Client 连接外部 MCP Server（stdio 本地子进程 / Streamable HTTP 远程服务），
//! 维护连接池并向上层提供工具发现与工具调用能力。

mod config;
mod error;
mod runtime;

pub use config::{McpServerConfig, McpTransportConfig};
pub use error::McpError;
pub use runtime::{
    McpConnectedServerMeta, McpEventHandler, McpRuntime, McpRuntimeConfig, McpToolInfo,
};
