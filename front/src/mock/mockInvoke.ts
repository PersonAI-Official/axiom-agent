/**
 * Mock Invoke 处理器
 *
 * 拦截 invokeCommand / invokeRaw 调用，根据 command 名称返回对应的静态数据。
 * 仅当 VITE_MOCK === 'true' 时生效。
 * 仅保留纯运维应用仍使用的命令：认证 / 系统配置 / 定时任务 / 服务器运维。
 */

import * as mock from './mockData'
import { mockKnowledgeGraph } from '../views/ops/mock'
import { handleResourceMock } from '../views/ops/mock/resources'

/** 模拟异步延迟（ms），让 UI 有加载感 */
const MOCK_DELAY = 150

function delay<T>(data: T): Promise<T> {
    return new Promise((resolve) => setTimeout(() => resolve(data), MOCK_DELAY))
}

/** 生成唯一 ID */
function uid(prefix = 'mock'): string {
    return `${prefix}-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`
}

/**
 * 微信渠道配置（mock）：与真实后端同形 —— **仅微信自身设置**（`enabled`）。
 * task-85：`showThinkingSummary` / `showToolProgress` 已移出微信配置，改为下面的
 * `mockChannelDisplayConfig`（全渠道通用，各自独立命令）。
 */
const mockWeixinConfig = {
    enabled: false,
}

/**
 * 通用「消息展示」配置（mock，task-85）：**对所有渠道生效**，默认两键均为 false；
 * `update_channel_display_config` 写入后 `get_channel_display_config` 能回读到新值。
 * 字段缺失时前端按 false 处理（`=== true` 回读，见 `ChannelDisplayPanel.load`）。
 */
const mockChannelDisplayConfig = {
    showThinkingSummary: false,
    showToolProgress: false,
}

/** 应用通知：未读通知（固定通知 3 条轮换 + 全部/指定各最多 3 条） */
const mockNotifications = [
    { id: 'ntf-sticky-1', content: 'Axiom Agent 支持用自然语言描述运维需求，自动生成命令并经风险判定后执行。', imageUrls: [], targetType: 'sticky', createdAt: '2026-09-17T00:00:00Z' },
    { id: 'ntf-sticky-2', content: '内置 137 条危险扫描规则，周期对服务器做只读探测，隐患自动闭环治理。', imageUrls: [], targetType: 'sticky', createdAt: '2026-09-16T00:00:00Z' },
    { id: 'ntf-sticky-3', content: '定时巡检、指标聚合、智能预测等自动化任务开箱即用，异常自动告警联动排查。', imageUrls: [], targetType: 'sticky', createdAt: '2026-09-15T00:00:00Z' },
    { id: 'ntf-all-1', content: '【升级公告】新版本已发布，本次更新优化了上下文压缩策略与整体稳定性，欢迎体验。', imageUrls: [], targetType: 'all', createdAt: '2026-09-17T01:00:00Z' },
    { id: 'ntf-selected-1', content: '【定向通知】您的账号已加入产品体验计划，将优先收到新功能内测邀请。', imageUrls: [], targetType: 'selected', createdAt: '2026-09-17T02:00:00Z' },
]

/** 看板组件示例（自包含 HTML；布局预览用，均为无外部依赖的静态演示卡） */
const mockWidgetCpuHtml = `<!doctype html><html><head><meta charset="utf-8"><style>
html,body{margin:0;height:100%;font:14px/1.4 system-ui,sans-serif}
.wrap{height:100%;display:flex;flex-direction:column;justify-content:center;gap:6px;padding:12px;box-sizing:border-box}
.name{opacity:.6;font-size:12px}.big{font-size:34px;font-weight:700;color:#7c3aed}
.sub{opacity:.6;font-size:12px}.bar{height:6px;border-radius:3px;background:rgba(128,128,128,.2);overflow:hidden}
.bar>i{display:block;height:100%;width:34%;background:#7c3aed}
</style></head><body><div class="wrap">
<div class="name">web-01 · CPU</div><div class="big">34.2%</div>
<div class="bar"><i></i></div><div class="sub">内存 61.8% · 8c16G · 负载 0.42</div>
</div></body></html>`

const mockWidgetCountdownHtml = `<!doctype html><html><head><meta charset="utf-8"><style>
html,body{margin:0;height:100%;font:system-ui,sans-serif}
.wrap{height:100%;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:4px}
.d{font-size:40px;font-weight:700;color:#e65100}.t{opacity:.6}
</style></head><body><div class="wrap">
<div class="t">距离 2026 国庆</div><div class="d" id="d">--</div><div class="t">天</div></div>
<script>
function tick(){var n=Math.ceil((new Date('2026-10-01')-Date.now())/86400000);document.getElementById('d').textContent=Math.max(n,0)}
tick();setInterval(tick,60000)
<\/script></body></html>`

const mockWidgets: Array<{
    id: string
    name: string
    description: string
    html: string
    pinned: number
    alwaysOnTop: number
    winX: number | null
    winY: number | null
    winW: number | null
    winH: number | null
    sortOrder: number
    questId: string | null
    createTime: string
    updateTime: string
}> = [
    {
        id: 'widget-mock-1',
        name: '运维总览看板',
        description: 'CPU/内存/告警一屏总览（示例）',
        html: mockWidgetCpuHtml,
        pinned: 0,
        alwaysOnTop: 0,
        winX: null,
        winY: null,
        winW: null,
        winH: null,
        sortOrder: 1,
        questId: null,
        createTime: '2026-09-25 10:00:00',
        updateTime: '2026-09-25 10:00:00',
    },
    {
        id: 'widget-mock-2',
        name: '值班看板',
        description: '倒计时与值班信息（示例）',
        html: mockWidgetCountdownHtml,
        pinned: 0,
        alwaysOnTop: 0,
        winX: null,
        winY: null,
        winW: null,
        winH: null,
        sortOrder: 2,
        questId: null,
        createTime: '2026-09-25 10:05:00',
        updateTime: '2026-09-25 10:05:00',
    },
]

/** 自动扫描：内置规则目录（覆盖 fault / anomaly / security / virus 四类，含 linux / windows / any 适用范围；heavy 规则默认禁用） */const mockScanRules = [
    { id: 'rule-f01', category: 'fault', level: 'critical', title: '进程崩溃未拉起', description: '检测关键进程崩溃后未被守护进程拉起', heavy: false, enabled: true, platform: 'any' },
    { id: 'fault_inode_top_dirs', category: 'fault', level: 'warning', title: 'inode 占用大户目录排行', description: '对 inode 使用率 ≥90% 的挂载点，递归统计各一级子目录下的文件总数并降序排序，定位小文件堆积、占满 inode 的目录。', heavy: false, enabled: true, platform: 'linux' },
    { id: 'anomaly_high_conn_proc', category: 'anomaly', level: 'warning', title: '存在建立连接数过高的程序', description: '按进程聚合 ss 已建立 TCP 连接数，存在单程序连接数超过 1000 的进程，可能是连接泄漏或遭受连接洪泛。', heavy: false, enabled: true, platform: 'linux' },
    { id: 'anomaly_proc_fd_leak', category: 'anomaly', level: 'warning', title: '进程句柄数接近上限（疑似句柄泄漏）', description: '单进程打开的文件句柄数超过其 soft limit 的 80%，疑似句柄泄漏，耗尽后该进程无法打开新文件与连接。', heavy: false, enabled: true, platform: 'linux' },
    { id: 'rule-a01', category: 'anomaly', level: 'warning', title: 'CPU 使用率异常波动', description: 'CPU 使用率较基线突增超过 50%', heavy: false, enabled: true, platform: 'any' },
    { id: 'rule-a02', category: 'anomaly', level: 'info', title: '磁盘空间增长过快', description: '磁盘占用日增长率超过 5%', heavy: false, enabled: true, platform: 'any' },
    { id: 'rule-a03', category: 'anomaly', level: 'critical', title: '内存泄漏嫌疑', description: '内存使用率连续 24 小时单调上升', heavy: true, enabled: false, platform: 'any' },
    { id: 'rule-s01', category: 'security', level: 'critical', title: '异常 SSH 登录', description: '检测到非常用来源 IP 的 SSH 成功登录', heavy: false, enabled: true, platform: 'any' },
    { id: 'rule-s02', category: 'security', level: 'warning', title: 'root 远程登录开启', description: 'sshd 配置允许 root 直接远程登录', heavy: false, enabled: true, platform: 'linux' },
    { id: 'rule-s03', category: 'security', level: 'info', title: '弱口令策略', description: '密码策略不满足最小长度/复杂度要求', heavy: false, enabled: true, platform: 'any' },
    { id: 'win_firewall_disabled', category: 'security', level: 'warning', title: 'Windows 防火墙未启用', description: '域 / 专用 / 公用网络配置文件中存在未启用的防火墙配置，主机暴露面增大。', heavy: false, enabled: true, platform: 'windows' },
    { id: 'virus_known_process_fp', category: 'virus', level: 'critical', title: '命中已知恶意程序进程指纹', description: '进程列表命中已知恶意程序/木马/后门进程名指纹（与挖矿规则去重），高度疑似恶意程序正在运行，需立即人工排查。', heavy: false, enabled: true, platform: 'any' },
    { id: 'virus_persistence_fp', category: 'virus', level: 'warning', title: '持久化点位近期新增或含下载执行特征', description: 'systemd 单元、init.d、rc.local、cron.d 等启动持久化点近 7 天新增脚本，或 rc/profile/bashrc 检出 curl|wget、base64 -d 下载执行特征。', heavy: false, enabled: true, platform: 'linux' },
    { id: 'win_defender_realtime_off', category: 'virus', level: 'critical', title: 'Windows Defender 实时保护关闭', description: 'Microsoft Defender 实时保护被关闭或相关服务停止，主机失去恶意程序实时防护。', heavy: false, enabled: true, platform: 'windows' },
    { id: 'heavy_virus_elf_suspect', category: 'virus', level: 'warning', title: '可执行文件疑似加壳', description: '对系统与用户目录下的 ELF 可执行文件做快速特征检查（UPX 加壳标记），加壳常被病毒用于免杀；需预装 strings，扫描开销大。', heavy: true, enabled: false, platform: 'linux' },
]

