//! 服务器运维处理器模块
//!
//! 对应设计文档: `docs/2026-07-29-服务器运维模式实施方案.md` §5.2
//!
//! 定义运维模式六个工具分类（server/monitor/exec/file/backup/database）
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

use super::tool::{EditOutcome, WriteOutcome};
use crate::util::edit_engine::FileEdit;

// ─── server（服务器资产） ─────────────────────────────────────

/// 服务器资产处理器
///
/// 提供服务器资产的查询、增删改与 SSH 连接测试。
/// 增删改必须在 src-tauri 侧经人工确认流并写 `ops_audit_log`。
pub trait OpsServerHandler: Send + Sync {
    /// 查询服务器资产列表与实时状态
    ///
    /// # 参数
    /// - `keyword` - 按服务器名称/IP 过滤（可选）
    /// - `tag` - 按标签过滤（可选）
    fn list_servers(
        &self,
        keyword: Option<&str>,
        tag: Option<&str>,
    ) -> Result<Vec<OpsServerVo>, String>;

    /// 分页列出服务器资产；page 从 1 开始，page_size 由调用方限制上限。
    fn page_servers(&self, page: u32, page_size: u32) -> Result<OpsServerPageVo, String> {
        paginate_servers(self.list_servers(None, None)?, page, page_size)
    }

