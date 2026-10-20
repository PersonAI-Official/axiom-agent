//! 指标采集 Provider 抽象
//!
//! 运维指标采集支持多源接入：
//! - `Ssh`：通过 SSH exec 采集完整采样（含资源、服务、容器、URL 探测等），
//!   服务/容器/URL 探测不可替代；
//! - `Prometheus`：通过 Prometheus HTTP Query API 采集资源类指标，
//!   仅覆盖资源维度，最终与 SSH 采样做字段级混合（merge）。

use crab_storage::OpsServerPo;

/// 一次采样的解析结果
///
/// 与 `ops_server_metric` 表字段一一对应；不同 Provider 返回的字段完整度不同，
/// SSH 返回全量，Prometheus 仅返回资源类字段，上层在采集侧按字段级混合后落库。
#[derive(Debug, Clone, PartialEq)]
pub struct MetricSample {
    pub cpu: f64,
    pub memory: f64,
    pub disk: f64,
    pub net_in: f64,
    pub net_out: f64,
    /// 磁盘读速率 KB/s
    pub disk_read: f64,
    /// 磁盘写速率 KB/s
    pub disk_write: f64,
    /// 网络延迟 ms（ping 目标均值，不可用时为 0）
    pub net_latency: f64,
    /// 网络丢包率 %（不可用/全丢为 100）
    pub net_loss: f64,
    /// 系统负载
    pub load_avg: String,
    /// 系统运行时间（秒）
    pub uptime_seconds: i64,
    /// CPU 核心数
    pub cpu_cores: i64,
    /// 内存总量（MB）
    pub memory_total_mb: f64,
    /// 磁盘总量（MB，根分区）
    pub disk_total_mb: f64,
    pub physical_memory_mb: f64,
    pub disks_json: String,
    /// TCP 连接总数
    pub connections: i64,
    /// TCP TIME_WAIT 连接数
    pub tcp_time_wait: i64,
    /// 服务器配置的最大连接数
    pub max_conns: i64,
    /// 系统线程总数
    pub thread_count: i64,
    /// 内核线程上限
    pub max_threads: i64,
    /// 网络最大带宽 KB/s
    pub max_bandwidth: f64,
    /// 目标平台是否为 Windows（上层告警链路需要按平台解析服务/端口/进程）
    pub is_windows: bool,
    /// 指标来源标记（ssh / prometheus / ...）
    pub source: String,
    /// 原始输出/调试信息
    pub raw_output: String,
    /// 本次实际执行的命令/查询
    pub command: String,
}

impl Default for MetricSample {
    fn default() -> Self {
        Self {
            cpu: 0.0,
            memory: 0.0,
            disk: 0.0,
            net_in: 0.0,
            net_out: 0.0,
            disk_read: 0.0,
            disk_write: 0.0,
            net_latency: 0.0,
            net_loss: 0.0,
            load_avg: String::new(),
            uptime_seconds: 0,
            cpu_cores: 0,
            memory_total_mb: 0.0,
            disk_total_mb: 0.0,
            physical_memory_mb: 0.0,
            disks_json: "[]".to_string(),
            connections: 0,
            tcp_time_wait: 0,
            max_conns: 0,
            thread_count: 0,
            max_threads: 0,
            max_bandwidth: 0.0,
            is_windows: false,
            source: "ssh".to_string(),
            raw_output: String::new(),
            command: String::new(),
        }
    }
}

/// 指标采集 Provider 抽象
#[async_trait::async_trait]
pub trait MetricProvider: Send + Sync {
    async fn collect(
        &self,
        server: &OpsServerPo,
        ping_target: &str,
    ) -> Result<MetricSample, String>;
}
