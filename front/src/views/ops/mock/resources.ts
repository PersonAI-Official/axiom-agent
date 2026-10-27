/**
 * 「中间件与应用」页面 mock 数据（VITE_MOCK=true 时生效）
 *
 * 目标：无后端也能完整演示页面每种状态 —— 正常 / 告警中 / 不可达 / 待采集，
 * 覆盖协议采集（collect）、探活+SSH 辅助（probe）与应用（app）三种口径。
 * 写操作（新增/编辑/删除/规则/依赖）在内存里真实生效，便于走通交互后再联调。
 */
import type {
    ResourceAlert,
    ResourceCollectLog,
    ResourceDetail,
    ResourceDiscoverItem,
    ResourceFilter,
    ResourceListItem,
    ResourceMetricDef,
    ResourceProfile,
    ResourceRule,
    ResourceTrend,
    ResourceTrendRange,
    ResourceUpsertPayload,
    TopologyGraph,
} from '@/api/moudels/resource'

interface MockResource extends ResourceListItem {
    credentialSet: boolean
    probeUrl: string
    paramsJson: string
    notifyChannelIds: string
}

const DEF = (key: string, label: string, unit: string, opts: Partial<ResourceMetricDef> = {}): ResourceMetricDef => ({
    key,
    label,
    unit,
    precision: unit === '%' ? 1 : 0,
    pinned: false,
    diagnostic: false,
    warning: null,
    critical: null,
    ...opts,
})

