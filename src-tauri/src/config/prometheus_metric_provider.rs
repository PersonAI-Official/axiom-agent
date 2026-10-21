//! Prometheus 外部指标 Provider
//!
//! 支持两种查询 API 形态（同一套字段级 merge 逻辑，仅传输层不同）：
//! - `Native`：Prometheus / VictoriaMetrics 原生查询（GET {base}/api/v1/query 即时；GET
//!   {base}/api/v1/query_range 范围，其 `start` / `end` 为 **Unix 秒**——本地真例 e2e-prom 实测：
//!   毫秒 → `400 bad_data: exceeded maximum resolution of 11,000 points per timeseries`，秒 → `200`；Bearer 可选）
//! - `Custom`：业务封装的自定义 query 端点（URL 由用户配置完整端点，鉴权方式可选无/Bearer/Token，
//!   参数约定 promql / start / end（Unix 毫秒）/ step，响应形状兼容解析）
//!
//! 通过 HTTP 查询 node_exporter 风格的资源指标，
//! 仅覆盖资源维度；服务/容器/URL 探测仍由 SSH Provider 提供，采集侧做字段级混合。

use std::collections::{BTreeSet, HashMap};
use std::time::Instant;

use crab_storage::OpsServerPo;
use tokio::sync::Mutex;

use super::http_egress;
use super::metric_provider::{MetricProvider, MetricSample};

/// 标签并集并行归并的分块粒度（序列数）；不超过该规模直接单线程，避免线程创建开销
const PARALLEL_MERGE_CHUNK_SERIES: usize = 512;
/// 超过该字节数的响应体在阻塞线程池里做 `serde_json` 解析，避免长时间占住 async 运行时
const PARSE_BLOCKING_MIN_BYTES: usize = 1024 * 1024;

/// 查询 API 形态
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueryApi {
    /// 原生 Prometheus / VictoriaMetrics：GET {base}/api/v1/query?query=...，Bearer 可选；
    /// 范围查询 `/api/v1/query_range` 的 `start` / `end` 必须是 Unix **秒**（真例实测毫秒 → 400 bad_data）
    Native,
    /// 业务封装（自定义端点）：GET {用户配置的完整 query 端点}，
    /// 鉴权方式可选（无 / Bearer / Token），参数约定 promql / start / end（Unix 毫秒）/ step
    Custom,
}

impl QueryApi {
    /// 解析配置的 apiType（**宽松版**，保留既有调用点签名）：白名单见 [`Self::from_config_strict`]；
    /// 未知值按原生处理并打 WARN。历史遗留的业务封装字面量**不再在此兼容**——它已由
    /// `migrations/V1_1_7_20261021__ops_obs_source.sql` 幂等归一为 `custom`（迁移先于任何查询执行）
    pub fn from_config(value: &str) -> Self {
        match Self::from_config_strict(value) {
            Ok(api) => api,
            Err(reason) => {
                tracing::warn!(api_type = %value, %reason, "未知的指标源 apiType，暂按原生 Prometheus 处理");
                QueryApi::Native
            }
        }
    }

    /// 严格解析 apiType：空 / `prometheus` / `native` → 原生，`custom` → 业务封装；
    /// **其它值 → 明确报错**（失败要响，不静默当原生）。报错文案与保存路径白名单
    /// （`commands/ops/obs_source_commands.rs::normalize_api_type`）同口径。
    /// 调用点目前仍是宽松版 [`Self::from_config`]（属 `commands/ops/server_commands.rs`，
    /// 不在本卡写范围）；切到本函数即得到用户可见的明确报错。
    pub fn from_config_strict(value: &str) -> Result<Self, String> {
        let v = value.trim();
        if v.is_empty() || v.eq_ignore_ascii_case("prometheus") || v.eq_ignore_ascii_case("native") {
            return Ok(QueryApi::Native);
        }
        if v.eq_ignore_ascii_case("custom") {
            return Ok(QueryApi::Custom);
        }
        Err(format!(
            "未知的指标源 apiType「{value}」：仅支持 prometheus / custom；请在 设置 → 运维配置 → 采集 中重新选择"
        ))
    }
}

/// 业务封装鉴权方式（自定义端点用；原生恒为 Bearer 可选）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthScheme {
    /// 不带鉴权头
    None,
    /// Authorization: Bearer <token>（历史值 "token" 方案已并入 Bearer）
    Bearer,
}

impl AuthScheme {
    /// 解析配置的鉴权方式；缺省 / 非法值 / 历史值 "token" 均回退 Bearer
    pub fn from_config(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "none" | "no" => AuthScheme::None,
            _ => AuthScheme::Bearer,
        }
    }
}

/// 指标序列查询结果（ad-hoc 查询控制台用）
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetricSeries {
    /// 序列标签（按 key 排序）
    pub labels: Vec<(String, String)>,
    /// 采样点 [Unix 毫秒, 值]
    pub points: Vec<(i64, f64)>,
}

/// 从查询响应的序列标签聚合「标签名 → 取值并集」（业务封装（custom）指标源深钻标签用，纯函数）。
///
/// - 输入是 `parse_series_results` 解析出的序列 → 与指标控制台查询共用同一信封解析口径，
///   不针对某个具体网关接口硬编码；
/// - **无任何上限**：标签名与取值都返回全量（去重后）；
/// - 取值：同一标签名下去重并按字典序（`BTreeSet`，与分块并行归并无关，结果确定）；
/// - 标签名：非 `__` 前缀优先（内部标签靠后），组内字典序；
/// - 序列规模大于 `PARALLEL_MERGE_CHUNK_SERIES` 时用 `std::thread::scope` 分块并行归并，
///   小规模直接单线程，避免线程创建开销。
pub fn merge_series_label_values(series: &[MetricSeries]) -> Vec<(String, Vec<String>)> {
    let merged = if series.len() <= PARALLEL_MERGE_CHUNK_SERIES {
        union_chunk(series)
    } else {
        let workers = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
            .clamp(1, series.len().div_ceil(PARALLEL_MERGE_CHUNK_SERIES));
        let chunk_size = series.len().div_ceil(workers);
        std::thread::scope(|scope| {
            let handles: Vec<_> = series
                .chunks(chunk_size)
                .map(|chunk| scope.spawn(move || union_chunk(chunk)))
                .collect();
            let mut acc: HashMap<String, BTreeSet<String>> = HashMap::new();
            for handle in handles {
                let part = handle.join().expect("标签并集并行归并线程异常");
                for (name, values) in part {
                    acc.entry(name).or_default().extend(values);
                }
            }
            acc
        })
    };
    let mut names: Vec<String> = merged.keys().cloned().collect();
    // 非 `__` 内部标签优先，组内字典序
    names.sort_by(|a, b| {
        a.starts_with("__")
            .cmp(&b.starts_with("__"))
            .then_with(|| a.cmp(b))
    });
    names
        .into_iter()
        .map(|name| {
            let values = merged
                .get(&name)
                .map(|vs| vs.iter().cloned().collect())
                .unwrap_or_default();
            (name, values)
        })
        .collect()
}

/// 单块内的并集（`BTreeSet` 天然去重 + 字典序，便于分块并行后无损合并）
fn union_chunk(series: &[MetricSeries]) -> HashMap<String, BTreeSet<String>> {
    let mut acc: HashMap<String, BTreeSet<String>> = HashMap::new();
    for s in series {
        for (name, value) in &s.labels {
            let name = name.trim();
            let value = value.trim();
            if name.is_empty() || value.is_empty() {
                continue;
            }
            acc.entry(name.to_string())
                .or_default()
                .insert(value.to_string());
        }
    }
    acc
}

/// 连通性测试结果（「测试连接」用）
#[derive(Debug, Clone, serde::Serialize)]
pub struct MetricSourceTestReport {
    /// 测试查询耗时（毫秒）
    pub elapsed_ms: u64,
    /// 测试查询（vector(1)）返回的序列数（恒 1）
    pub series_count: usize,
    /// 实际鉴权 scheme："Bearer" / "Token" / ""（无鉴权）
    pub auth_scheme: String,
}

/// Prometheus 指标源
pub struct PrometheusMetricProvider {
    base_url: String,
    token: Option<String>,
    allowlist: Vec<String>,
    allow_intranet: bool,
    /// 查询 API 形态（配置变更时上层会重建 Provider）
    api: QueryApi,
    /// 业务封装鉴权方式（原生恒为 Bearer 可选；配置变更时上层会重建 Provider）
    auth_scheme: AuthScheme,
    /// 业务封装映射路径（序列数组点路径，如 data / data.result；None = 原生 data.result）
    series_path: Option<String>,
    /// 上次网络累计字节数（server_id -> (rx_bytes, tx_bytes, 采样时刻)）
    prev_net: Mutex<HashMap<String, (u64, u64, Instant)>>,
    /// 上次磁盘累计字节数（server_id -> (read_bytes, write_bytes, 采样时刻)）
    prev_disk: Mutex<HashMap<String, (u64, u64, Instant)>>,
}

