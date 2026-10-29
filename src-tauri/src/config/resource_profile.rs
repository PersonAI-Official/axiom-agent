//! 中间件 / 应用类型 profile 注册表（Rust 内置，随安装包发布）
//!
//! 设计要点（15-中间件与应用管理设计 §3）：
//! - 每种资源类型 = 一份**声明式** profile：指标清单（key / 单位 / 精度 / 是否首屏核心 /
//!   是否列表诊断指标 / 默认阈值）+ 采集口径 + 连接参数提示 + 处置手册；
//! - profile **只允许内置**：不允许从外部导入，避免外部配置注入任意命令绕过审计；
//! - 页面与后端共用同一套 key：页面按 profile 渲染分组与文案，后端按 key 落库与判定，
//!   新增类型只需改这里 + 采集分支，不再动表结构；
//! - 阈值是"建议值"，创建实例时种到 `ops_resource_alert_rule`，用户可在页面改。

/// 指标角色：首屏核心信号（最多 4 个）
pub const ROLE_PINNED: u8 = 0b01;
/// 指标角色：列表页诊断指标（一个问题陈述，用于排序与一眼判断）
pub const ROLE_DIAGNOSTIC: u8 = 0b10;

/// 无阈值哨兵（`f64::NAN` 表示该级不告警）
pub const NO_THRESHOLD: f64 = f64::NAN;

/// 单个指标定义
#[derive(Debug, Clone, Copy)]
pub struct MetricDef {
    /// 指标键（落库 `ops_resource_metric.metric_key`，前后端共用，不可随意改名）
    pub key: &'static str,
    /// 中文名（页面展示）
    pub label: &'static str,
    /// 单位：% / ms / 个 / 次/秒 / 字节 / 秒 / 状态
    pub unit: &'static str,
    /// 展示精度（小数位）
    pub precision: u8,
    /// 角色位：ROLE_PINNED / ROLE_DIAGNOSTIC
    pub flags: u8,
    /// 建议 warning 阈值（NaN = 不告警）
    pub warning: f64,
    /// 建议 critical 阈值（NaN = 不告警）
    pub critical: f64,
    /// true = 数值越大越糟（容量/延迟类）；false = 数值越小越糟（命中率/可用性类）
    pub higher_is_worse: bool,
}

impl MetricDef {
    pub fn is_pinned(&self) -> bool {
        self.flags & ROLE_PINNED != 0
    }
    pub fn is_diagnostic(&self) -> bool {
        self.flags & ROLE_DIAGNOSTIC != 0
    }
    pub fn has_threshold(&self) -> bool {
        !self.warning.is_nan() || !self.critical.is_nan()
    }
}

const fn m(
    key: &'static str,
    label: &'static str,
    unit: &'static str,
    precision: u8,
    flags: u8,
    warning: f64,
    critical: f64,
    higher_is_worse: bool,
) -> MetricDef {
    MetricDef {
        key,
        label,
        unit,
        precision,
        flags,
        warning,
        critical,
        higher_is_worse,
    }
}

/// 采集口径：能否直连协议/HTTP 取深度指标；不能的退化为端口探活 + SSH 命令
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataPlane {
    /// 协议 / HTTP 直采（深度指标）
    Collect,
    /// 仅探活（TCP / HTTP 可达性与延迟）
    Probe,
    /// 只做查询（外部 Prometheus 等，不采集不告警）
    Query,
}

impl DataPlane {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Collect => "collect",
            Self::Probe => "probe",
            Self::Query => "query",
        }
    }
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_lowercase().as_str() {
            "collect" => Some(Self::Collect),
            "probe" => Some(Self::Probe),
            "query" => Some(Self::Query),
            _ => None,
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            Self::Collect => "协议采集",
            Self::Probe => "探活 + SSH 辅助",
            Self::Query => "外部查询",
        }
    }
}

/// 一种资源类型的 profile
#[derive(Debug)]
pub struct Profile {
    pub type_code: &'static str,
    /// 中文类型名（页面展示，如「Redis」「Kafka」）
    pub label: &'static str,
    /// 一级分类：middleware / app
    pub kind: &'static str,
    /// 默认端口（创建表单预填）
    pub default_port: u16,
    /// 该类型"能拿到的"采集口径（页面据此提示未接入深度指标的类型）
    pub data_plane: DataPlane,
    /// 是否需要连接凭证
    pub requires_credential: bool,
    /// 地址填写示例
    pub address_hint: &'static str,
    /// 连接参数提示（params_json 支持的键）
    pub params_hint: &'static str,
    /// 指标清单
    pub metrics: &'static [MetricDef],
    /// 处置手册（详情页「怎么办」折叠区，3 条以内）
    pub runbook: &'static [&'static str],
    /// HTTP 健康探测路径（空 = 不做 HTTP 探测，用 TCP 探活）
    pub probe_path: &'static str,
}

impl Profile {
    pub fn pinned(&self) -> impl Iterator<Item = &MetricDef> {
        self.metrics.iter().filter(|d| d.is_pinned())
    }
    pub fn diagnostic(&self) -> Option<&MetricDef> {
        self.metrics.iter().find(|d| d.is_diagnostic())
    }
    pub fn metric(&self, key: &str) -> Option<&MetricDef> {
        self.metrics.iter().find(|d| d.key == key)
    }
    pub fn metric_label(&self, key: &str) -> String {
        self.metric(key)
            .map(|d| d.label.to_string())
            .unwrap_or_else(|| key.to_string())
    }
}

// ─────────────────────────── 指标常量（跨类型复用） ───────────────────────────

