//! Prometheus 外部指标 Provider
//!
//! 支持两种查询 API 形态（同一套字段级 merge 逻辑，仅传输层不同）：
//! - `Native`：Prometheus / VictoriaMetrics 原生即时查询（GET {base}/api/v1/query，Bearer 可选）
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
    /// 原生 Prometheus / VictoriaMetrics：GET {base}/api/v1/query?query=...，Bearer 可选
    Native,
    /// 业务封装（自定义端点）：GET {用户配置的完整 query 端点}，
    /// 鉴权方式可选（无 / Bearer / Token），参数约定 promql / start / end（Unix 毫秒）/ step
    Custom,
}

impl QueryApi {
    /// 解析全局配置的 apiType；"custom"（及历史值 "poseidon"）→ 业务封装，其余回退原生
    pub fn from_config(value: &str) -> Self {
        let v = value.trim();
        if v.eq_ignore_ascii_case("custom") || v.eq_ignore_ascii_case("poseidon") {
            QueryApi::Custom
        } else {
            QueryApi::Native
        }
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

    /// 查询时间窗 (start, end)：end=当前时刻，start=5 分钟前（Unix 毫秒）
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
        let (status, body, _scheme) = self.fetch_custom(&url, None).await?;
        if status != 200 {
            // 携带响应片段：301（缺尾斜杠）/401（鉴权 scheme）/网关错误都能直接看出来
            let excerpt: String = body.chars().take(200).collect();
            return Err(format!(
                "业务封装指标查询返回非 200: {status}，响应片段: {excerpt}"
            ));
        }
        match parse_business_value(&body, self.series_path.as_deref())? {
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
                let (status, body, scheme) = self.fetch_custom(&url, None).await?;
                (status, body, scheme)
            }
        };
        if status != 200 {
            return Err(format!("返回非 200: {status}"));
        }
        let series_count = parse_series_count(&body, self.series_path.as_deref()).ok_or_else(|| {
            let excerpt: String = body.chars().take(200).collect();
            format!("响应解析失败，响应体片段: {excerpt}")
        })?;
        Ok(MetricSourceTestReport {
            elapsed_ms: started.elapsed().as_millis() as u64,
            series_count,
            auth_scheme: auth_used.to_string(),
        })
    }

    /// Ad-hoc 指标查询：原生走 /api/v1/query（即时）或 /api/v1/query_range（范围），
    /// 业务封装统一走 query_range（start 缺省近 5 分钟）。limit 限制返回序列数（0 = 不限制）
    pub async fn query_series(
        &self,
        promql: &str,
        start_ms: Option<u64>,
        end_ms: Option<u64>,
        step_secs: u64,
        limit: usize,
    ) -> Result<Vec<MetricSeries>, String> {
        let encoded: String = url::form_urlencoded::byte_serialize(promql.as_bytes()).collect();
        let url = match self.api {
            QueryApi::Native => match (start_ms, end_ms) {
                (Some(s), Some(e)) => format!(
                    "{}/api/v1/query_range?query={encoded}&start={s}&end={e}&step={step_secs}",
                    self.base_url
                ),
                _ => format!("{}/api/v1/query?query={encoded}", self.base_url),
            },
            QueryApi::Custom => {
                let (default_start, default_end) = Self::time_window();
                let start = start_ms.unwrap_or(default_start);
                let end = end_ms.unwrap_or(default_end);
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
                let (status, body, _scheme) =
                    self.fetch_custom(&url, Some(http_egress::HTTP_MAX_QUERY_RESPONSE_BYTES))
                        .await?;
                (status, body)
            }
        };
        if status != 200 {
            // 携带响应片段便于定位（网关 502 / 鉴权页 / 映射路径不符均可从片段看出）
            let excerpt: String = body.chars().take(200).collect();
            return Err(format!("指标查询返回非 200: {status}，响应片段: {excerpt}"));
        }
        let excerpt: String = body.chars().take(200).collect();
        // 大响应解析放到阻塞线程池（serde_json 是 CPU 密集型，直接在 async 上下文跑会长时间占住执行器）
        let parsed = if body.len() > PARSE_BLOCKING_MIN_BYTES {
            let path = self.series_path.clone();
            let raw = body;
            tokio::task::spawn_blocking(move || parse_series_results(&raw, limit, path.as_deref()))
                .await
                .map_err(|e| format!("指标响应解析任务失败: {e}"))?
        } else {
            parse_series_results(&body, limit, self.series_path.as_deref())
        };
        parsed.ok_or_else(|| format!("响应解析失败，响应体片段: {excerpt}"))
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

/// 定位响应中的序列数组：path=None（原生 Prometheus）→ data.result（标准形状，不猜测）；
/// path=Some(点路径)（业务封装映射）→ 严格按用户配置的映射导航（不猜测）
fn result_series_array<'a>(
    v: &'a serde_json::Value,
    path: Option<&str>,
) -> Option<&'a Vec<serde_json::Value>> {
    match path {
        Some(p) => navigate_dot_path(v, p)?.as_array(),
        None => v
            .get("data")
            .and_then(|d| d.get("result"))
            .and_then(|r| r.as_array()),
    }
}

