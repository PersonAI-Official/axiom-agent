//! 实体对象 (Persistent Object)
//!
//! 对应数据库表的 PO 结构体，字段使用 snake_case 命名（匹配 SQL 列名）。
//! JSON 序列化使用 camelCase，便于前端交互。

use serde::{Deserialize, Serialize};

// ─── Table 1: ai_agent ───────────────────────────────────────

/// 智能体基础信息 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiAgentPo {
    pub id: String,
    pub name: String,
    pub role_name: String,
    pub description: Option<String>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

// ─── Table 2: ai_agent_config ────────────────────────────────

/// 智能体配置 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiAgentConfigPo {
    pub id: String,
    pub agent_id: String,
    pub config_key: String,
    pub config_value: Option<String>,
    pub config_desc: Option<String>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

// ─── Table 3: ai_agent_relation ──────────────────────────────

/// 智能体关系 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiAgentRelationPo {
    pub id: String,
    pub source_agent_id: String,
    pub target_agent_id: String,
    pub create_time: Option<String>,
}

// ─── Table 4: a2a_agent_info ─────────────────────────────────

/// A2A 智能体信息 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct A2aAgentInfoPo {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub skills: Option<String>,
    pub source_type: String,
    pub agent_card_url: Option<String>,
    pub chat_url: Option<String>,
    pub api_key: Option<String>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

// ─── Table 5: raw_memory ─────────────────────────────────────

/// 原始记忆 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawMemoryPo {
    pub id: String,
    pub agent_id: String,
    pub upload_file_content: Option<String>,
    pub role: String,
    pub content: Option<String>,
    pub agent_type: String,
    pub conversation_id: Option<String>,
    pub input_token: i64,
    pub cached_input_token: i64,
    pub output_token: i64,
    pub is_summary: i64,
    pub sequence_no: i64,
    pub workspace_id: Option<String>,
    pub quest_id: Option<String>,
    pub create_time: Option<String>,
}

// ─── Table 6: short_term_memory ──────────────────────────────

/// 短期记忆 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortTermMemoryPo {
    pub id: String,
    pub agent_id: String,
    pub upload_file_content: Option<String>,
    pub role: String,
    pub content: Option<String>,
    pub agent_type: String,
    pub conversation_id: Option<String>,
    pub parent_conversation_id: Option<String>,
    pub input_token: i32,
    pub cached_input_token: i32,
    pub output_token: i32,
    pub answer_score: Option<f64>,
    pub sequence_no: i32,
    pub workspace_id: Option<String>,
    pub quest_id: Option<String>,
    pub create_time: Option<String>,
}

// ─── Table 7: kg_entities ────────────────────────────────────

/// 知识图谱实体 PO（复合主键: agent_id + id）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KgEntityPo {
    pub id: String,
    pub agent_id: String,
    pub label: String,
    pub description: Option<String>,
    pub r#type: Option<String>,
    pub attributes: Option<String>,
    pub fts_content: Option<String>,
    pub embedding: Option<String>,
    pub source_ref: Option<String>,
    pub valid_from: Option<String>,
    pub valid_to: Option<String>,
    pub deleted_at: Option<String>,
    pub strength: Option<f64>,
    pub access_count: Option<i64>,
    pub last_accessed_at: Option<String>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

// ─── Table 8: kg_entity_content ──────────────────────────────

/// 知识图谱实体内容 PO（复合主键: agent_id + id）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KgEntityContentPo {
    pub id: String,
    pub agent_id: String,
    pub content: Option<String>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

// ─── Table 9: kg_relations ───────────────────────────────────

/// 知识图谱关系 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KgRelationPo {
    pub id: String,
    pub agent_id: String,
    pub source_id: String,
    pub target_id: String,
    pub relation_label: String,
    pub path: Option<String>,
    pub create_time: Option<String>,
}

// ─── Table 10: system_config ─────────────────────────────────

/// 系统配置 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemConfigPo {
    pub id: String,
    pub config_key: String,
    pub config_value: Option<String>,
    pub config_desc: Option<String>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