const PORT_PROBE_LATENCY: MetricDef = m(
    "probe_latency_ms",
    "端口连通耗时",
    "ms",
    0,
    ROLE_PINNED | ROLE_DIAGNOSTIC,
    200.0,
    1000.0,
    true,
);
// 可达性只作辅助字段：不占「首屏核心」也不抢列表的诊断指标位（诊断位留给真正反映水位的指标）
const PORT_UP: MetricDef = m("probe_up", "可达性", "", 0, 0, NO_THRESHOLD, NO_THRESHOLD, false);
const HTTP_UP: MetricDef = m("http_up", "接口可用", "", 0, ROLE_DIAGNOSTIC, NO_THRESHOLD, NO_THRESHOLD, false);
const HTTP_LATENCY: MetricDef = m(
    "http_latency_ms",
    "接口响应耗时",
    "ms",
    0,
    ROLE_PINNED,
    500.0,
    2000.0,
    true,
);
const HTTP_STATUS: MetricDef = m("http_status_code", "HTTP 状态码", "", 0, 0, NO_THRESHOLD, NO_THRESHOLD, false);
const HTTP_5XX_RATE: MetricDef = m(
    "http_5xx_rate_pct",
    "5xx 占比",
    "%",
    2,
    ROLE_PINNED,
    1.0,
    5.0,
    true,
);
/// 探活口径的通用进程/连接诊断（SSH 只读采集，不依赖 JMX / 驱动）
///
/// kafka / rocketmq / tomcat / mongodb 这类只能探活 + SSH 的类型，仅靠「端口可达」
/// 无法判断健康度：进程还活着但句柄打满、客户端连接堆积、磁盘将满都是常见故障前兆。
/// 这些指标只要求主机已纳管（server_id 非空），采集命令固定模板、端口为整数。
const PROCESS_CPU_PCT: MetricDef = m(
    "process_cpu_pct",
    "进程 CPU",
    "%",
    1,
    0,
    NO_THRESHOLD,
    NO_THRESHOLD,
    true,
);
const PROCESS_RSS_MB: MetricDef = m(
    "process_rss_mb",
    "进程内存",
    "MB",
    1,
    0,
    NO_THRESHOLD,
    NO_THRESHOLD,
    true,
);
const DISK_USED_PCT_DIAG: MetricDef = m(
    "disk_used_pct",
    "数据盘使用率",
    "%",
    1,
    ROLE_PINNED | ROLE_DIAGNOSTIC,
    80.0,
    90.0,
    true,
);
const OPEN_FDS: MetricDef = m(
    "open_fds",
    "打开句柄数",
    "个",
    0,
    0,
    8192.0,
    16384.0,
    true,
);

const DISK_USED_PCT: MetricDef = m(
    "disk_used_pct",
    "数据盘使用率",
    "%",
    1,
    ROLE_PINNED | ROLE_DIAGNOSTIC,
    80.0,
    90.0,
    true,
);

// ─────────────────────────── Redis ───────────────────────────

const REDIS_PROFILE: Profile = Profile {
    type_code: "redis",
    label: "Redis",
    kind: "middleware",
    default_port: 6379,
    data_plane: DataPlane::Collect,
    requires_credential: true,
    address_hint: "10.0.0.5:6379",
    params_hint: "database：库序号 0-15（默认 0）；tls：true 时用 rediss://",
    probe_path: "",
    metrics: &[
        PORT_UP,
        m("used_memory_pct", "内存使用率", "%", 1, ROLE_PINNED | ROLE_DIAGNOSTIC, 80.0, 90.0, true),
        m("connected_clients", "客户端连接数", "个", 0, ROLE_PINNED, 5000.0, 8000.0, true),
        m("hit_rate_pct", "缓存命中率", "%", 1, ROLE_PINNED, 90.0, 70.0, false),
        m("ops_per_sec", "每秒命令数", "次/秒", 0, ROLE_PINNED, NO_THRESHOLD, NO_THRESHOLD, true),
        m("evicted_per_sec", "每秒淘汰键", "次/秒", 1, 0, 1.0, 100.0, true),
        m("rejected_connections", "累计拒绝连接", "个", 0, 0, NO_THRESHOLD, NO_THRESHOLD, true),
        m("blocked_clients", "阻塞客户端", "个", 0, 0, 10.0, 100.0, true),
        m("rdb_last_save_age_sec", "距上次落盘", "秒", 0, 0, 3600.0, 21600.0, true),
        m("fragmentation_ratio", "内存碎片率", "", 2, 0, 1.5, 2.0, true),
    ],
    runbook: &[
        "内存使用率持续高：先看大 key（--bigkeys）与 TTL 缺失的 key，再考虑扩内存或拆分实例",
        "命中率跌破 90%：检查是否有大批量穿透/缓存雪崩，确认 key 过期策略与热点集中度",
        "拒绝连接 / 阻塞客户端升高：连接泄漏或慢命令阻塞，查 CLIENT LIST 与 SLOWLOG",
    ],
};

// ─────────────────────────── Kafka ───────────────────────────

