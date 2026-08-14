import type {
    Server,
    ServerDetail,
    ChatSession,
    AuditLog,
    Alert,
    MetricPoint,
    QuickTemplate,
    ScheduleTask,
    BackupEntry,
    KnowledgeGraph,
} from '../types'

// 服务器资产
export const mockServers: Server[] = [
    {
        id: 'srv-01',
        name: 'prod-web-01',
        host: 'prod-web-01',
        ip: '10.20.3.11',
        port: 22,
        username: 'ops',
        status: 'online',
        distro: 'Ubuntu 22.04 LTS',
        tags: ['生产', 'web', 'nginx'],
        cpu: 38,
        memory: 62,
        disk: 71,
        uptime: '42d 6h',
        location: '北京-A',
    },
    {
        id: 'srv-02',
        name: 'prod-db-01',
        host: 'prod-db-01',
        ip: '10.20.3.21',
        port: 22,
        username: 'ops',
        status: 'warning',
        distro: 'Debian 12',
        tags: ['生产', '数据库', 'postgres'],
        cpu: 76,
        memory: 88,
        disk: 54,
        uptime: '18d 2h',
        location: '北京-A',
    },
    {
        id: 'srv-03',
        name: 'prod-cache-02',
        host: 'prod-cache-02',
        ip: '10.20.3.31',
        port: 22,
        username: 'ops',
        status: 'online',
        distro: 'CentOS Stream 9',
        tags: ['生产', '缓存', 'redis'],
        cpu: 24,
        memory: 41,
        disk: 33,
        uptime: '62d 11h',
        location: '上海-B',
    },
    {
        id: 'srv-04',
        name: 'stage-app-01',
        host: 'stage-app-01',
        ip: '10.20.5.12',
        port: 22,
        username: 'deploy',
        status: 'online',
        distro: 'Ubuntu 22.04 LTS',
        tags: ['预发', '应用'],
        cpu: 19,
        memory: 34,
        disk: 48,
        uptime: '9d 4h',
        location: '上海-B',
    },
    {
        id: 'srv-05',
        name: 'dev-build-01',
        host: 'dev-build-01',
        ip: '10.20.7.7',
        port: 22,
        username: 'ci',
        status: 'offline',
        distro: 'Ubuntu 24.04 LTS',
        tags: ['开发', '构建'],
        cpu: 0,
        memory: 0,
        disk: 67,
        uptime: '—',
        location: '北京-A',
    },
    {
        id: 'srv-06',
        name: 'prod-k8s-node-03',
        host: 'prod-k8s-node-03',
        ip: '10.20.4.23',
        port: 22,
        username: 'ops',
        status: 'online',
        distro: 'Rocky Linux 9',
        tags: ['生产', 'k8s', '计算'],
        cpu: 58,
        memory: 71,
        disk: 82,
        uptime: '31d 19h',
        location: '上海-B',
    },
]

// 服务器详情
export const mockServerDetails: Record<string, ServerDetail> = {
    'srv-01': {
        ...mockServers[0],
        services: [
            { name: 'nginx', status: 'running', uptime: '42d 6h' },
            { name: 'filebeat', status: 'running', uptime: '42d 5h' },
            { name: 'node-exporter', status: 'running', uptime: '42d 6h' },
        ],
        containers: [],
        recentOps: [
            { ts: Date.now() - 3600_000, action: 'nginx -t', user: 'ops' },
            { ts: Date.now() - 7200_000, action: 'systemctl reload nginx', user: 'ops' },
            { ts: Date.now() - 86400_000, action: 'df -h', user: 'ops' },
        ],
    },
    'srv-02': {
        ...mockServers[1],
        services: [
            { name: 'postgresql', status: 'running', uptime: '18d 2h' },
            { name: 'pgbouncer', status: 'running', uptime: '18d 2h' },
            { name: 'node-exporter', status: 'running', uptime: '18d 2h' },
        ],
        containers: [],
        recentOps: [
            { ts: Date.now() - 1800_000, action: 'pg_stat_activity', user: 'ops' },
            { ts: Date.now() - 5400_000, action: 'vacuum analyze', user: 'ops' },
        ],
    },
}