    /// 按名称/IP、标签和 CIDR 检索服务器，并分页返回结果。
    fn search_servers(
        &self,
        keyword: Option<&str>,
        tag: Option<&str>,
        cidr: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> Result<OpsServerPageVo, String> {
        let mut servers = self.list_servers(keyword, tag)?;
        if let Some(cidr) = cidr.map(str::trim).filter(|s| !s.is_empty()) {
            let (network, prefix) = parse_cidr(cidr)?;
            servers.retain(|server| cidr_contains(network, prefix, &server.host));
        }
        paginate_servers(servers, page, page_size)
    }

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

    /// 批量测试多台服务器的 SSH 连接（单台测试同样调用本方法）
    ///
    /// 逐台独立测试：单台不存在/失败不中断其余台，结果按去重后的传入顺序返回；
    /// 每台测试完成后回写该服务器的在线状态与系统发行版。
    ///
    /// # 参数
    /// - `server_ids` - 待测试的服务器 ID 列表，不能为空；重复 ID 由实现去重后
    ///   只测试一次（保留首次出现顺序），**去重后**长度不超过
    ///   [`MAX_BATCH_TEST_SERVERS`]（工具层在省略入参时展开为全量资产）
    fn test_connections(&self, server_ids: &[String]) -> Result<OpsTestConnectionsVo, String>;
}

/// 服务器分页结果
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsServerPageVo {
    pub page: u32,
    pub page_size: u32,
    pub total: u64,
    pub has_more: bool,
    pub records: Vec<OpsServerVo>,
}

fn paginate_servers(
    mut servers: Vec<OpsServerVo>,
    page: u32,
    page_size: u32,
) -> Result<OpsServerPageVo, String> {
    if page == 0 || page_size == 0 || page_size > 100 {
        return Err("page 必须大于 0，pageSize 必须在 1 到 100 之间".into());
    }
    let total = servers.len() as u64;
    let start = (page as usize - 1)
        .checked_mul(page_size as usize)
        .ok_or_else(|| "分页参数超出范围".to_string())?;
    let records = if start >= servers.len() {
        Vec::new()
    } else {
        servers.drain(start..).take(page_size as usize).collect()
    };
    let has_more = start.saturating_add(records.len()) < total as usize;
    Ok(OpsServerPageVo {
        page,
        page_size,
        total,
        has_more,
        records,
    })
}

fn parse_cidr(cidr: &str) -> Result<(std::net::IpAddr, u8), String> {
    use std::net::IpAddr;
    use std::str::FromStr;

    let (network, prefix) = cidr
        .split_once('/')
        .ok_or_else(|| format!("CIDR 格式无效: {cidr}"))?;
    let network =
        IpAddr::from_str(network.trim()).map_err(|_| format!("CIDR 网络地址无效: {cidr}"))?;
    let prefix: u8 = prefix
        .parse()
        .map_err(|_| format!("CIDR 前缀长度无效: {cidr}"))?;
    match network {
        IpAddr::V4(_) if prefix <= 32 => Ok((network, prefix)),
        IpAddr::V6(_) if prefix <= 128 => Ok((network, prefix)),
        _ => Err(format!("CIDR 前缀长度超出范围: {cidr}")),
    }
}

fn cidr_contains(network: std::net::IpAddr, prefix: u8, host: &str) -> bool {
    use std::net::IpAddr;
    use std::str::FromStr;

    let host = match IpAddr::from_str(host.trim()) {
        Ok(host) => host,
        Err(_) => return false,
    };
    match (network, host) {
        (IpAddr::V4(network), IpAddr::V4(host)) => {
            let mask = if prefix == 0 {
                0
            } else {
                u32::MAX << (32 - prefix)
            };
            u32::from(network) & mask == u32::from(host) & mask
        }
        (IpAddr::V6(network), IpAddr::V6(host)) => {
            let mask = if prefix == 0 {
                0
            } else {
                u128::MAX << (128 - prefix)
            };
            u128::from(network) & mask == u128::from(host) & mask
        }
        _ => false,
    }
}

/// 新增服务器资产请求 DTO
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsServerAddDto {
    /// 主机名
    pub name: String,
    /// IP 或域名
    pub host: String,
    /// 连接端口（缺省由实现方处理：SSH 22，plugin 50051）
    pub port: Option<u16>,
    /// SSH 登录用户（plugin 方式不使用，传 '-'）
    pub username: String,
    /// 认证方式：password / private_key / plugin
    pub auth_type: String,
    /// 密码、私钥内容或插件授权码，仅存密钥表，不回显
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

/// 单次批量连接测试的服务器数量上限（工具层与 handler 实现共用）
pub const MAX_BATCH_TEST_SERVERS: usize = 50;

/// 批量连接测试 · 单台结果
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsTestConnectionItemVo {
    /// 服务器 ID
    pub server_id: String,
    /// 主机名（服务器不存在时为空串）
    pub name: String,
    /// IP 或域名（服务器不存在时为空串）
    pub host: String,
    /// 是否连通
    pub success: bool,
    /// 连接延迟（毫秒，未发起连接时为 None）
    pub latency_ms: Option<u64>,
    /// 系统发行版（如 "Ubuntu 22.04 LTS"）
    pub os_release: Option<String>,
    /// 失败原因（单台失败不影响其余台）
    pub error: Option<String>,
}

/// 批量连接测试汇总结果
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsTestConnectionsVo {
    /// 本次测试台数
    pub total: usize,
    /// 连通台数
    pub success_count: usize,
    /// 失败台数
    pub failed_count: usize,
    /// 一句话汇总（可直接展示）
    pub summary: String,
    /// 逐台结果（与入参顺序一致）
    pub results: Vec<OpsTestConnectionItemVo>,
}

/// 审计摘要 VO（服务器详情「最近操作」用）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsAuditBriefVo {
    /// 操作时间
    pub time: String,
    /// 触发工具（remoteRunCommand / remoteWriteFile 等）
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

    /// 查询告警列表（服务器与数据库数据源）
    ///
    /// # 参数
    /// - `server_id` - 按目标过滤（可选；数据库告警复用告警表，该列存数据源 ID）
    /// - `source` - 按资源类型过滤：server（服务器）/ datasource（数据库数据源）（可选，缺省查全部）
    /// - `level` - 按等级过滤：critical / warning / info（可选）
    /// - `include_resolved` - 是否包含已恢复告警
    fn list_alerts(
        &self,
        server_id: Option<&str>,
        source: Option<&str>,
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

/// 可观测查询处理器（指标 + 链路）：高级模式「可观测」工具分类的数据依赖。
///
/// 数据来源为「系统配置 → 运维配置」中保存的外部指标源与链路源（多源清单，按编码指定）。
/// 全部只读；未配置数据源、源编码不存在或查询失败时返回 `Err`，由工具层转为 failure
/// 供智能体解释原因。查询方法**不做默认源静默回退**：调用方（工具层）必须传入已校验的
/// `source_code`，实现方按该编码精确取源。
pub trait OpsObservabilityHandler: Send + Sync {
    /// 数据源清单（`kind`：metric = 指标源 / trace = 链路源）
    ///
    /// 供「可观测」清单工具（listMetricSources / listTraceSources）展示，
    /// 也供查询工具做编码校验与「可用编码」提示；**实现方不得返回 token 等凭据**。
    fn list_sources(&self, kind: &str) -> Result<Vec<OpsObsSourceVo>, String>;

    /// 执行 PromQL 指标查询（按 `source_code` 指定外部指标源）
    ///
    /// # 参数
    /// - `source_code` - 指标源编码（必填；大小写不敏感去空格，实现方按编码取源）
    /// - `promql` - PromQL 表达式
    /// - `range_minutes` - 回看时长（分钟）；缺省走即时查询
    /// - `step_secs` - 步长（秒，可选）
    /// - `limit` - 序列数上限（可选；实现方按上限 100 截断）
    fn query_metrics(
        &self,
        source_code: &str,
        promql: &str,
        range_minutes: Option<u64>,
        step_secs: Option<u64>,
        limit: Option<usize>,
    ) -> Result<serde_json::Value, String>;

    /// 查询链路（按 `source_code` 指定链路源）：`trace_id` 存在时按 TraceID 精确查询，
    /// 否则按条件 + 时间范围过滤
    fn query_traces(
        &self,
        source_code: &str,
        req: &OpsTraceQueryReq,
    ) -> Result<serde_json::Value, String>;

    /// 指定指标源已有标签（tag）清单：标签名 + 采样取值，供智能体选择过滤维度
    fn list_metric_tags(&self, source_code: &str) -> Result<serde_json::Value, String>;

    /// 新建 / 更新可观测源（指标源 / 链路源），返回**回读结果**（与 `list_sources` 同形，
    /// **不含 token 等凭据**）
    ///
    /// - `kind`：`metric` / `trace`（实现方按 kind 归一；非此二者返回 `Err`）
    /// - 实现方**必须**复用「系统配置 → 运维配置」设置页同一条写入/校验路径
    ///   （`obs_source_commands.rs` 的保存核心），**不得**新写第二套落库逻辑
    /// - `req.update == false`（新建）：`code` / `base_url` 必填；`code` 已存在 → `Err`
    ///   （**拒绝重复，不得静默覆盖**）
    /// - `req.update == true`（修改）：按 `code` 定位既有源（大小写不敏感去空格），不存在 → `Err`；
    ///   **只覆盖已提供（`Some`）的字段**，未提供字段保持原值；`token` 为 `None`/空串时
    ///   **保持原 token 不变**（不得用空串覆盖）
    /// - 任意 `Err` 文案与返回值都**不得**包含 `token` 明文
    fn save_source(&self, kind: &str, req: OpsObsSourceSaveDto)
        -> Result<OpsObsSourceVo, String>;
}

/// 可观测数据源简要信息（清单工具返回；**不含 token 等凭据**）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsObsSourceVo {
    /// 唯一编码（查询工具按它指定从哪个源查询）
    pub code: String,
    /// 源类型：metric（指标源）/ trace（链路源）
    pub kind: String,
    /// 源名称
    pub name: String,
    /// 标签
    pub tags: Vec<String>,
    /// metric: prometheus（原生）/ custom（业务封装）；trace: jaeger
    pub api_type: String,
    /// 基地址
    pub base_url: String,
    /// 备注
    pub remark: String,
}

/// 可观测源写入请求（`createXxxSource`：`update = false`；`updateXxxSource`：`update = true`）
///
/// 语义见 [`OpsObservabilityHandler::save_source`]：新建时 `code` / `base_url` 必填、`code`
/// 重复即拒绝；修改时按 `code` 定位并**只覆盖已提供（`Some`）的字段**，`token` 缺省/空串
/// 表示保持原 token。`token` 明文**只进落库路径**，不得回显。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsObsSourceSaveDto {
    /// true = 修改既有源（按 `code` 定位）；false = 新建
    pub update: bool,
    /// 源编码（唯一；修改时按它定位目标）
    pub code: String,
    pub name: Option<String>,
    pub tags: Option<Vec<String>>,
    /// 仅标准协议（metric: prometheus / trace: jaeger）；`None` 按 kind 取默认
    pub api_type: Option<String>,
    /// 基地址（新建必填）
    pub base_url: Option<String>,
    /// 业务封装信封路径（metric）
    pub series_path: Option<String>,
    /// 标签发现查询（metric）
    pub tag_queries: Option<String>,
    /// none / bearer
    pub auth_scheme: Option<String>,
    /// 明文 token（加密入库；不回显；`None`/空串 = 保持原值）
    pub token: Option<String>,
    /// 出网白名单（每行一条）
    pub allowlist: Option<String>,
    pub allow_intranet: Option<bool>,
    pub remark: Option<String>,
}

/// 链路查询条件（全部可选；`trace_id` 存在时优先按 TraceID 精确查询）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsTraceQueryReq {
    /// 精确 TraceID（优先于其他条件）
    pub trace_id: Option<String>,
    /// 服务名（可选）
    pub service: Option<String>,
    /// 操作/接口名（可选）
    pub operation: Option<String>,
    /// 状态过滤：all / error / success（可选）
    pub state: Option<String>,
    /// 最小耗时（毫秒，可选）
    pub min_duration_ms: Option<u64>,
    /// 时间范围起点（Unix 毫秒，可选）
    pub start_ms: Option<u64>,
    /// 时间范围终点（Unix 毫秒，可选）
    pub end_ms: Option<u64>,
    /// 回看时长（分钟，可选；start_ms/end_ms 均缺省时生效）
    pub lookback_minutes: Option<u64>,
    /// 返回条数上限（可选）
    pub limit: Option<u32>,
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
    /// 磁盘读速率（KB/s）
    pub disk_read_kbps: Option<f64>,
    /// 磁盘写速率（KB/s）
    pub disk_write_kbps: Option<f64>,
    /// 网络延迟（ms，ping 目标均值）
    pub net_latency_ms: Option<f64>,
    /// 网络丢包率（%）
    pub net_loss_percent: Option<f64>,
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
    /// 告警来源：server（服务器）/ datasource（数据库数据源）
    pub source: Option<String>,
    /// 服务器 ID（数据库告警为数据源 ID）
    pub server_id: String,
    /// 主机名（数据库告警为数据源名）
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
    /// 风险由 low 档模型判定（五级），达到确认门槛的命令进入人工确认流；
    /// 无人值守自动化流程按阈值直接拒绝（无人工参与，拒绝详情见实现）。
    ///
    /// # 返回
    /// 受理结果（含 executorId 与当前状态；快速完成的命令可直接携带输出）
    fn exec_command(&self, request: OpsExecRequestDto) -> Result<OpsExecAcceptedVo, String>;