const KAFKA_PROFILE: Profile = Profile {
    type_code: "kafka",
    label: "Kafka",
    kind: "middleware",
    default_port: 9092,
    data_plane: DataPlane::Probe,
    requires_credential: false,
    address_hint: "10.0.0.7:9092（任一 broker 即可）",
    params_hint: "jmx_port：JMX 端口（有则给深度指标）；ssh_service：主机上的服务名",
    probe_path: "",
    metrics: &[
        m("probe_up", "Broker 可达", "", 0, ROLE_DIAGNOSTIC, NO_THRESHOLD, NO_THRESHOLD, false),
        PORT_PROBE_LATENCY,
        m("offline_partitions", "离线分区数", "个", 0, ROLE_PINNED, 1.0, 1.0, true),
        m("under_replicated_partitions", "副本缺失分区", "个", 0, ROLE_PINNED, 1.0, 10.0, true),
        m("active_controller_count", "Controller 数量", "个", 0, 0, NO_THRESHOLD, NO_THRESHOLD, true),
        m("isr_shrink_per_sec", "ISR 收缩频率", "次/秒", 2, 0, 1.0, 10.0, true),
        m("messages_in_per_sec", "每秒写入消息数", "条/秒", 0, 0, NO_THRESHOLD, NO_THRESHOLD, false),
        // JMX 不可得时的 SSH 只读补充：连接堆积 / 进程异常 / 句柄泄漏 / 数据盘水位
        m("client_connections", "客户端连接数", "个", 0, ROLE_DIAGNOSTIC, NO_THRESHOLD, NO_THRESHOLD, true),
        PROCESS_CPU_PCT,
        PROCESS_RSS_MB,
        OPEN_FDS,
        DISK_USED_PCT_DIAG,
    ],
    runbook: &[
        "离线分区 > 0：先确认 broker 进程与磁盘可用性，再看 controller 是否唯一",
        "副本缺失：多为 follower 追不上 leader（IO 打满/网络抖动），查 broker 日志 UnderReplicated",
        "ISR 频繁收缩：集群不稳，检查 GC、磁盘延迟与副本数配置",
    ],
};

// ─────────────────────────── RabbitMQ ───────────────────────────

const RABBITMQ_PROFILE: Profile = Profile {
    type_code: "rabbitmq",
    label: "RabbitMQ",
    kind: "middleware",
    default_port: 15672,
    data_plane: DataPlane::Collect,
    requires_credential: true,
    address_hint: "10.0.0.8:15672（管理插件端口，不是 AMQP 5672）",
    params_hint: "vhost：默认 /；use_tls：管理端 HTTPS",
    probe_path: "/api/overview",
    metrics: &[
        PORT_UP,
        m("queues_ready_messages", "待消费积压", "条", 0, ROLE_PINNED | ROLE_DIAGNOSTIC, 10000.0, 100000.0, true),
        m("messages_unacked", "未确认消息", "条", 0, ROLE_PINNED, 1000.0, 10000.0, true),
        m("publish_per_sec", "发布速率", "条/秒", 1, ROLE_PINNED, NO_THRESHOLD, NO_THRESHOLD, true),
        m("deliver_per_sec", "投递速率", "条/秒", 1, ROLE_PINNED, NO_THRESHOLD, NO_THRESHOLD, true),
        m("consumers", "消费者数量", "个", 0, 0, NO_THRESHOLD, NO_THRESHOLD, false),
        m("connections", "连接数", "个", 0, 0, 1000.0, 2000.0, true),
        m("partitions", "网络分区数", "个", 0, 0, 1.0, 1.0, true),
        m("memory_used_pct", "内存使用率", "%", 1, 0, 80.0, 90.0, true),
    ],
    runbook: &[
        "积压持续上涨：消费者下线或处理变慢，先看 consumers 数量与消费速率差",
        "未确认消息高：消费者卡住（死锁/长事务），查 channel 与 unacked 分布",
        "网络分区：集群脑裂风险，检查 Erlang cookie、网络与 partitions 告警",
    ],
};

// ─────────────────────────── RocketMQ ───────────────────────────

const ROCKETMQ_PROFILE: Profile = Profile {
    type_code: "rocketmq",
    label: "RocketMQ",
    kind: "middleware",
    default_port: 9876,
    data_plane: DataPlane::Probe,
    requires_credential: false,
    address_hint: "10.0.0.9:9876（NameServer 端口）",
    params_hint: "ssh_service：主机上的 broker 服务名（如 rocketmq-broker）",
    probe_path: "",
    metrics: &[
        m("probe_up", "NameServer 可达", "", 0, ROLE_DIAGNOSTIC, NO_THRESHOLD, NO_THRESHOLD, false),
        PORT_PROBE_LATENCY,
        m("broker_status_ok", "Broker 注册正常", "", 0, ROLE_PINNED, NO_THRESHOLD, NO_THRESHOLD, false),
        m("consumer_lag", "消费堆积量", "条", 0, ROLE_PINNED, 10000.0, 100000.0, true),
        m("client_connections", "客户端连接数", "个", 0, ROLE_DIAGNOSTIC, NO_THRESHOLD, NO_THRESHOLD, true),
        PROCESS_CPU_PCT,
        PROCESS_RSS_MB,
        OPEN_FDS,
        DISK_USED_PCT_DIAG,
    ],
    runbook: &[
        "Broker 未注册：NameServer 与 broker 网络/配置不一致，看 broker 启动日志 registerBroker",
        "消费堆积：消费者组下线或处理慢，查 consumerProgress 与消费 TPS",
        "数据盘满：commitlog 无法写入会导致 broker 拒写，立即清理或扩容",
    ],
};

// ─────────────────────────── Elasticsearch ───────────────────────────

const ELASTICSEARCH_PROFILE: Profile = Profile {
    type_code: "elasticsearch",
    label: "Elasticsearch",
    kind: "middleware",
    default_port: 9200,
    data_plane: DataPlane::Collect,
    requires_credential: true,
    address_hint: "10.0.0.10:9200",
    params_hint: "use_tls：true 时用 https；ca_file 不支持，走系统根证书",
    probe_path: "/_cluster/health",
    metrics: &[
        PORT_UP,
        m("cluster_status_code", "集群健康", "", 0, ROLE_PINNED | ROLE_DIAGNOSTIC, NO_THRESHOLD, NO_THRESHOLD, true),
        m("unassigned_shards", "未分配分片", "个", 0, ROLE_PINNED, 1.0, 10.0, true),
        m("relocating_shards", "迁移中分片", "个", 0, 0, 5.0, 20.0, true),
        m("jvm_heap_used_pct", "JVM 堆使用率", "%", 1, ROLE_PINNED, 75.0, 85.0, true),
        m("active_shards_percent", "可用分片占比", "%", 1, 0, 99.0, 95.0, false),
        m("search_rate_per_sec", "每秒查询数", "次/秒", 1, 0, NO_THRESHOLD, NO_THRESHOLD, true),
        m("indexing_rate_per_sec", "每秒写入文档数", "个/秒", 1, 0, NO_THRESHOLD, NO_THRESHOLD, true),
        m("search_latency_ms", "查询平均耗时", "ms", 1, 0, 200.0, 1000.0, true),
        DISK_USED_PCT,
    ],
    runbook: &[
        "集群 yellow/red：看未分配分片原因（节点下线/磁盘水位/分片分配规则），必要时 reroute",
        "JVM 堆 > 85%：写入或聚合压力过大，先查慢查询与 bulk 队列，再考虑扩容",
        "查询耗时上升：检查是否有全量聚合/未命中缓存，确认 index 的 refresh 与段合并压力",
    ],
};

