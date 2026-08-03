//! 服务器运维处理器模块
//!
//! 对应设计文档: `docs/2026-07-29-服务器运维模式实施方案.md` §5.2
//!
//! 定义运维模式六个工具分类（server/monitor/exec/file/backup/serviceCmd）
//! 所需的处理器接口与 DTO/VO，由 src-tauri 侧实现并注入。
//!
//! 所有方法为同步签名（仿 [`crate::handler::ScheduleHandler`]），
//! src-tauri 侧用 block_on 桥接异步 Mapper 与 SSH 层（ssh2 为同步 crate，
//! 其调用本身须走 `spawn_blocking`）。
//!
//! 风险判定、人工确认流、审计落库、AGUI 事件推送全部在 src-tauri 侧
//! 实现内部完成，本层只做数据透传。

use serde::{Deserialize, Serialize};
use serde_json::Value;

// ─── server（服务器资产） ─────────────────────────────────────

/// 服务器资产处理器
///
/// 提供服务器资产的查询、增删改与 SSH 连接测试。
/// 增删改必须在 src-tauri 侧经人工确认流并写 `ops_audit_log`。
pub trait OpsServerHandler: Send + Sync {
    /// 查询服务器资产列表与实时状态
    ///
    /// # 参数
    /// - `keyword` - 按名称/IP/系统过滤（可选）
    /// - `tag` - 按标签过滤（可选）
    fn list_servers(
        &self,
        keyword: Option<&str>,
        tag: Option<&str>,
    ) -> Result<Vec<OpsServerVo>, String>;

    /// 查询单台服务器详情（连接信息、最新指标、最近操作）
    ///
    /// # 返回
    /// 服务器详情，不存在时返回 `Ok(None)`
    fn get_server(&self, server_id: &str) -> Result<Option<OpsServerDetailVo>, String>;

    /// 新增服务器资产（写入后自动做 SSH 连接测试与系统识别）
    ///
    /// 凭证（密码/私钥）只允许写入密钥表，不得落资产表明文、不得回显。
    ///
    /// # 返回
    /// 新增服务器 ID
    fn add_server(&self, request: OpsServerAddDto) -> Result<String, String>;

    /// 修改服务器资产信息（标签、位置、连接参数），不影响主机本身
    ///
    /// # 参数
    /// - `fields` - 待更新字段 JSON（name/tags/location/port/username）
    fn update_server(&self, server_id: &str, fields: Value) -> Result<(), String>;

    /// 删除服务器资产（同时清理其指标与告警数据，审计保留）；不可逆
    fn remove_server(&self, server_id: &str) -> Result<(), String>;

    /// 对指定服务器发起 SSH 连接测试，返回连通性、延迟与系统发行版
    fn test_connection(&self, server_id: &str) -> Result<OpsTestConnectionVo, String>;
}

/// 新增服务器资产请求 DTO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsServerAddDto {
    /// 主机名
    pub name: String,
    /// IP 或域名
    pub host: String,
    /// SSH 端口（缺省由实现方按 22 处理）
    pub port: Option<u16>,
    /// SSH 登录用户
    pub username: String,
    /// 认证方式：password / private_key
    pub auth_type: String,
    /// 密码或私钥内容，仅存密钥表，不回显
    pub credential: String,
    /// 标签，逗号分隔
    pub tags: Option<String>,
    /// 机房位置
    pub location: Option<String>,
}

/// 服务器资产视图 VO（列表项）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsServerVo {
    /// 服务器 ID
    pub id: String,
    /// 主机名
    pub name: String,
    /// IP 或域名
    pub host: String,
    /// SSH 端口
    pub port: u16,
    /// SSH 登录用户
    pub username: String,
    /// 操作系统发行版（未识别时为 None）
    pub os: Option<String>,
    /// 标签列表
    pub tags: Vec<String>,
    /// 机房位置
    pub location: Option<String>,
    /// 实时状态：online / alerting / offline
    pub status: String,
    /// CPU 使用率（%）
    pub cpu_percent: Option<f64>,
    /// 内存使用率（%）
    pub memory_percent: Option<f64>,
    /// 磁盘使用率（%）
    pub disk_percent: Option<f64>,
}

/// 服务器详情 VO（连接信息 + 最新指标 + 最近操作）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsServerDetailVo {
    /// 资产基础信息
    #[serde(flatten)]
    pub server: OpsServerVo,
    /// 最新一条指标采样
    pub latest_metric: Option<OpsMetricSampleVo>,
    /// 最近操作（来自审计日志）
    pub recent_operations: Vec<OpsAuditBriefVo>,
}