    /// 获取后台执行中/已完成命令的输出（对标本地 localGetConsoleOutput）
    fn get_exec_output(&self, executor_id: &str) -> Result<OpsExecOutputVo, String>;

    /// 停止指定后台执行中的命令（远程发送 SIGTERM）
    fn stop_exec(&self, executor_id: &str) -> Result<(), String>;

    /// 预评估命令风险（供 TOOL_CALL_START 参数补充，展示在命令执行卡片上）
    ///
    /// 与 [`OpsExecHandler::exec_command`] 内部判定保持一致（同一实现），
    /// 实现方负责 low 档模型判定与模型不可用时的保守回退。
    ///
    /// # 参数
    /// - `server_ids` - 目标服务器 ID（用于从审计日志按服务器查询历史命令上下文）
    fn assess_command_risk(
        &self,
        server_ids: &[String],
        command: &str,
        intent: &str,
    ) -> OpsRiskAssessVo;
}

/// 命令风险预评估结果 VO（五级风险 + 命令解释，用于执行卡片展示）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsRiskAssessVo {
    /// safe / low / medium / high / critical
    pub level: String,
    /// 命令解释（一句大白话）
    pub explanation: String,
    /// 影响说明
    pub impact: String,
}

/// 远程命令执行请求 DTO
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsExecRequestDto {
    /// 目标服务器 ID 列表（多台逐台串行执行）
    pub server_ids: Vec<String>,
    /// 要执行的命令
    pub command: String,
    /// 命令意图说明，写入审计与确认卡片
    pub intent: String,
    /// 前台等待秒数（缺省由实现方按 120 处理）：超时后命令自动转入后台继续执行，
    /// SSH 调用不中断，最终结果经审计与完成事件记录，输出可随时 remoteGetExecOutput 轮询
    pub timeout_sec: Option<u64>,
    /// 立即转入后台执行（适用于预知耗时很长的任务，如镜像构建、大文件下载），
    /// true 时受理后立即返回 executorId，不等前台预算
    #[serde(default)]
    pub background: bool,
    /// 预评估风险等级（enrich_start_args 注入，随 TOOL_CALL_START 展示；为空时实现方自行评估）
    #[serde(default)]
    pub risk_level: Option<String>,
    /// 预评估命令解释（enrich_start_args 注入）
    #[serde(default)]
    pub risk_explanation: Option<String>,
    /// 预评估影响说明（enrich_start_args 注入）
    #[serde(default)]
    pub risk_impact: Option<String>,
}

/// 命令受理结果 VO
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsExecAcceptedVo {
    /// 执行 ID（用于 remoteGetExecOutput / remoteStopExec）
    pub executor_id: String,
    /// 当前状态：pending / running / completed / failed / blocked / cancelled
    pub status: String,
    /// 状态说明（如拦截原因、转入后台提示）
    pub message: Option<String>,
    /// 已完成时的输出（多台按台汇总，单次最大 64KB，超出截断并标注 ...[truncated]）
    pub output: Option<String>,
    /// 退出码（前台同步完成时透出，多台取最后一台；转后台/拦截/取消时为 None）
    pub exit_code: Option<i32>,
    /// 已完成时的 stderr 流内容（按台顺序拼接、不含台标，与 output 的合并视图互补；
    /// 转后台/拦截/取消时为 None）
    pub stderr: Option<String>,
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
    /// stderr 流内容（按台顺序拼接、不含台标；执行中为空，完成后与 output 的合并视图互补）
    pub stderr: String,
}

// ─── file（远程文件） ─────────────────────────────────────────

/// 远程文件读取结果
///
/// hash 一律由本地 Rust 计算（FNV-1a 64-bit 采样 hash，见 `util::file_hash`），
/// 远端只负责提供字节，不执行任何 hash 命令。
/// hash 是防呆机制（防止基于过期/截断内容编辑），不是安全机制。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteReadOutcome {
    /// 文件内容（超过 64KB 时截断为前 64KB 并标注 ...[truncated]）
    pub content: String,
    /// 文件总字节数（远端 stat 实测）
    pub size_bytes: u64,
    /// 总行数（远端 wc -l；≤64KB 为本地计数；获取失败为 None）
    pub total_lines: Option<usize>,
    /// 内容 hash（16 位 hex；≤64KB 为全量 hash，>64KB 为头/中/尾 24KB 采样 hash，仅供信息展示）
    pub hash: String,
    /// 内容是否因超过 64KB 被截断
    pub truncated: bool,
}