impl PrometheusMetricProvider {
    pub fn new(
        base_url: String,
        token: Option<String>,
        allowlist: Vec<String>,
        allow_intranet: bool,
        api: QueryApi,
        auth_scheme: AuthScheme,
        series_path: Option<String>,
    ) -> Self {
        // 原生恒用标准形状 data.result；业务封装按映射路径导航（缺省 data，业务封装惯例）
        let series_path = match api {
            QueryApi::Native => None,
            QueryApi::Custom => Some(
                series_path
                    .filter(|p| !p.trim().is_empty())
                    .unwrap_or_else(|| "data".to_string()),
            ),
        };
        // 业务封装端点由用户按网关要求配置（尾斜杠可能是语义的一部分——真实网关对缺斜杠
        // 形式会 301，而出网层有意不跟随重定向），故**原样使用**；原生形态需要拼接
        // `/api/v1/...` 路径，去掉尾斜杠避免出现 `//api`。
        let base_url = match api {
            QueryApi::Native => base_url.trim_end_matches('/').to_string(),
            QueryApi::Custom => base_url,
        };
        Self {
            base_url,
            token,
            allowlist,
            allow_intranet,
            api,
            auth_scheme,
            series_path,
            prev_net: Mutex::new(HashMap::new()),
            prev_disk: Mutex::new(HashMap::new()),
        }
    }

    /// 鉴权头 (scheme, token)：原生恒为 Bearer；业务封装按配置（None = 不带鉴权头）。
    /// 无 Token 或鉴权方式为 None 时返回 None
    fn auth_pair(&self) -> Option<(&'static str, &str)> {
        let token = self.token.as_deref()?;
        if token.is_empty() {
            return None;
        }
        let scheme = match self.api {
            QueryApi::Native => "Bearer",
            QueryApi::Custom => match self.auth_scheme {
                AuthScheme::Bearer => "Bearer",
                AuthScheme::None => return None,
            },
        };
        Some((scheme, token))
    }

    /// 原生范围查询 URL：`start` / `end` 必须是 **Unix 秒**（Prometheus 只接受秒或 RFC3339）。
    /// 本地真例 e2e-prom 实测：`start=<秒>&end=<秒>&step=60` → `200` + matrix；
    /// 把毫秒当秒 → `400 bad_data: exceeded maximum resolution of 11,000 points per timeseries`。
    /// 本函数只拼串、不换算（单位由调用方按协议给；明显是毫秒的值由 `ensure_unix_seconds` 拦下）
    fn native_range_url(
        base_url: &str,
        encoded_promql: &str,
        start_secs: u64,
        end_secs: u64,
        step_secs: u64,
    ) -> String {
        format!(
            "{base_url}/api/v1/query_range?query={encoded_promql}&start={start_secs}&end={end_secs}&step={step_secs}"
        )
    }

    /// 原生即时查询 URL：**无 start/end**（真例 e2e-prom 实测 `/api/v1/query?query=up` 直接 200，
    /// 不需要任何时间参数）
    fn native_instant_url(base_url: &str, encoded_promql: &str) -> String {
        format!("{base_url}/api/v1/query?query={encoded_promql}")
    }

    /// 原生时间戳单位守门：`start` / `end` 只接受 Unix 秒；收到**疑似毫秒**时提前明确报错，
    /// 不让用户对着上游那句 `400 bad_data: exceeded maximum resolution of 11,000 points per timeseries` 猜原因。
    ///
    /// 阈值取 **1e12（13 位）**：真实毫秒时间戳（2001-09 之后）都 ≥ 1e12，一定被拦；
    /// 而“秒”要到公元 33658 年才够 1e12，故正常秒值与 1e11 附近的边界值都不会被误拦。
    /// 这是启发式守门（不是单位换算），毫秒量级偏小（12 位）的历史时间戳仍会漏到上游，由其 400 兜底。
    fn ensure_unix_seconds(label: &str, v: u64) -> Result<(), String> {
        if v >= 1_000_000_000_000 {
            return Err(format!(
                "原生 Prometheus 的 {label} 需要 Unix 秒（10 位），收到疑似毫秒的时间戳 {v}（13 位）：请按秒传参（毫秒 ÷ 1000）。对照：真例 Prometheus 收到毫秒会返回 400 bad_data: exceeded maximum resolution of 11,000 points per timeseries"
            ));
        }
        Ok(())
    }

    /// 业务封装查询 URL：**原样使用**用户配置的端点（含尾斜杠，不做路径改写；
    /// 真实网关对缺尾斜杠形式会 301，而出网层有意不跟随重定向），
    /// 端点自带 query 串时用 `&` 追加参数。
    fn custom_query_url(
        base_url: &str,
        encoded_promql: &str,
        start_ms: u64,
        end_ms: u64,
        step_secs: u64,
    ) -> String {
        format!(
            "{}{}promql={encoded_promql}&start={start_ms}&end={end_ms}&step={step_secs}",
            base_url,
            if base_url.contains('?') { "&" } else { "?" }
        )
    }

    /// 业务封装取响应：先按配置鉴权（Bearer / 无），401/403 自动换 Token scheme 重试
    /// （业务网关鉴权 scheme 各异的兼容策略，与链路查询 trace_fetch 一致）。
    /// 返回 (HTTP 状态码, 响应体, 实际鉴权 scheme："Bearer" / "Token" / ""（无鉴权）)
    async fn fetch_custom(
        &self,
        url: &str,
        max_bytes: Option<usize>,
    ) -> Result<(u16, String, &'static str), String> {
        let (status, body) = http_egress::fetch_text(
            url,
            &self.allowlist,
            self.allow_intranet,
            self.auth_pair(),
            max_bytes,
        )
        .await
        .map_err(|e| format!("{e}"))?;
        let has_token = self.token.as_deref().is_some_and(|t| !t.is_empty());
        let used_bearer = self.auth_pair().is_some();
        if !(matches!(status, 401 | 403) && has_token) {
            return Ok((status, body, if used_bearer { "Bearer" } else { "" }));
        }
        let (status, body) = http_egress::fetch_text(
            url,
            &self.allowlist,
            self.allow_intranet,
            self.token
                .as_deref()
                .filter(|t| !t.is_empty())
                .map(|t| ("Token", t)),
            max_bytes,
        )
        .await
        .map_err(|e| format!("{e}"))?;
        Ok((status, body, "Token"))
    }

    /// 服务器实例标签：恒用 `host:port`。
    ///
    /// 已废弃：服务器级「指标实例」（`ops_server.metric_instance`）随「服务器级指标源」概念一并移除
    /// （外部指标源不再参与服务器采集），本函数不再读取该列，列仅为兼容保留。
    fn instance_label(&self, server: &OpsServerPo) -> String {
        format!("{}:{}", server.host, server.port)
    }

    /// 查询单值：按 API 形态分发到原生 / 业务封装实现
    async fn query_first_value(&self, query: &str) -> Result<f64, String> {
        match self.api {
            QueryApi::Native => self.query_first_value_native(query).await,
            QueryApi::Custom => self.query_first_value_custom(query).await,
        }
    }

    /// 原生 Prometheus 即时查询：GET {base}/api/v1/query?query=...，Bearer 鉴权
    async fn query_first_value_native(&self, query: &str) -> Result<f64, String> {
        let encoded: String = url::form_urlencoded::byte_serialize(query.as_bytes()).collect();
        let url = format!("{}/api/v1/query?query={encoded}", self.base_url);
        let (status, body) = http_egress::fetch_text(
            &url,
            &self.allowlist,
            self.allow_intranet,
            self.auth_pair(),
            None,
        )
        .await
        .map_err(|e| format!("{e}"))?;
        if status != 200 {
            return Err(format!("Prometheus 查询返回非 200: {status}"));
        }
        match parse_first_value(&body, None)? {
            Some(value) => Ok(value),
            // 200 + 空 result 说明 instance 标签不匹配或指标缺失：必须报错走 SSH 回退，
            // 禁止静默回 0.0 —— 那会把「采集失败」伪装成「主机空闲」并压制阈值告警（评审 A[2]）
            None => Err(format!("Prometheus 查询无匹配序列: {query}")),
        }
    }