// ─────────────────────────── ZooKeeper ───────────────────────────

const ZOOKEEPER_PROFILE: Profile = Profile {
    type_code: "zookeeper",
    label: "ZooKeeper",
    kind: "middleware",
    default_port: 2181,
    data_plane: DataPlane::Collect,
    requires_credential: false,
    address_hint: "10.0.0.11:2181",
    params_hint: "四字命令需服务端白名单（4lw.commands.whitelist）包含 mntr",
    probe_path: "",
    metrics: &[
        PORT_UP,
        m("avg_latency_ms", "平均请求耗时", "ms", 1, ROLE_PINNED | ROLE_DIAGNOSTIC, 50.0, 200.0, true),
        m("max_latency_ms", "最大请求耗时", "ms", 0, ROLE_PINNED, 500.0, 2000.0, true),
        m("outstanding_requests", "积压请求数", "个", 0, ROLE_PINNED, 10.0, 100.0, true),
        m("znode_count", "Znode 数量", "个", 0, ROLE_PINNED, NO_THRESHOLD, NO_THRESHOLD, true),
        m("watch_count", "Watcher 数量", "个", 0, 0, 100000.0, 500000.0, true),
        m("connections", "客户端连接数", "个", 0, 0, 1000.0, 2000.0, true),
        m("leader_count", "Leader 是否就绪", "", 0, 0, NO_THRESHOLD, NO_THRESHOLD, false),
        m("open_file_count", "打开文件数", "个", 0, 0, 1024.0, 4096.0, true),
    ],
    runbook: &[
        "请求耗时升高：多为磁盘 fsync 慢或事务日志写满，查 dataLogDir 所在盘 IO",
        "积压请求升高：客户端连接过多或单请求阻塞，查连接来源与 zkServer.sh status",
        "无 Leader：集群过半失联，恢复节点网络后确认选举完成",
    ],
};

// ─────────────────────────── etcd ───────────────────────────

const ETCD_PROFILE: Profile = Profile {
    type_code: "etcd",
    label: "etcd",
    kind: "middleware",
    default_port: 2379,
    data_plane: DataPlane::Collect,
    requires_credential: false,
    address_hint: "10.0.0.12:2379",
    params_hint: "use_tls：true 时用 https（/health 与 /metrics 均支持）",
    probe_path: "/health",
    metrics: &[
        PORT_UP,
        m("has_leader", "集群有 Leader", "", 0, ROLE_PINNED | ROLE_DIAGNOSTIC, NO_THRESHOLD, NO_THRESHOLD, false),
        m("db_size_bytes", "数据库大小", "字节", 0, ROLE_PINNED, 6.0e9, 7.5e9, true),
        m("quota_backend_used_pct", "配额使用率", "%", 1, ROLE_PINNED, 80.0, 90.0, true),
        m("proposal_fail_total", "提案失败总数", "个", 0, ROLE_PINNED, 1.0, 10.0, true),
        m("wal_fsync_duration_p99_ms", "WAL fsync P99", "ms", 1, 0, 50.0, 200.0, true),
        m("backend_commit_duration_p99_ms", "后端提交 P99", "ms", 1, 0, 100.0, 500.0, true),
        m("grpc_requests_per_sec", "gRPC 请求速率", "次/秒", 1, 0, NO_THRESHOLD, NO_THRESHOLD, true),
        m("raft_term", "Raft Term", "", 0, 0, NO_THRESHOLD, NO_THRESHOLD, true),
    ],
    runbook: &[
        "无 Leader：集群失去多数派，优先恢复节点网络与磁盘，不要盲目重启全部成员",
        "配额使用率 > 90%：接近 2GB 默认配额会触发 NOSPACE，先 compact + defrag",
        "WAL fsync P99 升高：磁盘抖动，检查 etcd 数据盘是否与系统盘混用",
    ],
};

// ─────────────────────────── MinIO ───────────────────────────

const MINIO_PROFILE: Profile = Profile {
    type_code: "minio",
    label: "MinIO",
    kind: "middleware",
    default_port: 9000,
    data_plane: DataPlane::Collect,
    requires_credential: false,
    address_hint: "10.0.0.13:9000（S3 API 端口）",
    params_hint: "use_tls：true 时用 https",
    probe_path: "/minio/health/cluster",
    metrics: &[
        PORT_UP,
        m("http_up", "集群健康", "", 0, ROLE_PINNED | ROLE_DIAGNOSTIC, NO_THRESHOLD, NO_THRESHOLD, false),
        HTTP_LATENCY,
        m("capacity_used_pct", "容量使用率", "%", 1, ROLE_PINNED, 80.0, 90.0, true),
        m("drives_offline", "离线磁盘数", "个", 0, ROLE_PINNED, 1.0, 1.0, true),
        m("nodes_online", "在线节点数", "个", 0, 0, NO_THRESHOLD, NO_THRESHOLD, false),
        m("healing_drives", "修复中磁盘数", "个", 0, 0, 1.0, 4.0, true),
    ],
    runbook: &[
        "集群健康接口失败：先确认节点数与磁盘挂载，单节点故障会降级但仍可读",
        "离线磁盘 > 0：立即检查磁盘挂载与 dmesg，修复期间不要删数据",
        "容量 > 90%：MinIO 会拒绝写入，先扩容或清理历史对象",
    ],
};