fn parse_first_value(body: &str, path: Option<&str>) -> Result<Option<f64>, String> {
    let v: serde_json::Value = serde_json::from_str(body).map_err(|e| format!("JSON 解析失败: {e}"))?;
    let value = result_series_array(&v, path)
        .and_then(|arr| arr.first())
        .and_then(|first| first.get("value"))
        .and_then(|val| val.as_array())
        .and_then(|arr| arr.get(1))
        .and_then(|s| s.as_str())
        .and_then(|s| s.parse::<f64>().ok());
    Ok(value)
}

/// query_range 返回矩阵（values = [[ts, "v"], ...]）：取首条序列的最后一个采样点
fn parse_last_matrix_value(body: &str, path: Option<&str>) -> Result<Option<f64>, String> {
    let v: serde_json::Value = serde_json::from_str(body).map_err(|e| format!("JSON 解析失败: {e}"))?;
    let value = result_series_array(&v, path)
        .and_then(|arr| arr.first())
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
/// 解析失败返回 Err 并附响应体片段（供映射调试）
fn parse_business_value(body: &str, path: Option<&str>) -> Result<Option<f64>, String> {
    if let Some(v) = parse_first_value(body, path)? {
        return Ok(Some(v));
    }
    if let Some(v) = parse_last_matrix_value(body, path)? {
        return Ok(Some(v));
    }
    let excerpt: String = body.chars().take(200).collect();
    Err(format!("业务封装响应解析失败，响应体片段: {excerpt}"))
}

/// 解析响应中的序列数（按映射路径 / 原生 data.result 定位数组长度）
fn parse_series_count(body: &str, path: Option<&str>) -> Option<usize> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    result_series_array(&v, path).map(|arr| arr.len())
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
/// 兼容即时向量 value（[ts, "val"]）与矩阵 values（[[ts,"val"],...]）；limit 限制序列数（0 = 不限制）
fn parse_series_results(body: &str, limit: usize, path: Option<&str>) -> Option<Vec<MetricSeries>> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let arr = result_series_array(&v, path)?;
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
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::{
        merge_series_label_values, navigate_dot_path, parse_business_value, parse_first_value,
        parse_last_matrix_value, parse_series_count, parse_series_results, AuthScheme,
        PrometheusMetricProvider, QueryApi,
    };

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
        // 业务封装真实形状：映射路径 data → data 直接承载序列数组
        let poseidon = r#"{"message":"success","code":0,"data":[
            {"metric":{},"values":[[1792414601.131,"1"],[1792414901.131,"1"]]}]}"#;
        assert_eq!(parse_last_matrix_value(poseidon, Some("data")), Ok(Some(1.0)));
    }

    /// 原生形状（data.result）在 code/msg 外壳下仍按标准形状解析
    #[test]
    fn parse_business_value_reads_native_result_shape() {
        let body = r#"{"code":0,"msg":"ok","data":{"resultType":"matrix",
            "result":[{"metric":{},"values":[[1760000000,"1.0"],[1760000060,"7.25"]]}]}}"#;
        assert_eq!(parse_business_value(body, None), Ok(Some(7.25)));
    }

    /// 业务封装真实形状（测试连接 vector(1) 的实际响应）：
    /// 按映射路径 data 导航，矩阵 values 末点即当前值
    #[test]
    fn parse_business_value_reads_poseidon_direct_array() {
        let body = r#"{"message":"success","code":0,"data":[
            {"metric":{},"values":[[1792414601.131,"1"],[1792414661.131,"1"],[1792414721.131,"1"],
            [1792414781.131,"1"],[1792414841.131,"1"],[1792414901.131,"1"]]}]}"#;
        assert_eq!(parse_business_value(body, Some("data")), Ok(Some(1.0)));
    }

    /// 映射路径不匹配：报错并携带响应体片段（供用户调整映射）
    #[test]
    fn parse_business_value_reports_excerpt_on_unknown_shape() {
        let body = r#"{"code":0,"msg":"ok","data":{"rows":[{"v":"3.14"}]}}"#;
        let err = parse_business_value(body, Some("data")).unwrap_err();
        assert!(err.contains("响应解析失败"));
        assert!(err.contains("rows"));
    }

    /// 映射路径严格性：路径配错（data.result 但实际是 data 直接数组）必须失败，不猜测
    #[test]
    fn parse_business_value_strict_on_wrong_mapping() {
        let body = r#"{"message":"success","code":0,"data":[{"metric":{},"values":[[1,"1"]]}]}"#;
        assert!(parse_business_value(body, Some("data.result")).is_err());
    }

    /// apiType 解析：custom（及历史值 poseidon）→ 业务封装，缺省 / 非法值回退原生
    #[test]
    fn query_api_from_config_defaults_to_native() {
        assert_eq!(QueryApi::from_config("custom"), QueryApi::Custom);
        assert_eq!(QueryApi::from_config("poseidon"), QueryApi::Custom);
        assert_eq!(QueryApi::from_config("prometheus"), QueryApi::Native);
        assert_eq!(QueryApi::from_config(""), QueryApi::Native);
        assert_eq!(QueryApi::from_config("unknown"), QueryApi::Native);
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
        assert_eq!(parse_series_count(native, None), Some(3));
        let envelope = r#"{"code":0,"msg":"ok","data":{"result":[{"values":[]}]}}"#;
        assert_eq!(parse_series_count(envelope, None), Some(1));
        let poseidon = r#"{"message":"success","code":0,"data":[{"metric":{},"values":[[1,"1"]]}]}"#;
        assert_eq!(parse_series_count(poseidon, Some("data")), Some(1));
        assert_eq!(parse_series_count(r#"{"code":0,"data":{}}"#, None), None);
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
        // 业务封装真实形状：映射路径 data，秒浮点时间戳 ×1000 归一
        let poseidon = r#"{"message":"success","code":0,"data":[
            {"metric":{},"values":[[1792414601.131,"1"],[1792414901.131,"2"]]}]}"#;
        let series = parse_series_results(poseidon, 0, Some("data")).unwrap();
        assert_eq!(series[0].points.len(), 2);
        assert_eq!(series[0].points[1], (1792414901131, 2.0));
        assert_eq!(parse_series_results(vector, 1, None).unwrap().len(), 1);
        assert!(parse_series_results(r#"{"code":0,"data":{}}"#, 0, None).is_none());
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
        assert!(parse_series_results("not json", 0, Some("data")).is_none());
        assert!(parse_series_results(r#"{"code":0,"msg":"ok"}"#, 0, Some("data")).is_none());
    }
}