export const mockProfiles: ResourceProfile[] = [
    {
        typeCode: 'redis',
        label: 'Redis',
        kind: 'middleware',
        defaultPort: 6379,
        dataPlane: 'collect',
        dataPlaneLabel: '协议采集',
        requiresCredential: true,
        addressHint: 'host:6379',
        paramsHint: '{"database":0}',
        probePath: '',
        runbook: [
            '先看 used_memory_pct 与 maxmemory 策略，确认是否发生内存淘汰',
            '检查 connected_clients 是否异常升高（连接泄漏），必要时用 CLIENT LIST 定位来源',
            '命中率骤降优先查慢查询与大 key（SLOWLOG GET 10 / --bigkeys）',
            '主从延迟看 INFO replication 的 master_link_status 与 offset 差值',
        ],
        metrics: [
            DEF('used_memory_pct', '内存使用率', '%', { precision: 1, pinned: true, diagnostic: true, warning: 80, critical: 90 }),
            DEF('connected_clients', '客户端连接数', '', { pinned: true, warning: 8000, critical: 9500 }),
            DEF('hit_rate_pct', '缓存命中率', '%', { precision: 1, pinned: true, warning: 95, critical: 90 }),
            DEF('ops_per_sec', '每秒操作数', '/s', { pinned: true }),
            DEF('evicted_keys', '淘汰键数', '', {}),
            DEF('blocked_clients', '阻塞连接数', '', { warning: 5, critical: 20 }),
        ],
    },
    {
        typeCode: 'kafka',
        label: 'Kafka',
        kind: 'middleware',
        defaultPort: 9092,
        dataPlane: 'probe',
        dataPlaneLabel: '探活 + SSH 辅助',
        requiresCredential: false,
        addressHint: 'host:9092',
        paramsHint: '{}',
        probePath: '',
        runbook: [
            '探活口径只能确认 broker 端口可达，吞吐/堆积需接 JMX 或外部指标源',
            '消费堆积优先查消费组 lag（kafka-consumer-groups.sh --describe）',
            '磁盘使用率超过 80% 会触发日志段清理，必要时调整 retention.ms',
        ],
        metrics: [DEF('port_listening', '端口可达', '', { pinned: true, diagnostic: true })],
    },
    {
        typeCode: 'rabbitmq',
        label: 'RabbitMQ',
        kind: 'middleware',
        defaultPort: 15672,
        dataPlane: 'collect',
        dataPlaneLabel: '协议采集',
        requiresCredential: true,
        addressHint: 'host:15672（管理端口）',
        paramsHint: '{}',
        probePath: '/api/health/checks/alarms',
        runbook: [
            'queues_ready 持续增长说明消费能力不足，先看消费者数量与 prefetch',
            '内存水位超过 40% 会触发流控（flow control），检查是否有超大消息',
            '出现分区（partitions）先确认网络分区而非节点宕机',
        ],
        metrics: [
            DEF('queues_ready', '待消费消息', '', { pinned: true, diagnostic: true, warning: 10000, critical: 50000 }),
            DEF('messages_unacked', '未确认消息', '', { pinned: true, warning: 5000, critical: 20000 }),
            DEF('consumers', '消费者数量', '', { pinned: true }),
            DEF('memory_used_pct', '内存水位', '%', { precision: 1, warning: 60, critical: 80 }),
            DEF('fd_used_pct', '文件描述符水位', '%', { precision: 1, warning: 70, critical: 85 }),
        ],
    },
    {
        typeCode: 'rocketmq',
        label: 'RocketMQ',
        kind: 'middleware',
        defaultPort: 9876,
        dataPlane: 'probe',
        dataPlaneLabel: '探活 + SSH 辅助',
        requiresCredential: false,
        addressHint: 'namesrv host:9876',
        paramsHint: '{}',
        probePath: '',
        runbook: ['探活只验证 NameServer 端口，消息堆积需 mqadmin consumerProgress 查看'],
        metrics: [DEF('port_listening', '端口可达', '', { pinned: true, diagnostic: true })],
    },
    {
        typeCode: 'elasticsearch',
        label: 'Elasticsearch',
        kind: 'middleware',
        defaultPort: 9200,
        dataPlane: 'collect',
        dataPlaneLabel: '协议采集',
        requiresCredential: true,
        addressHint: 'host:9200',
        paramsHint: '{}',
        probePath: '/_cluster/health',
        runbook: [
            'cluster_status 变为 yellow/red 先看未分配分片原因（_cluster/allocation/explain）',
            'JVM 堆使用率长期高于 75% 会拖慢查询并频繁 GC，考虑扩容或分片调整',
            '磁盘水位超过 85% 会触发只读索引（read_only_allow_delete）',
        ],
        metrics: [
            DEF('jvm_heap_pct', 'JVM 堆使用率', '%', { precision: 1, pinned: true, diagnostic: true, warning: 75, critical: 85 }),
            DEF('disk_used_pct', '磁盘使用率', '%', { precision: 1, pinned: true, warning: 80, critical: 85 }),
            DEF('cluster_status', '集群状态', '', { pinned: true }),
            DEF('unassigned_shards', '未分配分片', '', { pinned: true, warning: 1, critical: 10 }),
            DEF('search_latency_ms', '查询延迟', 'ms', { precision: 1, warning: 200, critical: 1000 }),
            DEF('indexing_rate', '写入速率', '/s', {}),
        ],
    },
    {
        typeCode: 'tomcat',
        label: 'Tomcat / Java 应用',
        kind: 'middleware',
        defaultPort: 8080,
        dataPlane: 'probe',
        dataPlaneLabel: '探活 + SSH 辅助',
        requiresCredential: false,
        addressHint: 'host:8080',
        paramsHint: '{}',
        probePath: '/actuator/health',
        runbook: [
            '探活可配合 probePath 判定 HTTP 健康检查结果',
            '线程池打满看 /actuator/metrics/tomcat.threads.busy',
            'GC 频繁优先看堆大小与 Full GC 次数',
        ],
        metrics: [DEF('port_listening', '端口可达', '', { pinned: true, diagnostic: true }), DEF('http_status', '健康检查状态码', '', {})],
    },
    {
        typeCode: 'zookeeper',
        label: 'ZooKeeper',
        kind: 'middleware',
        defaultPort: 2181,
        dataPlane: 'collect',
        dataPlaneLabel: '协议采集',
        requiresCredential: false,
        addressHint: 'host:2181',
        paramsHint: '{}',
        probePath: '',
        runbook: [
            'avg_latency 持续升高常见于磁盘慢或 snapshot 过大',
            'outstanding_requests 堆积说明请求处理不过来，检查 gc 与网络',
            '节点数异常增长可能是临时节点未清理（客户端会话泄漏）',
        ],
        metrics: [
            DEF('avg_latency_ms', '平均延迟', 'ms', { precision: 1, pinned: true, diagnostic: true, warning: 50, critical: 200 }),
            DEF('outstanding_requests', '积压请求', '', { pinned: true, warning: 10, critical: 100 }),
            DEF('znode_count', '节点数', '', { pinned: true }),
            DEF('watch_count', 'Watcher 数', '', {}),
            DEF('ephemerals_count', '临时节点数', '', {}),
        ],
    },
    {
        typeCode: 'etcd',
        label: 'etcd',
        kind: 'middleware',
        defaultPort: 2379,
        dataPlane: 'collect',
        dataPlaneLabel: '协议采集',
        requiresCredential: false,
        addressHint: 'host:2379',
        paramsHint: '{}',
        probePath: '/health',
        runbook: [
            'db_size 接近 quota（默认 2GB）会触发 NOSPACE 告警，需 compact + defrag',
            'leader 频繁切换先看磁盘 fsync 延迟与网络',
            'proposal_failed 增长说明集群写入受阻',
        ],
        metrics: [
            DEF('db_size_mb', '存储用量', 'MB', { precision: 1, pinned: true, diagnostic: true, warning: 1500, critical: 1900 }),
            DEF('leader_changes', 'Leader 变更次数', '', { pinned: true, warning: 3, critical: 10 }),
            DEF('proposal_failed', '写入失败数', '', { pinned: true, warning: 1, critical: 10 }),
            DEF('fsync_duration_p99_ms', 'fsync P99', 'ms', { precision: 1, warning: 50, critical: 200 }),
        ],
    },
    {
        typeCode: 'minio',
        label: 'MinIO',
        kind: 'middleware',
        defaultPort: 9000,
        dataPlane: 'collect',
        dataPlaneLabel: '协议采集',
        requiresCredential: true,
        addressHint: 'host:9000',
        paramsHint: '{}',
        probePath: '/minio/health/live',
        runbook: [
            '磁盘离线会直接降低纠删码冗余度，优先恢复节点',
            'bucket 用量增长过快检查是否有未清理的临时文件',
            '4xx/5xx 错误率升高先看访问密钥权限与网关超时',
        ],
        metrics: [
            DEF('disk_used_pct', '磁盘使用率', '%', { precision: 1, pinned: true, diagnostic: true, warning: 80, critical: 90 }),
            DEF('offline_disks', '离线磁盘数', '', { pinned: true, warning: 1, critical: 2 }),
            DEF('s3_requests_5xx', '5xx 请求数', '', { pinned: true, warning: 1, critical: 10 }),
        ],
    },
    {
        typeCode: 'haproxy',
        label: 'HAProxy',
        kind: 'middleware',
        defaultPort: 8404,
        dataPlane: 'collect',
        dataPlaneLabel: '协议采集',
        requiresCredential: false,
        addressHint: 'host:8404（stats 端口）',
        paramsHint: '{}',
        probePath: '/stats',
        runbook: [
            '后端 server 状态 DOWN 先看健康检查日志（/var/log/haproxy.log）',
            'session 使用率接近上限时调 maxconn 或扩容后端',
            '5xx 比例升高通常是后端超时或连接排队',
        ],
        metrics: [
            DEF('backend_down', 'DOWN 后端数', '', { pinned: true, diagnostic: true, warning: 1, critical: 3 }),
            DEF('session_used_pct', '会话使用率', '%', { precision: 1, pinned: true, warning: 80, critical: 90 }),
            DEF('http_5xx_rate', '5xx 比例', '%', { precision: 2, pinned: true, warning: 1, critical: 5 }),
        ],
    },
    {
        typeCode: 'mongodb',
        label: 'MongoDB',
        kind: 'middleware',
        defaultPort: 27017,
        dataPlane: 'probe',
        dataPlaneLabel: '探活 + SSH 辅助',
        requiresCredential: true,
        addressHint: 'host:27017',
        paramsHint: '{}',
        probePath: '',
        runbook: ['探活只验证端口；连接数/复制延迟需 mongosh 只读命令补充'],
        metrics: [DEF('port_listening', '端口可达', '', { pinned: true, diagnostic: true })],
    },
    {
        typeCode: 'generic-http',
        label: 'HTTP 端点',
        kind: 'middleware',
        defaultPort: 80,
        dataPlane: 'probe',
        dataPlaneLabel: '探活 + SSH 辅助',
        requiresCredential: false,
        addressHint: 'host:port 或完整 URL',
        paramsHint: '{}',
        probePath: '/health',
        runbook: ['用于纳管没有专用协议的健康检查端点：只校验状态码与响应时间'],
        metrics: [
            DEF('http_status', '状态码', '', { pinned: true, diagnostic: true, warning: 1, critical: 1 }),
            DEF('latency_ms', '响应时间', 'ms', { precision: 1, pinned: true, warning: 500, critical: 2000 }),
        ],
    },
    {
        typeCode: 'app',
        label: '业务应用',
        kind: 'app',
        defaultPort: 0,
        dataPlane: 'probe',
        dataPlaneLabel: '探活 + SSH 辅助',
        requiresCredential: false,
        addressHint: '',
        paramsHint: '{}',
        probePath: '',
        runbook: ['应用是逻辑分组：把同一业务的中间件实例挂到 appId 下，故障时先看影响面'],
        metrics: [
            DEF('members_total', '成员实例数', '', { pinned: true, diagnostic: true }),
            DEF('members_warning', '告警成员数', '', { pinned: true, warning: 1, critical: 2 }),
        ],
    },
]