// ─────────────────────────── HAProxy ───────────────────────────

const HAPROXY_PROFILE: Profile = Profile {
    type_code: "haproxy",
    label: "HAProxy",
    kind: "middleware",
    default_port: 8404,
    data_plane: DataPlane::Collect,
    requires_credential: true,
    address_hint: "10.0.0.14:8404（stats 页面端口）",
    params_hint: "stats_path：默认 /stats;csv；basic 认证账号密码填连接凭证",
    probe_path: "/stats;csv",
    metrics: &[
        PORT_UP,
        m("backend_down_count", "下线后端数", "个", 0, ROLE_PINNED | ROLE_DIAGNOSTIC, 1.0, 1.0, true),
        m("current_sessions", "当前会话数", "个", 0, ROLE_PINNED, NO_THRESHOLD, NO_THRESHOLD, true),
        m("qps", "每秒请求数", "次/秒", 1, ROLE_PINNED, NO_THRESHOLD, NO_THRESHOLD, true),
        HTTP_5XX_RATE,
        m("backend_up_count", "在线后端数", "个", 0, 0, NO_THRESHOLD, NO_THRESHOLD, false),
        m("response_time_ms", "平均响应耗时", "ms", 1, 0, 300.0, 1000.0, true),
        m("queue_size", "排队请求数", "个", 0, 0, 10.0, 100.0, true),
    ],
    runbook: &[
        "后端下线：先看后端服务健康检查失败原因（端口/健康检查路径/超时）",
        "5xx 占比升高：后端应用报错，按 backend 维度定位是哪个服务",
        "排队升高：后端处理能力不足或连接打满，检查 maxconn 与后端并发",
    ],
};

// ─────────────────────────── FRP 服务端（内网穿透） ───────────────────────────

const FRPS_PROFILE: Profile = Profile {
    type_code: "frps",
    label: "FRP 服务端",
    kind: "middleware",
    default_port: 7000,
    data_plane: DataPlane::Probe,
    requires_credential: false,
    address_hint: "10.0.0.20:7000（frps bind_port；容器部署按发布端口填）",
    params_hint: "bind_port：frps 监听端口（默认 7000）；dashboard 端口可另建通用 HTTP 探活",
    probe_path: "/",
    metrics: &[
        PORT_UP,
        PORT_PROBE_LATENCY,
    ],
    runbook: &[
        "bind_port 不通：确认 frps 进程/容器存活、bind_port 未被占用、云安全组已放行",
        "连通耗时升高：链路抖动或 frps 连接数打满，结合 frpc 重连日志判断",
        "端口映射异常：核对 frps.ini 与 frpc 的 proxy 配置是否一致",
    ],
};

// ─────────────────────────── Tomcat / Java 应用 ───────────────────────────

const TOMCAT_PROFILE: Profile = Profile {
    type_code: "tomcat",
    label: "Tomcat / Java 应用",
    kind: "middleware",
    default_port: 8080,
    data_plane: DataPlane::Probe,
    requires_credential: false,
    address_hint: "10.0.0.15:8080",
    params_hint: "metrics_path：Spring Actuator 指标路径（如 /actuator/prometheus）；ssh_service：主机服务名",
    probe_path: "/",
    metrics: &[
        // Probe 口径的主信号：TCP 探活恒有值；配了 probe_url 才补 http_*（http_up 因此排第一做诊断指标）。
        // probe_* / disk_* 不占首屏核心（首屏留给 http 水位类指标），只作为补充信号。
        m("probe_up", "可达性", "", 0, 0, NO_THRESHOLD, NO_THRESHOLD, false),
        m("probe_latency_ms", "端口连通耗时", "ms", 0, ROLE_DIAGNOSTIC, 200.0, 1000.0, true),
        m("disk_used_pct", "数据盘使用率", "%", 1, 0, 80.0, 90.0, true),
        m("http_up", "应用可用", "", 0, ROLE_PINNED | ROLE_DIAGNOSTIC, NO_THRESHOLD, NO_THRESHOLD, false),
        HTTP_LATENCY,
        HTTP_STATUS,
        m("heap_used_pct", "JVM 堆使用率", "%", 1, ROLE_PINNED, 75.0, 90.0, true),
        m("gc_pause_ms", "GC 停顿", "ms", 1, 0, 200.0, 1000.0, true),
        m("thread_count", "线程数", "个", 0, 0, 500.0, 1000.0, true),
        m("http_qps", "每秒请求数", "次/秒", 1, 0, NO_THRESHOLD, NO_THRESHOLD, true),
        HTTP_5XX_RATE,
        // SSH 只读补充（主机已纳管即生效）：入口连接数 / JVM 进程水位 / 句柄
        m("client_connections", "客户端连接数", "个", 0, ROLE_DIAGNOSTIC, NO_THRESHOLD, NO_THRESHOLD, true),
        PROCESS_CPU_PCT,
        PROCESS_RSS_MB,
        OPEN_FDS,
    ],
    runbook: &[
        "堆使用率持续 > 90%：先抓 heap dump 比对，确认是否内存泄漏或缓存无上限",
        "GC 停顿升高：Full GC 频繁，检查晋升速率与老年代占用，必要时调堆/换收集器",
        "5xx 升高：查看应用日志异常栈与下游依赖超时",
    ],
};

// ─────────────────────────── MongoDB ───────────────────────────