/// 远程文件处理器
///
/// 写/删操作在 src-tauri 侧先自动备份原文件（4.6，备份失败中止操作），
/// 再经人工确认流执行并写审计。
/// `path`、`grep` 等字符串参数由实现方做注入校验（禁 `;`、`|`、反引号、`$()`、`>`）。
pub trait OpsFileHandler: Send + Sync {
    /// 读取远程文本文件内容（单次最大返回 64KB，超出截断并标注 ...[truncated]）
    ///
    /// 返回内容、总字节数、总行数与 hash；hash 由实现方在本地计算
    /// （≤64KB 全量，>64KB 头/中/尾采样），可作为 `remoteEditFileByReplace`
    /// 的 `expectedHash`（仅 ≤64KB 可编辑文件）。
    fn read_remote_file(&self, server_id: &str, path: &str) -> Result<RemoteReadOutcome, String>;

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

    /// 在远程目录下递归匹配文件名称（正则匹配文件名或完整路径），返回匹配的完整路径列表
    ///
    /// # 参数
    /// - `path` - 目录绝对路径
    /// - `pattern` - 正则表达式（仅本地过滤，无注入限制）
    /// - `max_depth` - 递归深度（缺省 5，实现方按上限 20 截断）
    fn find_remote_files(
        &self,
        server_id: &str,
        path: &str,
        pattern: &str,
        max_depth: Option<u32>,
    ) -> Result<Vec<String>, String>;

    /// 在远程文件或目录内容中按正则搜索（grep -rn -E 语义），返回 path:line:content
    ///
    /// # 参数
    /// - `path` - 文件或目录绝对路径
    /// - `pattern` - 正则表达式（禁注入字符，与 remoteQueryLogs grep 同级校验）
    /// - `include` - 文件名过滤模式（可选，如 *.conf）
    /// - `max_results` - 最大返回条数（缺省 200，实现方按上限 1000 截断）
    fn grep_remote_file(
        &self,
        server_id: &str,
        path: &str,
        pattern: &str,
        include: Option<&str>,
        max_results: Option<u32>,
    ) -> Result<String, String>;

    /// 下载远程文件到本地应用数据区（远端只读，不改动服务器）
    ///
    /// 实现方职责：远端 stat 校验存在性与大小上限 → 落盘到应用数据区
    /// `downloads/<serverId>/` 目录（保留原文件名，同名自动重命名不覆盖）→ 写审计。
    fn download_remote_file(
        &self,
        server_id: &str,
        path: &str,
    ) -> Result<RemoteDownloadOutcome, String>;

    /// 上传本地文件到远程服务器指定路径（SFTP 传输，支持二进制）
    ///
    /// 实现方职责：本地源文件存在性与大小上限校验 → 远端预检（目录拒绝；
    /// 覆盖已存在文件前先快照原文件，超过备份上限拒绝覆盖）→ 风险判定与
    /// 确认门（与写工具同款，非交互流程命中阈值即拒）→ SFTP 上传 → 写审计。
    ///
    /// # 参数
    /// - `local_path` - 本地源文件绝对路径（智能体运行所在机器）
    /// - `path` - 远程目标文件绝对路径
    /// - `intent` - 变更意图说明，写入审计与确认卡片
    fn upload_remote_file(
        &self,
        server_id: &str,
        local_path: &str,
        path: &str,
        intent: &str,
    ) -> Result<RemoteUploadOutcome, String>;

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

    /// 创建远程新文件并写入完整内容（仅创建，已存在报错，无 overwrite）
    ///
    /// 内容不得超过 64KB（`util::file_hash::MAX_WRITE_BYTES`），超限直接拒绝。
    /// 写入前自动备份（新增快照）并经人工确认流执行，写审计。
    ///
    /// # 参数
    /// - `intent` - 变更意图说明，写入审计与确认卡片
    ///
    /// # 返回
    /// 写入结果（路径 + 行数 + 字节数 + hash），hash 可直接作为后续编辑的 `expectedHash`
    fn create_remote_file(
        &self,
        server_id: &str,
        path: &str,
        content: &str,
        intent: &str,
    ) -> Result<WriteOutcome, String>;

    /// 按精确匹配编辑远程已存在文件（`remoteEditFileByReplace`）
    ///
    /// 实现方职责：拉取全文 → 文件 >64KB 拒绝（超出可编辑上限）→ **先校验
    /// `expected_hash`**（不匹配返回当前 hash，提示重新 `remoteReadFile`，不进入
    /// 确认与写回流程）→ 调 `util::edit_engine::apply_edits` 逐条验证合成新全文
    /// （合成结果 >64KB 由引擎拒绝）→ **写回前重新拉取全文二次校验 hash**，
    /// 不符则中止 → 一次 `commit_remote_write` 写回（天然原子，含备份/确认/审计）。
    ///
    /// hash 是防呆机制：防止基于过期/截断内容编辑，不承诺抗恶意碰撞，
    /// 也不解决并发竞态（校验到写盘之间不原子，靠二次校验收口）。
    ///
    /// # 参数
    /// - `edits` - 编辑列表，顺序执行、任一失败全部不落盘（原子）
    /// - `expected_hash` - 必填，取自最近一次 remoteReadFile/remoteCreateFile/remoteEditFileByReplace 返回的 hash
    /// - `intent` - 变更意图说明，写入审计与确认卡片
    ///
    /// # 返回
    /// 编辑结果（编辑条数/替换处数/行数变化/新 hash），新 hash 可供链式编辑直接复用
    fn edit_remote_file_by_replace(
        &self,
        server_id: &str,
        path: &str,
        edits: Vec<FileEdit>,
        expected_hash: &str,
        intent: &str,
    ) -> Result<EditOutcome, String>;

    /// 删除远程服务器上的单个文件（目录删除走 remoteRunCommand）
    ///
    /// 删除前自动备份原文件到本地备份区，备份失败中止删除。
    ///
    /// # 参数
    /// - `intent` - 删除意图说明，写入审计与确认卡片
    fn delete_remote_file(&self, server_id: &str, path: &str, intent: &str) -> Result<(), String>;

    /// 按正则表达式替换远程单文件内容（替换全部匹配，replacement 支持 $1/${name} 捕获组）
    ///
    /// 替换前自动备份原文件到本地备份区，备份失败中止；经 4.5 人工确认流执行。
    /// 未匹配到任何内容时返回 0 且不写入、不备份。
    ///
    /// # 参数
    /// - `intent` - 变更意图说明，写入审计与确认卡片
    ///
    /// # 返回
    /// 实际替换处数
    fn regex_replace_remote_file(
        &self,
        server_id: &str,
        path: &str,
        pattern: &str,
        replacement: &str,
        intent: &str,
    ) -> Result<usize, String>;