let mockResources: MockResource[] = [
    mk('res-redis-1', 'redis', 'prod-cache-01', '10.20.0.11:6379', 'online', { serverId: 'srv-1', serverName: 'web-01', groupName: '核心链路', tags: '核心,缓存', diagnosticValue: 62.4, alertCount: 0, trend: gen(38, 68) }),
    mk('res-redis-2', 'redis', 'prod-cache-02', '10.20.0.12:6379', 'warning', { serverId: 'srv-2', serverName: 'db-01', diagnosticValue: 87.1, alertCount: 1, trend: gen(55, 88), statusText: '内存使用率 87.1% 超过预警线' }),
    mk('res-es-1', 'elasticsearch', 'search-cluster-01', '10.20.1.21:9200', 'warning', { serverId: 'srv-1', serverName: 'web-01', diagnosticValue: 78.3, alertCount: 2, trend: gen(50, 80) }),
    mk('res-kafka-1', 'kafka', 'mq-kafka-01', '10.20.2.31:9092', 'offline', {
        serverId: 'srv-3',
        serverName: 'bf-01',
        diagnosticKey: 'probe_up',
        diagnosticLabel: 'Broker 可达',
        diagnosticUnit: '',
        diagnosticValue: 1,
        alertCount: 1,
        trend: [],
        needsAuth: true,
        statusText: '连续失败 3 次：NOAUTH: Authentication required.',
        diagnostics: [
            { key: 'probe_up', label: 'Broker 可达', unit: '', precision: 0, value: 1 },
            { key: 'client_connections', label: '客户端连接数', unit: '个', precision: 0, value: 42 },
            { key: 'disk_used_pct', label: '数据盘使用率', unit: '%', precision: 1, value: 61.2 },
        ],
    }),
    mk('res-rmq-1', 'rabbitmq', 'mq-rabbit-01', '10.20.2.32:15672', 'online', { serverId: 'srv-2', serverName: 'db-01', diagnosticValue: 126, alertCount: 0, trend: gen(80, 200) }),
    mk('res-zk-1', 'zookeeper', 'zk-cluster-01', '10.20.2.41:2181', 'online', { serverId: 'srv-1', serverName: 'web-01', diagnosticValue: 6.2, alertCount: 0, trend: gen(3, 12) }),
    mk('res-etcd-1', 'etcd', 'k8s-etcd-01', '10.20.3.51:2379', 'unknown', { serverId: 'srv-3', serverName: 'bf-01', diagnosticValue: null, alertCount: 0, trend: [] }),
    mk('res-minio-1', 'minio', 'oss-minio-01', '10.20.4.61:9000', 'online', { serverId: 'srv-2', serverName: 'db-01', diagnosticValue: 41.8, alertCount: 0, trend: gen(30, 50) }),
    mk('res-tomcat-1', 'tomcat', 'order-service', '10.20.5.71:8080', 'online', { serverId: 'srv-1', serverName: 'web-01', appId: 'res-app-1', appName: '交易域', diagnosticValue: 1, alertCount: 0, trend: [1, 1, 1, 1] }),
    mk('res-app-1', 'app', '交易域', '', 'warning', { appId: '', diagnosticValue: 3, alertCount: 0, trend: [], memberCount: 3, statusText: '3 个实例中 1 个告警' }),
    mk('res-app-2', 'app', '基础中间件', '', 'online', { diagnosticValue: 4, alertCount: 0, trend: [], memberCount: 4 }),
]