const MONGODB_PROFILE: Profile = Profile {
    type_code: "mongodb",
    label: "MongoDB",
    kind: "middleware",
    default_port: 27017,
    data_plane: DataPlane::Probe,
    requires_credential: false,
    address_hint: "10.0.0.16:27017",
    params_hint: "ssh_service：主机服务名；auth_db：认证库（admin）",
    probe_path: "",
    metrics: &[
        m("probe_up", "服务可达", "", 0, ROLE_DIAGNOSTIC, NO_THRESHOLD, NO_THRESHOLD, false),
        PORT_PROBE_LATENCY,
        m("repl_lag_sec", "副本延迟", "秒", 1, ROLE_PINNED, 10.0, 60.0, true),
        m("connections_pct", "连接数占比", "%", 1, ROLE_PINNED, 80.0, 90.0, true),
        m("wt_cache_used_pct", "WiredTiger 缓存使用率", "%", 1, 0, 80.0, 95.0, true),
        m("client_connections", "客户端连接数", "个", 0, ROLE_DIAGNOSTIC, NO_THRESHOLD, NO_THRESHOLD, true),
        PROCESS_CPU_PCT,
        PROCESS_RSS_MB,
        OPEN_FDS,
        DISK_USED_PCT_DIAG,
    ],
    runbook: &[
        "副本延迟升高：从节点写不过来（IO/网络），查 secondary 的 applyOps 速率",
        "连接数接近上限：应用连接泄漏或未复用，查 currentOp 的连接来源",
        "缓存使用率 > 95%：工作集超过内存，考虑扩容或优化索引/查询",
    ],
};

// ─────────────────────────── MySQL / MariaDB ───────────────────────────
//
// 协议深度指标需要驱动与账号（v1 未内置 MySQL 客户端采集），先走「探活 + SSH 只读健康检查」，
// 与 kafka / tomcat / mongodb 同口径；服务名 mysql8 / mariadb / mysqld.service 均可识别。

const MYSQL_PROFILE: Profile = Profile {
    type_code: "mysql",
    label: "MySQL / MariaDB",
    kind: "middleware",
    default_port: 3306,
    data_plane: DataPlane::Probe,
    requires_credential: false,
    address_hint: "10.0.0.21:3306",
    params_hint: "ssh_service：主机服务名（默认 mysql）；data_dir：数据目录（查磁盘水位）",
    probe_path: "",
    metrics: &[
        PORT_UP,
        PORT_PROBE_LATENCY,
        m("client_connections", "客户端连接数", "个", 0, ROLE_DIAGNOSTIC, NO_THRESHOLD, NO_THRESHOLD, true),
        PROCESS_CPU_PCT,
        PROCESS_RSS_MB,
        OPEN_FDS,
        DISK_USED_PCT_DIAG,
    ],
    runbook: &[
        "端口不可达：确认 mysqld 进程与监听地址（bind-address）、防火墙与 Docker 端口映射",
        "连接数持续升高：应用连接池泄漏或慢查询堆积，查 SHOW PROCESSLIST 与 max_connections",
        "数据盘水位高：清理 binlog / 慢日志，确认是否开启过期清理",
    ],
};

// ─────────────────────────── PostgreSQL ───────────────────────────

const POSTGRESQL_PROFILE: Profile = Profile {
    type_code: "postgresql",
    label: "PostgreSQL",
    kind: "middleware",
    default_port: 5432,
    data_plane: DataPlane::Probe,
    requires_credential: false,
    address_hint: "10.0.0.22:5432",
    params_hint: "ssh_service：主机服务名（默认 postgresql）；data_dir：数据目录（查磁盘水位）",
    probe_path: "",
    metrics: &[
        PORT_UP,
        PORT_PROBE_LATENCY,
        m("client_connections", "客户端连接数", "个", 0, ROLE_DIAGNOSTIC, NO_THRESHOLD, NO_THRESHOLD, true),
        PROCESS_CPU_PCT,
        PROCESS_RSS_MB,
        OPEN_FDS,
        DISK_USED_PCT_DIAG,
    ],
    runbook: &[
        "端口不可达：确认 postmaster 进程与 listen_addresses、pg_hba 配置",
        "连接数升高：检查连接池与 idle in transaction，查 pg_stat_activity",
        "数据盘水位高：清理 WAL / 临时文件，确认归档与 autovacuum 状态",
    ],
};

// ─────────────────────────── Nginx ───────────────────────────

const NGINX_PROFILE: Profile = Profile {
    type_code: "nginx",
    label: "Nginx",
    kind: "middleware",
    default_port: 80,
    data_plane: DataPlane::Probe,
    requires_credential: false,
    address_hint: "10.0.0.23:80",
    params_hint: "ssh_service：主机服务名（默认 nginx）；data_dir：日志目录（查磁盘水位）",
    probe_path: "",
    metrics: &[
        PORT_UP,
        PORT_PROBE_LATENCY,
        PROCESS_CPU_PCT,
        PROCESS_RSS_MB,
        OPEN_FDS,
        DISK_USED_PCT_DIAG,
    ],
    runbook: &[
        "端口不可达：确认 nginx 进程、监听端口与 upstream 配置",
        "进程 CPU/句柄高：检查长连接与日志轮转，确认 worker_connections 是否被打满",
        "数据盘水位高：清理 access/error 日志，确认 logrotate 生效",
    ],
};

// ─────────────────────────── 主机应用（连接观测） ───────────────────────────
//
// 业务应用没有可枚举的默认端口，只能由依赖推断的「连接观测」建出主机应用节点：
// 监听进程与已纳管中间件存在 established 连接 ⇒ 认为它是业务应用。
// 只给「中」置信度，不自动纳管，用户在「自动发现」弹窗里手动勾选导入。