    /// 预评估远程文件变更风险（供 TOOL_CALL_START 参数补充与引擎权限门槛判定）
    ///
    /// 与写/删/替换执行路径内部判定保持一致（同一实现），
    /// 实现方负责 low 档模型判定与模型不可用时的保守回退。
    ///
    /// # 参数
    /// - `server_id` - 目标服务器 ID
    /// - `tool_command` - 语义化工具命令（如 `remoteWriteFile /path`），与执行路径判定串一致以命中判定缓存
    /// - `intent` - 变更意图说明
    fn assess_mutation_risk(
        &self,
        server_id: &str,
        tool_command: &str,
        intent: &str,
    ) -> OpsRiskAssessVo;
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

/// 远程文件下载结果
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteDownloadOutcome {
    /// 本地保存绝对路径（应用数据区 downloads/<serverId>/ 目录下）
    pub local_path: String,
    /// 文件字节数（本地落盘实测）
    pub size_bytes: u64,
}

/// 远程文件上传结果
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteUploadOutcome {
    /// 本地源文件绝对路径
    pub local_path: String,
    /// 远程目标文件绝对路径
    pub remote_path: String,
    /// 文件字节数（本地源文件实测）
    pub size_bytes: u64,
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

    /// 预评估备份恢复风险（供 TOOL_CALL_START 参数补充与引擎权限门槛判定）
    ///
    /// 与恢复执行路径内部判定保持一致（同一实现、同一判定串，共享判定缓存），
    /// 实现方负责 low 档模型判定与模型不可用时的保守回退。
    ///
    /// # 参数
    /// - `file_uuid` - 备份条目 ID
    /// - `version` - 要恢复的版本（old / new）
    /// - `intent` - 恢复意图说明
    fn assess_restore_risk(&self, file_uuid: &str, version: &str, intent: &str) -> OpsRiskAssessVo;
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

// ─── database（数据库数据源） ────────────────────────────────────

/// 数据库数据源处理器
///
/// 对应设计文档 `docs/服务器运维智能体设计文档/04-运维智能体设计.md` §5.2.5b。
/// 提供数据源的查询、新增、连接测试、SQL 执行、表结构/会话/死锁/慢 SQL 排查与指标查询。
///
/// 所有方法为同步签名（与 [`OpsServerHandler`] 一致），实现方内部经 block_on
/// 桥接异步 Mapper 与连接池。
///
/// `exec_sql` / `kill_session` / `set_max_connections` 的风险分级、人工确认流、
/// SQL 审计落库与事件推送全部在 src-tauri 侧实现内部完成，本层只做数据透传；
/// 所有带 `datasource_id` 的方法由实现方先做会话数据源白名单校验。
/// 凭证解密只在实现方内部完成，本层不透传凭证明文。
pub trait OpsDatasourceHandler: Send + Sync {
    /// 新增数据源资产（写入后自动做连接测试并回写状态）
    ///
    /// 凭证（密码等）只允许加密后入库，不得落明文、不得回显。
    ///
    /// # 返回
    /// 新增数据源 ID
    fn add_datasource(&self, request: OpsDatasourceAddDto) -> Result<String, String>;

    /// 修改数据源资产信息（标签、位置、连接参数等），不影响数据库本身
    ///
    /// # 参数
    /// - `fields` - 待更新字段 JSON（name/dbType/host/port/database/username/authType/
    ///   credential/sslMode/driverParams/tags/location/groupId）；
    ///   credential 留空/不传表示保留原加密凭证
    fn update_datasource(&self, datasource_id: &str, fields: Value) -> Result<(), String>;

    /// 查询数据源列表（凭证脱敏置空）
    ///
    /// # 参数
    /// - `keyword` - 按名称/地址/库名过滤（可选）
    /// - `tag` - 按标签过滤（可选）
    fn list_datasources(
        &self,
        keyword: Option<&str>,
        tag: Option<&str>,
    ) -> Result<Vec<OpsDatasourceVo>, String>;

    /// 查询单个数据源详情（含最新指标与最近 SQL 执行记录）
    ///
    /// # 返回
    /// 数据源详情，不存在时返回 `Ok(None)`
    fn get_datasource(&self, datasource_id: &str) -> Result<Option<OpsDatasourceDetailVo>, String>;

    /// 数据源连接测试，返回连通性与延迟
    ///
    /// 复用 [`OpsTestConnectionVo`]（`os_release` 字段实现方可回填数据库版本）。
    fn test_datasource(&self, datasource_id: &str) -> Result<OpsTestConnectionVo, String>;

    /// 执行 SQL（写/DDL 经风险分级与人工确认，全量审计）
    ///
    /// # 参数
    /// - `database` - 目标库名（可选，缺省用数据源配置的库）
    /// - `intent` - 操作意图说明，写入审计与确认卡片（可选）
    fn exec_sql(
        &self,
        datasource_id: &str,
        database: Option<&str>,
        sql: &str,
        intent: Option<&str>,
    ) -> Result<OpsSqlResultVo, String>;

    /// 列出表/视图（Redis 数据源为键空间概览）
    fn list_tables(&self, datasource_id: &str) -> Result<Vec<OpsTableInfoVo>, String>;

    /// 查看表结构（列定义；Redis 数据源为键类型）
    fn describe_table(
        &self,
        datasource_id: &str,
        table: &str,
    ) -> Result<Vec<OpsColumnInfoVo>, String>;

    /// 当前会话/连接列表（含线程、状态、执行中的 SQL）
    ///
    /// # 参数
    /// - `state` - 按状态过滤（可选，如 active / idle / Sleep）
    fn list_sessions(
        &self,
        datasource_id: &str,
        state: Option<&str>,
    ) -> Result<Vec<OpsDbSessionVo>, String>;

    /// 查询当前死锁与锁等待
    fn query_deadlocks(&self, datasource_id: &str) -> Result<Vec<OpsDeadlockInfoVo>, String>;

    /// 慢 SQL 排行
    ///
    /// # 参数
    /// - `top_n` - 返回条数（可选，缺省由实现方按 10 处理）
    fn query_slow_sql(
        &self,
        datasource_id: &str,
        top_n: Option<i64>,
    ) -> Result<Vec<OpsSlowSqlVo>, String>;

    /// 终止会话/执行线程（高危，固定经确认流与审计）
    ///
    /// # 参数
    /// - `kill_query` - 仅终止当前查询（可选，缺省终止整个会话）
    fn kill_session(
        &self,
        datasource_id: &str,
        session_id: &str,
        kill_query: Option<bool>,
    ) -> Result<OpsSqlResultVo, String>;

    /// 运行期设置最大连接数（高危，固定经确认流与审计；重启后是否生效由实现方说明）
    fn set_max_connections(
        &self,
        datasource_id: &str,
        max_connections: i64,
    ) -> Result<OpsSqlResultVo, String>;

    /// 查询数据源指标采样序列（仿 [`OpsMonitorHandler::query_metrics`]）
    ///
    /// # 参数
    /// - `metric` - 指标列名过滤（可选，缺省返回全量列）
    /// - `minutes` - 回看时长（分钟），实现方按上限截断
    fn query_metrics(
        &self,
        datasource_id: &str,
        metric: Option<&str>,
        minutes: Option<i64>,
    ) -> Result<Vec<OpsDatasourceMetricSampleVo>, String>;
}

/// 新增数据源请求 DTO
///
/// 与 src-tauri 侧 `commands::datasource::AddDatasourceReq` 字段对齐。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsDatasourceAddDto {
    /// 数据源名
    pub name: String,
    /// 数据库类型：mysql / mariadb / postgresql / sqlite / mssql / redis
    pub db_type: String,
    /// 连接地址（sqlite 为文件路径）
    pub host: String,
    /// 端口（缺省由实现方按数据库类型默认端口处理；sqlite 为 0）
    pub port: Option<u16>,
    /// 库名 / 连接参数（sqlite 为文件路径；redis 为 db 序号 0-15）
    pub database: Option<String>,
    /// 登录用户
    pub username: Option<String>,
    /// 认证方式：password / ssl_client_cert / no_auth（缺省 password）
    pub auth_type: Option<String>,
    /// 明文凭证，加密后入库，不落库明文、不回显
    pub credential: String,
    /// SSL 模式：disabled / prefer / require / verify_ca / verify_full（缺省 disabled）
    pub ssl_mode: Option<String>,
    /// 驱动参数 JSON 字符串
    pub driver_params: Option<String>,
    /// 标签，逗号分隔
    pub tags: Option<String>,
    /// 机房/位置
    pub location: Option<String>,
    /// 分组 ID
    pub group_id: Option<String>,
}

/// 数据源视图 VO（列表项；凭证字段不下发）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsDatasourceVo {
    /// 数据源 ID
    pub id: String,
    /// 数据源名
    pub name: String,
    /// 数据库类型：mysql / mariadb / postgresql / sqlite / mssql / redis
    pub db_type: String,
    /// 连接地址（sqlite 为文件路径）
    pub host: String,
    /// 端口（sqlite 为 0）
    pub port: u16,
    /// 库名 / 连接参数（sqlite 为文件路径；redis 为 db 序号 0-15）
    pub database: String,
    /// 登录用户
    pub username: String,
    /// 认证方式：password / ssl_client_cert / no_auth
    pub auth_type: String,
    /// SSL 模式：disabled / prefer / require / verify_ca / verify_full
    pub ssl_mode: String,
    /// 标签列表
    pub tags: Vec<String>,
    /// 机房/位置
    pub location: Option<String>,
    /// 分组 ID
    pub group_id: Option<String>,
    /// 实时状态：online / warning / offline
    pub status: String,
    /// 最近连通时间
    pub last_connected_at: Option<String>,
}

