//! 实体对象 (Persistent Object)
//!
//! 对应数据库表的 PO 结构体，字段使用 snake_case 命名（匹配 SQL 列名）。
//! JSON 序列化使用 camelCase，便于前端交互。

use serde::{Deserialize, Serialize};

// ─── Table: raw_memory ───────────────────────────────────────

/// 原始记忆 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawMemoryPo {
    pub id: String,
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
    pub quest_id: Option<String>,
    pub create_time: Option<String>,
}

// ─── Table: short_term_memory ────────────────────────────────

/// 短期记忆 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortTermMemoryPo {
    pub id: String,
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
    pub quest_id: Option<String>,
    pub create_time: Option<String>,
}

// ─── Table: kg_entities ──────────────────────────────────────

/// 知识图谱实体 PO（主键: id）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KgEntityPo {
    pub id: String,
    pub label: String,
    pub description: Option<String>,
    pub r#type: Option<String>,
    pub attributes: Option<String>,
    pub fts_content: Option<String>,
    pub embedding: Option<String>,
    pub source_ref: Option<String>,
    /// 来源主机资源 ID 列表（逗号分隔；空 = 通用记忆，不绑定具体资源）
    pub server_ids: Option<String>,
    /// 来源会话（quest）ID 列表（逗号分隔；用于溯源与同会话加权）
    pub quest_ids: Option<String>,
    pub valid_from: Option<String>,
    pub valid_to: Option<String>,
    pub deleted_at: Option<String>,
    pub strength: Option<f64>,
    pub access_count: Option<i64>,
    pub last_accessed_at: Option<String>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

// ─── Table: kg_entity_content ────────────────────────────────

/// 知识图谱实体内容 PO（主键: id，外键指向 kg_entities.id）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KgEntityContentPo {
    pub id: String,
    pub content: Option<String>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

// ─── Table: kg_relations ─────────────────────────────────────

/// 知识图谱关系 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KgRelationPo {
    pub id: String,
    pub source_id: String,
    pub target_id: String,
    pub relation_label: String,
    pub path: Option<String>,
    pub create_time: Option<String>,
}

// ─── Table: system_config ────────────────────────────────────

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

// ─── Table: mutil_work_secret_key ────────────────────────────

/// 多工作密钥 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretKeyPo {
    pub id: String,
    pub name: String,
    pub content: String,
    pub description: Option<String>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

// ─── Table: todo_item ────────────────────────────────────────

/// 待办事项 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoItemPo {
    pub id: String,
    pub title: String,
    pub description: Option<String>,
    #[serde(default = "default_todo_status")]
    pub status: String,
    pub sort_order: i32,
    pub quest_id: Option<String>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

fn default_todo_status() -> String {
    "pending".to_string()
}

// ─── Table: schedule_task ────────────────────────────────────

/// 定时任务 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleTaskPo {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub cron_expression: String,
    pub task_content: Option<String>,
    pub quest_id: Option<String>,
    /// 巡检目标类型：server/database（空按 server 处理）
    pub target_type: Option<String>,
    /// 巡检目标ID列表（逗号分隔，空=该类型全部目标）
    pub target_ids: Option<String>,
    /// 任务类型：dialog-对话任务（默认，到点即创建会话并下发指令），script-脚本任务（先执行脚本，输出命中匹配值才触发）
    pub task_type: Option<String>,
    /// 脚本内容（仅脚本任务；触发前在本机执行，输出命中匹配值才下发指令）
    pub script_content: Option<String>,
    /// 脚本输出匹配值（仅脚本任务；脚本执行结果包含该字符串才触发）
    pub match_value: Option<String>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

// ─── Table: skill ────────────────────────────────────────────

/// 技能 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillPo {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub content: Option<String>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

// ─── Table: skill_resource ───────────────────────────────────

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

// ─── Table: channel ──────────────────────────────────────────

/// 多通道 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelPo {
    pub id: String,
    pub name: String,
    pub r#type: String,
    pub description: Option<String>,
    pub config: Option<String>,
    pub enabled: i32,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

// ─── Table: quest_info ───────────────────────────────────────