/// SSH 连接测试结果 VO
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsTestConnectionVo {
    /// 是否连通
    pub success: bool,
    /// 连接延迟（毫秒）
    pub latency_ms: Option<u64>,
    /// 系统发行版（如 "Ubuntu 22.04 LTS"）
    pub os_release: Option<String>,
    /// 失败原因
    pub error: Option<String>,
}

/// 审计摘要 VO（服务器详情「最近操作」用）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsAuditBriefVo {
    /// 操作时间
    pub time: String,
    /// 触发工具（execCommand / writeRemoteFile 等）
    pub tool: String,
    /// 操作意图说明
    pub intent: String,
    /// 执行结果：success / failed / blocked / cancelled
    pub result: String,
}

// ─── monitor（监控告警） ──────────────────────────────────────

/// 监控告警处理器
///
/// 查询类方法全部只读；[`OpsMonitorHandler::report_alert`] 是唯一写操作，
/// 仅落库一行告警（analyze_status=pending），由实现方触发自动排查联动。
pub trait OpsMonitorHandler: Send + Sync {
    /// 查询指定服务器的指标采样序列
    ///
    /// # 参数
    /// - `minutes` - 回看时长（分钟），实现方按上限 1440 截断
    fn query_metrics(
        &self,
        server_id: &str,
        minutes: u32,
    ) -> Result<Vec<OpsMetricSampleVo>, String>;

    /// 获取集群总览（服务器总数、状态分布、平均水位、TOP 占用主机）
    fn cluster_overview(&self) -> Result<OpsClusterOverviewVo, String>;

    /// 查询告警列表
    ///
    /// # 参数
    /// - `server_id` - 按服务器过滤（可选）
    /// - `level` - 按等级过滤：critical / warning / info（可选）
    /// - `include_resolved` - 是否包含已恢复告警
    fn list_alerts(
        &self,
        server_id: Option<&str>,
        level: Option<&str>,
        include_resolved: bool,
    ) -> Result<Vec<OpsAlertVo>, String>;

    /// 巡检发现服务/主机异常时上报告警
    ///
    /// 实现方负责：校验服务器存在与 level 合法 → 插入告警
    /// （analyze_status=pending）→ 触发自动排查联动（防抖天然生效）。
    ///
    /// # 参数
    /// - `level` - 告警等级：critical / warning / info
    /// - `message` - 告警内容（异常摘要）
    ///
    /// # 返回
    /// 新增告警 ID
    fn report_alert(&self, server_id: &str, level: &str, message: &str) -> Result<String, String>;
}

/// 指标采样 VO
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsMetricSampleVo {
    /// 服务器 ID
    pub server_id: String,
    /// 采样时间
    pub timestamp: String,
    /// CPU 使用率（%）
    pub cpu_percent: Option<f64>,
    /// 内存使用率（%）
    pub memory_percent: Option<f64>,
    /// 磁盘使用率（%）
    pub disk_percent: Option<f64>,
    /// 系统负载（load average）
    pub load_avg: Option<String>,
    /// 网络入向速率（KB/s）
    pub net_in_kbps: Option<f64>,
    /// 网络出向速率（KB/s）
    pub net_out_kbps: Option<f64>,
}

/// 集群总览 VO
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsClusterOverviewVo {
    /// 服务器总数
    pub total: u32,
    /// 在线数
    pub online: u32,
    /// 告警中数量
    pub alerting: u32,
    /// 离线数
    pub offline: u32,
    /// 集群平均 CPU 使用率（%）
    pub avg_cpu_percent: Option<f64>,
    /// 集群平均内存使用率（%）
    pub avg_memory_percent: Option<f64>,
    /// 集群平均磁盘使用率（%）
    pub avg_disk_percent: Option<f64>,
    /// TOP 占用主机
    pub top_consumers: Vec<OpsTopConsumerVo>,
}

/// TOP 占用主机条目 VO
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsTopConsumerVo {
    /// 服务器 ID
    pub server_id: String,
    /// 主机名
    pub server_name: String,
    /// 指标类型：cpu / memory / disk
    pub metric: String,
    /// 占用率（%）
    pub value_percent: f64,
}