/// 数据源详情 VO（基础信息 + 最新指标 + 最近 SQL 执行记录）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsDatasourceDetailVo {
    /// 资产基础信息
    #[serde(flatten)]
    pub datasource: OpsDatasourceVo,
    /// 最新一条指标采样
    pub latest_metric: Option<OpsDatasourceMetricSampleVo>,
    /// 最近 SQL 执行记录（来自 ops_sql_exec_record）
    pub recent_sql_records: Vec<OpsSqlRecordBriefVo>,
}

/// SQL 执行记录摘要 VO（数据源详情「最近 SQL 记录」用）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsSqlRecordBriefVo {
    /// 执行时间
    pub time: String,
    /// 目标库名
    pub database: Option<String>,
    /// 执行 SQL（截断存储）
    pub sql_text: String,
    /// SQL 类型：select / insert / update / delete / ddl / other / redis_command
    pub sql_type: String,
    /// 风险等级：safe / low / medium / high / critical
    pub risk: String,
    /// 执行结果：success / failed / blocked / cancelled
    pub status: String,
    /// 影响行数
    pub rows_affected: Option<i64>,
    /// 操作者：agent / agent-auto / agent-cron / user
    pub operator: Option<String>,
}

/// SQL 执行结果 VO（execSql / killSession / setMaxConnections 共用）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsSqlResultVo {
    /// 是否执行成功
    pub success: bool,
    /// SQL 类型：select / insert / update / delete / ddl / other / redis_command
    pub sql_type: String,
    /// 风险等级：safe / low / medium / high / critical（未评估为 None）
    pub risk: Option<String>,
    /// 风险判定说明 / SQL 解释（一句大白话，供前端执行卡片展示）
    pub explanation: Option<String>,
    /// 结果集列名（查询类语句）
    pub columns: Vec<String>,
    /// 结果集行数据（与 columns 对齐；写入类语句为空）
    pub rows: Vec<Vec<Value>>,
    /// 影响行数（写入/DDL）
    pub rows_affected: Option<i64>,
    /// 结果集是否被截断
    pub truncated: bool,
    /// 执行耗时（毫秒）
    pub duration_ms: Option<u64>,
    /// 附加说明（如 kill/set 生效说明、拒绝原因）
    pub message: Option<String>,
    /// 失败原因
    pub error: Option<String>,
}

/// 表/视图信息 VO
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsTableInfoVo {
    /// 表名（Redis 数据源为键名）
    pub name: String,
    /// 类型：table / view / redis_key
    pub table_type: String,
    /// 估算行数
    pub row_count: Option<i64>,
    /// 占用大小（MB）
    pub size_mb: Option<f64>,
    /// 表注释
    pub comment: Option<String>,
}

/// 列定义 VO
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsColumnInfoVo {
    /// 列名（Redis 数据源为键名）
    pub name: String,
    /// 数据类型（Redis 数据源为 TYPE 结果）
    pub data_type: String,
    /// 是否可空
    pub nullable: bool,
    /// 是否主键
    pub primary_key: bool,
    /// 默认值
    pub default_value: Option<String>,
    /// 列注释
    pub comment: Option<String>,
}

/// 数据库会话 VO
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsDbSessionVo {
    /// 会话/线程 ID（MySQL processlist ID / PG pid / Redis client id）
    pub session_id: String,
    /// 登录用户
    pub user: Option<String>,
    /// 客户端地址
    pub host: Option<String>,
    /// 当前库
    pub database: Option<String>,
    /// 命令类型（MySQL COMMAND 列）
    pub command: Option<String>,
    /// 会话状态（active / idle / Sleep 等）
    pub state: Option<String>,
    /// 当前状态持续秒数
    pub duration_sec: Option<i64>,
    /// 正在执行的 SQL（截断）
    pub current_sql: Option<String>,
    /// 等待事件（PG wait_event 等）
    pub wait_event: Option<String>,
}