/// 任务信息 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuestInfoPo {
    pub id: String,
    pub name: String,
    /// 任务类型（如告警分析处理 quest 记为 '告警分析处理'，普通会话为空串）
    pub quest_type: Option<String>,
    /// 会话模型偏好：显式选择的模型编码（remote=远程模型编码 / local=本地高档模型名；None/空 = 自动选择）
    pub model_code: Option<String>,
    /// 会话模型偏好：选中模型类型（`remote` / `local`；None/空 = 自动选择）
    pub model_type: Option<String>,
    pub create_time: Option<String>,
}

// ─── Table: event_record ─────────────────────────────────────

/// 事件记录 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventRecordPo {
    pub id: String,
    pub event_type: String,
    pub agent_type: String,
    pub conversation_id: Option<String>,
    pub agent_phase: Option<String>,
    pub visibility: Option<String>,
    pub payload: Option<String>,
    pub sequence_no: i64,
    pub quest_id: Option<String>,
    pub create_time: Option<String>,
}

// ─── Table: entities_vec (vec0 虚拟表) ──────────────────────

/// 实体向量 PO（vec0 虚拟表）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntitiesVecPo {
    /// 知识图谱实体 ID
    pub id: String,
    /// JSON 数组格式的向量数据
    pub embedding: String,
}

// ─── Table: skill_vec (vec0 虚拟表) ─────────────────────────

/// 技能向量 PO（vec0 虚拟表）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillVecPo {
    pub id: String,
    /// JSON 数组格式的向量数据
    pub embedding: String,
}

// ─── Table: mcp_server ───────────────────────────────────────

/// MCP Server 配置 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerPo {
    pub id: String,
    pub name: String,
    pub raw_config: String,
    pub enabled: i32,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

// ─── Table: script_exec_record ───────────────────────────────

/// 脚本执行记录 PO（仅用于记录展示）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptExecRecordPo {
    pub id: String,
    pub quest_id: String,
    /// 脚本内容
    pub script_content: String,
    /// 脚本说明
    pub script_desc: String,
    /// 风险等级（critical/high/medium/low/safe 或空）
    pub risk_level: String,
    /// 执行状态（running/success/failed/cancelled）
    pub exec_status: String,
    /// 执行权限（ALLOW/ASK）
    pub exec_permission: String,
    /// 失败报错内容
    pub error_content: String,
    /// 取消执行原因
    pub cancel_reason: String,
    pub create_time: Option<String>,
}

// ─── 向量检索结果 ────────────────────────────────────────────

/// 向量检索结果
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VectorSearchResult {
    pub id: String,
    pub distance: f64,
}

// ─── Table: ops_server ───────────────────────────────────────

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
    /// 指标来源模式（ssh / prometheus / mixed）
    pub metric_source: String,
    /// Prometheus 实例标签（空=继承 host:port）
    pub metric_instance: String,
}

// ─── Table: ops_server_metric ────────────────────────────────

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
    /// 磁盘读速率（KB/s）
    pub disk_read: f64,
    /// 磁盘写速率（KB/s）
    pub disk_write: f64,
    /// 网络延迟（ms，ping 目标均值，不可用时为 0）
    pub net_latency: f64,
    /// 网络丢包率（%，不可用/全丢为 100）
    pub net_loss: f64,
    pub load_avg: String,
    /// 系统运行时间（秒）
    pub uptime_seconds: i64,
    /// CPU 核心数
    pub cpu_cores: i64,
    /// 内存总量（MB）
    pub memory_total_mb: f64,
    /// 磁盘总量（MB，根分区）
    pub disk_total_mb: f64,
    #[serde(default)]
    pub physical_memory_mb: f64,
    #[serde(default)]
    pub disks_json: String,

    /// TCP 连接总数
    pub connections: i64,
    /// TCP TIME_WAIT 连接数
    pub tcp_time_wait: i64,
    /// 服务器配置的最大连接数（`ulimit -n`，0 表示不可用）
    pub max_conns: i64,
    /// 系统线程总数（/proc/PID/task 目录计数，0 表示不可用）
    pub thread_count: i64,
    /// 内核线程上限（/proc/sys/kernel/threads-max，0 表示不可用）
    pub max_threads: i64,
    /// 网络最大带宽 KB/s（up 状态物理网卡速率之和，0 表示不可用）
    pub max_bandwidth: f64,
    /// 指标来源（ssh / prometheus / ...）
    #[serde(default = "default_metric_source")]
    pub source: String,
    pub create_time: Option<String>,
}