/// 告警 VO
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsAlertVo {
    /// 告警 ID
    pub id: String,
    /// 服务器 ID
    pub server_id: String,
    /// 主机名
    pub server_name: Option<String>,
    /// 等级：critical / warning / info
    pub level: String,
    /// 触发指标（cpu / memory / disk / 服务名等）
    pub metric: Option<String>,
    /// 告警内容
    pub message: String,
    /// 智能体排查结论摘要（未排查为 None）
    pub analysis: Option<String>,
    /// 是否已恢复
    pub resolved: bool,
    /// 创建时间
    pub create_time: String,
    /// 恢复时间
    pub resolve_time: Option<String>,
}

// ─── exec（远程执行） ─────────────────────────────────────────

/// 远程执行处理器
///
/// 每条命令的风险分级（4.4 五级）、人工确认流（4.5）、审计落库与
/// AGUI 事件分阶段推送全部在实现内部完成；同步返回受理结果，
/// 执行输出经 [`OpsExecHandler::get_exec_output`] 拉取。
pub trait OpsExecHandler: Send + Sync {
    /// 提交远程命令执行
    ///
    /// 多台服务器时逐台串行执行，单台失败不中断其余，结果按台汇总。
    /// 非常危险命令直接拦截（blocked）；其余等级一律经用户人工确认后执行。
    ///
    /// # 返回
    /// 受理结果（含 executorId 与当前状态；快速完成的命令可直接携带输出）
    fn exec_command(&self, request: OpsExecRequestDto) -> Result<OpsExecAcceptedVo, String>;

    /// 获取后台执行中/已完成命令的输出（对标本地 getCurrentConsoleOutput）
    fn get_exec_output(&self, executor_id: &str) -> Result<OpsExecOutputVo, String>;

    /// 停止指定后台执行中的命令（远程发送 SIGTERM）
    fn stop_exec(&self, executor_id: &str) -> Result<(), String>;
}

/// 远程命令执行请求 DTO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsExecRequestDto {
    /// 目标服务器 ID 列表（多台逐台串行执行）
    pub server_ids: Vec<String>,
    /// 要执行的命令
    pub command: String,
    /// 命令意图说明，写入审计与确认卡片
    pub intent: String,
    /// 单台超时秒数（缺省由实现方按 120 处理）
    pub timeout_sec: Option<u64>,
}

/// 命令受理结果 VO
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsExecAcceptedVo {
    /// 执行 ID（用于 getExecOutput / stopExec）
    pub executor_id: String,
    /// 当前状态：pending / running / completed / failed / blocked / cancelled
    pub status: String,
    /// 状态说明（如拦截原因、转入后台提示）
    pub message: Option<String>,
    /// 已完成时的输出（多台按台汇总，单次最大 64KB，超出截断并标注 ...[truncated]）
    pub output: Option<String>,
}

/// 命令执行输出 VO
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsExecOutputVo {
    /// 执行 ID
    pub executor_id: String,
    /// 当前状态：pending / running / completed / failed / blocked / cancelled
    pub status: String,
    /// 输出内容（多台按台汇总，单次最大 64KB，超出截断并标注 ...[truncated]）
    pub output: String,
    /// 退出码（完成为 0；多台前缀按台标注）
    pub exit_code: Option<i32>,
}

// ─── file（远程文件） ─────────────────────────────────────────

/// 远程文件处理器
///
/// 写/删操作在 src-tauri 侧先自动备份原文件（4.6，备份失败中止操作），
/// 再经人工确认流执行并写审计。
/// `path`、`grep` 等字符串参数由实现方做注入校验（禁 `;`、`|`、反引号、`$()`、`>`）。
pub trait OpsFileHandler: Send + Sync {
    /// 读取远程文本文件内容（单次最大返回 64KB，超出截断并标注 ...[truncated]）
    fn read_remote_file(&self, server_id: &str, path: &str) -> Result<String, String>;

    /// 读取远程日志文件末尾 N 行（tail 语义），支持远程侧关键字过滤
    ///
    /// # 参数
    /// - `lines` - 行数（缺省 100，实现方按上限 1000 截断）
    /// - `grep` - 关键字过滤（可选，在远程侧过滤减少传输）
    fn query_logs(
        &self,
        server_id: &str,
        path: &str,
        lines: Option<u32>,
        grep: Option<&str>,
    ) -> Result<String, String>;

    /// 列出远程目录内容（名称/类型/大小/修改时间）
    fn list_remote_dir(
        &self,
        server_id: &str,
        path: &str,
    ) -> Result<Vec<OpsRemoteDirEntryVo>, String>;

