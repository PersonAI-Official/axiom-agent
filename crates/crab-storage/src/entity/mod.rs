//! 实体对象 (Persistent Object)
//!
//! 对应数据库表的 PO 结构体，字段使用 snake_case 命名（匹配 SQL 列名）。
//! JSON 序列化使用 camelCase，便于前端交互。

use serde::{Deserialize, Serialize};

// ─── Table 5: raw_memory ─────────────────────────────────────

/// 原始记忆 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawMemoryPo {
    pub id: String,
    pub agent_id: String,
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
    pub role: String,
    pub content: Option<String>,
    pub agent_type: String,
    pub conversation_id: Option<String>,
    pub parent_conversation_id: Option<String>,
    pub input_token: i32,
    pub cached_input_token: i32,
    pub output_token: i32,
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
    pub tool_categories: Option<String>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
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
    /// SSH 凭证（密码或私钥明文，按 auth_type 解释；对外返回前须置空脱敏）
    pub credential: Option<String>,
    pub distro: String,
    pub tags: String,
    pub location: String,
    pub status: String,
    pub last_connected_at: Option<String>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
    /// 通知渠道 ID 列表（JSON 数组字符串，空表示继承全局配置）
    pub notify_channel_ids: String,
    /// 所属分组 ID（空表示未分组）
    pub group_id: String,
    /// 环境标签（dev / staging / prod / unknown）
    pub env: String,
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
    /// 恢复时间（SLA / MTTR 统计依赖）
    pub resolved_at: Option<String>,
}

// ─── Table 30: ops_chat_session ──────────────────────────────

/// 运维会话绑定 PO（id 与 quest_info.id 一致）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsChatSessionPo {
    pub id: String,
    pub title: String,
    pub server_ids: String,
    /// 是否已归档（列表默认隐藏，双击归档/恢复）
    pub archived: bool,
    /// 是否收藏（收藏会话置顶）
    pub is_favorite: bool,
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

// ─── skill / skill_resource ─────────────────────────────────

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

// ─── Sprint 1: 通知通道 ──────────────────────────────────────

/// 通知渠道 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsNotifyChannelPo {
    pub id: String,
    pub name: String,
    pub channel_type: String,
    pub config: Option<String>,
    pub enabled: bool,
    pub rate_limit_per_min: i64,
    pub silent_periods: Option<String>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

/// 通知记录 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsNotifyLogPo {
    pub id: String,
    pub alert_id: Option<String>,
    pub channel_id: String,
    pub channel_type: String,
    pub level: String,
    pub status: String,
    pub error: Option<String>,
    pub send_time: Option<String>,
}

// ─── Sprint 2: 指标聚合 / 预测 / 分组 ─────────────────────────

/// 指标小时级聚合 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsMetricHourlyPo {
    pub id: String,
    pub server_id: String,
    pub metric: String,
    pub hour: String,
    pub avg: f64,
    pub min: f64,
    pub max: f64,
    pub p95: f64,
    pub sample_count: i64,
    pub create_time: Option<String>,
}

/// 指标日级聚合 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsMetricDailyPo {
    pub id: String,
    pub server_id: String,
    pub metric: String,
    pub day: String,
    pub avg: f64,
    pub min: f64,
    pub max: f64,
    pub p95: f64,
    pub sample_count: i64,
    pub create_time: Option<String>,
}

/// 预测结果 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsPredictionResultPo {
    pub id: String,
    pub server_id: String,
    pub metric: String,
    pub predicted_at: Option<String>,
    pub trend: String,
    pub forecast_days: Option<f64>,
    pub confidence: f64,
    pub detail: Option<String>,
    pub create_time: Option<String>,
}

/// 服务器分组 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsServerGroupPo {
    pub id: String,
    pub name: String,
    pub parent_id: String,
    pub env: String,
    pub sort: i64,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

/// 动态分组规则 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsDynamicGroupRulePo {
    pub id: String,
    pub group_id: String,
    pub rule_json: String,
    pub last_match_count: i64,
    pub last_match_at: Option<String>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

// ─── Sprint 3: 文件版本 / 报表 / 状态日志 ────────────────────

/// 文件版本记录 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsFileVersionPo {
    pub id: String,
    pub server_id: String,
    pub file_path: String,
    pub version: i64,
    pub snapshot_id: String,
    pub size: i64,
    pub checksum: String,
    pub message: String,
    pub created_by: String,
    pub created_at: Option<String>,
}

/// 文件快照内容 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsFileSnapshotPo {
    pub id: String,
    pub server_id: String,
    pub file_path: String,
    /// 文件内容（二进制，BLOB 存储）
    pub content: Vec<u8>,
    pub size: i64,
    pub checksum: String,
    pub created_at: Option<String>,
}

/// 报表 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsReportPo {
    pub id: String,
    pub r#type: String,
    pub period_start: String,
    pub period_end: String,
    pub data_json: Option<String>,
    pub created_at: Option<String>,
}

/// 服务器状态变更日志 PO（SLA 依赖）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsServerStatusLogPo {
    pub id: String,
    pub server_id: String,
    pub from_status: String,
    pub to_status: String,
    pub change_time: Option<String>,
}