fn default_metric_source() -> String {
    "ssh".to_string()
}

// ─── Table: ops_alert ────────────────────────────────────────

/// 运维告警 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsAlertPo {
    pub id: String,
    pub server_id: String,
    /// 实体类型：server / datasource / resource（空 = server，兼容存量）
    pub entity_type: String,
    /// 实体 id（空 = 取 server_id；资源告警为 ops_resource.id）
    pub entity_id: String,
    /// 触发规则键（资源告警为 `<metric_key>:<op>`；其余为空）
    pub rule_key: String,
    pub level: String,
    pub message: String,
    pub resolved: i64,
    pub analyze_status: String,
    pub analysis: Option<String>,
    /// 排查会话 quest id（= ops_chat_session.id）：排查被应用重启中断后据此续跑原会话
    pub analyze_quest_id: Option<String>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
    /// 恢复时间（SLA / MTTR 统计依赖）
    pub resolved_at: Option<String>,
}

// ─── Table: ops_chat_session ─────────────────────────────────

/// 运维会话绑定 PO（id 与 quest_info.id 一致）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsChatSessionPo {
    pub id: String,
    pub title: String,
    pub server_ids: String,
    /// 会话绑定的数据源 ID 白名单（逗号分隔，§10.6；空串 = 未绑定）
    pub datasource_ids: String,
    /// 是否已归档（列表默认隐藏，双击归档/恢复）
    pub archived: bool,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

// ─── Table: ops_audit_log ────────────────────────────────────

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

// ─── Table: ops_notify_channel ───────────────────────────────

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

// ─── Table: ops_notify_log ───────────────────────────────────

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

// ─── Table: ops_metric_hourly / ops_metric_daily ─────────────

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

// ─── Table: ops_prediction_result ────────────────────────────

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

// ─── Table: ops_server_group ─────────────────────────────────

/// 服务器分组 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsServerGroupPo {
    pub id: String,
    pub name: String,
    pub parent_id: String,
    pub sort: i64,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

// ─── Table: ops_dynamic_group_rule ───────────────────────────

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

// ─── Table: ops_report ───────────────────────────────────────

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

// ─── Table: ops_alert_report ─────────────────────────────────

/// 告警分析报告与来源告警关联 PO（一份报告汇总多条告警，记录 report_id ↔ alert_id）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsAlertReportPo {
    pub report_id: String,
    pub alert_id: String,
    pub create_time: Option<String>,
}

// ─── Table: ops_server_status_log ────────────────────────────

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

// ─── Table: ops_server_service ───────────────────────────────

/// 运行软件/服务状态基线 PO（采集器周期对比，发现挂掉/异常/频繁变更）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsServerServicePo {
    pub id: String,
    pub server_id: String,
    /// 服务名/容器名（systemd unit，如 nginx.service；容器如 my-app）
    pub name: String,
    /// 安装类型：direct 直接安装 / docker / podman
    pub install_type: String,
    /// running / failed / stopped
    pub status: String,
    /// 原始状态文案（active running / Up 2 hours / Exited (0) ...）
    pub status_text: String,
    /// 绑定的 URL 探测地址（http/https，None = 不探测）
    pub probe_url: Option<String>,
    /// 首次采集发现时间
    pub first_seen_at: Option<String>,
    /// 最近采集发现时间
    pub last_seen_at: Option<String>,
    /// 最近状态变更时间
    pub last_change_at: Option<String>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

// ─── Table: ops_scan_task ────────────────────────────────────

/// 自动扫描任务 PO（§3.2）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsScanTaskPo {
    pub id: String,
    pub name: String,
    /// 目标范围："all" 或逗号分隔 server_id 列表
    pub server_scope: String,
    /// 任务范围类型：server / datasource（§8.1 改造点 3，幂等加列默认 'server'）
    pub scope_type: String,
    /// 启用的规则 id 列表（逗号分隔，空串 = 全部内置规则）
    pub rule_ids: String,
    pub interval_secs: i64,
    /// 每日定点执行时刻（HH:MM，本地时区；None = 按 interval_secs 周期执行）
    pub daily_time: Option<String>,
    pub enabled: i64,
    pub last_run_at: Option<String>,
    /// 最近一次执行结果：ok / partial
    pub last_status: Option<String>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

