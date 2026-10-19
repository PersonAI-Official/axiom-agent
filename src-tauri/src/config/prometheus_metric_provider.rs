//! Prometheus 外部指标 Provider
//!
//! 通过 Prometheus HTTP Query API 查询 node_exporter 风格的资源指标，
//! 仅覆盖资源维度；服务/容器/URL 探测仍由 SSH Provider 提供，采集侧做字段级混合。

use std::collections::HashMap;
use std::time::Instant;

use crab_storage::OpsServerPo;
use tokio::sync::Mutex;

use super::http_egress;
use super::metric_provider::{MetricProvider, MetricSample};

/// Prometheus 指标源
pub struct PrometheusMetricProvider {
    base_url: String,
    token: Option<String>,
    allowlist: Vec<String>,
    allow_intranet: bool,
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
    ) -> Self {
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            token,
            allowlist,
            allow_intranet,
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

    async fn query_first_value(&self, query: &str) -> Result<f64, String> {
        let encoded: String = url::form_urlencoded::byte_serialize(query.as_bytes()).collect();
        let url = format!("{}/api/v1/query?query={encoded}", self.base_url);
        let (status, body) = http_egress::fetch_text(
            &url,
            &self.allowlist,
            self.allow_intranet,
            self.token.as_deref(),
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

#[cfg(test)]
mod tests {
    use super::parse_first_value;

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
}