// 监控序列（近 12 点）
export const mockMetrics: MetricPoint[] = Array.from({ length: 12 }).map((_, i) => {
    const base = 30 + Math.sin(i / 2) * 14
    return {
        t: `${String(i * 5).padStart(2, '0')}m`,
        cpu: Math.round(base + (i % 3) * 4),
        memory: Math.round(50 + Math.cos(i / 3) * 12 + (i % 2) * 3),
        net: Math.round(15 + Math.sin(i / 1.5) * 22),
    }
})

// 告警
export const mockAlerts: Alert[] = [
    {
        id: 'a1',
        ts: Date.now() - 600_000,
        level: 'critical',
        server: 'prod-db-01',
        message: '内存使用率 88%，持续 5 分钟超阈值',
    },
    {
        id: 'a2',
        ts: Date.now() - 1800_000,
        level: 'warning',
        server: 'prod-db-01',
        message: 'PostgreSQL 慢查询数量上升 (>200/s)',
    },
    {
        id: 'a3',
        ts: Date.now() - 3600_000,
        level: 'warning',
        server: 'prod-k8s-node-03',
        message: '磁盘 /var 使用率 82%',
    },
    {
        id: 'a4',
        ts: Date.now() - 7200_000,
        level: 'info',
        server: 'prod-web-01',
        message: 'nginx 配置已重载，上游节点恢复',
    },
    {
        id: 'a5',
        ts: Date.now() - 86400_000,
        level: 'critical',
        server: 'dev-build-01',
        message: '主机失联，健康检查连续失败',
    },
]

// 审计日志
export const mockAuditLogs: AuditLog[] = [
    {
        id: 'log-1',
        ts: Date.now() - 600_000,
        server: 'prod-db-01',
        command: 'free -h && pg_stat_activity',
        explanation: '采集内存概况与 PostgreSQL 活跃连接数，定位内存占用来源',
        risk: 'safe',
        status: 'success',
        duration: 842,
        exitCode: 0,
    },
    {
        id: 'log-2',
        ts: Date.now() - 1800_000,
        server: 'prod-db-01',
        command: 'VACUUM ANALYZE;',
        explanation: '回收数据库死元组并更新统计信息，提升查询性能',
        risk: 'medium',
        status: 'success',
        duration: 18420,
        exitCode: 0,
    },
    {
        id: 'log-3',
        ts: Date.now() - 3600_000,
        server: 'prod-k8s-node-03',
        command: 'rm -rf /var/log/*.old',
        explanation: '删除 /var/log 下的 .old 归档日志以释放磁盘空间',
        risk: 'high',
        status: 'success',
        duration: 1240,
        exitCode: 0,
    },
    {
        id: 'log-4',
        ts: Date.now() - 5400_000,
        server: 'dev-build-01',
        command: 'rm -rf /',
        explanation: '递归强制删除根目录下所有文件，属不可逆破坏性操作',
        risk: 'critical',
        status: 'blocked',
        duration: 0,
    },
    {
        id: 'log-5',
        ts: Date.now() - 7200_000,
        server: 'prod-web-01',
        command: 'systemctl reload nginx',
        explanation: '平滑重载 nginx 配置，不中断现有连接',
        risk: 'medium',
        status: 'success',
        duration: 980,
        exitCode: 0,
    },
    {
        id: 'log-6',
        ts: Date.now() - 86400_000,
        server: 'stage-app-01',
        command: 'systemctl restart app.service',
        explanation: '重启应用服务以加载新版本，期间服务短暂不可用',
        risk: 'high',
        status: 'failed',
        duration: 5400,
        exitCode: 1,
    },
    {
        id: 'log-7',
        ts: Date.now() - 90000_000,
        server: 'prod-cache-02',
        command: 'redis-cli info memory',
        explanation: '查看 Redis 内存使用详情与键空间统计',
        risk: 'safe',
        status: 'success',
        duration: 320,
        exitCode: 0,
    },
]