function mk(
    id: string,
    typeCode: string,
    name: string,
    address: string,
    status: ResourceListItem['status'],
    extra: Partial<ResourceListItem> = {}
): MockResource {
    const profile = mockProfiles.find((p) => p.typeCode === typeCode)!
    const diagnostic = profile.metrics.find((m) => m.diagnostic) ?? profile.metrics[0]
    return {
        id,
        kind: profile.kind,
        typeCode,
        typeLabel: profile.label,
        name,
        serverId: '',
        serverName: null,
        appId: '',
        appName: null,
        dataPlane: profile.dataPlane,
        dataPlaneLabel: profile.dataPlaneLabel,
        address,
        status,
        needsAuth: false,
        statusText: '',
        installType: 'direct',
        enabled: true,
        groupName: '',
        tags: '',
        lastCollectAt: status === 'unknown' ? null : '2026-10-24 12:30:12',
        lastProbeAt: '2026-10-24 12:30:12',
        diagnosticKey: diagnostic?.key ?? '',
        diagnosticLabel: diagnostic?.label ?? '',
        diagnosticUnit: diagnostic?.unit ?? '',
        diagnosticValue: null,
        alertCount: 0,
        trend: [],
        memberCount: 0,
        credentialSet: false,
        probeUrl: '',
        paramsJson: '{}',
        notifyChannelIds: '',
        ...extra,
    }
}

function gen(base: number, top: number, n = 24): number[] {
    return Array.from({ length: n }).map((_, i) => {
        const ratio = i / Math.max(1, n - 1)
        const wave = Math.sin(i / 2.4) * (top - base) * 0.12
        return Number((base + (top - base) * ratio + wave).toFixed(1))
    })
}

function rulesOf(resource: MockResource): ResourceRule[] {
    const profile = mockProfiles.find((p) => p.typeCode === resource.typeCode)
    if (!profile) return []
    return profile.metrics
        .filter((m) => m.warning != null || m.critical != null)
        .map((m, index) => ({
            id: `rule-${resource.id}-${m.key}`,
            resourceId: resource.id,
            metricKey: m.key,
            metricLabel: m.label,
            op: (m.key === 'hit_rate_pct' ? 'lte' : 'gte') as string,
            warning: m.warning ?? null,
            critical: m.critical ?? null,
            forSecs: 60,
            enabled: true,
            notifyChannelIds: '',
        }))
}

function latestOf(resource: MockResource) {
    const profile = mockProfiles.find((p) => p.typeCode === resource.typeCode)
    if (!profile) return []
    return profile.metrics
        .filter((m) => m.key !== 'members_total' && m.key !== 'members_warning')
        .map((m) => ({
            key: m.key,
            label: m.label,
            unit: m.unit,
            precision: m.precision,
            pinned: m.pinned,
            value: valueOf(resource, m),
            text: null,
        }))
}