// ─── Table 11: mutil_work_secret_key ─────────────────────────

/// 多工作密钥 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretKeyPo {
    pub id: String,
    pub agent_id: String,
    pub name: String,
    pub content: String,
    pub description: Option<String>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

// ─── Table 12: sub_agent ─────────────────────────────────────

/// 子智能体 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubAgentPo {
    pub id: String,
    pub r#type: String,
    pub agent_id: String,
    pub sub_agent_name: Option<String>,
    pub sub_agent_role: Option<String>,
    pub sub_agent_description: Option<String>,
    pub chat_url: Option<String>,
    pub agent_card_url: Option<String>,
    pub friend_impression: Option<String>,
    pub skills_content: Option<String>,
    pub tool_categories: Option<String>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

// ─── Table 13: todo_item ─────────────────────────────────────

/// 待办事项 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoItemPo {
    pub id: String,
    pub agent_id: String,
    pub title: String,
    pub description: Option<String>,
    #[serde(default = "default_todo_status")]
    pub status: String,
    pub sort_order: i32,
    pub workspace_id: Option<String>,
    pub quest_id: Option<String>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

fn default_todo_status() -> String {
    "pending".to_string()
}

// ─── Table 14: schedule_task ─────────────────────────────────

/// 定时任务 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleTaskPo {
    pub id: String,
    pub agent_id: String,
    pub name: String,
    pub description: Option<String>,
    pub cron_expression: String,
    pub task_content: Option<String>,
    pub workspace_id: Option<String>,
    pub quest_id: Option<String>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

// ─── Table 15: skill ─────────────────────────────────────────

/// 技能 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillPo {
    pub id: String,
    pub agent_id: String,
    pub name: String,
    pub description: Option<String>,
    pub content: Option<String>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

// ─── Table 16: skill_resource ────────────────────────────────

/// 技能资源 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillResourcePo {
    pub id: String,
    pub skill_id: String,
    pub name: String,
    pub r#type: i32,
    pub content: Option<String>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

// ─── Table 17: channel ───────────────────────────────────────

/// 多通道 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelPo {
    pub id: String,
    pub agent_id: String,
    pub name: String,
    pub r#type: String,
    pub description: Option<String>,
    pub config: Option<String>,
    pub enabled: i32,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

// ─── Table 18: workspace_info ────────────────────────────────

/// 工作空间信息 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceInfoPo {
    pub id: String,
    pub agent_id: String,
    pub name: String,
    pub absolute_path: Option<String>,
    pub create_time: Option<String>,
}

// ─── Table 19: quest_info ────────────────────────────────────

/// 任务信息 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuestInfoPo {
    pub id: String,
    pub workspace_id: String,
    pub name: String,
    pub create_time: Option<String>,
}

// ─── Table 20: event_record ──────────────────────────────────

/// 事件记录 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventRecordPo {
    pub id: String,
    pub agent_id: String,
    pub event_type: String,
    pub agent_type: String,
    pub conversation_id: Option<String>,
    pub agent_phase: Option<String>,
    pub visibility: Option<String>,
    pub payload: Option<String>,
    pub sequence_no: i64,
    pub workspace_id: Option<String>,
    pub quest_id: Option<String>,
    pub create_time: Option<String>,
}

// ─── Table 21: entities_vec (vec0 虚拟表) ───────────────────

/// 实体向量 PO（vec0 虚拟表）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntitiesVecPo {
    /// 格式: "agentId:entityId"
    pub id: String,
    /// JSON 数组格式的向量数据
    pub embedding: String,
}

// ─── Table 22: skill_vec (vec0 虚拟表) ──────────────────────

/// 技能向量 PO（vec0 虚拟表）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillVecPo {
    pub id: String,
    /// JSON 数组格式的向量数据
    pub embedding: String,
}

// ─── Table 23: mcp_server ────────────────────────────────────

/// MCP Server 配置 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerPo {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub transport_type: String,
    pub command: Option<String>,
    pub args_json: Option<String>,
    pub env_json: Option<String>,
    pub url: Option<String>,
    pub headers_json: Option<String>,
    pub enabled: i32,
    pub oauth_enabled: i32,
    pub timeout_secs: i32,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