    /// 写入远程文本文件内容（全量覆盖，单次最大 64KB）
    ///
    /// 写入前自动备份原文件到本地备份区，备份失败中止写入。
    ///
    /// # 参数
    /// - `intent` - 变更意图说明，写入审计与确认卡片
    fn write_remote_file(
        &self,
        server_id: &str,
        path: &str,
        content: &str,
        intent: &str,
    ) -> Result<(), String>;

    /// 删除远程服务器上的单个文件（目录删除走 execCommand）
    ///
    /// 删除前自动备份原文件到本地备份区，备份失败中止删除。
    ///
    /// # 参数
    /// - `intent` - 删除意图说明，写入审计与确认卡片
    fn delete_remote_file(&self, server_id: &str, path: &str, intent: &str) -> Result<(), String>;
}

/// 远程目录条目 VO
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsRemoteDirEntryVo {
    /// 条目名称
    pub name: String,
    /// 条目类型：file / dir / link
    pub entry_type: String,
    /// 大小（字节，目录为 None）
    pub size: Option<u64>,
    /// 修改时间
    pub modify_time: Option<String>,
}

// ─── backup（备份管理） ───────────────────────────────────────

/// 远程文件备份处理器
///
/// 备份数据由 4.6 的自动备份产生（写/删/恢复前快照），
/// 索引条目以 `serverId` 字段标识来源服务器。
pub trait OpsBackupHandler: Send + Sync {
    /// 查询远程文件备份历史
    ///
    /// # 参数
    /// - `server_id` - 按服务器过滤（可选）
    /// - `file_path` - 按远程路径子串过滤（可选）
    fn list_remote_backups(
        &self,
        server_id: Option<&str>,
        file_path: Option<&str>,
    ) -> Result<Vec<OpsRemoteBackupEntryVo>, String>;

    /// 读取指定备份版本的内容
    ///
    /// # 参数
    /// - `version` - old（变更前）/ new（变更后）；新增文件无 old、删除文件无 new
    fn get_remote_backup_content(&self, file_uuid: &str, version: &str) -> Result<String, String>;

    /// 将备份版本恢复写回来源服务器的原路径
    ///
    /// 恢复前先把远程当前内容再备份一次（保证可逆），经人工确认流执行。
    ///
    /// # 参数
    /// - `intent` - 恢复意图说明，写入审计与确认卡片
    fn restore_remote_backup(
        &self,
        file_uuid: &str,
        version: &str,
        intent: &str,
    ) -> Result<(), String>;
}

/// 远程备份条目 VO
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsRemoteBackupEntryVo {
    /// 备份条目 ID
    pub file_uuid: String,
    /// 来源服务器 ID
    pub server_id: String,
    /// 来源服务器名称
    pub server_name: Option<String>,
    /// 远程文件路径
    pub file_path: String,
    /// 变更类型：added / modified / deleted
    pub change_type: String,
    /// 累计修改次数
    pub modify_count: u32,
    /// 首次备份时间
    pub first_backup_time: String,
    /// 最近备份时间
    pub last_backup_time: String,
}

// ─── local exec（本地执行） ─────────────────────────────────

/// 本地脚本执行处理器
///
/// 在本机执行 shell 命令，支持前台/后台执行与超时控制。
/// 风险判定（五级）、人工确认流、审计落库与 AGUI 事件推送
/// 全部在实现内部完成；同步返回受理结果，后台输出经
/// [`LocalExecHandler::get_local_exec_output`] 拉取。
pub trait LocalExecHandler: Send + Sync {
    /// 提交本地命令执行
    ///
    /// 非常危险命令直接拦截（blocked）；其余等级一律经用户人工确认后执行。
    /// 执行超过约 2 分钟转入后台并返回 executorId。
    ///
    /// # 返回
    /// 受理结果（含 executorId 与当前状态；快速完成的命令可直接携带输出）
    fn exec_local_command(
        &self,
        request: LocalExecRequestDto,
    ) -> Result<LocalExecAcceptedVo, String>;

    /// 获取后台执行中/已完成命令的输出
    fn get_local_exec_output(&self, executor_id: &str) -> Result<LocalExecOutputVo, String>;

    /// 停止指定后台执行中的命令
    fn stop_local_exec(&self, executor_id: &str) -> Result<(), String>;
}