// ─── Table: ops_finding ──────────────────────────────────────

/// 统一隐患记录 PO（扫描规则命中落库，§3.2）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsFindingPo {
    pub id: String,
    pub server_id: String,
    pub task_id: Option<String>,
    pub rule_id: String,
    /// security / fault / anomaly
    pub category: String,
    /// info / warning / critical
    pub level: String,
    pub title: String,
    pub detail: Option<String>,
    /// 命中证据（规则命令原始输出，截断存储）
    pub evidence: Option<String>,
    /// open / resolved / ignored
    pub status: String,
    pub first_seen: Option<String>,
    pub last_seen: Option<String>,
    pub resolved_at: Option<String>,
}

// ─── Table: ops_datasource ───────────────────────────────────

/// 数据源资产 PO（02-数据库设计 §3.4.18）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsDatasourcePo {
    pub id: String,
    /// 数据源名，如 prod-mysql-01
    pub name: String,
    /// mysql / mariadb / postgresql / sqlite / mssql / redis
    pub db_type: String,
    /// 连接地址（sqlite 类型填文件路径）
    pub host: String,
    /// 端口（sqlite 为 0）
    pub port: i64,
    /// 库名 / 连接参数（sqlite 填文件路径；redis 填 db 序号 0-15）
    pub database: String,
    pub username: String,
    /// password / ssl_client_cert / no_auth
    pub auth_type: String,
    /// 加密后的密码/客户端证书（AES-GCM；对外返回前须置空脱敏）
    pub credential_encrypted: Option<String>,
    /// disabled / prefer / require / verify_ca / verify_full
    pub ssl_mode: String,
    /// 驱动参数 JSON（charset、connectTimeout 等）
    pub driver_params: String,
    pub tags: String,
    pub location: String,
    /// online / warning / offline
    pub status: String,
    pub last_connected_at: Option<String>,
    pub group_id: String,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

// ─── Table: ops_sql_exec_record ──────────────────────────────

/// SQL 执行记录 PO（02-数据库设计 §3.4.19）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsSqlExecRecordPo {
    pub id: String,
    /// 来源会话（可选）
    pub session_id: Option<String>,
    pub datasource_id: String,
    /// 冗余数据源名，便于列表展示
    pub datasource_name: String,
    pub database: String,
    /// agent / agent-auto / agent-cron / user
    pub operator: String,
    /// 实际执行 SQL（截断存储，上限 64KB）
    pub sql_text: String,
    /// select / insert / update / delete / ddl / other（Redis 记 redis_command）
    pub sql_type: String,
    /// safe / low / medium / high / critical（与 ops_audit_log 同语义）
    pub risk: String,
    /// success / failed / blocked / cancelled
    pub status: String,
    /// 影响行数
    pub rows_affected: Option<i64>,
    /// 结果集摘要/错误信息（截断）
    pub output: Option<String>,
    pub duration: i64,
    pub confirmed_by: Option<String>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

// ─── Table: ops_datasource_metric ────────────────────────────

