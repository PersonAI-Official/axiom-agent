//! MCP 服务器配置处理器模块
//!
//! 提供 MCP 服务器配置的增删改查操作，支持 AI 自主管理 MCP 服务器。
//! 由上层模块（src-tauri）提供具体实现并注入。

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

// ─── MCP 服务器配置处理器 ─────────────────────────────────────

/// MCP 服务器配置处理器
///
/// 提供对 MCP 服务器配置的增删改查操作。
/// `save` 合并新增与更新：dto 无 id 时新增（由实现层生成 id），有 id 时更新。
/// 写操作由实现层同步维护 MCP 运行时的连接状态（启用时连接/重连，禁用时断开）。
pub trait McpServerConfigHandler: Send + Sync {
    /// 查询全部 MCP 服务器配置（含连接状态与工具数量）
    fn list(&self) -> Vec<McpServerConfigVo>;

    /// 根据 ID 获取 MCP 服务器配置，未找到时返回 None
    fn get_by_id(&self, id: &str) -> Option<McpServerConfigVo>;

    /// 保存 MCP 服务器配置（无 id 新增，有 id 更新）
    ///
    /// 启用状态下由实现层触发连接/重连，禁用状态下断开连接。
    fn save(&self, dto: McpServerConfigSaveDto) -> Result<McpServerConfigVo, String>;

    /// 删除 MCP 服务器配置（实现层先断开连接再删除）
    fn delete(&self, id: &str) -> Result<(), String>;
}

// ─── DTO / VO ────────────────────────────────────────────────

/// MCP 服务器配置保存 DTO
///
/// `oauth_enabled` 仅对 http 传输有意义；OAuth 授权需用户在 UI 交互完成。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerConfigSaveDto {
    /// 服务器 ID（None 表示新增）
    pub id: Option<String>,
    /// 归属智能体 ID（None 表示全局共享）
    pub agent_id: Option<String>,
    /// 服务器名称
    pub name: String,
    /// 服务器描述
    pub description: Option<String>,
    /// 传输类型：stdio / http
    pub transport_type: String,
    /// 启动命令（stdio 必填）
    pub command: Option<String>,
    /// 命令参数（stdio）
    pub args: Option<Vec<String>>,
    /// 环境变量（stdio）
    pub env: Option<HashMap<String, String>>,
    /// 服务地址（http 必填）
    pub url: Option<String>,
    /// 请求头（http）
    pub headers: Option<HashMap<String, String>>,
    /// 是否启用（新增时默认 true；更新时缺省保持原状态）
    pub enabled: Option<bool>,
    /// 是否启用 OAuth 授权（仅 http 传输；更新时缺省保持原配置）
    pub oauth_enabled: Option<bool>,
    /// 超时时间（秒）
    pub timeout_secs: Option<i32>,
}

/// MCP 服务器配置视图 VO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerConfigVo {
    /// 服务器唯一标识
    pub id: String,
    /// 归属智能体 ID（None 表示全局共享）
    pub agent_id: Option<String>,
    /// 服务器名称
    pub name: String,
    /// 服务器描述
    pub description: Option<String>,
    /// 传输类型：stdio / http
    pub transport_type: String,
    /// 启动命令（stdio）
    pub command: Option<String>,
    /// 命令参数（stdio）
    pub args: Vec<String>,
    /// 环境变量（stdio）
    pub env: HashMap<String, String>,
    /// 服务地址（http）
    pub url: Option<String>,
    /// 请求头（http）
    pub headers: HashMap<String, String>,
    /// 是否启用
    pub enabled: bool,
    /// 是否启用 OAuth 授权（仅 http 传输）
    pub oauth_enabled: bool,
    /// 超时时间（秒）
    pub timeout_secs: i32,
    /// 当前是否已连接
    pub connected: bool,
    /// 已发现的远程工具数量
    pub tool_count: usize,
}
