//! 与前端 front/src/types/index.ts 一一对应的 IPC 数据类型。
//! 所有结构体序列化为 camelCase，前端严格按此契约对接。

use serde::{Deserialize, Serialize};

/// 服务器资产
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Server {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    /// "online" | "offline" | "warning"
    pub status: String,
    pub distro: String,
    pub tags: Vec<String>,
    /// CPU 占比 %
    pub cpu: f64,
    /// 内存占比 %
    pub memory: f64,
    /// 磁盘占比 %
    pub disk: f64,
    pub uptime: String,
    pub location: String,
    pub ip: String,
}

/// 服务/进程快照（来自 metrics 采集的 ps 快照）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceInfo {
    pub name: String,
    /// "running" | "stopped"
    pub status: String,
    pub uptime: String,
}

/// 服务器最近操作（来自 audit_logs）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentOp {
    pub ts: i64,
    pub action: String,
    pub user: String,
}

/// 服务器详情 = Server + services + recentOps
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerDetail {
    #[serde(flatten)]
    pub server: Server,
    pub services: Vec<ServiceInfo>,
    pub recent_ops: Vec<RecentOp>,
}

/// 智能体生成的命令
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatCommand {
    pub text: String,
    /// "readonly" | "low" | "high" | "forbidden"
    pub risk: String,
    pub intent: String,
    pub explanation: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub impact: Option<String>,
}

/// 命令执行结果
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatResult {
    pub output: String,
    pub exit_code: i32,
    /// 耗时 ms
    pub duration: i64,
    /// "success" | "failed" | "blocked" | "pending"
    pub status: String,
}

/// 对话消息
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessage {
    pub id: String,
    /// "user" | "agent"
    pub role: String,
    pub content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<ChatCommand>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<ChatResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending: Option<bool>,
    pub ts: i64,
}

/// 会话
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSession {
    pub id: String,
    pub title: String,
    pub server_ids: Vec<String>,
    pub messages: Vec<ChatMessage>,
    pub updated_at: i64,
}

/// 审计记录
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditLog {
    pub id: String,
    pub ts: i64,
    pub user: String,
    pub server: String,
    pub command: String,
    pub risk: String,
    pub status: String,
    pub duration: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
}

/// 告警
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Alert {
    pub id: String,
    pub ts: i64,
    /// "critical" | "warning" | "info"
    pub level: String,
    pub server: String,
    pub message: String,
}

/// 监控序列点
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetricPoint {
    /// HH:MM
    pub t: String,
    pub cpu: f64,
    pub memory: f64,
    pub net: f64,
}

/// 应用设置
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub llm_base_url: String,
    pub llm_api_key: String,
    pub llm_model: String,
    pub exec_timeout_secs: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            llm_base_url: "https://api.openai.com/v1".to_string(),
            llm_api_key: String::new(),
            llm_model: "gpt-4o-mini".to_string(),
            exec_timeout_secs: 30,
        }
    }
}

/// 新增服务器入参
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddServerInput {
    pub name: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub location: Option<String>,
}

/// SSH 连通性测试结果
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestConnResult {
    pub ok: bool,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub distro: Option<String>,
}

/// chat-event 事件负载
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatEvent {
    pub session_id: String,
    pub message: ChatMessage,
}