/** 自动扫描：任务（内存 mock，save/delete/run 直接变更该数组） */
const mockScanTasks: Array<{
    id: string
    name: string
    serverScope: string
    ruleIds: string[]
    intervalSecs: number
    dailyTime?: string | null
    enabled: boolean
    lastRunAt?: string
    lastStatus?: string
    createTime?: string
    updateTime?: string
}> = [
    {
        id: 'default-danger-scan-high',
        name: '默认高等危险扫描（每日 02:00）',
        serverScope: 'all',
        ruleIds: ['rule-s01'],
        intervalSecs: 86400,
        dailyTime: '02:00',
        enabled: true,
        lastRunAt: mockUtcTime(Date.now() - 3600_000 * 5),
        lastStatus: 'success',
        createTime: mockUtcTime(Date.now() - 86400_000 * 7),
        updateTime: mockUtcTime(Date.now() - 3600_000 * 5),
    },
    {
        id: 'default-danger-scan-medium',
        name: '默认中等危险扫描（每 8 小时）',
        serverScope: 'all',
        ruleIds: ['rule-s02', 'rule-s03', 'anomaly_proc_fd_leak'],
        intervalSecs: 28800,
        enabled: true,
        lastRunAt: mockUtcTime(Date.now() - 3600_000 * 6),
        lastStatus: 'success',
        createTime: mockUtcTime(Date.now() - 86400_000 * 7),
        updateTime: mockUtcTime(Date.now() - 3600_000 * 6),
    },
    {
        id: 'default-danger-scan-low',
        name: '默认初等危险扫描（每 3 分钟）',
        serverScope: 'all',
        ruleIds: ['rule-a02'],
        intervalSecs: 180,
        enabled: true,
        lastRunAt: mockUtcTime(Date.now() - 600_000),
        lastStatus: 'success',
        createTime: mockUtcTime(Date.now() - 86400_000 * 7),
        updateTime: mockUtcTime(Date.now() - 600_000),
    },
    {
        id: 'task-01',
        name: '每日安全基线扫描',
        serverScope: 'all',
        ruleIds: ['rule-s01', 'rule-s02', 'rule-s03'],
        intervalSecs: 86400,
        enabled: true,
        lastRunAt: mockUtcTime(Date.now() - 3600_000 * 5),
        lastStatus: 'success',
        createTime: mockUtcTime(Date.now() - 86400_000 * 7),
        updateTime: mockUtcTime(Date.now() - 3600_000 * 5),
    },
    {
        id: 'task-02',
        name: '每小时性能异常扫描',
        serverScope: 'srv-01,srv-02',
        ruleIds: ['rule-a01', 'rule-a02', 'rule-a03', 'rule-f01'],
        intervalSecs: 3600,
        enabled: false,
        lastRunAt: mockUtcTime(Date.now() - 86400_000),
        lastStatus: 'failed',
        createTime: mockUtcTime(Date.now() - 86400_000 * 14),
        updateTime: mockUtcTime(Date.now() - 86400_000 * 2),
    },
]

/** 自动扫描：发现列表（内存 mock，updateStatus 直接变更该数组） */
const mockFindings = [
    { id: 'find-01', serverId: 'srv-01', taskId: 'task-01', ruleId: 'rule-s01', category: 'security', level: 'critical', title: '异常 SSH 登录：103.21.244.15', detail: '来自非常用来源 IP 的成功登录', evidence: 'auth.log: Accepted password for deploy from 103.21.244.15 port 52134 ssh2', status: 'open', firstSeen: mockUtcTime(Date.now() - 3600_000 * 3), lastSeen: mockUtcTime(Date.now() - 600_000) },
    { id: 'find-02', serverId: 'srv-01', taskId: 'task-02', ruleId: 'rule-a01', category: 'anomaly', level: 'warning', title: 'CPU 使用率较基线突增 72%', detail: '过去 1 小时平均 89%，基线 17%', status: 'open', firstSeen: mockUtcTime(Date.now() - 7200_000), lastSeen: mockUtcTime(Date.now() - 1200_000) },
    { id: 'find-03', serverId: 'srv-02', taskId: 'task-01', ruleId: 'rule-s02', category: 'security', level: 'warning', title: 'sshd 允许 root 远程登录', detail: 'PermitRootLogin yes', evidence: '/etc/ssh/sshd_config: PermitRootLogin yes', status: 'resolved', firstSeen: mockUtcTime(Date.now() - 86400_000 * 5), lastSeen: mockUtcTime(Date.now() - 86400_000 * 2), resolvedAt: mockUtcTime(Date.now() - 86400_000 * 1) },
    { id: 'find-04', serverId: 'srv-02', taskId: 'task-02', ruleId: 'rule-f01', category: 'fault', level: 'critical', title: '关键进程 nginx 崩溃未拉起', detail: '进程退出码 139，无 systemd 守护', status: 'open', firstSeen: mockUtcTime(Date.now() - 1800_000), lastSeen: mockUtcTime(Date.now() - 1800_000) },
    { id: 'find-05', serverId: 'srv-03', taskId: 'task-02', ruleId: 'rule-a02', category: 'anomaly', level: 'info', title: '磁盘占用日增长率 6.2%', detail: '/var/log 增长贡献 80%', status: 'ignored', firstSeen: mockUtcTime(Date.now() - 86400_000 * 6), lastSeen: mockUtcTime(Date.now() - 86400_000 * 1) },
    { id: 'find-06', serverId: 'srv-03', taskId: 'task-01', ruleId: 'rule-s03', category: 'security', level: 'info', title: '密码最小长度为 6', detail: '策略要求不低于 8', status: 'open', firstSeen: mockUtcTime(Date.now() - 86400_000 * 4), lastSeen: mockUtcTime(Date.now() - 86400_000) },
    { id: 'find-07', serverId: 'srv-01', taskId: 'task-02', ruleId: 'rule-a03', category: 'anomaly', level: 'critical', title: '内存使用率连续 24h 单调上升', detail: '从 41% 升至 78%，疑似泄漏', status: 'resolved', firstSeen: mockUtcTime(Date.now() - 86400_000 * 3), lastSeen: mockUtcTime(Date.now() - 86400_000 * 2), resolvedAt: mockUtcTime(Date.now() - 86400_000) },
    { id: 'find-08', serverId: 'srv-02', taskId: 'task-01', ruleId: 'rule-s01', category: 'security', level: 'critical', title: '异常 SSH 登录：45.142.120.9', detail: '非常用来源 IP', status: 'ignored', firstSeen: mockUtcTime(Date.now() - 86400_000 * 8), lastSeen: mockUtcTime(Date.now() - 86400_000 * 5) },
    { id: 'find-09', serverId: 'srv-03', taskId: 'task-02', ruleId: 'anomaly_proc_fd_leak', category: 'anomaly', level: 'warning', title: '进程句柄数接近上限（疑似句柄泄漏）', detail: 'pid=1234 comm=java fd=942/1024', status: 'open', firstSeen: mockUtcTime(Date.now() - 5400_000), lastSeen: mockUtcTime(Date.now() - 900_000) },
    { id: 'find-10', serverId: 'srv-02', taskId: 'task-01', ruleId: 'db_sec_empty_pw', category: 'security', level: 'critical', title: '存在空密码数据库账户', detail: 'MySQL user 表存在 authentication_string 为空的账户', evidence: "mysql.user: 'report'@'%' 密码为空", status: 'open', firstSeen: mockUtcTime(Date.now() - 86400_000 * 2), lastSeen: mockUtcTime(Date.now() - 3600_000) },
]

/** 服务/容器状态基线（内存 mock，set_probe_url 直接变更该数组） */
const mockServices: Array<{
    id: string
    serverId: string
    name: string
    installType: string
    status: string
    statusText: string
    probeUrl?: string
}> = [
    { id: 'svc-01', serverId: 'srv-01', name: 'nginx.service', installType: 'direct', status: 'running', statusText: 'active (running)', probeUrl: 'http://10.20.0.1/healthz' },
    { id: 'svc-02', serverId: 'srv-01', name: 'sshd.service', installType: 'direct', status: 'running', statusText: 'active (running)' },
    { id: 'svc-03', serverId: 'srv-01', name: 'web-app', installType: 'docker', status: 'running', statusText: 'Up 2 hours', probeUrl: 'https://web.example.com/api/ping' },
    { id: 'svc-04', serverId: 'srv-01', name: 'redis-cache', installType: 'docker', status: 'stopped', statusText: 'Exited (0) 3 days ago' },
]

/** ms 时间戳 → UTC "YYYY-MM-DD HH:MM:SS"（与后端 createTime 格式一致） */
function mockUtcTime(ms: number): string {
    const d = new Date(ms)
    const pad = (n: number) => String(n).padStart(2, '0')
    return `${d.getUTCFullYear()}-${pad(d.getUTCMonth() + 1)}-${pad(d.getUTCDate())} ${pad(d.getUTCHours())}:${pad(d.getUTCMinutes())}:${pad(d.getUTCSeconds())}`
}

/**
 * 根据 command 名称路由到对应的 mock 数据
 * 返回值为 Rust 端 Res<T>.data（invokeCommand 直接使用的部分）
 */
/** 反馈会话（内存 mock：send 追加用户消息 + 官方自动回复，messages 按时间正序分页） */
const mockFeedbackMessages: Array<{
    id: string
    messageType: number
    content: string
    images: string[]
    createdAt: string
}> = []

/** 可观测源（指标源 / 链路源）mock 清单：内存态，供清单 UI 增删改测；编码按 kind 唯一，token 仅以 hasToken 暴露 */
interface MockObsSourceRow {
    id: number
    code: string
    kind: 'metric' | 'trace'
    name: string
    tags: string[]
    apiType: string
    baseUrl: string
    seriesPath: string
    authScheme: 'none' | 'bearer'
    /** mock 内部留存明文（真实后端加密存储且不回传），仅用于推 hasToken */
    token: string
    allowlist: string
    tagQueries: string
    allowIntranet: boolean
    remark: string
    createTime: string
    updatedAt: string
}

const mockObsSources: MockObsSourceRow[] = []
let mockObsSourceSeq = 1

/**
 * mock 模式内置的演示密钥（真实密钥存储与占位符替换在 Rust `widget.rs`）：
 * 仅为了让看板按文档里的 `${secretName}` 示例在 mock 下也能走通成功路径；
 * 其余名称按后端**逐字**文案报「未登记」，避免 mock 假装成功。
 */
const mockSecretValues: Record<string, string> = { secretName: 'mock-secret-value' }

/**
 * 与后端 `resolve_secret_placeholders` 同语义：`${name}`（name 限字母数字下划线）替换为密钥值；
 * 未登记的合法名称 → 逐字报错；非法形态（空名 / 含非法字符 / 无右花括号）按普通文本原样保留；
 * 单次扫描、**不做递归展开**（密钥值里的 `${...}` 不再解析）。
 */
function resolveMockSecretPlaceholders(raw: string): string {
    let out = ''
    let rest = raw
    for (;;) {
        const start = rest.indexOf('${')
        if (start < 0) {
            out += rest
            return out
        }
        out += rest.slice(0, start)
        const after = rest.slice(start + 2)
        const end = after.indexOf('}')
        const name = end >= 0 ? after.slice(0, end) : ''
        if (end >= 0 && name && /^[A-Za-z0-9_]+$/.test(name)) {
            const value = mockSecretValues[name]
            if (value === undefined) {
                throw new Error(`密钥占位符 \${${name}} 未在密钥管理中登记，请先在 设置-密钥管理 中添加`)
            }
            out += value
            rest = after.slice(end + 1)
            continue
        }
        out += '${'
        rest = after
    }
}