function valueOf(resource: MockResource, metric: ResourceMetricDef): number {
    if (metric.key === resource.diagnosticKey) return resource.diagnosticValue ?? 0
    if (metric.key === 'hit_rate_pct') return 99.2
    if (metric.key === 'ops_per_sec') return 1240
    if (metric.key === 'connected_clients') return 231
    if (metric.key === 'cluster_status') return 1
    if (metric.key === 'port_listening') return 1
    if (metric.key === 'members_total') return resource.memberCount
    return resource.diagnosticValue ?? 0
}

function listItem(item: MockResource): ResourceListItem {
    const { credentialSet: _c, probeUrl: _p, paramsJson: _j, notifyChannelIds: _n, ...rest } = item
    // 与后端一致：有承载主机的资源展示「CPU / 内存 / 专属指标」三件套
    if (item.serverId && !item.diagnostics?.length) {
        const seed = [...item.id].reduce((sum, ch) => sum + ch.charCodeAt(0), 0)
        const profile = mockProfiles.find((p) => p.typeCode === item.typeCode)
        const core = profile?.metrics.find((m) => m.diagnostic)
        const diagnostics = [
            { key: 'host_cpu', label: 'CPU', unit: '%', precision: 1, value: 30 + (seed % 35) },
            { key: 'host_memory', label: '内存', unit: '%', precision: 1, value: 45 + (seed % 30) },
        ]
        if (core) {
            diagnostics.push({
                key: core.key,
                label: core.label,
                unit: core.unit,
                precision: core.precision,
                value: item.diagnosticValue ?? 0,
            })
        }
        return { ...rest, diagnostics }
    }
    return rest
}

function alertsOf(resource: MockResource): ResourceAlert[] {
    if (!resource.alertCount) return []
    const profile = mockProfiles.find((p) => p.typeCode === resource.typeCode)
    const metric = profile?.metrics.find((m) => m.diagnostic)
    const level = resource.status === 'offline' ? 'critical' : 'warning'
    return Array.from({ length: resource.alertCount }).map((_, i) => ({
        id: `alert-${resource.id}-${i}`,
        serverId: resource.serverId,
        entityType: 'resource',
        entityId: resource.id,
        level,
        metricKey: metric?.key ?? null,
        message:
            resource.status === 'offline'
                ? `资源不可达：${resource.statusText || '连续探测失败'}`
                : `${metric?.label ?? '指标'} ${resource.diagnosticValue}${metric?.unit ?? ''} 触发${level === 'critical' ? '严重' : '警告'}阈值`,
        resolved: 0,
        levelText: level === 'critical' ? '严重' : '警告',
        analyzeStatus: i === 0 ? 'analyzing' : 'pending',
        analysis: null,
        createTime: '2026-10-24 12:31:02',
        updateTime: '2026-10-24 12:31:02',
    }))
}

function trendOf(resource: MockResource, metricKey: string, range: ResourceTrendRange): ResourceTrend {
    const profile = mockProfiles.find((p) => p.typeCode === resource.typeCode)
    const def = profile?.metrics.find((m) => m.key === metricKey)
    const base = resource.diagnosticValue ?? 0
    const points = 24
    const stepMs = range === '1h' ? 150_000 : range === '6h' ? 900_000 : range === '24h' ? 3_600_000 : range === '7d' ? 86_400_000 / 4 : 86_400_000
    const now = Date.now()
    const series = Array.from({ length: points }).map((_, i) => {
        const ratio = i / (points - 1)
        return {
            ts: new Date(now - (points - 1 - i) * stepMs).toISOString().slice(0, 19).replace('T', ' '),
            value: Number((base * (0.86 + ratio * 0.22 + Math.sin(i / 2) * 0.03)).toFixed(2)),
        }
    })
    const values = series.map((p) => p.value)
    return {
        key: metricKey,
        label: def?.label ?? metricKey,
        unit: def?.unit ?? '',
        precision: def?.precision ?? 1,
        points: series,
        avg: Number((values.reduce((a, b) => a + b, 0) / values.length).toFixed(2)),
        min: Math.min(...values),
        max: Math.max(...values),
    }
}

function logsOf(resource: MockResource): ResourceCollectLog[] {
    const profile = mockProfiles.find((p) => p.typeCode === resource.typeCode)
    const sample = profile?.dataPlane === 'collect' ? 'INFO server' : 'ss -ltn | grep :port'
    const base = Date.now()
    return Array.from({ length: 6 }).map((_, i) => {
        const failed = resource.status === 'offline' && i < 3
        return {
            id: `log-${resource.id}-${i}`,
            resourceId: resource.id,
            dataPlane: profile?.dataPlane ?? 'probe',
            command: failed ? undefined : sample,
            status: failed ? 'failed' : 'success',
            durationMs: failed ? 3000 : 120 + i * 7,
            metricsCount: failed ? 0 : 6,
            error: failed ? 'connection refused' : null,
            createTime: new Date(base - i * 60_000).toISOString().slice(0, 19).replace('T', ' '),
        }
    })
}