/// 数据源指标采样 PO（02-数据库设计 §3.4.20，七大类指标固定列）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsDatasourceMetricPo {
    pub id: String,
    pub datasource_id: String,
    /// 1 连通 / 0 失败（探测失败时其余字段为 0）
    pub connected: i64,
    /// 探测延迟 ms（首个轻量查询耗时）
    pub latency_ms: f64,
    // ── ① 连接与会话 ──
    /// 当前连接数
    pub active_conns: i64,
    /// 连接上限
    pub max_conns: i64,
    /// 连接使用率 % = active_conns / max_conns
    pub conn_used_pct: f64,
    /// 历史最大使用连接数
    pub max_used_conns: i64,
    /// 活跃会话/正在执行数
    pub threads_running: i64,
    /// 总会话数
    pub threads_connected: i64,
    /// 累计创建线程数（差值）
    pub threads_created: i64,
    /// 空闲/Sleep 会话数
    pub sleep_conns: i64,
    /// 连接拒绝/中止数（差值）
    pub aborted_conns: i64,
    /// 运行超过 opsDbLongQuerySec 的长查询会话数
    pub long_running_queries: i64,
    /// 超过 opsDbLongTxSec 的长事务会话数
    pub long_running_txs: i64,
    // ── ② 吞吐量与性能 ──
    /// 每秒查询数
    pub qps: f64,
    pub qps_select: f64,
    pub qps_insert: f64,
    pub qps_update: f64,
    pub qps_delete: f64,
    pub qps_commit: f64,
    /// 每秒事务数
    pub tps: f64,
    /// 窗口内慢查询数
    pub slow_queries: i64,
    /// 慢查询率 % = slow_queries / 总查询
    pub slow_query_rate: f64,
    /// 全表扫描次数（差值）
    pub select_scan: i64,
    /// 全连接扫描次数（差值）
    pub full_join_scan: i64,
    /// 临时表落盘数（差值）
    pub tmp_disk_tables: i64,
    /// 排序合并次数（差值）
    pub sort_merge_passes: i64,
    // ── ③ 锁与并发 ──
    /// 行锁等待次数（差值）
    pub row_lock_waits: i64,
    /// 平均行锁等待 µs
    pub row_lock_wait_us: f64,
    /// 表锁等待次数（差值）
    pub table_lock_waits: i64,
    /// 窗口内死锁数
    pub deadlocks: i64,
    /// 当前阻塞会话数
    pub blocking_sessions: i64,
    // ── ④ 缓存效率 ──
    /// 缓冲池命中率 %
    pub buffer_pool_hit_ratio: f64,
    /// 缓冲池使用率 %
    pub buffer_pool_used_pct: f64,
    /// 脏页比例 %
    pub dirty_page_pct: f64,
    // ── ⑤ 复制状态（无主从时记 -1）──
    /// 复制 IO 线程 1 运行 / 0 停止 / -1 无复制
    pub repl_io_running: i64,
    /// 复制 SQL 线程 1 运行 / 0 停止 / -1 无复制
    pub repl_sql_running: i64,
    /// 主从延迟秒（-1 无复制）
    pub repl_lag_sec: i64,
    /// relay log 待应用字节（MySQL；其余记 0）
    pub relay_log_pending: i64,
    // ── ⑥ 空间与容量 ──
    /// 数据大小 MB
    pub data_size_mb: f64,
    /// 索引大小 MB
    pub index_size_mb: f64,
    /// 碎片/可回收空间 MB
    pub data_free_mb: f64,
    /// binlog/redo/WAL 估算占用 MB（近似）
    pub log_size_mb: f64,
    // ── ⑦ 错误与异常 ──
    /// 连接错误计数（差值）
    pub connection_errors: i64,
    /// 事务回滚率 % = rollback/(commit+rollback)
    pub rollback_rate: f64,
    /// 已打开表数（可选）
    pub open_tables: i64,
    /// 长尾指标 JSON（各库表大小 Top、阻塞明细、等待事件、Redis 专属等）
    pub extra_json: Option<String>,
    pub create_time: Option<String>,
}

// ─── Table: ops_widget ───────────────────────────────────────

/// 看板组件 PO（AI 对话生成的自包含 HTML 组件）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsWidgetPo {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    /// 自包含 HTML 组件（内联 CSS/JS，运行于沙箱 iframe）
    pub html: String,
    /// 0 看板内 / 1 固定到桌面独立窗口
    pub pinned: i64,
    /// 桌面窗口是否置顶
    pub always_on_top: i64,
    /// 固定窗口位置与尺寸（持久化，重启恢复；未固定时为 None）
    pub win_x: Option<i64>,
    pub win_y: Option<i64>,
    pub win_w: Option<i64>,
    pub win_h: Option<i64>,
    pub sort_order: i64,
    /// 来源会话（quest）
    pub quest_id: Option<String>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

// ─── Table: ops_obs_source ───────────────────────────────────