// 快捷指令模板
export const mockQuickTemplates: QuickTemplate[] = [
    { id: 'q1', label: '磁盘占用', prompt: '查看磁盘占用情况', risk: 'safe' },
    { id: 'q2', label: '内存状态', prompt: '看一下内存使用情况', risk: 'safe' },
    { id: 'q3', label: 'CPU 占用', prompt: '查看 CPU 占用情况', risk: 'safe' },
    { id: 'q4', label: '查慢日志', prompt: '检查最近的慢查询日志', risk: 'safe' },
    { id: 'q5', label: '清理日志', prompt: '清理 7 天前的日志文件', risk: 'high' },
    { id: 'q6', label: '进程 TOP', prompt: '查看 CPU 占用最高的进程', risk: 'safe' },
]

// 预置对话会话
export const mockChatSessions: ChatSession[] = [
    {
        id: 's1',
        title: 'prod-db-01 内存排查',
        serverIds: ['srv-02'],
        updatedAt: Date.now() - 600_000,
        messages: [
            {
                id: 'm1',
                role: 'user',
                content: 'prod-db-01 内存有点高，帮我看看',
                ts: Date.now() - 900_000,
            },
            {
                id: 'm2',
                role: 'agent',
                content: '已识别意图：资源诊断。我将采集内存与连接状态。',
                command: {
                    text: 'free -h && echo \'---\' && psql -c "SELECT count(*) FROM pg_stat_activity;"',
                    risk: 'safe',
                    intent: '资源诊断',
                    explanation: '采集内存概况与 PostgreSQL 活跃连接数，定位内存占用来源。',
                },
                result: {
                    output:
            '              total        used        free      shared  buff/cache   available\n' +
            'Mem:           31Gi        28Gi       1.2Gi       0.5Gi       1.8Gi       1.5Gi\n' +
            'Swap:          4.0G       2.1G       1.9G\n---\n count \n-------\n   214',
                    exitCode: 0,
                    duration: 842,
                    status: 'success',
                },
                ts: Date.now() - 840_000,
            },
            {
                id: 'm3',
                role: 'agent',
                content:
          '内存使用 28G/31G（88%），Swap 已占用 2.1G，活跃连接 214。建议检查长查询并考虑执行 VACUUM ANALYZE 释放膨胀空间。',
                ts: Date.now() - 600_000,
            },
        ],
    },
]

// 定时任务（巡检）
export const mockScheduleTasks: ScheduleTask[] = [
    {
        id: 'st-1',
        name: '凌晨服务巡检',
        description: '每日 03:00 巡检生产服务器核心服务状态',
        cronExpression: '0 3 * * *',
        taskContent: '巡检「生产」标签服务器的 nginx、postgresql、redis 服务状态，发现异常写入告警并排查原因',
        lastRunAt: Date.now() - 3600_000 * 9,
        createdAt: Date.now() - 86400_000 * 7,
    },
    {
        id: 'st-2',
        name: '磁盘水位巡检',
        description: '每 4 小时检查各服务器磁盘使用率',
        cronExpression: '0 */4 * * *',
        taskContent: '逐台检查磁盘使用率，超过 80% 时分析占用大户并给出清理建议',
        lastRunAt: Date.now() - 3600_000 * 2,
        createdAt: Date.now() - 86400_000 * 5,
    },
    {
        id: 'st-3',
        name: '证书到期检查',
        description: '每周一 09:00 检查 HTTPS 证书有效期',
        cronExpression: '0 9 * * 1',
        taskContent: '检查 prod-web-01 / prod-web-02 的 TLS 证书剩余有效期，不足 30 天写告警',
        createdAt: Date.now() - 86400_000 * 12,
    },
]