/// 本地命令执行请求 DTO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalExecRequestDto {
    /// 要执行的命令
    pub command: String,
    /// 命令意图说明，写入审计与确认卡片
    pub intent: String,
    /// 工作目录（可选，缺省使用进程当前目录）
    pub working_dir: Option<String>,
    /// 超时秒数（缺省由实现方按 120 处理）
    pub timeout_sec: Option<u64>,
    /// 是否异步执行（true 时立即返回 executorId，不等待完成）
    pub async_mode: Option<bool>,
}

/// 本地命令受理结果 VO
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalExecAcceptedVo {
    /// 执行 ID（用于 getLocalExecOutput / stopLocalExec）
    pub executor_id: String,
    /// 当前状态：pending / running / completed / failed / blocked / cancelled
    pub status: String,
    /// 状态说明（如拦截原因、转入后台提示）
    pub message: Option<String>,
    /// 已完成时的输出（单次最大 64KB，超出截断并标注 ...[truncated]）
    pub output: Option<String>,
}

/// 本地命令执行输出 VO
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalExecOutputVo {
    /// 执行 ID
    pub executor_id: String,
    /// 当前状态：pending / running / completed / failed / blocked / cancelled
    pub status: String,
    /// 输出内容（单次最大 64KB，超出截断并标注 ...[truncated]）
    pub output: String,
    /// 退出码
    pub exit_code: Option<i32>,
}

// ─── local file（本地文件） ──────────────────────────────────

/// 本地文件处理器
///
/// 写/删操作在 src-tauri 侧先自动备份原文件，再经人工确认流执行并写审计。
/// 不限制操作路径，由风险判定与用户确认把关。
pub trait LocalFileHandler: Send + Sync {
    /// 读取本地文本文件内容（单次最大返回 64KB，超出截断并标注 ...[truncated]）
    fn read_local_file(&self, path: &str) -> Result<String, String>;

    /// 列出本地目录内容（名称/类型/大小/修改时间）
    fn list_local_dir(&self, path: &str) -> Result<Vec<LocalDirEntryVo>, String>;

    /// 写入本地文本文件内容（全量覆盖，单次最大 64KB）
    ///
    /// 写入前自动备份原文件，备份失败中止写入。经人工确认流执行。
    ///
    /// # 参数
    /// - `intent` - 变更意图说明，写入审计与确认卡片
    fn write_local_file(&self, path: &str, content: &str, intent: &str) -> Result<(), String>;

    /// 删除本地单个文件（目录删除走 localExecCommand）
    ///
    /// 删除前自动备份原文件，备份失败中止删除。经人工确认流执行。
    ///
    /// # 参数
    /// - `intent` - 删除意图说明，写入审计与确认卡片
    fn delete_local_file(&self, path: &str, intent: &str) -> Result<(), String>;

    /// 在本地目录中搜索文件内容（grep 语义）
    ///
    /// 递归搜索指定目录下的文本文件，返回包含关键字的行。
    ///
    /// # 参数
    /// - `pattern` - 搜索关键字（大小写不敏感）
    /// - `path` - 搜索根目录绝对路径
    /// - `include` - 文件名过滤（可选，如 "*.rs" 或 "*.ts"）
    /// - `max_results` - 最大返回匹配数（缺省 50，上限 200）
    fn grep_local_files(
        &self,
        pattern: &str,
        path: &str,
        include: Option<&str>,
        max_results: Option<u32>,
    ) -> Result<Vec<LocalGrepMatchVo>, String>;

    /// 上传本地文件到远程服务器（SFTP）
    ///
    /// 经风险判定与人工确认流后执行；同步阻塞但每 3s 推送进度事件。
    ///
    /// # 参数
    /// - `local_path` - 本地文件绝对路径
    /// - `server_id` - 目标服务器 ID
    /// - `remote_path` - 远程目标文件绝对路径
    /// - `intent` - 上传意图说明，写入审计与确认卡片
    fn upload_local_file(
        &self,
        local_path: &str,
        server_id: &str,
        remote_path: &str,
        intent: &str,
    ) -> Result<(), String>;
}

/// 本地目录条目 VO
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalDirEntryVo {
    /// 条目名称
    pub name: String,
    /// 条目类型：file / dir / link
    pub entry_type: String,
    /// 大小（字节，目录为 None）
    pub size: Option<u64>,
    /// 修改时间
    pub modify_time: Option<String>,
}

/// 本地 grep 匹配结果 VO
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalGrepMatchVo {
    /// 文件路径
    pub file: String,
    /// 行号（从 1 开始）
    pub line_number: u32,
    /// 匹配行内容
    pub line: String,
}