/// 可观测数据源 PO（指标源 / 链路源共用一张表，`kind` 区分；一条记录 = 一个源）
///
/// 用户可配置多个源（dev / test / prod 等），每个源有唯一编码 `code`；
/// 工具与看板按 `code` 指定从哪个源查询。**不参与服务器指标采集**（采集恒 SSH）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ObsSourcePo {
    pub id: i64,
    /// 唯一编码（用户填写；大小写不敏感、去空格后唯一）
    pub code: String,
    /// 源类型：`metric` 指标源 / `trace` 链路源
    pub kind: String,
    /// 显示名
    pub name: String,
    /// 逗号分隔标签（与服务器资产 tags 同风格）
    pub tags: String,
    /// metric: prometheus（原生）/ custom（业务封装）；trace: jaeger（标准协议）
    pub api_type: String,
    pub base_url: String,
    /// 业务封装信封路径（如 data；空 = 缺省）
    pub series_path: String,
    /// 标签发现查询（一行一个 PromQL；空 = 内置默认 `up`）
    pub tag_queries: String,
    /// 鉴权方式：none / bearer
    pub auth_scheme: String,
    /// 密文 token（`v1:` 前缀，沿用 credential_crypto）；对外一律不返回
    pub token: String,
    /// 出网白名单（每行一条）
    pub allowlist: String,
    /// 是否允许内网地址（默认允许）
    pub allow_intranet: bool,
    /// 备注
    pub remark: String,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

// ─── Table: ops_resource ─────────────────────────────────────

/// 运维资源实例 PO（中间件 / 应用 / 工作负载）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsResourcePo {
    pub id: String,
    /// middleware / app / workload
    pub kind: String,
    /// 类型编码（redis / kafka / mongodb / jvm-app / generic-http / app ...）
    pub type_code: String,
    pub name: String,
    /// 承载主机（空 = 外部托管 / 未绑定）
    pub server_id: String,
    /// 归属应用（kind='app' 的 resource.id，空 = 未归类）
    pub app_id: String,
    /// collect / probe / query
    pub data_plane: String,
    pub address: String,
    /// 连接凭证密文（AES-256-GCM）
    pub credential: Option<String>,
    /// direct / docker / podman
    pub install_type: String,
    /// 关联 ops_server_service 发现行（升格溯源）
    pub service_record_id: String,
    pub probe_url: Option<String>,
    /// 类型专属连接参数 JSON
    pub params_json: String,
    /// online / warning / offline / unknown
    pub status: String,
    pub status_text: String,
    pub enabled: i64,
    pub tags: String,
    pub group_name: String,
    pub notify_channel_ids: String,
    pub last_probe_at: Option<String>,
    pub last_collect_at: Option<String>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

// ─── Table: ops_resource_metric ──────────────────────────────

/// 资源指标明细 PO（通用键值：metric_key + value）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsResourceMetricPo {
    pub id: String,
    pub resource_id: String,
    pub metric_key: String,
    pub value_num: f64,
    pub value_text: Option<String>,
    pub create_time: Option<String>,
}

/// 资源指标小时聚合 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsResourceMetricHourlyPo {
    pub id: String,
    pub resource_id: String,
    pub metric_key: String,
    pub hour: String,
    pub avg: f64,
    pub min: f64,
    pub max: f64,
    pub p95: f64,
    pub sample_count: i64,
    pub create_time: Option<String>,
}

/// 资源指标日聚合 PO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsResourceMetricDailyPo {
    pub id: String,
    pub resource_id: String,
    pub metric_key: String,
    pub day: String,
    pub avg: f64,
    pub min: f64,
    pub max: f64,
    pub p95: f64,
    pub sample_count: i64,
    pub create_time: Option<String>,
}

// ─── Table: ops_resource_alert_rule ─────────────────────────

/// 资源告警规则 PO（由类型 profile 建议值实例化，可编辑/停用）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsResourceAlertRulePo {
    pub id: String,
    pub resource_id: String,
    pub metric_key: String,
    /// gte / lte / gt / lt / eq / ne
    pub op: String,
    pub warning: Option<f64>,
    pub critical: Option<f64>,
    pub for_secs: i64,
    pub enabled: i64,
    pub notify_channel_ids: String,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

impl OpsResourceAlertRulePo {
    /// 规则键（告警去重与恢复用）：`<metric_key>:<op>`
    pub fn key(&self) -> String {
        format!("{}:{}", self.metric_key, self.op)
    }
}

// ─── Table: ops_resource_collect_log ────────────────────────

/// 资源采集日志 PO（执行了什么 / 耗时 / 失败原因）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsResourceCollectLogPo {
    pub id: String,
    pub resource_id: String,
    pub data_plane: String,
    pub command: Option<String>,
    /// success / failed / timeout / skipped
    pub status: String,
    pub duration_ms: i64,
    pub metrics_count: i64,
    pub error: Option<String>,
    pub create_time: Option<String>,
}