// 远程文件备份
export const mockBackupEntries: BackupEntry[] = [
    {
        id: 'bk-1',
        serverId: 'srv-01',
        server: 'prod-web-01',
        filePath: '/etc/nginx/nginx.conf',
        changeType: 'modified',
        modifyCount: 3,
        sizeKb: 4.2,
        lastBackupTime: Date.now() - 1800_000,
        content:
      'user  nginx;\nworker_processes  auto;\n\nevents {\n    worker_connections  1024;\n}\n\nhttp {\n    include       mime.types;\n    sendfile      on;\n    keepalive_timeout  65;\n    include /etc/nginx/conf.d/*.conf;\n}',
    },
    {
        id: 'bk-2',
        serverId: 'srv-02',
        server: 'prod-db-01',
        filePath: '/etc/postgresql/14/main/postgresql.conf',
        changeType: 'modified',
        modifyCount: 1,
        sizeKb: 26.8,
        lastBackupTime: Date.now() - 7200_000,
        content:
      'shared_buffers = 8GB\neffective_cache_size = 24GB\nwork_mem = 64MB\nmax_connections = 300\nlog_min_duration_statement = 2000',
    },
    {
        id: 'bk-3',
        serverId: 'srv-03',
        server: 'prod-k8s-node-03',
        filePath: '/var/log/app/deploy-20260721.log',
        changeType: 'deleted',
        modifyCount: 1,
        sizeKb: 318.5,
        lastBackupTime: Date.now() - 86400_000,
        content:
      '[2026-07-21 02:14:03] deploy start\n[2026-07-21 02:14:41] image pulled: app:v2.4.1\n[2026-07-21 02:15:02] rollout complete',
    },
    {
        id: 'bk-4',
        serverId: 'srv-01',
        server: 'prod-web-01',
        filePath: '/etc/nginx/conf.d/gzip.conf',
        changeType: 'added',
        modifyCount: 1,
        sizeKb: 0.6,
        lastBackupTime: Date.now() - 86400_000 * 2,
        content:
      'gzip on;\ngzip_types text/css application/javascript application/json;\ngzip_min_length 1k;',
    },
    {
        id: 'bk-5',
        serverId: 'srv-05',
        server: 'prod-cache-02',
        filePath: '/etc/redis/redis.conf',
        changeType: 'modified',
        modifyCount: 2,
        sizeKb: 61.3,
        lastBackupTime: Date.now() - 86400_000 * 3,
        content:
      'maxmemory 12gb\nmaxmemory-policy allkeys-lru\nsave 900 1\nsave 300 10\nappendonly yes',
    },
]

