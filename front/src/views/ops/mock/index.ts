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
    { id: 'q3', label: '重启 Nginx', prompt: '重启 nginx 服务', risk: 'high' },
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