/**
 * IPv4 字面量是否属于内网/保留地址——对应后端 `ip_is_blocked` 的 v4 分支
 * （`widget.rs:430-439`：环回 / 私有 / 链路本地 / 组播 / 未指定 / 0.0.0.0-8）。
 * mock 不做 DNS，只能按字面量判；域名解析出的内网 IP 无法模拟（见回报「不可模拟清单」）。
 */
function mockIpv4IsBlocked(v4: string): boolean {
    const parts = v4.split('.')
    if (parts.length !== 4) return false
    const nums = parts.map((p) => Number(p))
    if (nums.some((n) => !Number.isInteger(n) || n < 0 || n > 255)) return false
    const [a, b] = nums
    return (
        a === 127 || // 环回 127.0.0.0/8
        a === 10 || // 私有 10.0.0.0/8
        (a === 192 && b === 168) || // 私有 192.168.0.0/16
        (a === 172 && b >= 16 && b <= 31) || // 私有 172.16.0.0/12
        (a === 169 && b === 254) || // 链路本地 169.254.0.0/16
        a === 0 // 0.0.0.0/8（含未指定）
    )
}

/**
 * 主机**字面量**是否属于内网/保留地址（mock 无 DNS）：
 * 覆盖 `localhost`（含 `*.localhost`）、`ip_is_blocked` 的 v4 分支、`::1` 环回、`::ffff:a.b.c.d` 映射。
 * **不覆盖**：域名解析结果、`fc00::/7`、其余 v6 组播/未指定形态——见回报「不可模拟清单」。
 */
function mockHostIsBlockedLiteral(hostname: string): boolean {
    const host = hostname.replace(/^\[/, '').replace(/\]$/, '').toLowerCase()
    if (host === 'localhost' || host.endsWith('.localhost')) return true
    if (host === '::1' || /^(0:){7}1$/.test(host)) return true
    const mapped = /^::ffff:([0-9a-f]{1,4}):([0-9a-f]{1,4})$/.exec(host)
    if (mapped) {
        const hi = parseInt(mapped[1], 16)
        const lo = parseInt(mapped[2], 16)
        return mockIpv4IsBlocked([hi >> 8, hi & 255, lo >> 8, lo & 255].join('.'))
    }
    return mockIpv4IsBlocked(host)
}

/**
 * mock 模式的内存会话表（对齐后端 `ops_chat_session` 行）：
 * 会话相关命令**全部**落到它上面 —— 否则 create/archive/rename 各自临时造对象、改完即丢，
 * 「改名成功 → list 回读一致」「空标题被拦 → 内存标题未变」这类断言在 mock 下会失真（假成功）。
 * 种子为演示会话，使 mock 下「QUEST 列表」非空、可演示备注名。
 */
interface MockChatSessionRow {
    id: string
    title: string
    serverIds: string[]
    datasourceIds: string[]
    questType?: string
    /** 会话类型（task-68 契约）：channel 渠道 / inspection 巡检 / normal 普通 */
    sessionKind: 'channel' | 'inspection' | 'normal'
    /** 是否「激活中」的渠道会话（每联系人仅一个长期会话，当前那个为 true；激活中不可归档） */
    active: boolean
    /**
     * 模拟「后端尚未下发 sessionKind / active 字段」的旧行：VO 里两个字段都省略。
     * 用于验证前端降级（id 前缀 `channel-` → channel / active=false）与归档竞态（后端仍按 active 拒绝）。
     */
    legacyVo?: boolean
    archived: boolean
    createTime: string
    updateTime: string
}

/** 会话标题上限：与后端 `chat_commands.rs:171` `OPS_CHAT_SESSION_TITLE_MAX_CHARS` 一致（60 个字符，按码点计） */
const MOCK_SESSION_TITLE_MAX_CHARS = 60

/**
 * 会话种子（覆盖三个标签页：会话 / 巡检 / 渠道，含激活中渠道会话与已归档历史渠道会话）：
 * - `channel-demo-contact`：当前渠道会话（active=true，显示「激活中」、不可归档）；
 * - `channel-demo-history`：同联系人历史渠道会话（已归档，可恢复）；
 * - `channel-legacy-contact`：模拟旧后端缺字段的行（id 前缀推断 channel、active 降级 false，
 *   但后端仍按「激活中」拒绝归档 → 覆盖竞态报错路径）；
 * - `ops-inspect-demo`（`[定时巡检]` 标题 + sessionKind=inspection）、`ops-auto-alert-quest`
 *   （quest_type「告警分析处理」）与 `ops-auto-fix-quest`（`[自动排查]` 标题前缀）：均归「排查」页签
 *   （前两者分别覆盖「后端 sessionKind=inspection」与「既有自动排查判定」两条归位路径）；
 * - `ops-session-demo-1/2`：普通会话，归「会话」页签。
 *
 * 排序夹具（task-73「激活的永远显示在顶部」）：`channel-demo-contact` 是**激活中**的渠道行，
 * 其 `updateTime` 故意比非激活的 `channel-legacy-contact` **更旧** —— 只看时间倒序时它会掉到
 * 历史行之后，正好复现用户真机看到的顺序问题；改为 active 优先后它必须恒排第一。
 */
const mockChatSessions: MockChatSessionRow[] = [
    {
        id: 'channel-demo-contact',
        title: '微信 · demo-contact',
        serverIds: [],
        datasourceIds: [],
        sessionKind: 'channel',
        active: true,
        archived: false,
        createTime: mockUtcTime(Date.now() - 5_400_000),
        // updateTime **故意比下面那条非激活渠道行更旧**：「激活会话恒排顶部」的回归夹具 ——
        // 若列表只按 updatedAt 倒序，这条激活会话会被时间更新的历史行压下去（用户真机反馈的顺序问题）。
        // 不要"顺手"把它调新，否则该回归再也测不出来。
        updateTime: mockUtcTime(Date.now() - 1_800_000),
    },
    {
        id: 'channel-demo-history',
        title: '微信 · demo-contact（历史会话）',
        serverIds: [],
        datasourceIds: [],
        sessionKind: 'channel',
        active: false,
        archived: true,
        createTime: mockUtcTime(Date.now() - 86_400_000),
        updateTime: mockUtcTime(Date.now() - 3_600_000),
    },
    {
        id: 'channel-legacy-contact',
        title: '微信 · legacy-contact（旧后端字段缺失）',
        serverIds: [],
        datasourceIds: [],
        sessionKind: 'channel',
        active: true,
        legacyVo: true,
        archived: false,
        createTime: mockUtcTime(Date.now() - 2_700_000),
        // legacyVo ⇒ 后端 VO 不带 sessionKind/active，前端降级为 channel + active=false
        //（即用户眼里的「历史渠道行」）；时间**故意比上面的激活行更新**，构成
        //「历史行时间更新、但必须仍排在激活行之后」的回归夹具。
        updateTime: mockUtcTime(Date.now() - 120_000),
    },
    {
        id: 'ops-inspect-demo',
        title: '[定时巡检] 夜间磁盘检查',
        serverIds: [],
        datasourceIds: [],
        sessionKind: 'inspection',
        active: false,
        archived: false,
        createTime: mockUtcTime(Date.now() - 3_600_000),
        updateTime: mockUtcTime(Date.now() - 240_000),
    },
    {
        // 自动排查类（quest_type「告警分析处理」= 后端 ops_alert_report::QUEST_TYPE_ALERT_ANALYSIS）：
        // 后端 sessionKind 为 normal，前端按「排查类」判定并入「排查」页签
        id: 'ops-auto-alert-quest',
        title: '告警分析：订单服务 5xx 突增',
        serverIds: [],
        datasourceIds: [],
        questType: '告警分析处理',
        sessionKind: 'normal',
        active: false,
        archived: false,
        createTime: mockUtcTime(Date.now() - 900_000),
        updateTime: mockUtcTime(Date.now() - 180_000),
    },
    {
        // 自动修复类（历史数据缺 quest_type，靠标题前缀「[自动排查]」兜底判定）
        id: 'ops-auto-fix-quest',
        title: '[自动排查] 磁盘占用自动修复',
        serverIds: [],
        datasourceIds: [],
        sessionKind: 'normal',
        active: false,
        archived: false,
        createTime: mockUtcTime(Date.now() - 1_200_000),
        updateTime: mockUtcTime(Date.now() - 420_000),
    },
    {
        id: 'ops-session-demo-1',
        title: '服务器巡检演示',
        serverIds: [],
        datasourceIds: [],
        sessionKind: 'normal',
        active: false,
        archived: false,
        createTime: mockUtcTime(Date.now() - 3_600_000),
        updateTime: mockUtcTime(Date.now() - 300_000),
    },
    {
        id: 'ops-session-demo-2',
        title: '订单服务排障',
        serverIds: [],
        datasourceIds: [],
        sessionKind: 'normal',
        active: false,
        archived: false,
        createTime: mockUtcTime(Date.now() - 1_800_000),
        updateTime: mockUtcTime(Date.now() - 60_000),
    },
]

/** 会话行 → VO（字段对齐后端 `session_to_vo`；mock 不返回消息内容） */
function mockChatSessionVo(s: MockChatSessionRow) {
    return {
        id: s.id,
        title: s.title,
        serverIds: s.serverIds,
        datasourceIds: s.datasourceIds,
        questType: s.questType,
        // legacyVo：整行省略这两个字段，模拟旧后端（前端须自行降级）
        sessionKind: s.legacyVo ? undefined : s.sessionKind,
        active: s.legacyVo ? undefined : s.active,
        archived: s.archived,
        createTime: s.createTime,
        updateTime: s.updateTime,
    }
}