// 知识图谱记忆：智能体对运维环境的结构化记忆
// 节点 = 实体（服务器/服务/问题/命令/配置/用户/概念），边 = 语义关系
export const mockKnowledgeGraph: KnowledgeGraph = {
    nodes: [
        {
            id: 'srv-web',
            label: 'prod-web-01',
            type: 'server',
            description: '生产 Web 服务器，承载 nginx 反向代理与静态资源。',
            properties: [
                { key: 'IP', value: '10.20.3.11' },
                { key: '系统', value: 'Ubuntu 22.04 LTS' },
                { key: '位置', value: '北京-A' },
                { key: '运行时长', value: '42d 6h' },
            ],
        },
        {
            id: 'srv-db',
            label: 'prod-db-01',
            type: 'server',
            description: '生产数据库服务器，运行 PostgreSQL 主库。',
            properties: [
                { key: 'IP', value: '10.20.3.21' },
                { key: '系统', value: 'Debian 12' },
                { key: '位置', value: '北京-A' },
                { key: '运行时长', value: '18d 2h' },
            ],
        },
        {
            id: 'srv-cache',
            label: 'prod-cache-02',
            type: 'server',
            description: '生产缓存服务器，提供 Redis 热点缓存。',
            properties: [
                { key: 'IP', value: '10.20.3.31' },
                { key: '系统', value: 'CentOS Stream 9' },
                { key: '位置', value: '上海-B' },
                { key: '运行时长', value: '62d 11h' },
            ],
        },
        {
            id: 'srv-k8s',
            label: 'prod-k8s-node-03',
            type: 'server',
            description: '生产 Kubernetes 计算节点，承载容器化工作负载。',
            properties: [
                { key: 'IP', value: '10.20.4.23' },
                { key: '系统', value: 'Rocky Linux 9' },
                { key: '位置', value: '上海-B' },
                { key: '运行时长', value: '31d 19h' },
            ],
        },
        {
            id: 'svc-nginx',
            label: 'nginx',
            type: 'service',
            description: '反向代理与 Web 服务器，负责流量入口与负载均衡。',
            properties: [
                { key: '端口', value: '80 / 443' },
                { key: '状态', value: 'running' },
            ],
        },
        {
            id: 'svc-pg',
            label: 'PostgreSQL',
            type: 'service',
            description: '关系型数据库主服务，存储业务核心数据。',
            properties: [
                { key: '版本', value: '14' },
                { key: '端口', value: '5432' },
                { key: '状态', value: 'running' },
            ],
        },
        {
            id: 'svc-redis',
            label: 'Redis',
            type: 'service',
            description: '内存缓存与键值存储，承接热点查询。',
            properties: [
                { key: '端口', value: '6379' },
                { key: '策略', value: 'allkeys-lru' },
                { key: '状态', value: 'running' },
            ],
        },
        {
            id: 'issue-mem',
            label: '内存使用率过高',
            type: 'issue',
            description: 'prod-db-01 内存使用 88%，持续超阈值，Swap 已占用。',
            properties: [
                { key: '级别', value: 'critical' },
                { key: '触发时间', value: '10 分钟前' },
                { key: '当前值', value: '88%' },
            ],
        },
        {
            id: 'issue-disk',
            label: '磁盘水位告警',
            type: 'issue',
            description: 'prod-k8s-node-03 的 /var 分区使用率达 82%。',
            properties: [
                { key: '级别', value: 'warning' },
                { key: '触发时间', value: '1 小时前' },
                { key: '当前值', value: '82%' },
            ],
        },
        {
            id: 'issue-slow',
            label: '慢查询上升',
            type: 'issue',
            description: 'PostgreSQL 慢查询数量上升，超过 200/s。',
            properties: [
                { key: '级别', value: 'warning' },
                { key: '触发时间', value: '30 分钟前' },
                { key: '当前值', value: '>200/s' },
            ],
        },
        {
            id: 'cmd-vacuum',
            label: 'VACUUM ANALYZE',
            type: 'command',
            description: '回收数据库死元组并更新统计信息，缓解膨胀与慢查询。',
            properties: [
                { key: '风险', value: 'medium' },
                { key: '目标', value: 'prod-db-01' },
                { key: '最近执行', value: '30 分钟前' },
            ],
        },
        {
            id: 'cmd-reload',
            label: 'systemctl reload nginx',
            type: 'command',
            description: '平滑重载 nginx 配置，不中断现有连接。',
            properties: [
                { key: '风险', value: 'medium' },
                { key: '目标', value: 'prod-web-01' },
                { key: '最近执行', value: '2 小时前' },
            ],
        },
        {
            id: 'cfg-nginx',
            label: 'nginx.conf',
            type: 'config',
            description: 'nginx 主配置，定义 worker、事件与 http 块。',
            properties: [
                { key: '路径', value: '/etc/nginx/nginx.conf' },
                { key: '修改次数', value: '3' },
            ],
        },
        {
            id: 'cfg-pg',
            label: 'postgresql.conf',
            type: 'config',
            description: 'PostgreSQL 主配置，含内存与连接参数。',
            properties: [
                { key: '路径', value: '/etc/postgresql/14/main/postgresql.conf' },
                { key: 'shared_buffers', value: '8GB' },
                { key: 'max_connections', value: '300' },
            ],
        },
        {
            id: 'cfg-redis',
            label: 'redis.conf',
            type: 'config',
            description: 'Redis 配置，定义内存上限与淘汰策略。',
            properties: [
                { key: '路径', value: '/etc/redis/redis.conf' },
                { key: 'maxmemory', value: '12gb' },
                { key: '淘汰策略', value: 'allkeys-lru' },
            ],
        },
        {
            id: 'user-ops',
            label: 'ops',
            type: 'user',
            description: '运维账号，拥有生产服务器 SSH 与执行权限。',
            properties: [
                { key: '角色', value: '运维工程师' },
                { key: '权限', value: 'ssh / sudo' },
            ],
        },
        {
            id: 'concept-connpool',
            label: '连接池 pgbouncer',
            type: 'concept',
            description: 'PostgreSQL 连接池中间件，复用连接以降低内存与慢查询压力。',
            properties: [
                { key: '关联服务', value: 'PostgreSQL' },
                { key: '状态', value: 'running' },
            ],
        },
        {
            id: 'concept-slowopt',
            label: '慢查询优化',
            type: 'concept',
            description: '通过 VACUUM、索引与连接池治理慢查询的知识沉淀。',
            properties: [
                { key: '手段', value: 'VACUUM / 索引 / 连接池' },
                { key: '关联问题', value: '慢查询上升' },
            ],
        },
    ],
    edges: [
        { source: 'srv-web', target: 'svc-nginx', type: 'runs', label: '运行' },
        { source: 'srv-db', target: 'svc-pg', type: 'runs', label: '运行' },
        { source: 'srv-cache', target: 'svc-redis', type: 'runs', label: '运行' },
        { source: 'srv-k8s', target: 'svc-nginx', type: 'runs', label: '运行' },
        { source: 'svc-nginx', target: 'svc-pg', type: 'depends', label: '依赖' },
        { source: 'svc-nginx', target: 'svc-redis', type: 'depends', label: '依赖' },
        { source: 'srv-db', target: 'issue-mem', type: 'triggers', label: '触发' },
        { source: 'svc-pg', target: 'issue-slow', type: 'triggers', label: '触发' },
        { source: 'srv-k8s', target: 'issue-disk', type: 'triggers', label: '触发' },
        { source: 'issue-mem', target: 'issue-slow', type: 'relates', label: '相关' },
        { source: 'user-ops', target: 'srv-web', type: 'owns', label: '归属' },
        { source: 'user-ops', target: 'srv-db', type: 'owns', label: '归属' },
        { source: 'user-ops', target: 'srv-cache', type: 'owns', label: '归属' },
        { source: 'user-ops', target: 'srv-k8s', type: 'owns', label: '归属' },
        { source: 'user-ops', target: 'cmd-vacuum', type: 'executes', label: '执行' },
        { source: 'user-ops', target: 'cmd-reload', type: 'executes', label: '执行' },
        { source: 'cmd-vacuum', target: 'srv-db', type: 'executes', label: '作用于' },
        { source: 'cmd-reload', target: 'srv-web', type: 'executes', label: '作用于' },
        { source: 'cfg-nginx', target: 'svc-nginx', type: 'configures', label: '配置' },
        { source: 'cfg-pg', target: 'svc-pg', type: 'configures', label: '配置' },
        { source: 'cfg-redis', target: 'svc-redis', type: 'configures', label: '配置' },
        { source: 'concept-connpool', target: 'svc-pg', type: 'relates', label: '关联' },
        { source: 'concept-connpool', target: 'issue-mem', type: 'relates', label: '关联' },
        { source: 'concept-slowopt', target: 'issue-slow', type: 'relates', label: '关联' },
        { source: 'concept-slowopt', target: 'cmd-vacuum', type: 'relates', label: '关联' },
    ],
}