function findResource(id: string) {
    return mockResources.find((r) => r.id === id)
}

function detailOf(resource: MockResource): ResourceDetail {
    const profile = mockProfiles.find((p) => p.typeCode === resource.typeCode)!
    const diagnostics = profile.metrics.filter((m) => m.pinned || m.diagnostic)
    const members =
        resource.kind === 'app'
            ? mockResources.filter((r) => r.appId === resource.id).map(listItem)
            : []
    if (resource.kind === 'app') {
        // mock：应用成员按 appName 反查，保证示例里有内容
        const byName = mockResources.filter((r) => r.appName === resource.name).map(listItem)
        if (byName.length) members.push(...byName.map((m) => ({ ...m, appId: resource.id })))
    }
    const host = resource.serverId
        ? {
            id: resource.serverId,
            name: resource.serverName ?? resource.serverId,
            status: 'online',
            typeLabel: '主机',
            origin: '',
            nodeKind: 'host',
        }
        : null
    return {
        resource: listItem(resource),
        profile,
        rules: rulesOf(resource),
        latest: latestOf(resource),
        alerts: alertsOf(resource),
        collectLogs: logsOf(resource),
        upstream: [],
        downstream: [],
        members,
        host,
        topologyAvailable: true,
    }
}

const discoverCandidates: ResourceDiscoverItem[] = [
    { typeCode: 'redis', typeLabel: 'Redis', name: 'redis-server', address: '10.20.0.11:6379', installType: 'systemd', serviceRecordId: 'svc-1', serverId: 'srv-1', port: 6379, confidence: 'high', reason: '服务名命中关键字：redis', managed: true },
    { typeCode: 'kafka', typeLabel: 'Kafka', name: 'kafka-broker', address: '10.20.2.31:9092', installType: 'docker', serviceRecordId: 'svc-2', serverId: 'srv-3', port: 9092, confidence: 'high', reason: '服务名命中关键字：kafka', managed: false },
    { typeCode: 'etcd', typeLabel: 'etcd', name: 'etcd-main', address: '10.20.3.51:2379', installType: 'systemd', serviceRecordId: 'svc-3', serverId: 'srv-3', port: 2379, confidence: 'medium', reason: '服务名命中关键字：etcd', managed: false },
    { typeCode: 'tomcat', typeLabel: 'Tomcat / Java 应用', name: 'java-order-svc', address: '10.20.5.71:8080', installType: 'systemd', serviceRecordId: 'svc-4', serverId: 'srv-1', port: 8080, confidence: 'medium', reason: '服务名命中关键字：java / spring / boot', managed: false },
]

let mockEdges: Array<{ from: string; to: string }> = [
    { from: 'res-tomcat-1', to: 'res-redis-1' },
    { from: 'res-tomcat-1', to: 'res-es-1' },
    { from: 'res-app-1', to: 'res-rmq-1' },
]

function applyFilter(list: MockResource[], filter?: ResourceFilter): MockResource[] {
    if (!filter) return list
    return list.filter((item) => {
        if (filter.kind && item.kind !== filter.kind) return false
        if (filter.typeCode && item.typeCode !== filter.typeCode) return false
        if (filter.status && item.status !== filter.status) return false
        if (filter.serverId && item.serverId !== filter.serverId) return false
        if (filter.appId && item.appId !== filter.appId) return false
        if (filter.enabledOnly && !item.enabled) return false
        if (filter.keyword) {
            const kw = filter.keyword.toLowerCase()
            if (!`${item.name} ${item.address} ${item.typeLabel}`.toLowerCase().includes(kw)) return false
        }
        return true
    })
}

const statusRank: Record<string, number> = { offline: 0, warning: 1, unknown: 2, online: 3 }