// ─── Table 24: code_graph_files ──────────────────────────────

/// 代码知识图谱文件索引 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeGraphFilePo {
    pub id: String,
    pub workspace_id: String,
    pub file_path: String,
    pub language: Option<String>,
    pub content_hash: Option<String>,
    pub mtime: Option<i64>,
    pub symbol_count: Option<i64>,
    pub status: Option<String>,
    pub error_msg: Option<String>,
    pub indexed_at: Option<String>,
    pub updated_at: Option<String>,
}

// ─── Table 25: code_graph_symbols ────────────────────────────

/// 代码知识图谱符号节点 PO
///
/// id 为确定性哈希（sha256(workspace_id:file_path:qualified_name:symbol_type) 前 32 位 hex），
/// 由调用方（crab-codegraph）生成，保证增量重解析后 id 稳定。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeGraphSymbolPo {
    pub id: String,
    pub workspace_id: String,
    pub file_id: String,
    pub file_path: String,
    pub symbol_type: String,
    pub name: String,
    pub qualified_name: String,
    pub start_line: i64,
    pub end_line: i64,
    pub start_col: Option<i64>,
    pub end_col: Option<i64>,
    pub signature: Option<String>,
    pub doc: Option<String>,
    pub fts_content: Option<String>,
    pub embedding: Option<String>,
    pub updated_at: Option<String>,
}

// ─── Table 26: code_graph_refs ───────────────────────────────

/// 代码知识图谱关系边 PO
///
/// id 为确定性哈希（sha256(workspace_id:source_symbol_id:ref_type:target_name:line) 前 32 位 hex），
/// 由调用方（crab-codegraph）生成，避免重复索引产生重复边。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeGraphRefPo {
    pub id: String,
    pub workspace_id: String,
    pub source_symbol_id: String,
    pub target_symbol_id: Option<String>,
    pub target_name: String,
    pub ref_type: String,
    pub file_path: String,
    pub line: i64,
    pub col: Option<i64>,
    pub updated_at: Option<String>,
}

// ─── Table 27: ops_server ────────────────────────────────────

/// 运维服务器资产 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsServerPo {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: i64,
    pub username: String,
    pub auth_type: String,
    pub secret_key_id: Option<String>,
    pub distro: String,
    pub tags: String,
    pub location: String,
    pub status: String,
    pub last_connected_at: Option<String>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

// ─── Table 28: ops_server_metric ─────────────────────────────

/// 运维服务器指标采样 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsServerMetricPo {
    pub id: String,
    pub server_id: String,
    pub cpu: f64,
    pub memory: f64,
    pub disk: f64,
    pub net_in: f64,
    pub net_out: f64,
    pub load_avg: String,
    pub create_time: Option<String>,
}

// ─── Table 29: ops_alert ─────────────────────────────────────

/// 运维告警 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsAlertPo {
    pub id: String,
    pub server_id: String,
    pub level: String,
    pub message: String,
    pub resolved: i64,
    pub analyze_status: String,
    pub analysis: Option<String>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

// ─── Table 30: ops_chat_session ──────────────────────────────

/// 运维会话绑定 PO（id 与 quest_info.id 一致）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsChatSessionPo {
    pub id: String,
    pub title: String,
    pub server_ids: String,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

// ─── Table 31: ops_audit_log ─────────────────────────────────

/// 运维审计日志 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsAuditLogPo {
    pub id: String,
    pub session_id: Option<String>,
    pub server_id: String,
    pub server_name: String,
    pub operator: String,
    pub intent: String,
    pub explanation: Option<String>,
    pub command: String,
    pub risk: String,
    pub status: String,
    pub output: Option<String>,
    pub exit_code: Option<i64>,
    pub duration: i64,
    pub confirmed_by: Option<String>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

// ─── 向量检索结果 ────────────────────────────────────────────

/// 向量检索结果
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VectorSearchResult {
    pub id: String,
    pub distance: f64,
}
