//! Prometheus 外部指标 Provider
//!
//! 支持两种查询 API 形态（同一套字段级 merge 逻辑，仅传输层不同）：
//! - `Native`：Prometheus / VictoriaMetrics 原生即时查询（GET /api/v1/query，Bearer）
//! - `Poseidon`：业务封装的 query_range 接口（Token 鉴权，参数 promql/start/end/step）
//!
//! 通过 HTTP 查询 node_exporter 风格的资源指标，
//! 仅覆盖资源维度；服务/容器/URL 探测仍由 SSH Provider 提供，采集侧做字段级混合。

use std::collections::HashMap;
use std::time::Instant;

use crab_storage::OpsServerPo;
use tokio::sync::Mutex;

use super::http_egress;
use super::metric_provider::{MetricProvider, MetricSample};

/// 查询 API 形态
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueryApi {
    /// 原生 Prometheus / VictoriaMetrics：GET {base}/api/v1/query?query=...，Bearer 鉴权
    Native,
    /// 业务封装（Poseidon）：GET {配置的完整 query_range 端点}，Token 鉴权，
    /// 参数 promql / start / end（Unix 毫秒）/ step
    Poseidon,
}

impl QueryApi {
    /// 解析全局配置的 apiType；缺省或非法值回退原生 Prometheus
    pub fn from_config(value: &str) -> Self {
        if value.trim().eq_ignore_ascii_case("poseidon") {
            QueryApi::Poseidon
        } else {
            QueryApi::Native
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

/// 连通性测试结果（「测试连接」用）
#[derive(Debug, Clone, serde::Serialize)]
pub struct MetricSourceTestReport {
    /// 测试查询耗时（毫秒）
    pub elapsed_ms: u64,
    /// 测试查询（vector(1)）返回的序列数（恒 1）
    pub series_count: usize,
}

/// Prometheus 指标源
pub struct PrometheusMetricProvider {
    base_url: String,
    token: Option<String>,
    allowlist: Vec<String>,
    allow_intranet: bool,
    /// 查询 API 形态（配置变更时上层会重建 Provider）
    api: QueryApi,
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
    ) -> Self {
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            token,
            allowlist,
            allow_intranet,
            api,
            prev_net: Mutex::new(HashMap::new()),
            prev_disk: Mutex::new(HashMap::new()),
        }
    }

    fn instance_label(&self, server: &OpsServerPo) -> String {
        if server.metric_instance.is_empty() {
            format!("{}:{}", server.host, server.port)
        } else {
            server.metric_instance.clone()
        }
    }

    /// 查询单值：按 API 形态分发到原生 / 业务封装实现
    async fn query_first_value(&self, query: &str) -> Result<f64, String> {
        match self.api {
            QueryApi::Native => self.query_first_value_native(query).await,
            QueryApi::Poseidon => self.query_first_value_poseidon(query).await,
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
            self.token.as_deref().map(|t| ("Bearer", t)),
            None,
        )
        .await
        .map_err(|e| format!("{e}"))?;
        if status != 200 {
            return Err(format!("Prometheus 查询返回非 200: {status}"));
        }
        match parse_first_value(&body)? {
            Some(value) => Ok(value),
            // 200 + 空 result 说明 instance 标签不匹配或指标缺失：必须报错走 SSH 回退，
            // 禁止静默回 0.0 —— 那会把「采集失败」伪装成「主机空闲」并压制阈值告警（评审 A[2]）
            None => Err(format!("Prometheus 查询无匹配序列: {query}")),
        }
    }

    /// 业务封装端点：配置为完整 query_range 端点则直接使用，
    /// 只填网关地址则按业务网关路径拼接（正确路径为 /api/monitor/prometheus/query_range/）
    fn poseidon_endpoint(&self) -> String {
        let base = self.base_url.trim_end_matches('/');
        if base.contains("query_range") {
            base.to_string()
        } else {
            format!("{base}/api/monitor/prometheus/query_range/")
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

    /// 业务封装查询（Poseidon query_range）：Token 鉴权，
    /// 参数 promql / start / end（Unix 毫秒）/ step；取时间窗内最后一个采样点为当前值
    async fn query_first_value_poseidon(&self, query: &str) -> Result<f64, String> {
        let (start_ms, end_ms) = Self::time_window();
        let encoded: String = url::form_urlencoded::byte_serialize(query.as_bytes()).collect();
        let url = format!(
            "{}?promql={encoded}&start={start_ms}&end={end_ms}&step=60",
            self.poseidon_endpoint()
        );
        let (status, body) = http_egress::fetch_text(
            &url,
            &self.allowlist,
            self.allow_intranet,
            self.token.as_deref().map(|t| ("Token", t)),
            None,
        )
        .await
        .map_err(|e| format!("{e}"))?;
        if status != 200 {
            return Err(format!("Poseidon 指标查询返回非 200: {status}"));
        }
        match parse_business_value(&body)? {
            Some(value) => Ok(value),
            None => Err(format!("Poseidon 查询无匹配序列: {query}")),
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
        let (status, body) = match self.api {
            QueryApi::Native => {
                let url = format!("{}/api/v1/query?query={encoded}", self.base_url);
                http_egress::fetch_text(
                    &url,
                    &self.allowlist,
                    self.allow_intranet,
                    self.token.as_deref().map(|t| ("Bearer", t)),
                    None,
                )
                .await
                .map_err(|e| format!("{e}"))?
            }
            QueryApi::Poseidon => {
                let (start_ms, end_ms) = Self::time_window();
                let url = format!(
                    "{}?promql={encoded}&start={start_ms}&end={end_ms}&step=60",
                    self.poseidon_endpoint()
                );
                http_egress::fetch_text(
                    &url,
                    &self.allowlist,
                    self.allow_intranet,
                    self.token.as_deref().map(|t| ("Token", t)),
                    None,
                )
                .await
                .map_err(|e| format!("{e}"))?
            }
        };
        if status != 200 {
            return Err(format!("返回非 200: {status}"));
        }
        let series_count = parse_series_count(&body).ok_or_else(|| {
            let excerpt: String = body.chars().take(200).collect();
            format!("响应解析失败，响应体片段: {excerpt}")
        })?;
        Ok(MetricSourceTestReport {
            elapsed_ms: started.elapsed().as_millis() as u64,
            series_count,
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
        let (url, scheme) = match self.api {
            QueryApi::Native => match (start_ms, end_ms) {
                (Some(s), Some(e)) => (
                    format!(
                        "{}/api/v1/query_range?query={encoded}&start={s}&end={e}&step={step_secs}",
                        self.base_url
                    ),
                    "Bearer",
                ),
                _ => (format!("{}/api/v1/query?query={encoded}", self.base_url), "Bearer"),
            },
            QueryApi::Poseidon => {
                let (default_start, default_end) = Self::time_window();
                let start = start_ms.unwrap_or(default_start);
                let end = end_ms.unwrap_or(default_end);
                (
                    format!(
                        "{}?promql={encoded}&start={start}&end={end}&step={step_secs}",
                        self.poseidon_endpoint()
                    ),
                    "Token",
                )
            }
        };
        let (status, body) = http_egress::fetch_text(
            &url,
            &self.allowlist,
            self.allow_intranet,
            self.token.as_deref().map(|t| (scheme, t)),
            Some(http_egress::HTTP_MAX_QUERY_RESPONSE_BYTES),
        )
        .await
        .map_err(|e| format!("{e}"))?;
        if status != 200 {
            return Err(format!("指标查询返回非 200: {status}"));
        }
        parse_series_results(&body, limit).ok_or_else(|| {
            let excerpt: String = body.chars().take(200).collect();
            format!("响应解析失败，响应体片段: {excerpt}")
        })
    }
}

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

fn parse_first_value(body: &str) -> Result<Option<f64>, String> {
    let v: serde_json::Value = serde_json::from_str(body).map_err(|e| format!("JSON 解析失败: {e}"))?;
    let value = v
        .get("data")
        .and_then(|d| d.get("result"))
        .and_then(|r| r.as_array())
        .and_then(|arr| arr.first())
        .and_then(|first| first.get("value"))
        .and_then(|val| val.as_array())
        .and_then(|arr| arr.get(1))
        .and_then(|s| s.as_str())
        .and_then(|s| s.parse::<f64>().ok());
    Ok(value)
}

/// query_range 返回矩阵（result.values = [[ts, "v"], ...]）：取首条序列的最后一个采样点
fn parse_last_matrix_value(body: &str) -> Result<Option<f64>, String> {
    let v: serde_json::Value = serde_json::from_str(body).map_err(|e| format!("JSON 解析失败: {e}"))?;
    let value = v
        .get("data")
        .and_then(|d| d.get("result"))
        .and_then(|r| r.as_array())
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

/// 业务封装响应解析（响应形状尚未最终确认：业务在 Prometheus 之外又包了一层信封）。
/// 依次尝试：① 原生 Prometheus JSON（vector value / matrix values 末点）；
/// ② 业务信封 {code, msg, data} —— data 内容再按 ① 解析。
/// 解析失败返回 Err 并附响应体片段（采集日志可见真实形状，便于最终适配解析层）
fn parse_business_value(body: &str) -> Result<Option<f64>, String> {
    // ① 直接按原生形状解析（注意：None = 形状不匹配，需继续尝试，不得提前返回）
    if let Some(v) = parse_first_value(body)? {
        return Ok(Some(v));
    }
    if let Some(v) = parse_last_matrix_value(body)? {
        return Ok(Some(v));
    }
    // ② 信封包裹：剥掉 {code, msg, data} 外壳，data 内容再按原生形状解析
    if let Ok(envelope) = serde_json::from_str::<serde_json::Value>(body) {
        if let Some(data) = envelope.get("data") {
            let data_str = data.to_string();
            if let Some(v) = parse_first_value(&data_str)? {
                return Ok(Some(v));
            }
            if let Some(v) = parse_last_matrix_value(&data_str)? {
                return Ok(Some(v));
            }
        }
    }
    let excerpt: String = body.chars().take(200).collect();
    Err(format!("Poseidon 响应解析失败，响应体片段: {excerpt}"))
}

/// 解析响应中的序列数（data.result 数组长度；业务信封 {code,msg,data} 的 data.result 同样命中）
fn parse_series_count(body: &str) -> Option<usize> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    v.get("data")
        .and_then(|d| d.get("result"))
        .and_then(|r| r.as_array())
        .map(|arr| arr.len())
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

/// 解析完整序列结果：兼容即时向量 value（[ts, "val"]）与矩阵 values（[[ts,"val"],...]），
/// 信封 {code,msg,data} 同样命中；limit 限制序列数（0 = 不限制）
fn parse_series_results(body: &str, limit: usize) -> Option<Vec<MetricSeries>> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let arr = v.get("data")?.get("result")?.as_array()?;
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
        parse_business_value, parse_first_value, parse_last_matrix_value, parse_series_count,
        parse_series_results, QueryApi,
    };

    #[test]
    fn parse_first_value_reads_first_vector_sample() {
        let body = r#"{"status":"success","data":{"resultType":"vector",
            "result":[{"metric":{"__name__":"up"},"value":[1760000000,"12.5"]}]}}"#;
        assert_eq!(parse_first_value(body), Ok(Some(12.5)));
    }

    /// 200 + 空 result（instance 不匹配 / 指标缺失）必须返回 None 而非 0，
    /// 由 query_first_value 转为 Err 走 SSH 回退（评审 A[2]）
    #[test]
    fn parse_first_value_empty_result_is_none() {
        let body = r#"{"status":"success","data":{"resultType":"vector","result":[]}}"#;
        assert_eq!(parse_first_value(body), Ok(None));
    }

    #[test]
    fn parse_first_value_rejects_invalid_json() {
        assert!(parse_first_value("not json").is_err());
    }

    /// query_range 矩阵取最后一个采样点
    #[test]
    fn parse_last_matrix_value_reads_last_point() {
        let body = r#"{"status":"success","data":{"resultType":"matrix",
            "result":[{"metric":{},"values":[[1760000000,"1.0"],[1760000060,"42.5"]]}]}}"#;
        assert_eq!(parse_last_matrix_value(body), Ok(Some(42.5)));
    }

    /// 业务信封 {code,msg,data} 包裹的原生形状可被剥壳解析
    #[test]
    fn parse_business_value_unwraps_envelope() {
        let body = r#"{"code":0,"msg":"ok","data":{"resultType":"matrix",
            "result":[{"metric":{},"values":[[1760000000,"1.0"],[1760000060,"7.25"]]}]}}"#;
        assert_eq!(parse_business_value(body), Ok(Some(7.25)));
    }

    /// 业务信封 + 非原生形状：报错并携带响应体片段（用于确认真实形状）
    #[test]
    fn parse_business_value_reports_excerpt_on_unknown_shape() {
        let body = r#"{"code":0,"msg":"ok","data":{"rows":[{"v":"3.14"}]}}"#;
        let err = parse_business_value(body).unwrap_err();
        assert!(err.contains("响应解析失败"));
        assert!(err.contains("rows"));
    }

    /// apiType 解析：缺省 / 非法值回退原生
    #[test]
    fn query_api_from_config_defaults_to_native() {
        assert_eq!(QueryApi::from_config("poseidon"), QueryApi::Poseidon);
        assert_eq!(QueryApi::from_config("prometheus"), QueryApi::Native);
        assert_eq!(QueryApi::from_config(""), QueryApi::Native);
        assert_eq!(QueryApi::from_config("unknown"), QueryApi::Native);
    }

    /// 序列数解析：原生形状与业务信封均命中 data.result 数组长度
    #[test]
    fn parse_series_count_reads_result_array() {
        let native = r#"{"status":"success","data":{"resultType":"vector",
            "result":[{"metric":{},"value":[1,"1"]},{"metric":{},"value":[2,"2"]},{"metric":{},"value":[3,"3"]}]}}"#;
        assert_eq!(parse_series_count(native), Some(3));
        let envelope = r#"{"code":0,"msg":"ok","data":{"result":[{"values":[]}]}}"#;
        assert_eq!(parse_series_count(envelope), Some(1));
        assert_eq!(parse_series_count(r#"{"code":0,"data":{}}"#), None);
    }

    /// 完整序列解析：即时向量 value / 矩阵 values / 信封均命中，limit 生效
    #[test]
    fn parse_series_results_reads_vector_matrix_and_envelope() {
        let vector = r#"{"status":"success","data":{"resultType":"vector","result":[
            {"metric":{"__name__":"up","job":"node"},"value":[1760000000.5,"1"]},
            {"metric":{"__name__":"up","job":"db"},"value":[1760000000.5,"0"]}]}}"#;
        let series = parse_series_results(vector, 0).unwrap();
        assert_eq!(series.len(), 2);
        assert_eq!(series[0].labels, vec![("__name__".to_string(), "up".to_string()), ("job".to_string(), "node".to_string())]);
        assert_eq!(series[0].points, vec![(1760000000500, 1.0)]);
        let matrix = r#"{"status":"success","data":{"resultType":"matrix","result":[
            {"metric":{"job":"node"},"values":[[1760000000,"1"],[1760000060,"2"]]}]}}"#;
        let series = parse_series_results(matrix, 0).unwrap();
        assert_eq!(series[0].points.len(), 2);
        assert_eq!(series[0].points[1], (1760000060000, 2.0));
        let envelope = r#"{"code":0,"msg":"ok","data":{"result":[{"metric":{"app":"web"},"values":[[1760000000,"3"]]}]}}"#;
        assert_eq!(parse_series_results(envelope, 0).unwrap()[0].points, vec![(1760000000000, 3.0)]);
        assert_eq!(parse_series_results(vector, 1).unwrap().len(), 1);
        assert!(parse_series_results(r#"{"code":0,"data":{}}"#, 0).is_none());
    }
}