/** 命令分发：未匹配返回 undefined，交由 mockInvoke 的兜底处理 */
export function handleResourceMock(command: string, args?: Record<string, unknown>): unknown | undefined {
    const payload = (args?.payload ?? {}) as ResourceUpsertPayload

    switch (command) {
    case 'ops_resource_profiles':
        return mockProfiles
    case 'ops_resource_list': {
        const filter = (args?.filter ?? undefined) as ResourceFilter | undefined
        return applyFilter(mockResources, filter)
            .map(listItem)
            .sort(
                (a, b) =>
                    (statusRank[a.status] ?? 9) - (statusRank[b.status] ?? 9) ||
                        b.alertCount - a.alertCount ||
                        a.name.localeCompare(b.name)
            )
    }
    case 'ops_resource_summary':
        return {
            total: mockResources.length,
            online: mockResources.filter((r) => r.status === 'online').length,
            warning: mockResources.filter((r) => r.status === 'warning').length,
            offline: mockResources.filter((r) => r.status === 'offline').length,
            unknown: mockResources.filter((r) => r.status === 'unknown').length,
            middlewareTotal: mockResources.filter((r) => r.kind === 'middleware').length,
            appTotal: mockResources.filter((r) => r.kind === 'app').length,
        }
    case 'ops_resource_get': {
        const resource = findResource(String(args?.id ?? ''))
        return resource ? detailOf(resource) : null
    }
    case 'ops_resource_create':
    case 'ops_resource_update': {
        const profile = mockProfiles.find((p) => p.typeCode === payload.typeCode)
        if (!profile) throw new Error(`不支持的类型：${payload.typeCode}`)
        const existing = payload.id ? findResource(payload.id) : undefined
        const id = existing?.id ?? `res-${Date.now()}`
        const app = payload.appId ? findResource(payload.appId) : undefined
        const created = mk(id, profile.typeCode, payload.name, payload.address ?? '', existing?.status ?? 'unknown', {
            serverId: payload.serverId ?? '',
            serverName: payload.serverId ? `srv-${payload.serverId}` : null,
            appId: payload.appId ?? '',
            appName: app?.name ?? null,
            dataPlane: payload.dataPlane ?? profile.dataPlane,
            dataPlaneLabel: profile.dataPlaneLabel,
            installType: payload.installType ?? 'direct',
            tags: payload.tags ?? '',
            groupName: payload.groupName ?? '',
            enabled: payload.enabled ?? true,
            trend: existing?.trend ?? [],
            diagnosticValue: existing?.diagnosticValue ?? null,
            alertCount: existing?.alertCount ?? 0,
        })
        if (existing) {
            mockResources = mockResources.map((r) => (r.id === id ? created : r))
        } else {
            mockResources = [...mockResources, created]
            mockEdges = [...mockEdges, { from: id, to: 'res-redis-1' }]
        }
        return detailOf(created)
    }
    case 'ops_resource_delete':
        mockResources = mockResources.filter((r) => r.id !== args?.id)
        mockEdges = mockEdges.filter((e) => e.from !== args?.id && e.to !== args?.id)
        return null
    case 'ops_resource_set_enabled': {
        const resource = findResource(String(args?.id ?? ''))
        if (resource) resource.enabled = Boolean(args?.enabled)
        return null
    }
    case 'ops_resource_test': {
        const resource = findResource(String(args?.id ?? ''))
        if (!resource) return { ok: false, statusText: '资源不存在', samples: [] }
        if (resource.status === 'offline') {
            return { ok: false, statusText: 'connection refused（10.20.2.31:9092）', samples: [] }
        }
        const profile = mockProfiles.find((p) => p.typeCode === resource.typeCode)
        return {
            ok: true,
            statusText: `检测成功，返回 ${profile?.metrics.length ?? 0} 项指标`,
            samples: (profile?.metrics ?? []).slice(0, 4).map((m) => ({
                key: m.key,
                label: m.label,
                unit: m.unit,
                value: valueOf(resource, m),
                text: null,
            })),
        }
    }
    case 'ops_resource_discover':
        return discoverCandidates
    case 'ops_resource_import': {
        const items = (args?.items ?? []) as ResourceDiscoverItem[]
        const serverId = String(args?.serverId ?? '')
        let created = 0
        let skipped = 0
        for (const item of items) {
            if (item.managed) {
                skipped += 1
                continue
            }
            const profile = mockProfiles.find((p) => p.typeCode === item.typeCode)
            if (!profile) {
                skipped += 1
                continue
            }
            mockResources = [...mockResources, mk(`res-${Date.now()}-${created}`, item.typeCode, item.name, item.address, 'unknown', { serverId, diagnosticValue: null })]
            created += 1
        }
        return { created, skipped }
    }
    case 'ops_resource_metric_trend': {
        const resource = findResource(String(args?.resourceId ?? ''))
        if (!resource) return null
        return trendOf(resource, String(args?.metricKey ?? resource.diagnosticKey), (args?.range ?? '1h') as ResourceTrendRange)
    }
    case 'ops_resource_rules': {
        const resource = findResource(String(args?.resourceId ?? ''))
        return resource ? rulesOf(resource) : []
    }
    case 'ops_resource_rule_update': {
        const ruleId = String(args?.ruleId ?? '')
        for (const resource of mockResources) {
            const rule = rulesOf(resource).find((r) => r.id === ruleId)
            if (rule) {
                if (args?.warning !== null && args?.warning !== undefined) rule.warning = Number(args.warning)
                if (args?.critical !== null && args?.critical !== undefined) rule.critical = Number(args.critical)
                return rule
            }
        }
        return null
    }
    case 'ops_resource_rule_reset': {
        const resource = findResource(String(args?.resourceId ?? ''))
        return resource ? rulesOf(resource) : []
    }
    case 'ops_resource_collect_logs': {
        const id = args?.resourceId ? String(args.resourceId) : ''
        if (id) {
            const resource = findResource(id)
            return resource ? logsOf(resource) : []
        }
        return mockResources.flatMap(logsOf).slice(0, 50)
    }
    case 'ops_resource_alerts': {
        const resource = findResource(String(args?.resourceId ?? ''))
        return resource ? alertsOf(resource) : []
    }
    case 'ops_resource_chat_context': {
        const resource = findResource(String(args?.resourceId ?? ''))
        return {
            title: `排查：${resource?.name ?? '资源'}`,
            serverIds: resource?.serverId ? [resource.serverId] : [],
            content: `请排查并分析这个中间件实例的当前状态与潜在问题：${resource?.name ?? ''}。\n\n（mock 上下文）`,
        }
    }
    case 'ops_resource_dependency_add':
        mockEdges = [...mockEdges, { from: String(args?.from ?? ''), to: String(args?.to ?? '') }]
        return null
    case 'ops_resource_dependency_remove':
        mockEdges = mockEdges.filter((e) => !(e.from === args?.from && e.to === args?.to))
        return null
    case 'ops_resource_topology': {
        const nodes: TopologyGraph['nodes'] = []
        const edges: TopologyGraph['edges'] = []
        const serverNames = new Map<string, string>()
        for (const resource of mockResources) {
            if (resource.serverId && !serverNames.has(resource.serverId)) {
                serverNames.set(resource.serverId, resource.serverName ?? resource.serverId)
            }
        }
        for (const [id, name] of serverNames) {
            nodes.push({ id, name, kind: 'server', sub: '10.20.0.10', status: 'online', serverId: '', subKind: '' })
        }
        for (const resource of mockResources) {
            nodes.push({
                id: resource.id,
                name: resource.name,
                kind: 'resource',
                sub: resource.typeLabel,
                status: resource.status,
                serverId: resource.serverId,
                subKind: resource.kind,
            })
            if (resource.serverId) {
                edges.push({ from: resource.id, to: resource.serverId, origin: 'runs_on', edgeKind: 'runs_on', fromKind: 'resource' })
            }
        }
        for (const edge of mockEdges) {
            edges.push({ from: edge.from, to: edge.to, origin: 'auto', edgeKind: 'depends', fromKind: 'resource' })
        }
        const apps = [
            { id: 'hostapp:srv-1:8080', name: 'java :8080', serverId: 'srv-1', targets: ['res-redis-1', 'res-es-1'] },
            { id: 'hostapp:srv-2:9308', name: 'kafka-exporter :9308', serverId: 'srv-2', targets: ['res-rmq-1'] },
        ]
        for (const app of apps) {
            const subKind = /exporter|vmagent|prometheus|telegraf|filebeat|logstash|metricbeat|victoria/i.test(app.name)
                ? 'agent'
                : /sentinel|redis|kafka|elastic/i.test(app.name)
                    ? 'middleware'
                    : 'app'
            nodes.push({
                id: app.id,
                name: app.name,
                kind: 'app',
                sub: subKind === 'middleware' ? '中间件进程' : subKind === 'agent' ? '监控组件' : '主机应用',
                status: 'unknown',
                serverId: app.serverId,
                subKind,
            })
            edges.push({ from: app.id, to: app.serverId, origin: 'runs_on', edgeKind: 'runs_on', fromKind: 'app' })
            for (const target of app.targets) {
                edges.push({ from: app.id, to: target, origin: 'auto', edgeKind: 'depends', fromKind: 'app' })
            }
        }
        const workloads = [
            // loki 的 Pod 分布在两个节点，用来覆盖「多承载主机」的展示
            { id: 'k8s:mock:poseidon:Deployment.loki', name: 'poseidon/loki', targets: ['res-minio-1'], servers: ['srv-2', 'srv-1'] },
            { id: 'k8s:mock:istio-system:Deployment.ratelimit', name: 'istio-system/ratelimit', targets: ['res-redis-2'], servers: ['srv-1'] },
            { id: 'k8s:mock:monitoring:Deployment.skywalking-oap', name: 'monitoring/skywalking-oap', targets: ['res-es-1'], servers: ['srv-3'] },
        ]
        for (const workload of workloads) {
            nodes.push({ id: workload.id, name: workload.name, kind: 'workload', sub: 'Deployment · mock-cluster', status: 'unknown', serverId: '', subKind: 'workload' })
            for (const serverId of workload.servers) {
                edges.push({ from: workload.id, to: serverId, origin: 'runs_on', edgeKind: 'runs_on', fromKind: 'workload' })
            }
            for (const target of workload.targets) {
                edges.push({ from: workload.id, to: target, origin: 'k8s', edgeKind: 'depends', fromKind: 'workload' })
            }
        }
        return { nodes, edges, message: '' } satisfies TopologyGraph
    }
    case 'ops_resource_collect_all':
        return mockResources.filter((r) => r.enabled).length
    case 'ops_server_resources': {
        const serverId = String(args?.serverId ?? '')
        return mockResources.filter((r) => r.serverId === serverId).map(listItem)
    }
    default:
        return undefined
    }
}