    /// 错误串脱敏：响应片段/网关报错可能回显 token → 复用看板那套
    /// [`crate::commands::widget::redact_secrets_in_text`]（同 crate，口径与看板错误串一致），
    /// 把本次请求实际使用的 token 真值替换回 `${token}` 形式。**不自己写简化版**，
    /// 也**不把 token 明文**写进任何错误串/日志。
    fn redact_error(&self, msg: String) -> String {
        let Some(token) = self.token.as_deref().filter(|t| !t.is_empty()) else {
            return msg;
        };
        let mut secrets = std::collections::HashMap::new();
        secrets.insert("token".to_string(), token.to_string());
        crate::commands::widget::redact_secrets_in_text(&msg, &secrets)
    }

    /// 业务封装（Custom）用的查询时间窗 (start, end)：end=当前时刻，start=5 分钟前，**Unix 毫秒**
    /// （Native 的范围查询要秒，故此处不可复用给原生，见 `ensure_unix_seconds`）
    fn time_window() -> (u64, u64) {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        (now_ms.saturating_sub(5 * 60 * 1000), now_ms)
    }

    /// 业务封装查询（自定义端点）：URL 为用户配置的完整 query 端点（不做路径拼接），
    /// 参数约定 promql / start / end（Unix 毫秒）/ step；鉴权按配置；取时间窗内最后一个采样点为当前值
    async fn query_first_value_custom(&self, query: &str) -> Result<f64, String> {
        let (start_ms, end_ms) = Self::time_window();
        let encoded: String = url::form_urlencoded::byte_serialize(query.as_bytes()).collect();
        let url = Self::custom_query_url(&self.base_url, &encoded, start_ms, end_ms, 60);
        let (status, body, _scheme) = self.fetch_custom(&url, None).await.map_err(|e| self.redact_error(e))?;
        if status != 200 {
            // 携带响应片段：301（缺尾斜杠）/401（鉴权 scheme）/网关错误都能直接看出来
            return Err(self.redact_error(format!(
                "业务封装指标查询返回非 200: {status}，响应片段: {}",
                excerpt_of(&body)
            )));
        }
        match parse_business_value(&body, self.series_path.as_deref()).map_err(|e| self.redact_error(e))? {
            Some(value) => Ok(value),
            None => Err(format!("业务封装查询无匹配序列: {query}")),
        }
    }

    /// 连通性测试：用最小查询（vector(1)，纯引擎常量、零 TSDB 读取）探测配置的端点，
    /// 完整走通「传输 → 鉴权 → 查询引擎 → 解析」链路。
    /// 不用 up（返回全部目标序列，响应可达 MB 级触发 1MB 出网上限，且无谓消耗后端算力）。
    /// 供「测试连接」在保存前验证地址 / Token / 白名单配置
    pub async fn test_connection(&self) -> Result<MetricSourceTestReport, String> {
        let started = Instant::now();
        let test_promql = "vector(1)";
        let encoded: String = url::form_urlencoded::byte_serialize(test_promql.as_bytes()).collect();
        let (status, body, auth_used) = match self.api {
            QueryApi::Native => {
                let url = format!("{}/api/v1/query?query={encoded}", self.base_url);
                let (status, body) = http_egress::fetch_text(
                    &url,
                    &self.allowlist,
                    self.allow_intranet,
                    self.auth_pair(),
                    None,
                )
                .await
                .map_err(|e| format!("{e}"))?;
                (status, body, "Bearer")
            }
            QueryApi::Custom => {
                let (start_ms, end_ms) = Self::time_window();
                let url = Self::custom_query_url(&self.base_url, &encoded, start_ms, end_ms, 60);
                let (status, body, scheme) = self.fetch_custom(&url, None).await.map_err(|e| self.redact_error(e))?;
                (status, body, scheme)
            }
        };
        if status != 200 {
            return Err(format!("返回非 200: {status}"));
        }
        let series_count =
            parse_series_count(&body, self.series_path.as_deref()).map_err(|e| self.redact_error(e))?;
        Ok(MetricSourceTestReport {
            elapsed_ms: started.elapsed().as_millis() as u64,
            series_count,
            auth_scheme: auth_used.to_string(),
        })
    }

    /// Ad-hoc 指标查询：原生走 `/api/v1/query`（即时）或 `/api/v1/query_range`（范围），
    /// 业务封装统一走 query_range（start 缺省近 5 分钟）。limit 限制返回序列数（0 = 不限制）
    ///
    /// **时间单位按协议线格式，本 provider 不做换算**（调用方按协议传，参数名刻意不带单位后缀）：
    /// - `Native`：Unix **秒**。真例 e2e-prom 对照：`start/end=秒` → `200` + matrix；
    ///   `start/end=毫秒当秒` → `400 bad_data: exceeded maximum resolution of 11,000 points per timeseries`。
    ///   明显是毫秒的值由 [`Self::ensure_unix_seconds`] 提前明确报错。
    /// - `Custom`：Unix **毫秒**（业务封装约定 `promql/start/end/step`，与 [`Self::time_window`] 一致）。
    pub async fn query_series(
        &self,
        promql: &str,
        start: Option<u64>,
        end: Option<u64>,
        step_secs: u64,
        limit: usize,
    ) -> Result<Vec<MetricSeries>, String> {
        let encoded: String = url::form_urlencoded::byte_serialize(promql.as_bytes()).collect();
        let url = match self.api {
            QueryApi::Native => match (start, end) {
                (Some(s), Some(e)) => {
                    Self::ensure_unix_seconds("start", s)?;
                    Self::ensure_unix_seconds("end", e)?;
                    Self::native_range_url(&self.base_url, &encoded, s, e, step_secs)
                }
                // 只给一端（或不给）时退回即时查询：即时查询无时间窗，不需要单位换算
                _ => Self::native_instant_url(&self.base_url, &encoded),
            },
            QueryApi::Custom => {
                let (default_start, default_end) = Self::time_window();
                let start = start.unwrap_or(default_start);
                let end = end.unwrap_or(default_end);
                Self::custom_query_url(&self.base_url, &encoded, start, end, step_secs)
            }
        };
        let (status, body) = match self.api {
            QueryApi::Native => http_egress::fetch_text(
                &url,
                &self.allowlist,
                self.allow_intranet,
                self.auth_pair(),
                Some(http_egress::HTTP_MAX_QUERY_RESPONSE_BYTES),
            )
            .await
            .map_err(|e| format!("{e}"))?,
            QueryApi::Custom => {
                let (status, body, _scheme) = self
                    .fetch_custom(&url, Some(http_egress::HTTP_MAX_QUERY_RESPONSE_BYTES))
                    .await
                    .map_err(|e| self.redact_error(e))?;
                (status, body)
            }
        };
        if status != 200 {
            // 携带响应片段便于定位（网关 502 / 鉴权页 / 映射路径不符均可从片段看出）
            return Err(self.redact_error(format!(
                "指标查询返回非 200: {status}，响应片段: {}",
                excerpt_of(&body)
            )));
        }
        // 大响应解析放到阻塞线程池（serde_json 是 CPU 密集型，直接在 async 上下文跑会长时间占住执行器）
        // 解析失败的原因（映射路径错 / 元素非序列 / 非法 JSON）由解析函数逐字给出，此处不再压成泛化文案
        let parsed = if body.len() > PARSE_BLOCKING_MIN_BYTES {
            let path = self.series_path.clone();
            let raw = body;
            tokio::task::spawn_blocking(move || parse_series_results(&raw, limit, path.as_deref()))
                .await
                .map_err(|e| format!("指标响应解析任务失败: {e}"))?
        } else {
            parse_series_results(&body, limit, self.series_path.as_deref())
        };
        parsed.map_err(|e| self.redact_error(e))
    }
}