const HOST_APP_PROFILE: Profile = Profile {
    type_code: "host-app",
    label: "业务应用（观测）",
    kind: "app",
    default_port: 0,
    data_plane: DataPlane::Probe,
    requires_credential: false,
    address_hint: "自动观测得到 host:port；容器内应用可能为「容器 IP:端口」（SSH 通道直达）",
    params_hint: "ssh_service：主机进程名（可选）；probe_url：应用健康检查地址",
    probe_path: "/",
    metrics: &[
        PORT_UP,
        PORT_PROBE_LATENCY,
        PROCESS_CPU_PCT,
        PROCESS_RSS_MB,
        OPEN_FDS,
        DISK_USED_PCT_DIAG,
    ],
    runbook: &[
        "应用端口不可达：确认进程是否存活、监听地址与端口映射",
        "进程 CPU/内存持续升高：结合业务日志定位热点，确认是否需扩容",
        "句柄数逼近上限：检查连接/文件是否泄漏",
    ],
};

// ─────────────────────────── 通用 HTTP 探活 ───────────────────────────

const GENERIC_HTTP_PROFILE: Profile = Profile {
    type_code: "generic-http",
    label: "通用 HTTP 探活",
    kind: "middleware",
    default_port: 80,
    data_plane: DataPlane::Collect,
    requires_credential: false,
    address_hint: "http://10.0.0.20:8080/health 或 10.0.0.20:8080",
    params_hint: "path：健康检查路径；method：GET/HEAD；expect_status：期望状态码（默认 2xx/3xx）",
    probe_path: "/",
    metrics: &[
        PORT_UP,
        HTTP_UP,
        HTTP_LATENCY,
        HTTP_STATUS,
    ],
    runbook: &[
        "接口不可用：先确认端口与路径、网关/防火墙，再看服务自身日志",
        "响应变慢：检查下游依赖与线程池，确认是否偶发 GC 或连接池耗尽",
    ],
};

// ─────────────────────────── 业务应用（逻辑分组） ───────────────────────────

const APP_PROFILE: Profile = Profile {
    type_code: "app",
    label: "业务应用",
    kind: "app",
    default_port: 0,
    data_plane: DataPlane::Probe,
    requires_credential: false,
    address_hint: "可留空（应用是逻辑分组，绑定实例后聚合指标）",
    params_hint: "owner：负责人；repo：代码仓库；probe_url：整体健康检查地址",
    probe_path: "/",
    metrics: &[
        PORT_UP,
        // 应用是聚合视角：成员离线数比「应用整体是否可达」更能说明问题，故用前者做诊断指标
        m("members_offline", "离线成员数", "个", 0, ROLE_PINNED | ROLE_DIAGNOSTIC, 1.0, 2.0, true),
        m("http_up", "应用整体可用", "", 0, ROLE_PINNED, NO_THRESHOLD, NO_THRESHOLD, false),
        HTTP_LATENCY,
        HTTP_5XX_RATE,
        m("members_total", "成员实例数", "个", 0, 0, NO_THRESHOLD, NO_THRESHOLD, false),
        m("members_warning", "告警成员数", "个", 0, 0, 1.0, 3.0, true),
    ],
    runbook: &[
        "应用整体不可用：先看成员实例与依赖中间件状态，再定位上游入口",
        "5xx 升高：按成员实例拆分定位具体服务，结合链路追踪确认失败节点",
    ],
};


// ─────────────────────────── 监控组件（exporter） ───────────────────────────

const EXPORTER_PROFILE: Profile = Profile {
    type_code: "exporter",
    label: "Prometheus Exporter",
    kind: "agent",
    default_port: 9100,
    data_plane: DataPlane::Collect,
    requires_credential: false,
    address_hint: "10.0.0.20:9308（自动发现会按监听端口填写）",
    params_hint: "path：指标路径（默认 /metrics）",
    probe_path: "/metrics",
    metrics: &[
        m("exporter_up", "Exporter 可用", "", 0, ROLE_PINNED | ROLE_DIAGNOSTIC, 1.0, 0.5, false),
        m("scrape_latency_ms", "抓取耗时", "ms", 0, ROLE_PINNED, 3000.0, 8000.0, true),
        m("samples_total", "指标样本数", "个", 0, ROLE_PINNED, NO_THRESHOLD, NO_THRESHOLD, false),
        HTTP_STATUS,
        m("scrape_bytes", "响应字节数", "字节", 0, 0, NO_THRESHOLD, NO_THRESHOLD, false),
    ],
    runbook: &[
        "Exporter 不可用：先确认进程是否在运行、监听端口是否变化",
        "返回非 200 或解析不出样本：检查 /metrics 路径、被采集目标的配置与日志",
    ],
};

// ─────────────────────────── Redis Sentinel ───────────────────────────

const REDIS_SENTINEL_PROFILE: Profile = Profile {
    type_code: "redis-sentinel",
    label: "Redis Sentinel",
    kind: "middleware",
    default_port: 26379,
    data_plane: DataPlane::Collect,
    requires_credential: false,
    address_hint: "10.0.0.20:26379",
    params_hint: "tls：true/false；credential：requirepass（如有）",
    probe_path: "",
    metrics: &[
        m("sentinel_masters", "被监控主库数", "个", 0, ROLE_PINNED | ROLE_DIAGNOSTIC, NO_THRESHOLD, NO_THRESHOLD, true),
        m("sentinel_replicas", "从库总数", "个", 0, ROLE_PINNED, NO_THRESHOLD, NO_THRESHOLD, false),
        m("sentinel_s_down", "主观下线数", "个", 0, ROLE_PINNED, 1.0, 3.0, true),
        m("sentinel_o_down", "客观下线数", "个", 0, ROLE_PINNED, 1.0, 2.0, true),
    ],
    runbook: &[
        "主观下线：确认 Sentinel 到 Redis 的网络与 timeout 配置",
        "客观下线：检查主库进程、复制链路与故障转移状态",
    ],
};

// ─────────────────────────── Java 应用 ───────────────────────────