/// 死锁/锁等待信息 VO
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsDeadlockInfoVo {
    /// 等待方会话 ID
    pub session_id: String,
    /// 会话状态（如 LOCK WAIT）
    pub state: Option<String>,
    /// 阻塞方会话 ID
    pub blocking_session_id: Option<String>,
    /// 登录用户
    pub user: Option<String>,
    /// 当前库
    pub database: Option<String>,
    /// 已等待秒数
    pub wait_sec: Option<i64>,
    /// 等待中的 SQL（截断）
    pub current_sql: Option<String>,
    /// 死锁详情原文（如 SHOW ENGINE INNODB STATUS 的 LATEST DETECTED DEADLOCK 段）
    pub detail: Option<String>,
}

/// 慢 SQL 条目 VO
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsSlowSqlVo {
    /// SQL 文本/摘要（截断）
    pub sql_text: String,
    /// 所属库
    pub database: Option<String>,
    /// 执行次数
    pub exec_count: Option<i64>,
    /// 累计耗时（毫秒）
    pub total_time_ms: Option<f64>,
    /// 平均耗时（毫秒）
    pub avg_time_ms: Option<f64>,
    /// 最大单次耗时（毫秒）
    pub max_time_ms: Option<f64>,
    /// 累计扫描行数
    pub rows_examined: Option<i64>,
    /// 累计返回行数
    pub rows_sent: Option<i64>,
    /// 最近执行时间
    pub last_seen: Option<String>,
}

/// 数据源指标采样 VO
///
/// 列与 `ops_datasource_metric` 表对齐（七大类指标）；不存在语义的列为 0，
/// 复制类无主从时为 -1。注意与服务器指标的 [`OpsMetricSampleVo`] 是不同结构。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsDatasourceMetricSampleVo {
    /// 数据源 ID
    pub datasource_id: String,
    /// 采样时间
    pub timestamp: String,
    /// 是否连通（探测失败时其余字段为 0）
    pub connected: bool,
    /// 探测延迟（毫秒）
    pub latency_ms: Option<f64>,
    // ① 连接与会话
    /// 当前连接数
    pub active_conns: Option<f64>,
    /// 连接上限
    pub max_conns: Option<f64>,
    /// 连接使用率（%）
    pub conn_used_pct: Option<f64>,
    /// 历史最大使用连接数
    pub max_used_conns: Option<f64>,
    /// 活跃会话/正在执行数
    pub threads_running: Option<f64>,
    /// 总会话数
    pub threads_connected: Option<f64>,
    /// 累计创建线程数（差值）
    pub threads_created: Option<f64>,
    /// 空闲/Sleep 会话数
    pub sleep_conns: Option<f64>,
    /// 连接拒绝/中止数（差值）
    pub aborted_conns: Option<f64>,
    /// 长查询会话数
    pub long_running_queries: Option<f64>,
    /// 长事务会话数
    pub long_running_txs: Option<f64>,
    // ② 吞吐量与性能
    /// 每秒查询数
    pub qps: Option<f64>,
    /// 每秒 SELECT
    pub qps_select: Option<f64>,
    /// 每秒 INSERT
    pub qps_insert: Option<f64>,
    /// 每秒 UPDATE
    pub qps_update: Option<f64>,
    /// 每秒 DELETE
    pub qps_delete: Option<f64>,
    /// 每秒 COMMIT
    pub qps_commit: Option<f64>,
    /// 每秒事务数
    pub tps: Option<f64>,
    /// 窗口内慢查询数
    pub slow_queries: Option<f64>,
    /// 慢查询率（%）
    pub slow_query_rate: Option<f64>,
    /// 全表扫描次数（差值）
    pub select_scan: Option<f64>,
    /// 全连接扫描次数（差值）
    pub full_join_scan: Option<f64>,
    /// 临时表落盘数（差值）
    pub tmp_disk_tables: Option<f64>,
    /// 排序合并次数（差值）
    pub sort_merge_passes: Option<f64>,
    // ③ 锁与并发
    /// 行锁等待次数（差值）
    pub row_lock_waits: Option<f64>,
    /// 平均行锁等待（µs）
    pub row_lock_wait_us: Option<f64>,
    /// 表锁等待次数（差值）
    pub table_lock_waits: Option<f64>,
    /// 窗口内死锁数（差值）
    pub deadlocks: Option<f64>,
    /// 当前阻塞会话数
    pub blocking_sessions: Option<f64>,
    // ④ 缓存效率
    /// 缓冲池命中率（%）
    pub buffer_pool_hit_ratio: Option<f64>,
    /// 缓冲池使用率（%）
    pub buffer_pool_used_pct: Option<f64>,
    /// 脏页比例（%）
    pub dirty_page_pct: Option<f64>,
    // ⑤ 复制状态（无主从时为 -1）
    /// 复制 IO 线程：1 运行 / 0 停止 / -1 无复制
    pub repl_io_running: Option<f64>,
    /// 复制 SQL 线程：1 运行 / 0 停止 / -1 无复制
    pub repl_sql_running: Option<f64>,
    /// 主从延迟秒（-1 无复制）
    pub repl_lag_sec: Option<f64>,
    /// relay log 待应用字节
    pub relay_log_pending: Option<f64>,
    // ⑥ 空间与容量
    /// 数据大小（MB）
    pub data_size_mb: Option<f64>,
    /// 索引大小（MB）
    pub index_size_mb: Option<f64>,
    /// 碎片/可回收空间（MB）
    pub data_free_mb: Option<f64>,
    /// binlog/redo/WAL 估算占用（MB）
    pub log_size_mb: Option<f64>,
    // ⑦ 错误与异常
    /// 连接错误计数（差值）
    pub connection_errors: Option<f64>,
    /// 事务回滚率（%）
    pub rollback_rate: Option<f64>,
    /// 已打开表数
    pub open_tables: Option<f64>,
    /// 长尾指标 JSON（各库表大小 Top、阻塞明细、Redis 专属等）
    pub extra_json: Option<String>,
}

// ─── resource（中间件 / 应用）与 topology（依赖拓扑） ─────────────