function mockObsTimestamp(): string {
    const d = new Date()
    const pad = (n: number) => String(n).padStart(2, '0')
    return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`
}

/** 落库行 → 清单 VO（**绝不带 token 明文**） */
function mockObsVoOf(s: MockObsSourceRow) {
    const { token, ...rest } = s
    return { ...rest, hasToken: Boolean(token.trim()) }
}

function mockObsLabels() {
    return [
        { name: 'instance', values: ['10.0.0.1:9100', '10.0.0.2:9100'], totalValues: 2 },
        { name: 'job', values: ['node-exporter', 'mysql-exporter'], totalValues: 2 },
        { name: 'application', values: ['order-service', 'user-service'], totalValues: 2 },
    ]
}

/**
 * 按编码解析已保存的源（看板查询 / 服务列表 / 标签用），语义与后端 `resolve_obs_source` 逐条对齐：
 * 缺省编码 = `default` 源，不存在则取最早一条（id ASC）；编码不存在 → 报错并列出**排序后**的可用编码；
 * 该 kind 一个源都没有 → 提示去「运维配置 → 采集」先配置；源未填地址 → 提示先保存配置。
 */
function mockResolveObsSource(kind: 'metric' | 'trace', code?: unknown): MockObsSourceRow {
    const rows = mockObsSources.filter((s) => s.kind === kind)
    const label = kind === 'metric' ? '指标源' : '链路源'
    const wanted = String(code ?? '').trim()
    let hit: MockObsSourceRow | undefined
    if (!wanted) {
        hit = rows.find((s) => s.code.toLowerCase() === 'default') ?? rows[0]
        if (!hit) {
            throw new Error(`未配置${label}：请先在「系统配置 → 运维配置 → 采集」中添加并保存`)
        }
    } else {
        hit = rows.find((s) => s.code.toLowerCase() === wanted.toLowerCase())
        if (!hit) {
            const codes = rows.map((s) => s.code).sort()
            throw new Error(
                `未找到编码为 ${wanted} 的${label}；可用编码：${codes.length ? codes.join(', ') : '（该类型暂无可用编码）'}`,
            )
        }
    }
    if (!hit.baseUrl.trim()) {
        throw new Error(`${label} ${hit.code} 未填写地址，请先保存配置`)
    }
    return hit
}

/** mock 保存：与后端同款校验（编码必填/长度/空白、按 kind 唯一、形态白名单、地址 URL） */
function mockObsSave(args?: Record<string, unknown>) {
    const req = (args?.req ?? {}) as Record<string, unknown>
    const kind: 'metric' | 'trace' = String(req.kind ?? '').trim().toLowerCase() === 'trace' ? 'trace' : 'metric'
    const code = String(req.code ?? '').trim()
    if (!code) throw new Error('请填写唯一编码')
    if (code.length > 64) throw new Error('编码最长 64 个字符')
    if (/\s/.test(code)) throw new Error('编码不允许包含空格或控制字符')
    if (!/^[A-Za-z0-9_-]+$/.test(code)) {
        throw new Error('编码仅允许字母、数字、下划线和短横线（1-64 个字符）')
    }
    const id = req.id === undefined || req.id === null ? null : Number(req.id)
    const dup = mockObsSources.some(
        (s) => s.kind === kind && s.code.toLowerCase() === code.toLowerCase() && s.id !== id,
    )
    if (dup) throw new Error(`编码已存在：${code}`)
    const apiType = String(req.apiType ?? '').trim().toLowerCase() || (kind === 'trace' ? 'jaeger' : 'prometheus')
    if (kind === 'metric' && !['prometheus', 'custom'].includes(apiType)) {
        throw new Error(`指标源 apiType 仅支持 prometheus/custom，收到: ${apiType}`)
    }
    if (kind === 'trace' && apiType !== 'jaeger') {
        throw new Error(`链路源 apiType 仅支持 jaeger，收到: ${apiType}`)
    }
    const baseUrl = String(req.baseUrl ?? '').trim()
    if (baseUrl) {
        try {
            new URL(baseUrl)
        } catch (e) {
            throw new Error(`地址非法: ${(e as Error).message}`)
        }
    }
    const tags = Array.isArray(req.tags)
        ? (req.tags as unknown[]).map((t) => String(t).trim()).filter((t) => t)
        : []
    const token = String(req.token ?? '').trim()
    const patch = {
        code,
        kind,
        name: String(req.name ?? '').trim(),
        tags,
        apiType,
        baseUrl,
        seriesPath: String(req.seriesPath ?? '').trim(),
        authScheme: String(req.authScheme ?? '').trim().toLowerCase() === 'none' ? ('none' as const) : ('bearer' as const),
        allowlist: String(req.allowlist ?? '').trim(),
        tagQueries: String(req.tagQueries ?? '').trim(),
        allowIntranet: req.allowIntranet === undefined ? true : Boolean(req.allowIntranet),
        remark: String(req.remark ?? '').trim(),
        updatedAt: mockObsTimestamp(),
    }
    const existing = id === null ? null : mockObsSources.find((s) => s.id === id)
    if (id !== null && !existing) throw new Error('可观测数据源不存在')
    if (existing) {
        // token 留空 = 保持原 token 不变（与后端 apply_token 语义一致）
        Object.assign(existing, patch, { token: token || existing.token })
        return mockObsVoOf(existing)
    }
    const row: MockObsSourceRow = {
        id: mockObsSourceSeq++,
        createTime: patch.updatedAt,
        token,
        ...patch,
    }
    mockObsSources.push(row)
    return mockObsVoOf(row)
}

export async function handleMockCommand<T = unknown>(
    command: string,
    args?: Record<string, unknown>
): Promise<T> {

    console.log('[Mock]', command, args)

    switch (command) {
    // ---- 认证 ----
    case 'get_server_auth_status':
        return delay(mock.mockServerAuthStatus as unknown as T)
    case 'get_token_status':
        return delay(mock.mockTokenStatus as unknown as T)
    case 'create_auth_session':
        return delay({ sessionId: uid('session'), status: 'pending', loginUrl: '' } as unknown as T)
    case 'get_auth_session':
        return delay({ sessionId: args?.sessionId, status: 'pending', loginUrl: '' } as unknown as T)
    case 'cancel_auth_session':
        return delay(true as unknown as T)
    case 'save_auth_result':
        return delay(true as unknown as T)
    case 'logout_server_auth':
        return delay(true as unknown as T)
    case 'get_account_info':
        return delay(mock.mockAccountInfo as unknown as T)

        // ---- 系统配置 ----
    case 'get_initialized_status':
        return delay(true as unknown as T)
    case 'get_system_id':
        return delay('mock-system-id' as unknown as T)
    case 'get_config_list':
        return delay(mock.mockConfigList as unknown as T)

        // ---- 微信渠道配置（仅微信自身设置；task-85 起两个展示开关已移出）----
    case 'get_weixin_config':
        return delay({
            enabled: mockWeixinConfig.enabled,
            configured: mockWeixinConfig.enabled,
        } as unknown as T)
    case 'update_weixin_config': {
        // 只接受布尔值：缺字段 / 非布尔不覆盖既有值（与后端 Option<bool> 语义一致）
        const config = (args?.config || {}) as Record<string, unknown>
        if (typeof config.enabled === 'boolean') mockWeixinConfig.enabled = config.enabled
        return delay(true as unknown as T)
    }
    // ---- 通用「消息展示」配置（task-85：对所有渠道生效，独立 get/save 命令）----
    case 'get_channel_display_config':
        return delay({
            showThinkingSummary: mockChannelDisplayConfig.showThinkingSummary,
            showToolProgress: mockChannelDisplayConfig.showToolProgress,
        } as unknown as T)
    case 'update_channel_display_config': {
        // 同样只接受布尔值：缺字段 / 非布尔不覆盖既有值（对齐后端 Option<bool> + serde(default)）
        const config = (args?.config || {}) as Record<string, unknown>
        if (typeof config.showThinkingSummary === 'boolean') mockChannelDisplayConfig.showThinkingSummary = config.showThinkingSummary
        if (typeof config.showToolProgress === 'boolean') mockChannelDisplayConfig.showToolProgress = config.showToolProgress
        return delay(true as unknown as T)
    }
    case 'update_system_config': {
        // 按 key upsert 到 mockConfigList，保证再次读取时拿到更新后的值
        const cfg = (args?.config || {}) as Record<string, unknown>
        for (const [key, val] of Object.entries(cfg)) {
            if (val === undefined || val === null) continue
            const item = mock.mockConfigList.find((c) => c.configKey === key)
            if (item) item.configValue = String(val)
            else mock.mockConfigList.push({ id: uid('cfg'), configKey: key, configValue: String(val) })
        }
        return delay(true as unknown as T)
    }
    case 'update_model_config': {
        // 本地高档模型列表写入 mockConfigList（掩码语义与后端一致：apiKey 清空 + apiKeySet 标记）
        const list = (args?.localModelHighList || null) as Record<string, unknown>[] | null
        if (Array.isArray(list)) {
            const nextKey = list.length ? ('localModelHighList') : 'localModelHighList'
            const value = JSON.stringify(
                list.map((it) => ({
                    ...it,
                    apiKey: '',
                    apiKeySet: Boolean(it?.apiKeyConfigured) || Boolean(it?.apiKey),
                }))
            )
            const item = mock.mockConfigList.find((c) => c.configKey === nextKey)
            if (item) item.configValue = value
            else mock.mockConfigList.push({ id: uid('cfg'), configKey: nextKey, configValue: value })
        } else if (args?.useRemoteModel !== undefined) {
            const item = mock.mockConfigList.find((c) => c.configKey === 'useRemoteModel')
            if (item) item.configValue = args.useRemoteModel ? 'true' : 'false'
            else mock.mockConfigList.push({ id: uid('cfg'), configKey: 'useRemoteModel', configValue: args.useRemoteModel ? 'true' : 'false' })
        }
        return delay(true as unknown as T)
    }
    case 'test_local_model':
        return delay({
            success: true,
            latencyMs: 120,
            message: '服务端返回 8 个可用模型',
        } as unknown as T)
    case 'update_quest_model':
        return delay(true as unknown as T)
    case 'update_embedding_config': {
        // 嵌入模型配置写入 mockConfigList（apiKey 与后端一致：落库后读取按 ****** 掩码回显）
        const cfg = (args?.config || {}) as Record<string, unknown>
        const keyMapping: Record<string, string> = {
            vendor: 'embeddingVendor',
            modelCode: 'embeddingModelCode',
            modelUrl: 'embeddingModelUrl',
        }
        for (const [field, configKey] of Object.entries(keyMapping)) {
            const val = cfg[field]
            if (val === undefined || val === null) continue
            const item = mock.mockConfigList.find((c) => c.configKey === configKey)
            if (item) item.configValue = String(val)
            else mock.mockConfigList.push({ id: uid('cfg'), configKey, configValue: String(val) })
        }
        if (typeof cfg.apiKey === 'string' && cfg.apiKey.trim()) {
            const item = mock.mockConfigList.find((c) => c.configKey === 'embeddingApiKey')
            if (item) item.configValue = '******'
            else mock.mockConfigList.push({ id: uid('cfg'), configKey: 'embeddingApiKey', configValue: '******' })
        }
        return delay((args?.config || {}) as unknown as T)
    }
    case 'get_chat_models':
        return delay(mock.mockChatModels as unknown as T)
    case 'get_embedding_vendors':
        return delay(mock.mockEmbeddingVendors as unknown as T)
    case 'get_embedding_models':
        return delay(mock.mockEmbeddingModels as unknown as T)
    case 'test_embedding_config':
        return delay({
            success: true,
            latencyMs: 260,
            message: '嵌入成功，返回 1024 维向量',
        } as unknown as T)

        // ---- 积分中心（配额 / 消耗记录 / 签到） ----
    case 'get_credits_quota':
        return delay({
            membership: { level: 'vip', levelName: 'VIP', tokenQuota: 50000, startedAt: '2026-04-01T00:00:00+08:00', expiredAt: '2026-05-01T00:00:00+08:00', isActive: true },
            today: { totalRequests: 12, totalTokens: 34500, totalPoints: 123.5, estimatedCost: 0.06 },
            period: { totalRequests: 210, totalTokens: 989900, totalPoints: 9991.0, estimatedCost: 4.99 },
            usedTokens: 989900,
            usedPoints: 9991.0,
            remainingTokens: 40009.0,
            usagePercent: 20,
            remainingDays: 12,
        } as unknown as T)
    case 'get_credits_history':
        return delay({
            items: [
                { id: uid('rec'), modelId: 'gpt-x', modelName: 'GPT-X', requestType: 'chat', productCode: 'axiom-agent', productVersion: '1.9.2', promptTokens: 1200, completionTokens: 2300, cachedTokens: 600, totalTokens: 3500, points: 12.5, estimatedCost: 0.01, latencyMs: 1230, createdAt: new Date().toISOString().replace('T', ' ').slice(0, 19) },
                { id: uid('rec'), modelId: 'embed-y', modelName: 'Embed-Y', requestType: 'embedding', productCode: 'axiom-agent', productVersion: '1.9.2', promptTokens: null, completionTokens: null, cachedTokens: null, totalTokens: 1024, points: 0.5, estimatedCost: 0.0005, latencyMs: 120, createdAt: new Date(Date.now() - 3600_000).toISOString().replace('T', ' ').slice(0, 19) },
                { id: uid('rec'), modelId: 'stt-z', modelName: 'STT-Z', requestType: 'stt', productCode: 'axiom-agent', productVersion: '1.9.2', promptTokens: null, completionTokens: null, cachedTokens: null, totalTokens: 800, points: 2.0, estimatedCost: 0.001, latencyMs: 3200, createdAt: new Date(Date.now() - 7200_000).toISOString().replace('T', ' ').slice(0, 19) },
            ],
            total: 3,
        } as unknown as T)
    case 'get_checkin_status':
        return delay({
            todayCheckedIn: false,
            continuousDays: 4,
            totalPoints: 260.0,
            totalDays: 12,
            todayRewardPoints: 20,
            nextRuleMinDays: 7,
            nextRulePoints: 50,
            rules: [
                { minContinuousDays: 1, rewardPoints: 10 },
                { minContinuousDays: 3, rewardPoints: 20 },
                { minContinuousDays: 7, rewardPoints: 50 },
            ],
            recentRecords: [
                { id: uid('ck'), checkinDate: '2026-04-15', continuousDays: 4, points: 20.0, createdAt: '2026-04-15T08:00:00+08:00' },
                { id: uid('ck'), checkinDate: '2026-04-14', continuousDays: 3, points: 20.0, createdAt: '2026-04-14T08:00:00+08:00' },
            ],
        } as unknown as T)
    case 'daily_checkin':
        return delay({ id: uid('ck'), checkinDate: new Date().toISOString().slice(0, 10), continuousDays: 5, points: 20.0, createdAt: new Date().toISOString().replace('T', ' ').slice(0, 19) } as unknown as T)

        // ---- 定时任务 ----
    case 'list_schedule_tasks':
        return delay([] as unknown as T)
    case 'page_schedule_tasks':
        return delay({ records: [], total: 0, page: 1, size: 10 } as unknown as T)
    case 'get_schedule_task_by_id':
        return delay(null as unknown as T)
    case 'create_schedule_task':
        return delay(uid('schedule') as unknown as T)
    case 'update_schedule_task':
        return delay(true as unknown as T)
    case 'delete_schedule_task':
        return delay(true as unknown as T)

        // ---- 服务器运维模式 ----
    case 'ops_group_tree':
        // 未覆盖时返回 null 会让 ServersPage 的 flatGroups 计算属性抛 TypeError（mock 下渲染报错），
        // 这里给一个空分组树（mock 无分组数据）
        return delay([] as unknown as T)
    case 'ops_server_list':
        return delay([] as unknown as T)
    case 'ops_server_export':
        return delay([
            { id: 'mock-srv-1', name: 'web-01', host: '10.20.0.1', port: 22, username: 'ops', authType: 'password', credential: 'mock-pass-1', distro: 'Ubuntu 22.04', tags: '生产,web', location: '北京-A', status: 'online' },
            { id: 'mock-srv-2', name: 'db-01', host: '10.20.0.2', port: 22, username: 'ops', authType: 'private_key', credential: 'mock-key-2', distro: 'CentOS 7', tags: '生产,db', location: '北京-A', status: 'online' },
            { id: 'mock-srv-3', name: 'bf-01', host: '10.20.0.3', port: 50051, username: '-', authType: 'plugin', credential: 'mock-auth-3', distro: 'Linux 堡垒机', tags: '生产,堡垒机', location: '北京-A', status: 'online' },
        ] as unknown as T)
    case 'ops_server_add': {
        const req = (args?.req || {}) as Record<string, unknown>
        // 主机名留空时模拟命令探测回填（以地址作为临时名）
        const name = (req.name as string) || (req.host as string) || 'mock-host'
        return delay({
            id: uid('srv'),
            name,
            host: req.host || '',
            port: req.port || 22,
            username: req.username || '',
            authType: req.authType || 'password',
            distro: '',
            tags: Array.isArray(req.tags) ? (req.tags as string[]).join(',') : '',
            location: req.location || '',
            status: 'offline',
        } as unknown as T)
    }
    case 'ops_server_update': {
        const req = (args?.req || {}) as Record<string, unknown>
        return delay({ ...req, distro: '', tags: '', status: 'offline' } as unknown as T)
    }
    case 'ops_server_import': {
        const items = (args?.items || []) as Array<Record<string, unknown>>
        const valid = items.filter(
            (it) => it.host && it.username && it.credential
        ).length
        return delay(valid as unknown as T)
    }
    case 'ops_server_delete':
        return delay(true as unknown as T)
    case 'ops_server_test_connection':
        return delay({ ok: true, latencyMs: 12, distro: 'Ubuntu 22.04 LTS', hostname: 'mock-host' } as unknown as T)

    // ---- 插件客户端（堡垒机 Linux / Windows 客户端）版本检查与下载 ----
    case 'plugin_client_check':
        return delay({
            available: true,
            version: '1.2.0',
            versionId: 'mock-ver-plug-1',
            packages: [
                { osType: 120, osName: 'Windows x86_64', fileName: 'axiom-agent-client-windows-x86_64.zip' },
                { osType: 130, osName: 'Windows ARM64', fileName: 'axiom-agent-client-windows-arm64.zip' },
                { osType: 310, osName: 'Linux x86', fileName: 'axiom-agent-client-linux-x86.tar.gz' },
                { osType: 320, osName: 'Linux x86_64', fileName: 'axiom-agent-client-linux-x86_64.tar.gz' },
                { osType: 330, osName: 'Linux ARM64', fileName: 'axiom-agent-client-linux-arm64.tar.gz' },
            ],
        } as unknown as T)
    case 'plugin_client_download_url':
        return delay('https://mock.example.com/axiom-agent-client-linux-x86_64.tar.gz' as unknown as T)
    case 'ops_server_refresh': {
        const id = args?.id as string | undefined
        const items = id ? [id] : ['srv-01', 'srv-02']
        return delay(items.map((serverId) => ({ serverId, ok: true })) as unknown as T)
    }
    case 'ops_service_list': {
        const serverId = args?.serverId as string | undefined
        return delay(mockServices.filter((s) => !serverId || s.serverId === serverId) as unknown as T)
    }
    case 'ops_service_set_probe_url': {
        const id = args?.id as string
        const probeUrl = (args?.probeUrl as string | null) || undefined
        const svc = mockServices.find((s) => s.id === id)
        if (svc) svc.probeUrl = probeUrl
        return delay(null as unknown as T)
    }
    case 'ops_metric_series': {
        const serverId = (args?.serverId as string) || 'srv-01'
        const points = Array.from({ length: 12 }).map((_, i) => {
            const base = 30 + Math.sin(i / 2) * 14
            const d = new Date(Date.now() - (11 - i) * 5 * 60_000)
            const pad = (n: number) => String(n).padStart(2, '0')
            return {
                id: `mock-metric-${i}`,
                serverId,
                cpu: Math.round(base + (i % 3) * 4),
                memory: Math.round(50 + Math.cos(i / 3) * 12 + (i % 2) * 3),
                disk: 62,
                netIn: Math.round(15 + Math.sin(i / 1.5) * 22),
                netOut: Math.round(10 + Math.cos(i / 2) * 8),
                diskRead: Math.round(120 + Math.sin(i / 2) * 80),
                diskWrite: Math.round(60 + Math.cos(i / 2.5) * 40),
                netLatency: Math.round((20 + Math.sin(i / 3) * 6) * 10) / 10,
                netLoss: 0,
                loadAvg: '0.42, 0.58, 0.71',
                createTime: `${d.getUTCFullYear()}-${pad(d.getUTCMonth() + 1)}-${pad(d.getUTCDate())} ${pad(d.getUTCHours())}:${pad(d.getUTCMinutes())}:${pad(d.getUTCSeconds())}`,
            }
        })
        return delay(points as unknown as T)
    }
    case 'ops_metric_latest':
        return delay([] as unknown as T)
    case 'ops_overview_trends':
        return delay({
            servers: [5, 5, 5, 6, 6, 6, 7, 7, 6, 6, 6, 6],
            datasources: [2, 2, 3, 3, 3, 4, 4, 4, 5, 5, 5, 5],
            alerts: [1, 2, 1, 3, 2, 4, 3, 5, 4, 3, 4, 5],
            reports: [2, 3, 2, 4, 3, 3, 5, 4, 5, 4, 5, 6],
            findings: [3, 4, 3, 5, 4, 6, 5, 6, 5, 4, 5, 4],
            onlineBucketSeconds: 300,
            eventBucketSeconds: 7200,
        } as unknown as T)
    case 'ops_obs_source_list': {
        const kind = String(args?.kind ?? '').trim().toLowerCase()
        const list = mockObsSources.filter((s) => !kind || s.kind === kind).map(mockObsVoOf)
        return delay(list as unknown as T)
    }
    case 'ops_obs_source_save':
        return delay(mockObsSave(args) as unknown as T)
    case 'ops_obs_source_delete': {
        const index = mockObsSources.findIndex((s) => s.id === Number(args?.id))
        if (index < 0) throw new Error('可观测数据源不存在')
        mockObsSources.splice(index, 1)
        return delay(null as unknown as T)
    }
    case 'ops_obs_source_test': {
        const source = mockObsSources.find((s) => s.id === Number(args?.id))
        if (!source) throw new Error('可观测数据源不存在')
        // 地址为空按失败返回（与后端一致：就地展示原因，而不是抛异常）
        if (!source.baseUrl.trim()) {
            return delay({
                ok: false,
                message: `${source.kind === 'trace' ? '链路源' : '指标源'} ${source.code} 未填写地址`,
                latencyMs: 0,
                statusCode: 0,
                authScheme: '',
            } as unknown as T)
        }
        return delay({
            ok: true,
            message: '连接成功（mock）：耗时 42ms，返回 3 条序列',
            latencyMs: 42,
            statusCode: 200,
            seriesCount: source.kind === 'metric' ? 3 : undefined,
            authScheme: source.token ? 'Bearer' : '',
        } as unknown as T)
    }
    case 'ops_metric_tags_refresh': {
        // code 必填（前端按行传该行编码）；解析语义与 ops_metric_query 一致（未知编码列出可用编码）
        mockResolveObsSource('metric', args?.code)
        return delay({
            refreshedAt: mockObsTimestamp(),
            totalLabels: mockObsLabels().length,
            labels: mockObsLabels(),
        } as unknown as T)
    }
    case 'ops_metric_tags':
        // 与真实命令同语义：code 指定源（缺省 = 默认指标源）；未知编码 / 无源 / 无地址 → 抛后端同款文案。
        // refresh 仅决定是否强制重发现，mock 两种情况都回同一份标签
        mockResolveObsSource('metric', args?.code)
        // 全量返回，不做截断：totalLabels / totalValues 与实际条数一致
        return delay({
            refreshedAt: '2026-10-20 16:30:00',
            totalLabels: mockObsLabels().length,
            labels: mockObsLabels(),
        } as unknown as T)
    case 'ops_trace_search': {
        // code 是顶层可选参数（缺省 = 默认链路源）；标准 Jaeger 响应形状：{ data: [ { traceID, spans, processes } ] }
        const req = (args?.req ?? {}) as Record<string, unknown>
        const s = mockResolveObsSource('trace', args?.code)
        // 与后端同序同文案：先解析源（未知编码/无源先报错），再要求 traceId 或 service
        if (!String(req.traceId ?? '').trim() && !String(req.service ?? '').trim()) {
            throw new Error('标准 Jaeger 查询需要服务名（service）')
        }
        // state=success 后端**显式拒绝**（Jaeger 的 tags 只能正向过滤，没有服务端「非 error」语义，
        // 发 tags={"error":"false"} 对正常链路只会返回空列表）。mock 必须同文案同行为，否则
        // 「success 看起来还能用」= mock 与后端漂移。文案逐字来源：
        // src-tauri/src/commands/ops/server_commands.rs:871-878（task-56，真例 Jaeger v1.76.0 实测）
        const state = String(req.state ?? 'all').trim().toLowerCase()
        if (state === 'success') {
            throw new Error(
                '状态过滤 state=success 不受支持：Jaeger 只能按标签正向过滤，无法筛选「未标记失败」的链路；' +
                    '正常链路通常不带 error 标签，发 tags={"error":"false"} 只会返回空列表。' +
                    '请改用 state=error 只看失败，或省略 state 查全部。'
            )
        }
        // error → 只见失败样本；all/缺省/未知 → 正常样本。样本不再无条件带 error=false 标签
        // （那正是「success 能用」的误导来源）
        const spans =
            state === 'error'
                ? [
                      {
                          operationName: 'POST /api/v1/orders',
                          duration: 1_320_000,
                          startTime: (Date.now() - 60_000) * 1000,
                          tags: [{ key: 'error', type: 'bool', value: true }],
                      },
                  ]
                : [
                      {
                          operationName: 'GET /api/v1/orders',
                          duration: 486_000,
                          startTime: (Date.now() - 60_000) * 1000,
                          tags: [],
                      },
                  ]
        return delay({
            raw: JSON.stringify({
                data: [
                    {
                        traceID: 'mock-trace-0001',
                        spans,
                        processes: { 'p1': { serviceName: 'order-service' } },
                    },
                ],
            }),
            truncated: false,
            elapsedMs: 230,
            authScheme: s.authScheme === 'bearer' ? 'Bearer' : '',
            requestUrl: `mock://trace/search?code=${s.code}`,
        } as unknown as T)
    }
    case 'ops_trace_services': {
        // code 指定链路源（缺省 = 默认链路源），与 ops_trace_search 同一解析语义
        const s = mockResolveObsSource('trace', args?.code)
        return delay({
            services: ['order-service', 'user-service', 'gateway'],
            supported: true,
            elapsedMs: 120,
            authScheme: s.authScheme === 'bearer' ? 'Bearer' : '',
            requestUrl: `mock://trace/services?code=${s.code}`,
        } as unknown as T)
    }
    case 'ops_metric_probe':
        return delay({
            statusCode: 200,
            elapsedMs: 42,
            authScheme: 'Bearer',
            body: JSON.stringify({
                message: 'success',
                code: 0,
                data: [{ metric: {}, values: [[1792414601.131, '1'], [1792414901.131, '1']] }],
            }),
            truncated: false,
        } as unknown as T)
    case 'ops_obs_source_test_batch':
        return delay(((args?.items as Array<{ kind?: string }> | undefined) ?? []).map((it, index) => ({
            index,
            kind: it?.kind ?? 'metrics',
            ok: true,
            message: '连接成功（mock）：耗时 42ms，返回 3 条序列',
            elapsedMs: 42,
            statusCode: 200,
            seriesCount: it?.kind === 'tracing' ? undefined : 3,
            authScheme: it?.kind === 'tracing' ? 'Bearer' : '',
        })) as unknown as T)
    case 'ops_metric_query': {
        // code 指定指标源（缺省 = 默认指标源，控制台行为不变）；未知编码报错并列出可用编码
        const s = mockResolveObsSource('metric', args?.code)
        return delay([{
            labels: [['job', 'node-exporter'], ['instance', '10.0.0.1:9100'], ['source', s.code]],
            points: [[Date.now() - 60_000, 0.42], [Date.now(), 0.45]],
        }, {
            labels: [['job', 'node-exporter'], ['instance', '10.0.0.2:9100'], ['source', s.code]],
            points: [[Date.now() - 60_000, 0.87], [Date.now(), 0.9]],
        }] as unknown as T)
    }
    case 'ops_alert_list': {
        const now = Date.now()
        const pad = (n: number) => String(n).padStart(2, '0')
        const fmt = (ms: number) => {
            const d = new Date(ms)
            return `${d.getUTCFullYear()}-${pad(d.getUTCMonth() + 1)}-${pad(d.getUTCDate())} ${pad(d.getUTCHours())}:${pad(d.getUTCMinutes())}:${pad(d.getUTCSeconds())}`
        }
        const items = [
            { id: 'mock-alert-1', serverId: 'srv-02', level: 'critical', message: '内存使用率 91% 超过阈值 85%', resolved: 0, analyzeStatus: 'pending', updateTime: fmt(now - 600_000) },
            { id: 'mock-alert-2', serverId: 'srv-06', level: 'warning', message: '磁盘使用率 88% 超过阈值 85%', resolved: 0, analyzeStatus: 'pending', updateTime: fmt(now - 1800_000) },
            // 数据库告警：server_id 即 datasource_id
            { id: 'mock-alert-3', serverId: 'ds-01', level: 'critical', message: '数据库连接使用率 96% 超过阈值 90%', resolved: 0, analyzeStatus: 'done', analysis: '连接数接近上限，慢查询堆积导致连接未及时释放，建议扩容 max_connections 并排查慢 SQL。', updateTime: fmt(now - 900_000) },
        ]
            .filter((a) => !args?.serverId || a.serverId === args.serverId)
        // 后端 limit 语义：只返回前 N 条未恢复
        return delay((args?.limit ? items.slice(0, args.limit as number) : items) as unknown as T)
    }
    case 'ops_alert_stats':
        return delay({ total: 2, done: 0 } as unknown as T)
    case 'datasource_list':
        return delay([
            {
                id: 'ds-01',
                name: '订单库 MySQL',
                dbType: 'mysql',
                host: '10.0.0.21',
                port: 3306,
                database: 'orders',
                username: 'ops_read',
                authType: 'password',
                sslMode: 'preferred',
                driverParams: '{}',
                tags: '核心,生产',
                location: '机房A',
                status: 'online',
                lastConnectedAt: mockUtcTime(Date.now() - 300_000),
                groupId: '',
                createTime: mockUtcTime(Date.now() - 86400_000 * 30),
                updateTime: mockUtcTime(Date.now() - 300_000),
            },
        ] as unknown as T)
    case 'datasource_metric_latest':
        return delay([] as unknown as T)
    case 'ops_agent_ensure':
        return delay({ id: 'ops-assistant', name: '运维助手' } as unknown as T)
    case 'ops_chat_session_list':
        // 读内存会话表（种子 + 运行期新建/归档/改名都反映在这里）
        return delay(mockChatSessions.map(mockChatSessionVo) as unknown as T)
    case 'ops_chat_session_create': {
        const now = mockUtcTime(Date.now())
        const row: MockChatSessionRow = {
            id: uid('ops-session'),
            title: String(args?.title ?? '').trim() || '新会话',
            serverIds: (args?.serverIds as string[]) || [],
            datasourceIds: (args?.datasourceIds as string[]) || [],
            sessionKind: 'normal',
            active: false,
            archived: false,
            createTime: now,
            updateTime: now,
        }
        mockChatSessions.unshift(row)
        return delay(mockChatSessionVo(row) as unknown as T)
    }
    case 'ops_chat_session_delete': {
        const index = mockChatSessions.findIndex((s) => s.id === String(args?.id ?? ''))
        if (index >= 0) mockChatSessions.splice(index, 1)
        return delay(true as unknown as T)
    }
    case 'delete_chat_messages':
        return delay(true as unknown as T)
    case 'ops_chat_session_archive': {
        const row = mockChatSessions.find((s) => s.id === String(args?.id ?? ''))
        if (row) {
            // 激活中的渠道会话不可归档（后端 task-68：`ops_chat_session_archive` 返回 code 400，
            // 解包后即 Error.message）——文案逐字对齐后端。
            if (row.active && row.sessionKind === 'channel') {
                throw new Error('激活中的渠道会话不能归档；如需开启新会话，请在渠道内发送 /新会话')
            }
            row.archived = (args?.archived as boolean) ?? false
            row.updateTime = mockUtcTime(Date.now())
            return delay(mockChatSessionVo(row) as unknown as T)
        }
        throw new Error('未找到资源: 运维会话不存在')
    }
    case 'ops_chat_session_bind_servers': {
        const row = mockChatSessions.find((s) => s.id === String(args?.id ?? ''))
        if (row) {
            row.serverIds = (args?.serverIds as string[]) || []
            row.datasourceIds = (args?.datasourceIds as string[]) || []
            row.updateTime = mockUtcTime(Date.now())
            return delay(mockChatSessionVo(row) as unknown as T)
        }
        throw new Error('未找到资源: 运维会话不存在')
    }
    case 'ops_chat_session_rename': {
        // 逐字文案与后端 `chat_commands.rs` 一致（含 `AppError` Display 前缀）：
        // :177 空/纯空白 → 「参数校验失败: 会话标题不能为空」；:182 超长 →
        // 「参数校验失败: 会话标题过长：最多 60 个字符，当前 {len} 个」（{len} 按码点计，与 chars().count() 一致）；
        // :204 不存在 → 「未找到资源: 运维会话不存在」。成功则**真改**内存表里的标题（不回显假值）。
        const raw = String(args?.title ?? '')
        const title = raw.trim()
        if (!title) throw new Error('参数校验失败: 会话标题不能为空')
        const len = [...title].length
        if (len > MOCK_SESSION_TITLE_MAX_CHARS) {
            throw new Error(
                `参数校验失败: 会话标题过长：最多 ${MOCK_SESSION_TITLE_MAX_CHARS} 个字符，当前 ${len} 个`,
            )
        }
        const row = mockChatSessions.find((s) => s.id === String(args?.id ?? ''))
        if (!row) throw new Error('未找到资源: 运维会话不存在')
        row.title = title
        row.updateTime = mockUtcTime(Date.now())
        return delay(mockChatSessionVo(row) as unknown as T)
    }
    case 'ops_chat_session_search': {
        const kw = String(args?.keyword ?? '').trim().toLowerCase()
        const hit = kw ? mockChatSessions.filter((s) => s.title.toLowerCase().includes(kw)) : mockChatSessions
        return delay(hit.map(mockChatSessionVo) as unknown as T)
    }
    case 'ops_chat_session_export':
        return delay('# 新会话\n\n> 消息记录请于应用内查看\n' as unknown as T)
    case 'ops_chat_send':
        return delay(null as unknown as T)
    case 'ops_get_exec_output':
        return delay({
            executorId: args?.executorId || '',
            status: 'completed',
            output: '',
            exitCode: 0,
        } as unknown as T)
    case 'ops_audit_list': {
        const { mockAuditLogs } = await import('@/views/ops/mock')
        const filter = (args?.filter || {}) as {
            keyword?: string
            risk?: string
            status?: string
            serverId?: string
            targetType?: string
            page?: number
            size?: number
        }
        const k = (filter.keyword || '').trim().toLowerCase()
        const matched = mockAuditLogs
            .filter(
                (l) =>
                    !filter.targetType ||
            filter.targetType === 'all' ||
            (l.targetType || 'server') === filter.targetType
            )
            .filter(
                (l) =>
                    !k ||
            l.command.toLowerCase().includes(k) ||
            l.explanation.toLowerCase().includes(k) ||
            l.server.toLowerCase().includes(k)
            )
            .filter((l) => !filter.risk || l.risk === filter.risk)
            .filter((l) => !filter.status || l.status === filter.status)
            .filter(
                (l) =>
                    !filter.serverId ||
            l.server.toLowerCase().includes(String(filter.serverId).toLowerCase())
            )
            .map((l) => ({
                id: l.id,
                sessionId: null,
                serverId: l.targetType === 'local' ? 'local' : filter.serverId || 'srv-mock',
                serverName: l.server,
                operator: 'agent',
                intent: l.explanation,
                explanation: l.explanation,
                command: l.command,
                risk: l.risk,
                status: l.status,
                output: l.output ?? null,
                exitCode: l.exitCode ?? null,
                duration: l.duration,
                confirmedBy: l.execStrategy === 'confirm' ? 'user' : l.execStrategy === 'auto' ? 'auto' : null,
                createTime: mockUtcTime(l.ts),
                updateTime: mockUtcTime(l.ts),
            }))
        const page = filter.page || 1
        const size = filter.size || 20
        return delay({
            records: matched.slice((page - 1) * size, page * size),
            total: matched.length,
        } as unknown as T)
    }
    case 'ops_backup_list': {
        const { mockBackupEntries } = await import('@/views/ops/mock')
        const items = mockBackupEntries
            .filter((e) => !args?.serverId || e.serverId === args.serverId)
            .filter((e) => !args?.filePath || e.filePath.includes(String(args.filePath)))
            .map((e) => ({
                fileUuid: e.id,
                serverId: e.serverId,
                serverName: e.server,
                filePath: e.filePath,
                changeType: e.changeType,
                modifyCount: e.modifyCount,
                firstBackupTime: mockUtcTime(e.lastBackupTime),
                lastBackupTime: mockUtcTime(e.lastBackupTime),
            }))
        return delay(items as unknown as T)
    }
    case 'ops_backup_content': {
        const { mockBackupEntries } = await import('@/views/ops/mock')
        const e = mockBackupEntries.find((x) => x.id === args?.fileUuid)
        return delay((e?.content || '') as unknown as T)
    }
    case 'ops_backup_restore':
        return delay(true as unknown as T)
    case 'ops_gateway_status':
        return delay({
            onlineServers: 2,
            totalServers: 3,
            lastSampleTime: mockUtcTime(Date.now()),
        } as unknown as T)

        // ---- 知识图谱 ----
    case 'ops_kg_graph': {
        // 前端 mock → 后端 KgGraph 格式（properties → attributes）
        const nodes = mockKnowledgeGraph.nodes.map((n) => ({
            id: n.id,
            label: n.label,
            description: n.description,
            type: n.type,
            attributes: n.properties?.reduce(
                (acc, p) => { acc[p.key] = p.value; return acc },
                {} as Record<string, unknown>,
            ),
            createTime: mockUtcTime(Date.now() - Math.random() * 86400000),
            updateTime: mockUtcTime(Date.now()),
        }))
        const edges = mockKnowledgeGraph.edges.map((e, i) => ({
            id: `edge-${i}`,
            source: e.source,
            target: e.target,
            label: e.label ?? e.type,
        }))
        return delay({ nodes, edges } as unknown as T)
    }
    case 'ops_kg_node_detail': {
        const id = args?.id as string
        const node = mockKnowledgeGraph.nodes.find((n) => n.id === id)
        if (!node) return delay(null as unknown as T)
        const neighbors = mockKnowledgeGraph.edges
            .filter((e) => e.source === id || e.target === id)
            .map((e) => {
                const otherId = e.source === id ? e.target : e.source
                const other = mockKnowledgeGraph.nodes.find((n) => n.id === otherId)
                return other
                    ? {
                        node: {
                            id: other.id,
                            label: other.label,
                            description: other.description,
                            type: other.type,
                            attributes: other.properties?.reduce(
                                (acc, p) => { acc[p.key] = p.value; return acc },
                                {} as Record<string, unknown>,
                            ),
                        },
                        relationLabel: e.label ?? e.type,
                        direction: e.source === id ? 'outgoing' : 'incoming',
                    }
                    : null
            })
            .filter(Boolean)
        return delay({
            node: {
                id: node.id,
                label: node.label,
                description: node.description,
                type: node.type,
                attributes: node.properties?.reduce(
                    (acc, p) => { acc[p.key] = p.value; return acc },
                    {} as Record<string, unknown>,
                ),
            },
            content: `${node.description}\n\n这是 ${node.label} 的完整排查记录全文（mock 数据）。`,
            neighbors,
        } as unknown as T)
    }

        // ---- 自动扫描 ----
    case 'ops_scan_rule_list':
        return delay(mockScanRules as unknown as T)
    case 'ops_scan_rule_set_enabled': {
        const rule = mockScanRules.find((r) => r.id === args?.ruleId)
        if (rule) rule.enabled = args?.enabled !== false
        return delay(null as unknown as T)
    }
    case 'ops_scan_task_list':
        return delay(mockScanTasks as unknown as T)
    case 'ops_scan_task_save': {
        const req = (args?.input || {}) as Record<string, unknown> & { id?: string }
        const existing = req.id ? mockScanTasks.find((t) => t.id === req.id) : undefined
        const now = mockUtcTime(Date.now())
        if (existing) {
            Object.assign(existing, req, { updateTime: now })
            return delay(existing as unknown as T)
        }
        const created = {
            id: uid('task'),
            name: (req.name as string) || '',
            serverScope: (req.serverScope as string) || 'all',
            ruleIds: (req.ruleIds as string[]) || [],
            intervalSecs: (req.intervalSecs as number) || 3600,
            enabled: req.enabled !== false,
            createTime: now,
            updateTime: now,
        }
        mockScanTasks.push(created)
        return delay(created as unknown as T)
    }
    case 'ops_scan_task_delete': {
        const idx = mockScanTasks.findIndex((t) => t.id === args?.id)
        if (idx >= 0) mockScanTasks.splice(idx, 1)
        return delay(true as unknown as T)
    }
    case 'ops_scan_task_run': {
        const task = mockScanTasks.find((t) => t.id === args?.id)
        if (task) {
            task.lastRunAt = mockUtcTime(Date.now())
            task.lastStatus = 'running'
        }
        return delay(null as unknown as T)
    }
    case 'ops_finding_list': {
        const req = (args || {}) as {
            serverId?: string
            status?: string
            category?: string
            keyword?: string
            database?: boolean
            page?: number
            pageSize?: number
        }
        const kw = (req.keyword || '').trim().toLowerCase()
        const matched = mockFindings
            .filter((f) => !req.serverId || f.serverId === req.serverId)
            .filter((f) => !req.status || f.status === req.status)
            .filter((f) => !req.category || f.category === req.category)
            .filter(
                (f) =>
                    req.database === undefined ||
                    req.database === null ||
                    f.ruleId.startsWith('db_') === req.database
            )
            .filter(
                (f) =>
                    !kw ||
                    f.title.toLowerCase().includes(kw) ||
                    (f.detail || '').toLowerCase().includes(kw)
            )
        const page = req.page || 1
        const pageSize = req.pageSize || 10
        return delay({
            total: matched.length,
            list: matched.slice((page - 1) * pageSize, page * pageSize),
        } as unknown as T)
    }
    case 'ops_finding_update_status': {
        const f = mockFindings.find((x) => x.id === args?.id)
        if (f) {
            f.status = args?.status as typeof f.status
            if (f.status === 'resolved') f.resolvedAt = mockUtcTime(Date.now())
        }
        return delay(null as unknown as T)
    }
    case 'ops_finding_batch_update_status': {
        const req = (args || {}) as { serverId?: string; category?: string; keyword?: string; database?: boolean; status?: string }
        const kw = (req.keyword || '').trim().toLowerCase()
        let updated = 0
        for (const f of mockFindings) {
            if (f.status !== 'open') continue
            if (req.serverId && f.serverId !== req.serverId) continue
            if (req.category && f.category !== req.category) continue
            if (req.database !== undefined && req.database !== null && f.ruleId.startsWith('db_') !== req.database) continue
            if (kw && !f.title.toLowerCase().includes(kw) && !(f.detail || '').toLowerCase().includes(kw)) continue
            f.status = (req.status || 'ignored') as typeof f.status
            if (f.status === 'resolved') f.resolvedAt = mockUtcTime(Date.now())
            updated++
        }
        return delay(updated as unknown as T)
    }

        // ---- 技能本地导入 ----
    case 'import_local_skill':
        return delay({ imported: ['Mock技能'], skipped: [] } as unknown as T)

        // ---- 反馈会话 ----
    case 'feedback_unread_count':
        return delay(0 as unknown as T)
    case 'feedback_messages': {
        const page = Math.max(1, Number(args?.page || 1))
        const size = Math.min(50, Math.max(1, Number(args?.pageSize || 20)))
        const start = Math.max(0, mockFeedbackMessages.length - page * size)
        const items = mockFeedbackMessages.slice(start, start + size)
        return delay({ items, total: mockFeedbackMessages.length, hasMore: start > 0 } as unknown as T)
    }
    case 'feedback_send_message': {
        const content = String(args?.content || '')
        const images = Array.isArray(args?.images) ? (args?.images as string[]) : []
        const saved = { id: uid('fb'), messageType: 0, content, images, createdAt: new Date().toISOString() }
        mockFeedbackMessages.push(saved)
        // 模拟官方自动回复
        mockFeedbackMessages.push({
            id: uid('fb'),
            messageType: 1,
            content: '已收到您的反馈，我们会尽快处理，感谢支持！',
            images: [],
            createdAt: new Date().toISOString(),
        })
        return delay(saved as unknown as T)
    }

    // ---- 应用通知（系统通知弹窗：固定/全部/指定） ----
    case 'notification_unread':
        return delay(mockNotifications as unknown as T)
    case 'notification_mark_read':
        return delay(null as unknown as T)

    // ---- 看板组件 ----
    case 'widget_list':
        return delay([...mockWidgets] as unknown as T)
    case 'widget_get':
        return delay((mockWidgets.find((w) => w.id === args?.id) ?? null) as unknown as T)
    case 'widget_delete': {
        const idx = mockWidgets.findIndex((w) => w.id === args?.id)
        if (idx >= 0) mockWidgets.splice(idx, 1)
        return delay(true as unknown as T)
    }
    case 'widget_rename': {
        const w = mockWidgets.find((item) => item.id === args?.id)
        const name = typeof args?.name === 'string' ? args.name.trim() : ''
        if (w && name) w.name = name
        return delay(true as unknown as T)
    }
    case 'widget_set_pinned': {
        const w = mockWidgets.find((item) => item.id === args?.id)
        if (w) w.pinned = args?.pinned ? 1 : 0
        return delay(true as unknown as T)
    }
    case 'widget_set_geometry':
        return delay(true as unknown as T)
    case 'widget_set_always_on_top': {
        const w = mockWidgets.find((item) => item.id === args?.id)
        if (w) w.alwaysOnTop = args?.alwaysOnTop ? 1 : 0
        return delay(true as unknown as T)
    }
    case 'widget_reorder': {
        const ids = (args?.orderedIds || []) as string[]
        ids.forEach((id, index) => {
            const w = mockWidgets.find((item) => item.id === id)
            if (w) w.sortOrder = index + 1
        })
        return delay(true as unknown as T)
    }
    case 'widget_open_desktop_window':
        return delay(true as unknown as T)
    case 'widget_close_desktop_window':
        return delay(true as unknown as T)
    case 'widget_http_fetch': {
        const req = (args?.req ?? {}) as Record<string, unknown>
        const reqHeaders = (req.headers ?? {}) as Record<string, unknown>
        // ① 方法白名单（后端 `widget.rs:671-673` 逐字；大小写不敏感，缺省 GET）
        const method = String(req.method ?? 'GET').toUpperCase()
        if (method !== 'GET' && method !== 'POST') throw new Error('仅允许 GET / POST 方法')
        // ② 密钥占位符先解析（与后端同序：先替换密钥，再做请求头放行校验）；解析结果只用于校验与
        //    主机判定，假响应的 url 仍用**占位符形式**回显——避免密钥经响应/错误消息回流看板
        const resolvedUrl = typeof req.url === 'string' ? resolveMockSecretPlaceholders(req.url) : ''
        for (const value of Object.values(reqHeaders)) {
            if (typeof value === 'string') resolveMockSecretPlaceholders(value)
        }
        const resolvedBody = typeof req.body === 'string' ? resolveMockSecretPlaceholders(req.body) : undefined
        // ③ 请求头白名单（system_config.widgetHttpHeaderAllowlist）：生效放行集合 =
        // 内置三头（authorization/content-type/accept）∪ 登记名单（追加放行，大小写不敏感）；
        // 解析同后端 parse_header_allowlist（trim + 小写、忽略空行与 `#` 注释行）；
        // 拒绝文案与后端 widget.rs:364（`filter_allowed_headers`）**逐字一致**：分隔符「、」、
// 设置入口路径「设置 → 运维配置 → 看板 → 请求头白名单」、内置三头署名「始终放行」
        const configured = String(
            mock.mockConfigList.find((c) => c.configKey === 'widgetHttpHeaderAllowlist')?.configValue ?? '',
        )
            .split('\n')
            .map((line) => line.trim().toLowerCase())
            .filter((line) => Boolean(line) && !line.startsWith('#'))
        const allowed = new Set(['authorization', 'content-type', 'accept'])
        configured.forEach((name) => allowed.add(name))
        const blocked = Object.keys(reqHeaders)
            .filter((name) => !allowed.has(name.toLowerCase()))
            .sort()
        if (blocked.length) {
            throw new Error(
                `看板 HTTP 请求头未放行：${blocked.join('、')}（请在 设置 → 运维配置 → 看板 → 请求头白名单 中追加登记，每行一个头名，大小写不敏感；authorization / content-type / accept 始终放行）`,
            )
        }
        // ④ 请求体大小：以密钥替换后的为准（后端 `widget.rs:717-719` 逐字）
        if (resolvedBody !== undefined && new TextEncoder().encode(resolvedBody).length > 64 * 1024) {
            throw new Error('请求体超过 64KB 上限')
        }
        // ⑤ 超时夹取（后端 `widget.rs:722` `unwrap_or(10_000).clamp(100, 10_000)`）：
        //    mock 只夹取值并回显在假响应里（便于联调核对），**不会真的超时**（无真实网络）
        const timeoutMs = Math.min(
            Math.max(typeof req.timeoutMs === 'number' ? req.timeoutMs : 10_000, 100),
            10_000,
        )
        // ⑥ 目标校验：主机**不做任何白名单校验**（后端 task-41 删除域名白名单后两边一致）；
        //    仅 http/https（`widget.rs:471`）；「允许访问内网地址」显式 false 时拒内网/保留地址
        //    字面量（`widget.rs:503`，mock 无 DNS 故只判字面量）
        const parsedTarget = ((): URL => {
            try {
                return new URL(resolvedUrl)
            } catch (e) {
                // 后端同结构：`URL 非法: {解析器错误}`（widget.rs:735）；内层错误文本来自各自解析器
                throw new Error(`URL 非法: ${(e as Error).message}`)
            }
        })()
        if (parsedTarget.protocol !== 'http:' && parsedTarget.protocol !== 'https:') {
            throw new Error('仅允许 http/https 协议')
        }
        // 开关语义同后端（`widget.rs:665-667`）：未配置或非 "false" 都视为开启
        const intranetAllowed =
            String(
                mock.mockConfigList.find((c) => c.configKey === 'widgetHttpAllowIntranet')?.configValue ?? '',
            ) !== 'false'
        if (!intranetAllowed && mockHostIsBlockedLiteral(parsedTarget.hostname)) {
            const displayHost = (() => {
                try {
                    return new URL(String(req.url ?? '')).hostname
                } catch {
                    return '?'
                }
            })()
            throw new Error(
                `禁止访问内网/保留地址（${displayHost} 解析含受限 IP）。如需访问内网服务（如自建监控 / 指标服务），请确认 设置 → 运维配置 → 看板 的「允许访问内网地址」已开启（默认开启）`,
            )
        }
        // Mock：回一段假 JSON（形状对齐真实响应 { status, body }），供看板开发联调
        // （`url` 保持占位符形式；`timeoutMs` 是夹取后的回显，真实响应的 body 是上游原文、无此字段）
        const url = typeof req.url === 'string' ? req.url : ''
        const mockBody = JSON.stringify({
            mock: true,
            url,
            timeoutMs,
            status: 'up',
            value: Math.round(Math.random() * 1000) / 10,
            timestamp: new Date().toISOString(),
        })
        return delay({ status: 200, body: mockBody } as unknown as T)
    }

    // ---- 中间件与应用（15-设计 §5）----
    case 'ops_resource_topology':
    case 'ops_resource_profiles':
    case 'ops_resource_list':
    case 'ops_resource_summary':
    case 'ops_resource_get':
    case 'ops_resource_create':
    case 'ops_resource_update':
    case 'ops_resource_delete':
    case 'ops_resource_set_enabled':
    case 'ops_resource_test':
    case 'ops_resource_discover':
    case 'ops_resource_import':
    case 'ops_resource_metric_trend':
    case 'ops_resource_rules':
    case 'ops_resource_rule_update':
    case 'ops_resource_rule_reset':
    case 'ops_resource_collect_logs':
    case 'ops_resource_alerts':
    case 'ops_resource_chat_context':
    case 'ops_resource_dependency_add':
    case 'ops_resource_dependency_remove':
    case 'ops_resource_collect_all':
    case 'ops_server_resources':
        return delay(handleResourceMock(command, args) as T)

    // ---- 兜底 ----
    default:

        console.warn('[Mock] 未处理的命令:', command)
        return delay(null as unknown as T)
    }
}

/**
 * Mock 版 invokeRaw，返回完整的 Res<T> 结构
 */
export async function handleMockRaw<T = unknown>(
    command: string,
    args?: Record<string, unknown>
): Promise<{ code: number; msg: string; data: T | null }> {
    const data = await handleMockCommand<T>(command, args)
    return { code: 200, msg: 'success', data }
}