const JAVA_APP_PROFILE: Profile = Profile {
    type_code: "java-app",
    label: "Java 应用",
    kind: "app",
    default_port: 8080,
    data_plane: DataPlane::Collect,
    requires_credential: false,
    address_hint: "10.0.0.20:8080（自动发现会按监听端口填写）",
    params_hint: "probe_url：探活地址（默认自动探测 /actuator 端点，可填完整 http(s) 地址或路径）；actuator_path：健康路径前缀（默认 /actuator）",
    probe_path: "/actuator/health",
    metrics: &[
        // 可用性布尔指标：向下为异常，1 正常；阈值 0.5/0.0 避免「1 ≤ 1」恒告警
        m("java_up", "应用可用", "", 0, ROLE_PINNED | ROLE_DIAGNOSTIC, 0.5, 0.0, false),
        m("http_status_code", "HTTP 状态码", "", 0, ROLE_PINNED, NO_THRESHOLD, NO_THRESHOLD, false),
        m("http_latency_ms", "响应耗时", "ms", 0, ROLE_PINNED, 500.0, 2000.0, true),
        m("jvm_heap_pct", "堆内存使用率", "%", 0, ROLE_PINNED, 80.0, 92.0, true),
        m("jvm_gc_count", "GC 次数", "次", 0, 0, NO_THRESHOLD, NO_THRESHOLD, true),
    ],
    runbook: &[
        "未发现 actuator：确认是否引入 spring-boot-actuator 并暴露 health/prometheus",
        "堆内存高：结合 GC 次数与线程 dump 判断是否内存泄漏",
    ],
};

/// 全部内置类型（顺序即页面下拉顺序：先中间件，后应用）
pub fn all_profiles() -> &'static [Profile] {
    &[
        REDIS_PROFILE,
        KAFKA_PROFILE,
        RABBITMQ_PROFILE,
        ROCKETMQ_PROFILE,
        ELASTICSEARCH_PROFILE,
        TOMCAT_PROFILE,
        ZOOKEEPER_PROFILE,
        ETCD_PROFILE,
        MINIO_PROFILE,
        HAPROXY_PROFILE,
        FRPS_PROFILE,
        MONGODB_PROFILE,
        MYSQL_PROFILE,
        POSTGRESQL_PROFILE,
        NGINX_PROFILE,
        HOST_APP_PROFILE,
        GENERIC_HTTP_PROFILE,
        APP_PROFILE,
        EXPORTER_PROFILE,
        REDIS_SENTINEL_PROFILE,
        JAVA_APP_PROFILE,
    ]
}

/// 按类型编码取 profile
pub fn profile_for(type_code: &str) -> Option<&'static Profile> {
    all_profiles()
        .iter()
        .find(|p| p.type_code == type_code.trim().to_lowercase())
}

/// 中间件类型（页面下拉「中间件」组）
pub fn middleware_profiles() -> impl Iterator<Item = &'static Profile> {
    all_profiles().iter().filter(|p| p.kind == "middleware")
}

/// 状态中文名（页面/后端共用）
pub fn status_label(status: &str) -> &'static str {
    match status {
        "online" => "正常",
        "warning" => "告警",
        "offline" => "失联",
        _ => "未知",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_registry_is_consistent() {
        assert!(all_profiles().len() >= 12);
        for profile in all_profiles() {
            // type_code 唯一
            let dup = all_profiles()
                .iter()
                .filter(|p| p.type_code == profile.type_code)
                .count();
            assert_eq!(dup, 1, "type_code 重复: {}", profile.type_code);
            // 指标体系：key 唯一、最多 4 个首屏核心、必须有 1 个诊断指标
            assert!(profile.metrics.len() >= 2, "{} 指标过少", profile.type_code);
            assert!(
                profile.pinned().count() <= 4,
                "{} 首屏核心超过 4 个：{:?}",
                profile.type_code,
                profile
                    .pinned()
                    .map(|d| d.key)
                    .collect::<Vec<_>>()
            );
            assert!(
                profile.diagnostic().is_some(),
                "{} 缺少列表诊断指标",
                profile.type_code
            );
            let mut keys = profile.metrics.iter().map(|d| d.key).collect::<Vec<_>>();
            keys.sort_unstable();
            keys.dedup();
            assert_eq!(keys.len(), profile.metrics.len(), "{} 指标 key 重复", profile.type_code);
            // 有阈值的指标必须至少 high/low 一致（warning 严于 critical）
            for def in profile.metrics {
                if def.has_threshold() && !def.warning.is_nan() && !def.critical.is_nan() {
                    if def.higher_is_worse {
                        assert!(
                            def.warning <= def.critical,
                            "{} {} 阈值顺序反了",
                            profile.type_code,
                            def.key
                        );
                    } else {
                        assert!(
                            def.warning >= def.critical,
                            "{} {} 阈值顺序反了（越小越糟）",
                            profile.type_code,
                            def.key
                        );
                    }
                }
            }
        }
        // 关键类型都在
        for code in [
            "redis",
            "kafka",
            "rabbitmq",
            "rocketmq",
            "elasticsearch",
            "tomcat",
            "zookeeper",
            "etcd",
            "minio",
            "haproxy",
            "frps",
            "mongodb",
            "mysql",
            "postgresql",
            "nginx",
            "host-app",
            "app",
        ] {
            assert!(profile_for(code).is_some(), "缺少类型 {code}");
        }
        assert!(profile_for("REDIS").is_some());
        // 前后空格会被 trim 掉（服务名/手工输入容错）
        assert!(profile_for(" nginx ").is_some());
        assert!(profile_for("unknown-type").is_none());
    }

    #[test]
    fn status_labels_cover_all() {
        assert_eq!(status_label("online"), "正常");
        assert_eq!(status_label("warning"), "告警");
        assert_eq!(status_label("offline"), "失联");
        assert_eq!(status_label("unknown"), "未知");
    }
}