/// 中间件 / 应用资源摘要（列表与详情共用）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsResourceVo {
    pub id: String,
    /// middleware / app
    pub kind: String,
    pub type_code: String,
    pub type_label: String,
    pub name: String,
    pub server_id: String,
    pub server_name: Option<String>,
    pub app_id: String,
    pub address: String,
    pub data_plane: String,
    pub status: String,
    pub status_text: String,
    /// 是否需要凭证（凭证已保存 / 类型要求凭证但尚未保存）
    pub needs_auth: bool,
    pub enabled: bool,
    pub install_type: String,
    pub tags: Vec<String>,
    pub group_name: Option<String>,
    pub last_collect_at: Option<String>,
    pub last_probe_at: Option<String>,
    /// 未恢复告警数
    pub alert_count: u32,
    /// 最新指标（按 profile 指标顺序，最多约 12 项）
    pub metrics: Vec<OpsResourceMetricVo>,
}

/// 资源最新指标
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsResourceMetricVo {
    pub key: String,
    pub label: String,
    pub unit: String,
    pub value: f64,
    pub text: Option<String>,
}

/// 资源告警规则
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsResourceRuleVo {
    pub metric_key: String,
    pub metric_label: String,
    pub op: String,
    pub warning: Option<f64>,
    pub critical: Option<f64>,
    pub for_secs: i64,
    pub enabled: bool,
}

/// 资源上下游关系
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsResourceRelationVo {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub type_code: String,
    pub origin: String,
}

/// 资源详情（基础信息 + 指标 + 规则 + 依赖 + 承载主机上的邻居）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsResourceDetailVo {
    #[serde(flatten)]
    pub resource: OpsResourceVo,
    /// 依赖本资源的上游（故障影响面）
    pub upstream: Vec<OpsResourceRelationVo>,
    /// 本资源依赖的下游
    pub downstream: Vec<OpsResourceRelationVo>,
    /// 同机部署的其它资源（便于回答「这台机器上还有什么」）
    pub co_located: Vec<OpsResourceRelationVo>,
    pub rules: Vec<OpsResourceRuleVo>,
    /// 最近一次采集错误（有则返回）
    pub last_error: Option<String>,
}

/// 资源分页结果
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsResourcePageVo {
    pub page: u32,
    pub page_size: u32,
    pub total: u64,
    pub has_more: bool,
    pub records: Vec<OpsResourceVo>,
}

/// 资源类型（profile）摘要，供智能体选择 typeCode 与填写地址/参数
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsResourceTypeVo {
    pub type_code: String,
    pub label: String,
    pub kind: String,
    pub default_port: u16,
    pub data_plane: String,
    pub requires_credential: bool,
    pub address_hint: String,
    pub params_hint: String,
    /// 核心指标键与中文名
    pub metrics: Vec<String>,
}

/// 新增资源请求
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsResourceAddDto {
    pub type_code: String,
    pub name: String,
    pub server_id: String,
    pub address: String,
    pub credential: Option<String>,
    pub params_json: Option<String>,
    pub probe_url: Option<String>,
    pub install_type: Option<String>,
    pub data_plane: Option<String>,
    pub app_id: Option<String>,
    pub tags: Option<String>,
    pub group_name: Option<String>,
    pub enabled: Option<bool>,
}

/// 资源连接测试结果
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsResourceTestVo {
    pub ok: bool,
    pub status_text: String,
    pub samples: Vec<OpsResourceTestSampleVo>,
}

/// 资源连接测试采样
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsResourceTestSampleVo {
    pub key: String,
    pub label: String,
    pub unit: String,
    pub value: f64,
    pub text: Option<String>,
}

/// 拓扑节点
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsTopologyNodeVo {
    pub id: String,
    pub name: String,
    /// server / resource / workload / app
    pub kind: String,
    pub type_code: String,
    pub status: String,
    pub server_id: Option<String>,
    pub server_name: Option<String>,
}

/// 拓扑边
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsTopologyEdgeVo {
    pub from: String,
    pub to: String,
    /// depends / runs_on
    pub edge_kind: String,
    pub origin: String,
}

/// 拓扑图（可过滤）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsTopologyGraphVo {
    pub nodes: Vec<OpsTopologyNodeVo>,
    pub edges: Vec<OpsTopologyEdgeVo>,
    pub total_nodes: usize,
    pub total_edges: usize,
    pub message: Option<String>,
}

/// 中间件 / 应用与依赖拓扑处理器
///
/// 查询只读直读 mapper / 图库；新增、修改、删除在 src-tauri 侧完成校验、凭证加密、
/// 图库同步与审计，凭证永不回显。
pub trait OpsResourceHandler: Send + Sync {
    /// 全部内置资源类型（typeCode / 默认端口 / 地址示例 / 核心指标）
    fn list_resource_types(&self) -> Result<Vec<OpsResourceTypeVo>, String>;

    /// 分页 / 检索资源；所有过滤条件可组合
    fn search_resources(
        &self,
        keyword: Option<&str>,
        kind: Option<&str>,
        type_code: Option<&str>,
        status: Option<&str>,
        server_id: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> Result<OpsResourcePageVo, String>;

    /// 按资源 ID 或名称查询详情（名称重复时返回错误并提示用 ID）
    fn get_resource(&self, id_or_name: &str) -> Result<Option<OpsResourceDetailVo>, String>;

    /// 新增资源并种下默认告警规则；返回新资源 ID
    fn add_resource(&self, request: OpsResourceAddDto) -> Result<String, String>;

    /// 修改资源字段；fields 为部分更新 JSON
    fn update_resource(&self, resource_id: &str, fields: Value) -> Result<(), String>;

    /// 删除资源（连带规则 / 指标 / 采集日志 / 告警 / 图节点）；不可逆
    fn remove_resource(&self, resource_id: &str) -> Result<(), String>;

    /// 用已保存配置真实采集一次（不落库），验证地址 / 凭证
    fn test_resource(&self, resource_id: &str) -> Result<OpsResourceTestVo, String>;

    /// 查询依赖拓扑；server 支持服务器 ID / 名称 / IP，kind 支持 server/resource/workload/app
    fn query_topology(
        &self,
        server: Option<&str>,
        kind: Option<&str>,
        keyword: Option<&str>,
        include_workloads: bool,
    ) -> Result<OpsTopologyGraphVo, String>;

    /// 查询单节点上下游（资源 ID 或名称）
    fn resource_relations(&self, id_or_name: &str) -> Result<OpsResourceDetailVo, String>;

    /// 新增人工依赖边（`from` 依赖 `to`，两端须为已纳管资源；幂等）
    fn add_dependency(&self, from: &str, to: &str) -> Result<(), String>;

    /// 删除依赖边（人工 / 自动推断的边都可删除；幂等）
    fn remove_dependency(&self, from: &str, to: &str) -> Result<(), String>;
}