/// ⚠️ 服务器采集已恒为 SSH（用户决策：外部指标源不参与服务器采集，仅用于 agent 工具与看板查询），
/// 因此本实现**不再处于采集路径上**；保留其查询/解析能力供后续「多源查询」复用
/// （Phase 2 的主要入口是 [`PrometheusMetricProvider::query_series`] / `test_connection`）。
#[async_trait::async_trait]
impl MetricProvider for PrometheusMetricProvider {
    async fn collect(&self, server: &OpsServerPo, _ping_target: &str) -> Result<MetricSample, String> {
        let instance = self.instance_label(server);
        let inst = &instance;

        // CPU 使用率 (%)
        let cpu_query = format!(
            r#"100 - (avg by (instance) (irate(node_cpu_seconds_total{{instance="{inst}",mode="idle"}}[5m])) * 100)"#
        );
        let cpu = self.query_first_value(&cpu_query).await?.clamp(0.0, 100.0);

        // 内存使用率 (%) 与总量
        let mem_usage_query = format!(
            r#"100 * (1 - node_memory_MemAvailable_bytes{{instance="{inst}"}} / node_memory_MemTotal_bytes{{instance="{inst}"}})"#
        );
        let memory = self.query_first_value(&mem_usage_query).await?.clamp(0.0, 100.0);

        let mem_total_query = format!(r#"node_memory_MemTotal_bytes{{instance="{inst}"}}"#);
        let memory_total_bytes = self.query_first_value(&mem_total_query).await?;
        let memory_total_mb = (memory_total_bytes / (1024.0 * 1024.0)).max(0.0);

        // 磁盘使用率 (%) 与总量
        let disk_usage_query = format!(
            r#"100 * (1 - node_filesystem_avail_bytes{{instance="{inst}",mountpoint="/"}} / node_filesystem_size_bytes{{instance="{inst}",mountpoint="/"}})"#
        );
        let disk = self.query_first_value(&disk_usage_query).await?.clamp(0.0, 100.0);

        let disk_total_query = format!(r#"node_filesystem_size_bytes{{instance="{inst}",mountpoint="/"}}"#);
        let disk_total_bytes = self.query_first_value(&disk_total_query).await?;
        let disk_total_mb = (disk_total_bytes / (1024.0 * 1024.0)).max(0.0);

        // 网络累计字节数 -> 速率
        let rx_total_query = format!(r#"node_network_receive_bytes_total{{instance="{inst}"}}"#);
        let tx_total_query = format!(r#"node_network_transmit_bytes_total{{instance="{inst}"}}"#);
        let rx_total = self.query_first_value(&rx_total_query).await?.max(0.0) as u64;
        let tx_total = self.query_first_value(&tx_total_query).await?.max(0.0) as u64;
        let (net_in, net_out) = {
            let mut prev = self.prev_net.lock().await;
            let now = Instant::now();
            let (net_in, net_out) = if let Some((prev_rx, prev_tx, prev_at)) =
                prev.insert(server.id.clone(), (rx_total, tx_total, now))
            {
                let elapsed = prev_at.elapsed().as_secs_f64().max(1.0);
                let net_in = rx_total.saturating_sub(prev_rx) as f64 / 1024.0 / elapsed;
                let net_out = tx_total.saturating_sub(prev_tx) as f64 / 1024.0 / elapsed;
                (net_in, net_out)
            } else {
                (0.0, 0.0)
            };
            (net_in, net_out)
        };

        // 磁盘累计字节数 -> 速率
        let read_total_query = format!(r#"node_disk_read_bytes_total{{instance="{inst}"}}"#);
        let write_total_query = format!(r#"node_disk_written_bytes_total{{instance="{inst}"}}"#);
        let read_total = self.query_first_value(&read_total_query).await?.max(0.0) as u64;
        let write_total = self.query_first_value(&write_total_query).await?.max(0.0) as u64;
        let (disk_read, disk_write) = {
            let mut prev = self.prev_disk.lock().await;
            let now = Instant::now();
            let (disk_read, disk_write) = if let Some((prev_read, prev_write, prev_at)) =
                prev.insert(server.id.clone(), (read_total, write_total, now))
            {
                let elapsed = prev_at.elapsed().as_secs_f64().max(1.0);
                let disk_read = read_total.saturating_sub(prev_read) as f64 / 1024.0 / elapsed;
                let disk_write = write_total.saturating_sub(prev_write) as f64 / 1024.0 / elapsed;
                (disk_read, disk_write)
            } else {
                (0.0, 0.0)
            };
            (disk_read, disk_write)
        };

        // 负载、运行时间、CPU 核心数
        let load1 = self
            .query_first_value(&format!(r#"node_load1{{instance="{inst}"}}"#))
            .await?;
        let load_avg = format!("{:.2}, 0.00, 0.00", load1);

        let uptime_query = format!(
            r#"node_time_seconds{{instance="{inst}"}} - node_boot_time_seconds{{instance="{inst}"}}"#
        );
        let uptime_seconds = self.query_first_value(&uptime_query).await? as i64;

        let cpu_cores_query = format!(
            r#"count by (instance) (node_cpu_seconds_total{{instance="{inst}",mode="system"}})"#
        );
        let cpu_cores = self.query_first_value(&cpu_cores_query).await? as i64;

        let max_bandwidth = 0.0;
        let physical_memory_mb = memory_total_mb;

        Ok(MetricSample {
            cpu,
            memory,
            disk,
            net_in,
            net_out,
            disk_read,
            disk_write,
            net_latency: 0.0,
            net_loss: 0.0,
            load_avg,
            uptime_seconds,
            cpu_cores,
            memory_total_mb,
            disk_total_mb,
            physical_memory_mb,
            disks_json: "[]".to_string(),
            connections: 0,
            tcp_time_wait: 0,
            max_conns: 0,
            thread_count: 0,
            max_threads: 0,
            max_bandwidth,
            is_windows: false,
            source: "prometheus".to_string(),
            raw_output: String::new(),
            command: self.base_url.clone(),
        })
    }
}

/// 按点路径（a.b.c）导航 JSON 值
fn navigate_dot_path<'a>(v: &'a serde_json::Value, path: &str) -> Option<&'a serde_json::Value> {
    let mut cur = v;
    for seg in path.split('.').filter(|s| !s.is_empty()) {
        cur = cur.get(seg)?;
    }
    Some(cur)
}

/// 响应体片段（报错时随附，供用户核对映射/网关返回）：最多 200 字符，超出加「…（已截断）」标记，
/// 避免巨量响应把错误消息撑爆。**注意**：片段可能回显 token，拼进错误串前必须经
/// [`PrometheusMetricProvider::redact_error`] 脱敏（走看板那套 `redact_secrets_in_text`）。
fn excerpt_of(body: &str) -> String {
    const MAX: usize = 200;
    if body.chars().count() > MAX {
        format!("{}…（已截断）", body.chars().take(MAX).collect::<String>())
    } else {
        body.to_string()
    }
}

/// JSON 解析：失败时明确指出"响应不是合法 JSON"，不再与映射错误混为一谈
fn parse_json(body: &str) -> Result<serde_json::Value, String> {
    serde_json::from_str(body)
        .map_err(|e| format!("响应不是合法 JSON: {e}；响应体片段: {}", excerpt_of(body)))
}

/// 序列形状判定：每个序列至少含 `metric`（对象）/ `value`（即时向量）/ `values`（矩阵）之一
fn is_series_shaped(item: &serde_json::Value) -> bool {
    item.get("metric").is_some() || item.get("value").is_some() || item.get("values").is_some()
}

/// 定位并**校验**响应中的序列数组（原先"一律 None"，点路径配错时只能看到泛化文案）：
///
/// - `path=None`（原生 Prometheus）→ 标准 `data.result`（不猜测）；
/// - `path=Some(点路径)`（业务封装映射）→ 严格按用户配置的映射导航（不猜测）。
///
/// 三种情形分开处理：
/// ① 路径不存在 / 不是数组 → 明确报错并**点名映射路径**（可行动）；
/// ② 数组元素不是序列形状 → 明确报错（原先 `parse_series_results` 会静默返回 N 条空序列、
///    `parse_series_count` 会把映射错误报成"N 条序列"）；
/// ③ 空数组合法（PromQL 未匹配到序列）→ 交由调用点按既有语义处理（输出「无匹配序列」）。
fn locate_series_array<'a>(
    v: &'a serde_json::Value,
    path: Option<&str>,
    excerpt: &str,
) -> Result<&'a Vec<serde_json::Value>, String> {
    let (arr, what) = match path {
        Some(p) => {
            let node = navigate_dot_path(v, p).ok_or_else(|| {
                format!(
                    "业务封装映射路径「{p}」在响应中不存在，无法定位序列数组（请检查 series_path 配置）；响应体片段: {excerpt}"
                )
            })?;
            let arr = node.as_array().ok_or_else(|| {
                format!(
                    "业务封装映射路径「{p}」指向的不是数组（序列数组必须是 JSON 数组）；响应体片段: {excerpt}"
                )
            })?;
            (arr, format!("业务封装映射路径「{p}」"))
        }
        None => {
            let node = v
                .get("data")
                .and_then(|d| d.get("result"))
                .ok_or_else(|| format!("原生响应缺少 data.result 数组；响应体片段: {excerpt}"))?;
            let arr = node
                .as_array()
                .ok_or_else(|| format!("原生响应 data.result 不是数组；响应体片段: {excerpt}"))?;
            (arr, "原生响应 data.result".to_string())
        }
    };
    if let Some(bad) = arr.iter().find(|item| !is_series_shaped(item)) {
        let kind = if bad.is_array() {
            "数组（不是对象）"
        } else if bad.is_object() {
            "对象（缺 metric / value / values）"
        } else {
            "标量"
        };
        return Err(format!(
            "{what}指向的数组里有元素不是 Prometheus 序列形状（{kind}）；每个元素至少应含 metric / value / values 之一；响应体片段: {excerpt}"
        ));
    }
    Ok(arr)
}

fn parse_first_value(body: &str, path: Option<&str>) -> Result<Option<f64>, String> {
    let excerpt = excerpt_of(body);
    let v = parse_json(body)?;
    let value = locate_series_array(&v, path, &excerpt)?
        .first()
        .and_then(|first| first.get("value"))
        .and_then(|val| val.as_array())
        .and_then(|arr| arr.get(1))
        .and_then(|s| s.as_str())
        .and_then(|s| s.parse::<f64>().ok());
    Ok(value)
}

/// query_range 返回矩阵（values = [[ts, "v"], ...]）：取首条序列的最后一个采样点
fn parse_last_matrix_value(body: &str, path: Option<&str>) -> Result<Option<f64>, String> {
    let excerpt = excerpt_of(body);
    let v = parse_json(body)?;
    let value = locate_series_array(&v, path, &excerpt)?
        .first()
        .and_then(|first| first.get("values"))
        .and_then(|vals| vals.as_array())
        .and_then(|arr| arr.last())
        .and_then(|point| point.as_array())
        .and_then(|arr| arr.get(1))
        .and_then(|s| s.as_str())
        .and_then(|s| s.parse::<f64>().ok());
    Ok(value)
}

/// 业务封装响应解析：严格按映射路径（序列数组点路径）导航后取值，
/// 依次尝试：① 即时向量 value 末点 / ② 矩阵 values 末点。
///
/// - 映射路径错 / 元素非序列 / 非法 JSON → `Err`（逐字给出原因 + 响应体片段，供映射调试）；
/// - 路径正确但数组里没有可用采样点（含空数组）→ `Ok(None)`：这是"查询无匹配序列"，
///   由调用点输出既有文案（原实现一律报"解析失败"，把"没数据"误报成"解析错了"）。
fn parse_business_value(body: &str, path: Option<&str>) -> Result<Option<f64>, String> {
    if let Some(v) = parse_first_value(body, path)? {
        return Ok(Some(v));
    }
    if let Some(v) = parse_last_matrix_value(body, path)? {
        return Ok(Some(v));
    }
    Ok(None)
}

/// 解析响应中的序列数（按映射路径 / 原生 data.result 定位数组长度）。
/// 路径错 / 元素不是序列 → 明确报错（原先返回 `None`，调用点只能笼统说"解析失败"；
/// 而"元素不是序列"当时更是被算成 N 条序列）
fn parse_series_count(body: &str, path: Option<&str>) -> Result<usize, String> {
    let excerpt = excerpt_of(body);
    let v = parse_json(body)?;
    Ok(locate_series_array(&v, path, &excerpt)?.len())
}

/// 采样时间戳归一为 Unix 毫秒：Prometheus 原生为秒（浮点），业务封装可能直接回毫秒
/// （> 1e11 视为已是毫秒直通，秒值 ×1000）
fn sample_ts_to_ms(ts: f64) -> i64 {
    if ts > 1e11 {
        ts as i64
    } else {
        (ts * 1000.0).round() as i64
    }
}

/// 解析完整序列结果：按映射路径 / 原生 data.result 定位序列数组；
/// 兼容即时向量 value（[ts, "val"]）与矩阵 values（[[ts,"val"],...]）；limit 限制序列数（0 = 不限制）。
///
/// 路径错 / 元素不是序列 / 非法 JSON → `Err`（逐字原因）；空数组合法（返回空列表 = 无匹配序列）。
/// 注意：原实现在"映射路径指向的数组元素不是序列"时**静默返回 N 条空序列**，
/// 调用方看不出映射配错——现已改为明确报错（`locate_series_array` 形状校验）。
fn parse_series_results(
    body: &str,
    limit: usize,
    path: Option<&str>,
) -> Result<Vec<MetricSeries>, String> {
    let excerpt = excerpt_of(body);
    let v = parse_json(body)?;
    let arr = locate_series_array(&v, path, &excerpt)?;
    let mut out = Vec::new();
    for item in arr {
        if limit > 0 && out.len() >= limit {
            break;
        }
        let mut labels: Vec<(String, String)> = item
            .get("metric")
            .and_then(|m| m.as_object())
            .map(|m| {
                m.iter()
                    .map(|(k, val)| (k.clone(), val.as_str().unwrap_or_default().to_string()))
                    .collect()
            })
            .unwrap_or_default();
        labels.sort();
        let mut points: Vec<(i64, f64)> = Vec::new();
        let mut push_point = |pair: Option<(&serde_json::Value, &serde_json::Value)>| {
            if let Some((ts, raw)) = pair {
                if let (Some(ts), Ok(num)) = (ts.as_f64(), raw.as_str().unwrap_or_default().parse::<f64>()) {
                    points.push((sample_ts_to_ms(ts), num));
                }
            }
        };
        if let Some(val) = item.get("value").and_then(|x| x.as_array()) {
            push_point(val.first().zip(val.get(1)));
        }
        if let Some(vals) = item.get("values").and_then(|x| x.as_array()) {
            for val in vals.iter().filter_map(|v| v.as_array()) {
                push_point(val.first().zip(val.get(1)));
            }
        }
        out.push(MetricSeries { labels, points });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{
        merge_series_label_values, navigate_dot_path, parse_business_value, parse_first_value,
        excerpt_of, parse_last_matrix_value, parse_series_count, parse_series_results,
        sample_ts_to_ms, AuthScheme, PrometheusMetricProvider, QueryApi,
    };

    /// 单次响应桩服务（`127.0.0.1:0`）：服务一个请求后退出，join 返回收到的原始请求文本
    struct StubHttp {
        port: u16,
        handle: std::thread::JoinHandle<String>,
    }

    impl StubHttp {
        fn start(response: String) -> Self {
            use std::io::{Read, Write};
            let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("绑定本地端口");
            let port = listener.local_addr().expect("读取端口").port();
            let handle = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().expect("应收到连接");
                let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(3)));
                let mut buf = Vec::new();
                let mut chunk = [0u8; 2048];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut chunk) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    }
                }
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
                String::from_utf8_lossy(&buf).to_string()
            });
            Self { port, handle }
        }

        fn url(&self, path: &str) -> String {
            format!("http://127.0.0.1:{}{path}", self.port)
        }

        fn request(self) -> String {
            self.handle.join().expect("桩线程正常退出")
        }
    }

    /// 原生形态 provider 指向本机桩服务（允许内网 + 白名单 127.0.0.1）
    fn native_provider(base_url: String) -> PrometheusMetricProvider {
        PrometheusMetricProvider::new(
            base_url,
            None,
            vec!["127.0.0.1".to_string()],
            true,
            QueryApi::Native,
            AuthScheme::Bearer,
            None,
        )
    }

    /// 端点规整（task-16）：业务封装**原样保留**用户配置的端点（尾斜杠可能语义相关——
    /// 真实网关对缺尾斜杠形式会 301，而出网层 Policy::none 有意不跟随）；
    /// 原生形态仍去尾斜杠，避免拼出 `//api/v1/...`
    #[test]
    fn provider_url_keeps_custom_endpoint_verbatim_and_trims_native() {
        let custom = PrometheusMetricProvider::new(
            "https://gw.example.com/api/monitor/prometheus/query_range/".to_string(),
            None,
            vec!["gw.example.com".to_string()],
            true,
            QueryApi::Custom,
            AuthScheme::Bearer,
            Some("data".to_string()),
        );
        assert_eq!(
            custom.base_url,
            "https://gw.example.com/api/monitor/prometheus/query_range/"
        );
        assert_eq!(
            PrometheusMetricProvider::custom_query_url(&custom.base_url, "up", 1, 2, 60),
            "https://gw.example.com/api/monitor/prometheus/query_range/?promql=up&start=1&end=2&step=60"
        );
        // 端点自带 query 串 → 用 `&` 追加，不破坏既有参数
        assert_eq!(
            PrometheusMetricProvider::custom_query_url("https://gw.example.com/q?token=1", "up", 1, 2, 60),
            "https://gw.example.com/q?token=1&promql=up&start=1&end=2&step=60"
        );

        let native = PrometheusMetricProvider::new(
            "https://prom.example.com/prom/".to_string(),
            None,
            vec!["prom.example.com".to_string()],
            true,
            QueryApi::Native,
            AuthScheme::Bearer,
            None,
        );
        assert_eq!(native.base_url, "https://prom.example.com/prom");
    }


    /// 点路径导航：逐段下钻，缺段返回 None
    #[test]
    fn navigate_dot_path_walks_segments() {
        let v: serde_json::Value =
            serde_json::from_str(r#"{"a":{"b":{"c":[1,2]}}}"#).unwrap();
        assert!(navigate_dot_path(&v, "a.b").is_some());
        assert_eq!(
            navigate_dot_path(&v, "a.b.c").and_then(|x| x.as_array()).map(|a| a.len()),
            Some(2)
        );
        assert!(navigate_dot_path(&v, "").is_some());
        assert!(navigate_dot_path(&v, "a.x.y").is_none());
    }

    #[test]
    fn parse_first_value_reads_first_vector_sample() {
        let body = r#"{"status":"success","data":{"resultType":"vector",
            "result":[{"metric":{"__name__":"up"},"value":[1760000000,"12.5"]}]}}"#;
        assert_eq!(parse_first_value(body, None), Ok(Some(12.5)));
    }

    /// 200 + 空 result（instance 不匹配 / 指标缺失）必须返回 None 而非 0，
    /// 由 query_first_value 转为 Err 走 SSH 回退（评审 A[2]）
    #[test]
    fn parse_first_value_empty_result_is_none() {
        let body = r#"{"status":"success","data":{"resultType":"vector","result":[]}}"#;
        assert_eq!(parse_first_value(body, None), Ok(None));
    }

    #[test]
    fn parse_first_value_rejects_invalid_json() {
        assert!(parse_first_value("not json", None).is_err());
    }

    /// query_range 矩阵取最后一个采样点；业务封装按映射路径导航
    #[test]
    fn parse_last_matrix_value_reads_last_point() {
        let body = r#"{"status":"success","data":{"resultType":"matrix",
            "result":[{"metric":{},"values":[[1760000000,"1.0"],[1760000060,"42.5"]]}]}}"#;
        assert_eq!(parse_last_matrix_value(body, None), Ok(Some(42.5)));
        // 业务封装形状：映射路径 data → data 直接承载序列数组
        let business_gateway = r#"{"message":"success","code":0,"data":[
            {"metric":{},"values":[[1792414601.131,"1"],[1792414901.131,"1"]]}]}"#;
        assert_eq!(parse_last_matrix_value(business_gateway, Some("data")), Ok(Some(1.0)));
    }

    /// 原生形状（data.result）在 code/msg 外壳下仍按标准形状解析
    #[test]
    fn parse_business_value_reads_native_result_shape() {
        let body = r#"{"code":0,"msg":"ok","data":{"resultType":"matrix",
            "result":[{"metric":{},"values":[[1760000000,"1.0"],[1760000060,"7.25"]]}]}}"#;
        assert_eq!(parse_business_value(body, None), Ok(Some(7.25)));
    }

    /// 业务封装形状（测试连接 vector(1) 的响应）：
    /// 按映射路径 data 导航，矩阵 values 末点即当前值
    #[test]
    fn parse_business_value_reads_business_gateway_direct_array() {
        let body = r#"{"message":"success","code":0,"data":[
            {"metric":{},"values":[[1792414601.131,"1"],[1792414661.131,"1"],[1792414721.131,"1"],
            [1792414781.131,"1"],[1792414841.131,"1"],[1792414901.131,"1"]]}]}"#;
        assert_eq!(parse_business_value(body, Some("data")), Ok(Some(1.0)));
    }

    /// 映射路径指向非数组：报错点名路径 + 携带响应体片段（供用户调整映射）
    #[test]
    fn parse_business_value_reports_explicit_reason_on_unknown_shape() {
        let body = r#"{"code":0,"msg":"ok","data":{"rows":[{"v":"3.14"}]}}"#;
        let err = parse_business_value(body, Some("data")).unwrap_err();
        assert!(err.contains("映射路径「data」指向的不是数组"), "{err}");
        assert!(err.contains("rows"), "{err}");
    }

    /// 映射路径严格性：路径配错（data.result 但实际是 data 直接数组）必须失败，不猜测
    #[test]
    fn parse_business_value_strict_on_wrong_mapping() {
        let body = r#"{"message":"success","code":0,"data":[{"metric":{},"values":[[1,"1"]]}]}"#;
        assert!(parse_business_value(body, Some("data.result")).is_err());
    }

    /// apiType 解析：custom（含历史遗留业务封装字面量，老配置兼容）→ 业务封装，缺省 / 非法值回退原生
    #[test]
    fn query_api_from_config_defaults_to_native() {
        // 白名单 → 明确映射（空 / native / prometheus 都是原生，兼容历史与缺省）
        assert_eq!(QueryApi::from_config_strict("custom"), Ok(QueryApi::Custom));
        assert_eq!(QueryApi::from_config_strict("CUSTOM"), Ok(QueryApi::Custom));
        assert_eq!(QueryApi::from_config_strict("prometheus"), Ok(QueryApi::Native));
        assert_eq!(QueryApi::from_config_strict(" native "), Ok(QueryApi::Native));
        assert_eq!(QueryApi::from_config_strict(""), Ok(QueryApi::Native));
        // 未知值 → **严格版明确报错**（失败要响，不再静默当原生）
        assert_eq!(
            QueryApi::from_config_strict("garbage"),
            Err("未知的指标源 apiType「garbage」：仅支持 prometheus / custom；请在 设置 → 运维配置 → 采集 中重新选择".to_string())
        );
        // 历史遗留的业务封装字面量**不在解析层兼容**（已在迁移层归一为 custom）：任何非白名单值都报错，
        // 这里用中性值覆盖该分支，避免在代码里引用厂商/历史字面量
        assert!(QueryApi::from_config_strict("legacy-business-wrapper").is_err());
        // 宽松版（现调用点签名）：未知值走原生 + WARN，行为不变，避免调用点被本卡改动
        assert_eq!(QueryApi::from_config("garbage"), QueryApi::Native);
    }

    /// 鉴权方式解析：历史值 token 并入 bearer，none 显式无鉴权
    #[test]
    fn auth_scheme_from_config_merges_legacy_token_into_bearer() {
        assert_eq!(AuthScheme::from_config("bearer"), AuthScheme::Bearer);
        assert_eq!(AuthScheme::from_config("token"), AuthScheme::Bearer);
        assert_eq!(AuthScheme::from_config(""), AuthScheme::Bearer);
        assert_eq!(AuthScheme::from_config("none"), AuthScheme::None);
    }

    /// 序列数解析：原生 data.result 与映射路径均命中
    #[test]
    fn parse_series_count_reads_result_array() {
        let native = r#"{"status":"success","data":{"resultType":"vector",
            "result":[{"metric":{},"value":[1,"1"]},{"metric":{},"value":[2,"2"]},{"metric":{},"value":[3,"3"]}]}}"#;
        assert_eq!(parse_series_count(native, None), Ok(3));
        let envelope = r#"{"code":0,"msg":"ok","data":{"result":[{"values":[]}]}}"#;
        assert_eq!(parse_series_count(envelope, None), Ok(1));
        let business_gateway = r#"{"message":"success","code":0,"data":[{"metric":{},"values":[[1,"1"]]}]}"#;
        assert_eq!(parse_series_count(business_gateway, Some("data")), Ok(1));
        // 原生缺 data.result：明确报错（不再含糊的 None → "解析失败"）
        assert_eq!(
            parse_series_count(r#"{"code":0,"data":{}}"#, None).unwrap_err(),
            r#"原生响应缺少 data.result 数组；响应体片段: {"code":0,"data":{}}"#
        );
        // 空数组合法：0 条序列不是错误
        assert_eq!(parse_series_count(r#"{"code":0,"data":{"result":[]}}"#, None), Ok(0));
    }

    /// 完整序列解析：即时向量 value / 矩阵 values / 映射路径均命中，limit 生效
    #[test]
    fn parse_series_results_reads_vector_matrix_and_envelope() {
        let vector = r#"{"status":"success","data":{"resultType":"vector","result":[
            {"metric":{"__name__":"up","job":"node"},"value":[1760000000.5,"1"]},
            {"metric":{"__name__":"up","job":"db"},"value":[1760000000.5,"0"]}]}}"#;
        let series = parse_series_results(vector, 0, None).unwrap();
        assert_eq!(series.len(), 2);
        assert_eq!(series[0].labels, vec![("__name__".to_string(), "up".to_string()), ("job".to_string(), "node".to_string())]);
        assert_eq!(series[0].points, vec![(1760000000500, 1.0)]);
        let matrix = r#"{"status":"success","data":{"resultType":"matrix","result":[
            {"metric":{"job":"node"},"values":[[1760000000,"1"],[1760000060,"2"]]}]}}"#;
        let series = parse_series_results(matrix, 0, None).unwrap();
        assert_eq!(series[0].points.len(), 2);
        assert_eq!(series[0].points[1], (1760000060000, 2.0));
        let envelope = r#"{"code":0,"msg":"ok","data":{"result":[{"metric":{"app":"web"},"values":[[1760000000,"3"]]}]}}"#;
        assert_eq!(parse_series_results(envelope, 0, None).unwrap()[0].points, vec![(1760000000000, 3.0)]);
        // 业务封装形状：映射路径 data，秒浮点时间戳 ×1000 归一
        let business_gateway = r#"{"message":"success","code":0,"data":[
            {"metric":{},"values":[[1792414601.131,"1"],[1792414901.131,"2"]]}]}"#;
        let series = parse_series_results(business_gateway, 0, Some("data")).unwrap();
        assert_eq!(series[0].points.len(), 2);
        assert_eq!(series[0].points[1], (1792414901131, 2.0));
        assert_eq!(parse_series_results(vector, 1, None).unwrap().len(), 1);
        // 原生缺 data.result：明确报错
        assert!(parse_series_results(r#"{"code":0,"data":{}}"#, 0, None).is_err());
    }

    /// 业务封装（custom）信封 → 标签深钻：从序列 metric 标签映射取并集，
    /// 非 `__` 内部标签优先，同标签多取值按出现顺序去重
    #[test]
    fn merge_series_label_values_extracts_custom_envelope_tags() {
        let body = r#"{"code":0,"msg":"ok","data":[
            {"metric":{"app":"web","job":"api"},"values":[[1760000000,"1"]]},
            {"metric":{"__name__":"up","app":"web","job":"db","env":"prod"},"values":[[1760000060,"1"]]}]}"#;
        let series = parse_series_results(body, 50, Some("data")).unwrap();
        let tags = merge_series_label_values(&series);
        assert_eq!(
            tags,
            vec![
                ("app".to_string(), vec!["web".to_string()]),
                ("env".to_string(), vec!["prod".to_string()]),
                ("job".to_string(), vec!["api".to_string(), "db".to_string()]),
                ("__name__".to_string(), vec!["up".to_string()]),
            ]
        );
    }

    /// 并集不截断（上限由调用方应用）+ 空序列 / 空值标签 / 异常 JSON 不编造标签
    #[test]
    fn merge_series_label_values_returns_full_union_and_tolerates_bad_input() {
        let body = r#"{"code":0,"msg":"ok","data":[
            {"metric":{"app":"web","job":"api","env":"prod","zone":"az1"},"values":[[1,"1"]]},
            {"metric":{"app":"web","job":"db"},"values":[[1,"1"]]}]}"#;
        let series = parse_series_results(body, 0, Some("data")).unwrap();
        let tags = merge_series_label_values(&series);
        // 4 个标签名、job 两个取值，全量返回（深钻不做任何截断）
        assert_eq!(
            tags.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
            vec!["app", "env", "job", "zone"]
        );
        assert_eq!(tags[2].1, vec!["api".to_string(), "db".to_string()]);

        // 空值标签忽略（与标准 /api/v1/label/<name>/values 的过滤口径一致）
        let empty_value = r#"{"code":0,"data":[{"metric":{"app":""},"values":[[1,"1"]]}]}"#;
        let series = parse_series_results(empty_value, 0, Some("data")).unwrap();
        assert!(merge_series_label_values(&series).is_empty());

        assert!(merge_series_label_values(&[]).is_empty());
        // 非法 JSON / 映射路径缺失：都是明确报错（原因逐字不同）
        let err = parse_series_results("not json", 0, Some("data")).unwrap_err();
        assert!(err.starts_with("响应不是合法 JSON:"), "{err}");
        let err = parse_series_results(r#"{"code":0,"msg":"ok"}"#, 0, Some("data")).unwrap_err();
        assert!(err.contains("映射路径「data」在响应中不存在"), "{err}");
    }

    // ─── task-52：真机判定的时间单位与信封口径 ───

    /// 线格式固化成纯函数断言（真机依据见 `native_range_url` 文档）：
    /// 原生范围 = Unix **秒**、原生即时 = 无 start/end、业务封装 = Unix **毫秒**
    #[test]
    fn url_builders_pin_protocol_time_units() {
        assert_eq!(
            PrometheusMetricProvider::native_range_url(
                "http://127.0.0.1:9090",
                "up",
                1_792_556_340,
                1_792_557_180,
                60
            ),
            "http://127.0.0.1:9090/api/v1/query_range?query=up&start=1792556340&end=1792557180&step=60"
        );
        assert_eq!(
            PrometheusMetricProvider::native_instant_url("http://127.0.0.1:9090", "up"),
            "http://127.0.0.1:9090/api/v1/query?query=up"
        );
        assert_eq!(
            PrometheusMetricProvider::custom_query_url(
                "https://gw.example.com/q/",
                "up",
                1_792_556_340_000,
                1_792_557_180_000,
                60
            ),
            "https://gw.example.com/q/?promql=up&start=1792556340000&end=1792557180000&step=60"
        );
    }

    /// 真例时间戳归一：e2e-prom 真机响应 `values:[[1792556340,"1"],…]` 的**秒**时间戳 → 毫秒；
    /// 业务封装若直接回毫秒（> 1e11）→ 直通；真例 `value:[1792557180.618,"1"]` 秒浮点 → 毫秒
    #[test]
    fn sample_ts_to_ms_from_real_prometheus_response() {
        assert_eq!(sample_ts_to_ms(1_792_556_340.0), 1_792_556_340_000);
        assert_eq!(sample_ts_to_ms(1_792_557_180.618), 1_792_557_180_618);
        assert_eq!(sample_ts_to_ms(1_792_557_180_000.0), 1_792_557_180_000);
    }

    /// 端到端（本机桩）：原生 range 请求串里 start/end 是 **Unix 秒**，且响应按真机形状解析
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn native_query_range_sends_unix_seconds_in_request_line() {
        // 桩回真例 e2e-prom 实际形状（matrix，时间戳为秒）
        let body = r#"{"status":"success","data":{"resultType":"matrix","result":[{"metric":{"__name__":"up","job":"prometheus"},"values":[[1792556340,"1"],[1792556400,"1"]]}]}}"#;
        let stub = StubHttp::start(format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        ));
        let provider = native_provider(stub.url(""));
        let (start, end) = (1_792_556_340u64, 1_792_557_180u64);
        let series = provider
            .query_series("up", Some(start), Some(end), 60, 0)
            .await
            .expect("桩应返回可解析矩阵");
        assert_eq!(series[0].points[0], (1_792_556_340_000, 1.0));
        assert_eq!(series[0].points.len(), 2);
        let req = stub.request();
        let line = req.lines().next().unwrap_or_default().to_string();
        assert_eq!(
            line,
            format!("GET /api/v1/query_range?query=up&start={start}&end={end}&step=60 HTTP/1.1")
        );
        // 反向断言：请求串里不出现毫秒形态（13 位）
        assert!(!line.contains(&(start * 1000).to_string()), "{line}");
    }

    /// 原生 start/end 传毫秒 → 发请求前就明确报错（不再让用户对着上游 400 bad_data 猜原因）
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn native_range_rejects_millisecond_like_timestamps_verbatim() {
        // 端口 1 不可达：能走到这里只可能是"守门先报错"，出网会立刻失败，用例语义不受影响
        let provider = native_provider("http://127.0.0.1:1".to_string());
        let err = provider
            .query_series("up", Some(1_792_557_180_000), Some(1_792_557_180_000), 60, 0)
            .await
            .unwrap_err();
        assert_eq!(
            err,
            "原生 Prometheus 的 start 需要 Unix 秒（10 位），收到疑似毫秒的时间戳 1792557180000（13 位）：请按秒传参（毫秒 ÷ 1000）。对照：真例 Prometheus 收到毫秒会返回 400 bad_data: exceeded maximum resolution of 11,000 points per timeseries"
        );
        // 反向守卫：真例 200 的秒值、以及 1e11 附近的边界值都不许被误拦
        for ok in [1_792_557_180u64, 100_000_000_000, 999_999_999_999] {
            assert!(
                PrometheusMetricProvider::ensure_unix_seconds("start", ok).is_ok(),
                "{ok} 不该被拦"
            );
        }
        assert!(PrometheusMetricProvider::ensure_unix_seconds("end", 1_000_000_000_000).is_err());
    }

    /// 信封取证①：`series_path` 在响应里不存在 → 明确报错并**点名路径**（原先只有泛化"解析失败"）
    #[test]
    fn custom_envelope_missing_series_path_is_explicit_error() {
        let body = r#"{"data":{"rows":[{"metric":{"a":"1"},"values":[[1,"2"]]}]}}"#;
        assert_eq!(
            parse_series_results(body, 0, Some("data.items")).unwrap_err(),
            format!(
                "业务封装映射路径「data.items」在响应中不存在，无法定位序列数组（请检查 series_path 配置）；响应体片段: {body}"
            )
        );
    }

    /// 信封取证②：`series_path` 指向**非数组** → 明确报错
    #[test]
    fn custom_envelope_non_array_series_path_is_explicit_error() {
        let body = r#"{"data":{"items":{"total":3}}}"#;
        assert_eq!(
            parse_series_results(body, 0, Some("data.items")).unwrap_err(),
            format!("业务封装映射路径「data.items」指向的不是数组（序列数组必须是 JSON 数组）；响应体片段: {body}")
        );
    }

    /// 信封取证③（**本轮修掉的静默**）：`series_path` 指向"数组但元素不是序列"。
    /// 桩实测旧行为：`parse_series_results` = `Some([(0,0),(0,0),(0,0)])`（静默 3 条空序列）、
    /// `parse_series_count` = `Some(3)`（把映射错误报成"有 3 条序列"）；现改为逐字报错。
    #[test]
    fn custom_envelope_non_series_array_is_explicit_error() {
        let body = r#"{"data":{"items":[1,2,3]}}"#;
        let expected = format!(
            "业务封装映射路径「data.items」指向的数组里有元素不是 Prometheus 序列形状（标量）；每个元素至少应含 metric / value / values 之一；响应体片段: {body}"
        );
        assert_eq!(
            parse_series_results(body, 0, Some("data.items")).unwrap_err(),
            expected
        );
        assert_eq!(
            parse_series_count(body, Some("data.items")).unwrap_err(),
            expected
        );
        // 对象元素但缺三个关键字段 → 同样点名原因
        let objects = r#"{"data":{"items":[{"total":3}]}}"#;
        let err = parse_series_results(objects, 0, Some("data.items")).unwrap_err();
        assert!(err.contains("对象（缺 metric / value / values）"), "{err}");
    }

    /// 信封正常档：空数组合法（无匹配序列不是错误）；单值取不到 → `Ok(None)`，
    /// 由调用点输出既有「业务封装查询无匹配序列」文案
    #[test]
    fn custom_envelope_empty_array_is_empty_result_not_error() {
        let body = r#"{"data":{"items":[]}}"#;
        assert!(parse_series_results(body, 0, Some("data.items")).is_ok());
        assert_eq!(parse_series_results(body, 0, Some("data.items")).unwrap().len(), 0);
        assert_eq!(parse_series_count(body, Some("data.items")), Ok(0));
        assert_eq!(parse_business_value(body, Some("data.items")), Ok(None));
    }

    /// 原生信封异常：缺 `data.result` / 不是数组 → 各自逐字报错
    #[test]
    fn native_envelope_missing_or_non_array_result_is_explicit_error() {
        let missing = r#"{"code":0,"data":{}}"#;
        assert_eq!(
            parse_series_results(missing, 0, None).unwrap_err(),
            format!("原生响应缺少 data.result 数组；响应体片段: {missing}")
        );
        let not_array = r#"{"status":"success","data":{"resultType":"vector","result":{"a":1}}}"#;
        assert_eq!(
            parse_series_results(not_array, 0, None).unwrap_err(),
            format!("原生响应 data.result 不是数组；响应体片段: {not_array}")
        );
    }

    /// 真机 fixture：e2e-prom（宿主 9090）`/api/v1/query_range?query=up&start=<秒>&end=<秒>&step=60`
    /// 的实际返回（2026-10-21 抓取，逐字）：① 原生路径解析出秒时间戳并归一为毫秒；
    /// ② 同一响应按错误 `series_path` 解析时逐字报错（真机响应里没有 data.items / resultType 不是数组）
    #[test]
    fn real_prometheus_matrix_body_parses_and_wrong_series_path_errors() {
        let real = r#"{"status":"success","data":{"resultType":"matrix","result":[{"metric":{"__name__":"up","app":"prometheus","instance":"localhost:9090","job":"prometheus"},"values":[[1792556327,"1"],[1792556387,"1"],[1792556447,"1"],[1792556507,"1"],[1792556567,"1"],[1792556627,"1"],[1792556687,"1"],[1792556747,"1"],[1792556807,"1"],[1792556867,"1"],[1792556927,"1"],[1792556987,"1"],[1792557047,"1"],[1792557107,"1"],[1792557167,"1"],[1792557227,"1"],[1792557287,"1"],[1792557347,"1"],[1792557407,"1"],[1792557467,"1"],[1792557527,"1"],[1792557587,"1"],[1792557647,"1"],[1792557707,"1"],[1792557767,"1"],[1792557827,"1"],[1792557887,"1"]]}]}}"#;
        let series = parse_series_results(real, 0, None).unwrap();
        assert_eq!(series.len(), 1);
        assert_eq!(series[0].points[0].0 % 1000, 0, "秒时间戳应被归一为毫秒整数");
        assert!(series[0].labels.contains(&("job".to_string(), "prometheus".to_string())));
        assert!(series[0].points.iter().all(|(_, v)| *v == 1.0), "真机 up 系列取值恒为 1");
        let err = parse_series_results(real, 0, Some("data.items")).unwrap_err();
        assert!(
            err.starts_with("业务封装映射路径「data.items」在响应中不存在"),
            "{err}"
        );
        let err = parse_series_results(real, 0, Some("data.resultType")).unwrap_err();
        assert!(
            err.starts_with("业务封装映射路径「data.resultType」指向的不是数组"),
            "{err}"
        );
    }

    /// 响应片段截断：≤200 字符原样，超出加「…（已截断）」（避免巨量响应撑爆错误消息）
    #[test]
    fn excerpt_of_truncates_long_bodies_with_marker() {
        let short = r#"{"code":0}"#;
        assert_eq!(excerpt_of(short), short);
        let long = "a".repeat(500);
        let out = excerpt_of(&long);
        assert_eq!(out.chars().count(), 200 + "…（已截断）".chars().count());
        assert!(out.ends_with("…（已截断）"), "{out}");
    }

    /// 错误串脱敏（真值绝不入错误串）：桩回显 token + `series_path` 配错 →
    /// 消息里只剩 `${token}`，**原始 token 一个字符都不出现**（复用看板那套 redact）
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn query_series_redacts_echoed_token_in_parse_error() {
        let body = r#"{"message":"success","token":"SECRET_TOKEN_1234","data":{"rows":[]}}"#;
        let stub = StubHttp::start(format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        ));
        let provider = PrometheusMetricProvider::new(
            stub.url("/q"),
            Some("SECRET_TOKEN_1234".to_string()),
            vec!["127.0.0.1".to_string()],
            true,
            QueryApi::Custom,
            AuthScheme::Bearer,
            Some("data.items".to_string()),
        );
        let err = provider.query_series("up", None, None, 60, 0).await.unwrap_err();
        assert!(err.contains("映射路径「data.items」在响应中不存在"), "{err}");
        assert!(err.contains("${token}"), "脱敏占位符缺失: {err}");
        assert!(!err.contains("SECRET_TOKEN_1234"), "原始 token 泄漏: {err}");
        let _ = stub.request();
    }

    /// 错误串脱敏（非 200 路径同样覆盖）：网关把 token 回显在错误体里 → 只留 `${token}`
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn query_series_redacts_echoed_token_in_http_error() {
        let body = r#"{"error":"invalid token SECRET_TOKEN_1234"}"#;
        let stub = StubHttp::start(format!(
            "HTTP/1.1 500 Internal Server Error\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        ));
        let provider = PrometheusMetricProvider::new(
            stub.url("/q"),
            Some("SECRET_TOKEN_1234".to_string()),
            vec!["127.0.0.1".to_string()],
            true,
            QueryApi::Custom,
            AuthScheme::Bearer,
            None,
        );
        let err = provider.query_series("up", None, None, 60, 0).await.unwrap_err();
        assert!(err.starts_with("指标查询返回非 200: 500"), "{err}");
        assert!(err.contains("${token}"), "脱敏占位符缺失: {err}");
        assert!(!err.contains("SECRET_TOKEN_1234"), "原始 token 泄漏: {err}");
        let _ = stub.request();
    }
}
