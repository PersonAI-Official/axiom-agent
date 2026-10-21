<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted } from 'vue'
import { useRouter } from 'vue-router'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { useOpsNavStore, type OpsPage } from '../stores/nav'
import { useOpsChatStore } from '../stores/chat'
import { useStartSession } from '../composables/useStartSession'
import {
    Server as ServerIcon,
    Search,
    TriangleAlert,
    Activity,
    ArrowUpRight,
    CircleAlert,
    Info,
    Terminal,
    FileBarChart,
    ShieldAlert,
    Database,
    Copy,
    Check,
} from 'lucide-vue-next'
import PageHeader from '../components/PageHeader.vue'
import StatCard from '../components/StatCard.vue'
import Badge from '../components/Badge.vue'
import Drawer from '../components/Drawer.vue'
import Modal from '../components/Modal.vue'
import DbMetricTrends from '../components/DbMetricTrends.vue'
import apiList from '@/api/apiList'
import type opsApi from '@/api/moudels/ops'
import type opsScanApi from '@/api/moudels/opsScan'
import type configApi from '@/api/moudels/config'
import type datasourceApi from '@/api/moudels/datasource'
import type { OpsMetricPoint } from '@/api/moudels/ops'
import { useOpsServersStore, parseMetricTime, toMetricPoint } from '../stores/servers'
import { useOpsDatasourcesStore, toDbTrendPoint, hasDbMetric, type DbMetricTrendPoint, type Datasource } from '../stores/datasources'
import { DB_TYPE_LABELS } from '../datasourceTypes'
import { formatTime } from '../meta'
import type { Alert, AlertAnalyzeStatus, MetricPoint, Server } from '../types'

const $api = apiList as {
    ops: typeof opsApi
    opsScan: typeof opsScanApi
    config: typeof configApi
    datasource: typeof datasourceApi
}

const opsNav = useOpsNavStore()
const servers = useOpsServersStore()
const dsStore = useOpsDatasourcesStore()
const chat = useOpsChatStore()
// 「开始会话」类入口必须新建普通会话再进入对话页（task-83），不能只跳转
const { startNewSession } = useStartSession()
const router = useRouter()
// stats 是 store 的 computed，必须包一层保持响应式，否则初次加载时拿到的是空快照
const s = computed(() => servers.stats)

// 真实数据：告警列表（后端已按 limit=3 限定为最近 3 条未恢复，避免全量拉取卡顿）
const alerts = ref<Alert[]>([])
// 最近告警：仪表盘仅展示最多 3 条，其余通过“查看全部告警”查看
const recentAlerts = computed(() => alerts.value.slice(0, 3))

// 统计卡：告警分析报告数 / 危险扫描隐患数（按状态计数）
const reportCount = ref(0)
const findingOpen = ref(0)
const findingResolved = ref(0)
const findingIgnored = ref(0)
const findingTotal = computed(() => findingOpen.value + findingResolved.value + findingIgnored.value)
// 未恢复告警统计（后端聚合总数/已排查数，与 limit 后的列表解耦）
const alertStats = ref<{ total: number; done: number }>({ total: 0, done: 0 })
const alertUndone = computed(() => alertStats.value.total - alertStats.value.done)

// 运维配置中的资源阈值（默认与后端 init.sql 种子一致）：超过则标红
const thresholds = ref({ cpu: 90, memory: 85, disk: 85, conn: 85, bandwidth: 85 })
// 数据源水位阈值（默认与后端 system_config 种子一致，§3.5）
const dbThresholds = ref({ connPctCritical: 90, connPctWarning: 75, threadsRunning: 50, slowQueries: 10 })
// 数据源未恢复告警数（统计卡）
const dsAlertUnresolved = ref(0)

async function loadThresholds() {
    const list = await $api.config.getConfigList().catch(() => null)
    if (!list || !Array.isArray(list)) return
    const map: Record<string, string> = {}
    list.forEach((item) => {
        map[item.configKey] = item.configValue
    })
    thresholds.value = {
        cpu: Number(map['opsAlertCpuThreshold']) || 90,
        memory: Number(map['opsAlertMemoryThreshold']) || 85,
        disk: Number(map['opsAlertDiskThreshold']) || 85,
        conn: Number(map['opsAlertConnThreshold']) || 85,
        bandwidth: Number(map['opsAlertBandwidthThreshold']) || 85,
    }
    dbThresholds.value = {
        connPctCritical: Number(map['opsDbConnPctCritical']) || 90,
        connPctWarning: Number(map['opsDbConnPctWarning']) || 75,
        threadsRunning: Number(map['opsDbThreadsRunningThreshold']) || 50,
        slowQueries: Number(map['opsDbSlowQueryThreshold']) || 10,
    }
}

// 后端 analyze_status 为自由字符串，非法值回退 pending，避免徽标映射失败
function toAlertStatus(v: string | undefined): AlertAnalyzeStatus {
    return v === 'analyzing' || v === 'done' || v === 'failed' || v === 'skipped' ? v : 'pending'
}

function visibleTrend(arr: number[]): number[] | undefined {
    return arr.length && arr.some((v) => v > 0) ? arr : undefined
}

async function loadDashboard() {
    await loadThresholds()
    // 数据源列表与最新水位随仪表盘 60s 定时刷新一并更新
    await dsStore.load().catch(() => {})
    // 真实趋势数据
    const trends = await $api.ops.overviewTrends().catch(() => null)
    if (trends) {
        onlineTrend.value = trends.servers
        dsTrend.value = trends.datasources
        alertTrend.value = trends.alerts
        reportTrend.value = trends.reports
        findingTrend.value = trends.findings
    }
    // 最近告警：后端 LIMIT 3（未恢复、按时间倒序）
    const alertPos = await $api.ops.alertList(undefined, false, 3).catch(() => [])
    // server_id → 名称映射同时覆盖数据源（数据源告警的 server_id 存 datasource_id，§5.3）
    const nameByServerId = new Map(servers.servers.map((srv) => [srv.id, srv.name]))
    dsStore.datasources.forEach((d) => nameByServerId.set(d.id, d.name))
    alerts.value = alertPos.map((a) => ({
        id: a.id,
        ts: parseMetricTime(a.createTime ?? a.updateTime),
        level: a.level,
        server: nameByServerId.get(a.serverId) ?? a.serverId,
        message: a.message,
        analyzeStatus: toAlertStatus(a.analyzeStatus),
        analysis: a.analysis,
    }))

    // 数据源未恢复告警数：全量未恢复告警按 datasource_id 归集（统计卡，独立于 limit=3 的最近告警）
    const allUnresolved = await $api.ops.alertList(undefined, false).catch(() => [] as typeof alertPos)
    const dsIds = new Set(dsStore.datasources.map((d) => d.id))
    dsAlertUnresolved.value = allUnresolved.filter((a) => dsIds.has(a.serverId)).length

    // 统计卡：未恢复告警总数/已排查数（后端聚合，不受列表 limit 影响）
    const stat = await $api.ops.alertStats().catch(() => null)
    alertStats.value = stat ?? { total: 0, done: 0 }

    // 统计卡：告警分析报告数 + 危险扫描隐患数（按状态取总数）
    const reports = await $api.ops.reportList('alert', 1000).catch(() => null)
    reportCount.value = Array.isArray(reports) ? reports.length : 0
    const [openPage, resolvedPage, ignoredPage] = await Promise.all([
        $api.opsScan.findingList({ status: 'open', pageSize: 1 }).catch(() => null),
        $api.opsScan.findingList({ status: 'resolved', pageSize: 1 }).catch(() => null),
        $api.opsScan.findingList({ status: 'ignored', pageSize: 1 }).catch(() => null),
    ])
    findingOpen.value = openPage?.total ?? 0
    findingResolved.value = resolvedPage?.total ?? 0
    findingIgnored.value = ignoredPage?.total ?? 0
}

let refreshTimer: ReturnType<typeof setInterval> | undefined
let unlistenAnalyzed: UnlistenFn | undefined
onMounted(async () => {
    if (!servers.servers.length) {
        await servers.load().catch(() => {})
    }
    await loadDashboard()
    refreshTimer = setInterval(loadDashboard, 60_000)
    // 阶段 5：自动排查完成事件，立即刷新告警分析摘要（60s 定时刷新兜底）
    unlistenAnalyzed = await listen('ops_alert_analyzed', () => {
        loadDashboard().catch(() => {})
    })
})
onUnmounted(() => {
    if (refreshTimer) clearInterval(refreshTimer)
    unlistenAnalyzed?.()
})

// 智能体分析摘要：列表内截断 100 字，完整内容在详情抽屉中查看
const detailAlert = ref<Alert | null>(null)

function analysisSummary(a: Alert): string {
    const text = a.analysis ?? ''
    if (text.length <= 100) return text
    return `${text.slice(0, 100)}…`
}

// 告警详情「对话运维」（task-83）：必须**新建普通会话**再进入对话页，不能只跳转 ——
// 只跳转会落到对话页默认选中的列表首条（后端按 create_time DESC 返回，渠道会话常在首），
// 表现为「打开我的微信」。服务器绑定沿用同类入口口径：带上该告警所属服务器。
async function openChatFromDetail() {
    const serverId = detailAlert.value?.serverId
    detailAlert.value = null
    await startNewSession({ serverIds: serverId ? [serverId] : [] })
}

// 资源趋势弹窗「新建对话」：创建绑定当前服务器的新会话，并进入对话运维页
async function openChatWithServer() {
    const srv = selectedServer.value
    if (!srv) return
    selectedServerId.value = null
    if (!servers.servers.length) {
        await servers.load().catch(() => {})
    }
    await chat.newSession([srv.id], '新会话')
    goto('chat')
}

// 跳转到对应的告警分析处理报告（报表中心 · 告警分析页签，携带告警日期定位当日报告）
function gotoReport() {
    const a = detailAlert.value
    if (!a) return
    const d = new Date(a.ts)
    const date = `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`
    detailAlert.value = null
    router.push({ name: 'ops-reports', query: { type: 'alert', date } })
}

// 真实趋势数据（运维仪表盘统计卡）
const onlineTrend = ref<number[]>([])
const dsTrend = ref<number[]>([])
const alertTrend = ref<number[]>([])
const reportTrend = ref<number[]>([])
const findingTrend = ref<number[]>([])

// ─── 服务器资源行（每个服务器一行展示资源使用，过高红色高亮，点击弹窗堆叠图） ─────
interface ServerMetrics {
    series: MetricPoint[]
    loading: boolean
}

const serverMetricsMap = ref<Map<string, ServerMetrics>>(new Map())

// 资源监控表列排序：点击表头切换，同列再点反转方向
type MetricSortKey =
    | 'name'
    | 'uptime'
    | 'cpu'
    | 'memory'
    | 'memoryTotal'
    | 'disk'
    | 'netIn'
    | 'netOut'
    | 'diskRead'
    | 'diskWrite'
    | 'connections'
    | 'tcpTimeWait'
    | 'cpuCores'
const metricSortKey = ref<MetricSortKey>('cpu')
const metricSortAsc = ref(false)

// 名称 / IP 模糊匹配关键字（大小写不敏感，空串不过滤）
const serverKeyword = ref('')

/** 排序列数值取值（name 走名称/IP 字典序，不经过此函数） */
function metricValue(srv: Server, key: MetricSortKey): number {
    switch (key) {
    case 'uptime': return srv.uptimeSeconds
    case 'cpu': return srv.cpu
    case 'memory': return srv.memory
    case 'memoryTotal': return srv.memoryTotalMb
    case 'disk': return srv.disk
    case 'netIn': return srv.netIn
    case 'netOut': return srv.netOut
    case 'diskRead': return srv.diskRead
    case 'diskWrite': return srv.diskWrite
    case 'connections': return srv.connections
    case 'tcpTimeWait': return srv.tcpTimeWait
    case 'cpuCores': return srv.cpuCores
    case 'name': return 0
    }
}

/** 点击表头：新列默认数值降序 / 名称升序，同列再点反转升降序 */
function toggleMetricSort(key: MetricSortKey) {
    if (metricSortKey.value === key) {
        metricSortAsc.value = !metricSortAsc.value
        return
    }
    metricSortKey.value = key
    metricSortAsc.value = key === 'name'
}

/** 表头排序态样式（活动列高亮 + 方向箭头） */
function thSortClass(key: MetricSortKey): Record<string, boolean> {
    return {
        'th-sort': true,
        'th-sort--active': metricSortKey.value === key,
        'th-sort--asc': metricSortKey.value === key && metricSortAsc.value,
        'th-sort--desc': metricSortKey.value === key && !metricSortAsc.value,
    }
}

const monitorServers = computed(() => {
    const kw = serverKeyword.value.trim().toLowerCase()
    const list = [...servers.servers].filter((s) => {
        if (s.status === 'offline') return false
        if (!kw) return true
        return s.name.toLowerCase().includes(kw) || s.host.toLowerCase().includes(kw)
    })
    const key = metricSortKey.value
    const dir = metricSortAsc.value ? 1 : -1
    list.sort((a, b) => {
        if (key === 'name') {
            const nc = a.name.localeCompare(b.name, 'zh-CN')
            if (nc !== 0) return nc * dir
            return a.host.localeCompare(b.host) * dir
        }
        return (metricValue(a, key) - metricValue(b, key)) * dir
    })
    return list.slice(0, 20)
})

/** 资源指标着色：超过运维配置阈值标红，否则标绿 */
function pctTone(value: number, threshold: number): Record<string, boolean> {
    return { 'val-danger': value >= threshold, 'val-ok': value < threshold }
}

/** 连接数占比 %（最大连接数不可用时返回 null，不参与判定） */
function connPct(srv: Server): number | null {
    if (!srv.maxConns) return null
    return (srv.connections / srv.maxConns) * 100
}

/** 带宽占比 %（网络入/出速率取较大者 / 最大带宽；最大带宽不可用时返回 null） */
function bandwidthPct(srv: Server): number | null {
    if (!srv.maxBandwidth) return null
    return (Math.max(srv.netIn, srv.netOut) / srv.maxBandwidth) * 100
}

/** 连接数列着色：无占比数据（最大连接数不可用）时保持中性 */
function connTone(srv: Server): Record<string, boolean> {
    const pct = connPct(srv)
    if (pct === null) return {}
    return { 'val-danger': pct >= thresholds.value.conn, 'val-ok': pct < thresholds.value.conn }
}

/** 带宽列着色：无占比数据（最大带宽不可用）时保持中性 */
function bandwidthTone(srv: Server): Record<string, boolean> {
    const pct = bandwidthPct(srv)
    if (pct === null) return {}
    return { 'val-danger': pct >= thresholds.value.bandwidth, 'val-ok': pct < thresholds.value.bandwidth }
}

/** 速率（KB/s）人性化展示：超过 1MB/s 时换算 */
function fmtRate(kb: number): string {
    const v = Math.round(kb)
    if (v >= 1024) return `${(v / 1024).toFixed(1)} MB/s`
    return `${v} KB/s`
}

/** 内存总量（MB）人性化展示：超过 1GB 时换算为 GiB */
function fmtMemory(mb: number): string {
    if (!mb) return '-'
    if (mb >= 1024) return `${(mb / 1024).toFixed(2)} GiB`
    return `${Math.round(mb)} MiB`
}

/** 带宽（KB/s → kbps）人性化展示 */
function fmtBandwidth(kb: number): string {
    const kbps = kb * 8
    if (kbps >= 1024) return `${(kbps / 1024).toFixed(1)} Mbps`
    return `${Math.round(kbps)} kbps`
}

function serverIsHigh(srv: Server): boolean {
    return (
        srv.cpu >= thresholds.value.cpu ||
        srv.memory >= thresholds.value.memory ||
        srv.disk >= thresholds.value.disk ||
        (connPct(srv) ?? 0) >= thresholds.value.conn ||
        (bandwidthPct(srv) ?? 0) >= thresholds.value.bandwidth
    )
}

// 选中服务器的堆叠图弹窗
const selectedServerId = ref<string | null>(null)
const selectedMetrics = ref<MetricPoint[]>([])
const selectedLoading = ref(false)

const selectedServer = computed(() =>
    servers.servers.find((s) => s.id === selectedServerId.value) ?? null,
)

async function openServerChart(srv: Server) {
    selectedServerId.value = srv.id
    const cached = serverMetricsMap.value.get(srv.id)
    if (cached?.series.length) {
        selectedMetrics.value = cached.series
        return
    }
    selectedLoading.value = true
    selectedMetrics.value = []
    try {
        const series = await $api.ops.metricSeries(srv.id, 60).catch(() => [] as OpsMetricPoint[])
        const points = series.map(toMetricPoint)
        serverMetricsMap.value.set(srv.id, { series: points, loading: false })
        selectedMetrics.value = points
    } finally {
        selectedLoading.value = false
    }
}

// ─── 复制 IP（资源监控表格行 + 趋势弹窗共用逻辑） ──────────────

/** 表格中已复制 IP 的服务器 id（1.5s 后还原图标） */
const copiedHostId = ref('')
async function copyHostIp(srv: Server) {
    if (!srv.host) return
    try {
        await navigator.clipboard.writeText(srv.host)
        copiedHostId.value = srv.id
        setTimeout(() => {
            if (copiedHostId.value === srv.id) copiedHostId.value = ''
        }, 1500)
    } catch {
        /* ignore */
    }
}

/** 趋势弹窗中已复制 IP 标记 */
const copiedDetailIp = ref(false)
async function copyDetailIp() {
    const host = selectedServer.value?.host
    if (!host) return
    try {
        await navigator.clipboard.writeText(host)
        copiedDetailIp.value = true
        setTimeout(() => (copiedDetailIp.value = false), 1500)
    } catch {
        /* ignore */
    }
}

// ─── 数据源水位监控（datasource_metric_latest；点击行弹近 60 分钟趋势） ─────
const dsStats = computed(() => dsStore.stats)

// 名称 / IP 模糊匹配关键字（大小写不敏感，空串不过滤）
const dsKeyword = ref('')

/** 水位行按连接使用率降序，高的排前面 */
const monitorDatasources = computed(() => {
    const kw = dsKeyword.value.trim().toLowerCase()
    return [...dsStore.datasources]
        .filter((d) => !kw || d.name.toLowerCase().includes(kw) || d.host.toLowerCase().includes(kw))
        .sort((a, b) => b.connUsedPct - a.connUsedPct)
        .slice(0, 20)
})

/** 连接使用率着色：≥ critical 标红，≥ warning 标黄，否则标绿 */
function dsConnTone(pct: number): Record<string, boolean> {
    return {
        'val-danger': pct >= dbThresholds.value.connPctCritical,
        'val-warn': pct >= dbThresholds.value.connPctWarning && pct < dbThresholds.value.connPctCritical,
        'val-ok': pct < dbThresholds.value.connPctWarning,
    }
}

/** SQL 执行线程水位着色：≥ 阈值标黄 */
function dsThreadsTone(v: number): Record<string, boolean> {
    return { 'val-warn': v >= dbThresholds.value.threadsRunning, 'val-ok': v < dbThresholds.value.threadsRunning }
}

/** 慢查询水位着色：≥ 阈值标黄 */
function dsSlowTone(v: number): Record<string, boolean> {
    return { 'val-warn': v >= dbThresholds.value.slowQueries, 'val-ok': v < dbThresholds.value.slowQueries }
}

function dsIsHigh(d: Datasource): boolean {
    return (
        (hasDbMetric(d, 'conn_used_pct') && d.connUsedPct >= dbThresholds.value.connPctCritical) ||
        (hasDbMetric(d, 'threads_running') && d.threadsRunning >= dbThresholds.value.threadsRunning) ||
        (hasDbMetric(d, 'slow_queries') && d.slowQueries >= dbThresholds.value.slowQueries)
    )
}

// 选中数据源的趋势弹窗
const selectedDsId = ref<string | null>(null)
const selectedDsTrends = ref<DbMetricTrendPoint[]>([])
const selectedDsLoading = ref(false)

const selectedDs = computed(() =>
    dsStore.datasources.find((d) => d.id === selectedDsId.value) ?? null,
)

async function openDsChart(id: string) {
    selectedDsId.value = id
    selectedDsLoading.value = true
    selectedDsTrends.value = []
    try {
        const series = await $api.datasource.metricSeries(id, 60).catch(() => [])
        selectedDsTrends.value = series.map(toDbTrendPoint)
    } finally {
        selectedDsLoading.value = false
    }
}

// ─── 堆叠面积图（弹窗详情用） ─────────────────────────────────
const VB_W = 1000
const VB_H = 200

interface StackPoint {
    i: number
    t: string
    cpu: number
    mem: number
    netInRaw: number
    netOutRaw: number
    diskReadRaw: number
    diskWriteRaw: number
    cpuBase: number
    cpuTop: number
    memBase: number
    memTop: number
    netInBase: number
    netInTop: number
    netOutBase: number
    netOutTop: number
    diskRBase: number
    diskRTop: number
    diskWBase: number
    diskWTop: number
}

const stackedData = computed<StackPoint[]>(() => {
    if (!selectedMetrics.value.length) return []
    const netMax = Math.max(1, ...selectedMetrics.value.map((m) => Math.max(m.netIn, m.netOut)))
    const ioMax = Math.max(1, ...selectedMetrics.value.map((m) => Math.max(m.diskRead, m.diskWrite)))
    return selectedMetrics.value.map((m, i) => {
        const cpu = m.cpu
        const mem = m.memory
        const netIn = Math.round((m.netIn / netMax) * 100)
        const netOut = Math.round((m.netOut / netMax) * 100)
        const diskR = Math.round((m.diskRead / ioMax) * 100)
        const diskW = Math.round((m.diskWrite / ioMax) * 100)
        return {
            i,
            t: m.t,
            cpu,
            mem,
            netInRaw: m.netIn,
            netOutRaw: m.netOut,
            diskReadRaw: m.diskRead,
            diskWriteRaw: m.diskWrite,
            cpuBase: 0,
            cpuTop: cpu,
            memBase: cpu,
            memTop: cpu + mem,
            netInBase: cpu + mem,
            netInTop: cpu + mem + netIn,
            netOutBase: cpu + mem + netIn,
            netOutTop: cpu + mem + netIn + netOut,
            diskRBase: cpu + mem + netIn + netOut,
            diskRTop: cpu + mem + netIn + netOut + diskR,
            diskWBase: cpu + mem + netIn + netOut + diskR,
            diskWTop: cpu + mem + netIn + netOut + diskR + diskW,
        }
    })
})

const stackMax = computed(() => {
    if (!stackedData.value.length) return 100
    const max = Math.max(...stackedData.value.map((d) => d.diskWTop))
    return Math.max(100, max * 1.1)
})

function xAt(i: number, count: number): number {
    if (count <= 1) return 0
    return (i / (count - 1)) * VB_W
}

function yAt(value: number): number {
    return VB_H - (value / stackMax.value) * VB_H
}

type StackBaseKey = 'cpuBase' | 'memBase' | 'netInBase' | 'netOutBase' | 'diskRBase' | 'diskWBase'
type StackTopKey = 'cpuTop' | 'memTop' | 'netInTop' | 'netOutTop' | 'diskRTop' | 'diskWTop'

function buildAreaPath(
    data: StackPoint[],
    baseKey: StackBaseKey,
    topKey: StackTopKey,
): string {
    if (!data.length) return ''
    const count = data.length
    let path = `M ${xAt(0, count)} ${yAt(data[0][topKey])}`
    for (let i = 1; i < count; i++) {
        path += ` L ${xAt(i, count)} ${yAt(data[i][topKey])}`
    }
    for (let i = count - 1; i >= 0; i--) {
        path += ` L ${xAt(i, count)} ${yAt(data[i][baseKey])}`
    }
    return path + ' Z'
}

const cpuAreaPath = computed(() => buildAreaPath(stackedData.value, 'cpuBase', 'cpuTop'))
const memAreaPath = computed(() => buildAreaPath(stackedData.value, 'memBase', 'memTop'))
const netInAreaPath = computed(() => buildAreaPath(stackedData.value, 'netInBase', 'netInTop'))
const netOutAreaPath = computed(() => buildAreaPath(stackedData.value, 'netOutBase', 'netOutTop'))
const diskReadAreaPath = computed(() => buildAreaPath(stackedData.value, 'diskRBase', 'diskRTop'))
const diskWriteAreaPath = computed(() => buildAreaPath(stackedData.value, 'diskWBase', 'diskWTop'))

// hover
const hoverIndex = ref<number | null>(null)
const tooltipLeft = ref(0)
const chartRef = ref<HTMLElement | null>(null)
const tooltipRef = ref<HTMLElement | null>(null)

function onChartMove(e: MouseEvent) {
    const el = chartRef.value
    if (!el) return
    const rect = el.getBoundingClientRect()
    const count = stackedData.value.length
    if (!count) return
    const ratio = Math.max(0, Math.min(1, (e.clientX - rect.left) / rect.width))
    hoverIndex.value = Math.round(ratio * (count - 1))
    let left = (hoverIndex.value / Math.max(1, count - 1)) * rect.width
    // 提示框为居中定位（translateX(-50%)），钳制其不超出图表区域，
    // 避免 hover 最右侧时提示框溢出被弹窗裁切
    const half = (tooltipRef.value?.offsetWidth || 140) / 2
    left = Math.max(half, Math.min(rect.width - half, left))
    tooltipLeft.value = left
}

function onChartLeave() {
    hoverIndex.value = null
}

const hoverData = computed(() => {
    if (hoverIndex.value === null) return null
    return stackedData.value[hoverIndex.value] ?? null
})

const hoverLineX = computed(() => {
    if (hoverIndex.value === null) return null
    return xAt(hoverIndex.value, stackedData.value.length)
})

const alertMeta: Record<Alert['level'], { tone: 'danger' | 'warn' | 'info'; icon: typeof Info }> = {
    critical: { tone: 'danger', icon: CircleAlert },
    warning: { tone: 'warn', icon: TriangleAlert },
    info: { tone: 'info', icon: Info },
}

function goto(page: OpsPage) {
    opsNav.go(page)
}

// 报告数卡片：跳转报表中心并激活「告警分析」页签（统计口径为告警分析报告数）
function gotoReports() {
    router.push({ name: 'ops-reports', query: { type: 'alert' } })
}

// 隐患数卡片：跳转危险扫描并激活「隐患列表」页签
function gotoFindings() {
    router.push({ name: 'ops-scan', query: { section: 'findings' } })
}
</script>

<template>
  <div class="dashboard">
    <PageHeader
      eyebrow="// overview"
      title="运维仪表盘"
      subtitle="实时掌控服务器集群状态、资源水位与告警事件"
    />

    <!-- 统计卡：点击跳转到对应页面 -->
    <div class="stat-grid">
      <StatCard
        label="服务器总数"
        :value="s.total"
        unit="台"
        :icon="ServerIcon"
        tone="accent"
        :trend="visibleTrend(onlineTrend)"
        :foot="`在线 ${s.online} · 离线 ${s.offline} · 告警 ${s.warning}`"
        clickable
        @click="goto('servers')"
      />
      <StatCard
        label="数据源"
        :value="dsStats.total"
        unit="个"
        :icon="Database"
        :tone="dsStats.offline > 0 || dsAlertUnresolved > 0 ? 'warn' : 'accent'"
        :trend="visibleTrend(dsTrend)"
        :foot="`在线 ${dsStats.online} · 离线 ${dsStats.offline} · 未恢复告警 ${dsAlertUnresolved}`"
        clickable
        @click="goto('datasources')"
      />
      <StatCard
        label="告警信息"
        :value="alertStats.total"
        unit="条"
        :icon="TriangleAlert"
        :tone="alertUndone > 0 ? 'warn' : 'ok'"
        :trend="visibleTrend(alertTrend)"
        :foot="`已排查 ${alertStats.done} · 未排查 ${alertUndone}`"
        clickable
        @click="goto('alerts')"
      />
      <StatCard
        label="报告数"
        :value="reportCount"
        unit="份"
        :icon="FileBarChart"
        tone="accent"
        :trend="visibleTrend(reportTrend)"
        foot="告警分析报告"
        clickable
        @click="gotoReports"
      />
      <StatCard
        label="隐患数"
        :value="findingTotal"
        unit="项"
        :icon="ShieldAlert"
        :tone="findingOpen > 0 ? 'warn' : 'ok'"
        :trend="visibleTrend(findingTrend)"
        :foot="`待处理 ${findingOpen} · 已处理 ${findingResolved} · 已忽略 ${findingIgnored}`"
        clickable
        @click="gotoFindings"
      />
    </div>

    <!-- 监控 -->
    <div class="monitor-grid">
      <!-- 监控图表 -->
      <div class="ops-card monitor-card" :class="{ 'monitor-card--empty': !monitorServers.length }">
        <div class="card-head">
            <div class="card-head-left">
              <Activity :size="15" class="ops-tone-accent" />
              <span class="ops-mono card-title">资源监控</span>
              <span class="ops-mono-tag ops-text-faint">{{ monitorServers.length }} 台在线</span>
            </div>
            <div class="card-head-right">
              <div class="head-search">
                <Search :size="12" class="head-search-icon" />
                <input
                  v-model="serverKeyword"
                  class="ops-input ops-mono head-search-input"
                  placeholder="搜索名称 / IP"
                />
              </div>
              <div class="legend">
                <span class="legend-item"><span class="ops-dot ops-dot--ok" />正常</span>
                <span class="legend-item"><span class="ops-dot ops-dot--warn" />警告</span>
                <span class="legend-item"><span class="ops-dot ops-dot--danger" />危险</span>
              </div>
            </div>
          </div>
        <!-- 资源监控表格 -->
        <div v-if="monitorServers.length" class="metric-table-wrap">
          <table class="metric-table">
            <thead>
              <tr>
                <th class="col-server" :class="thSortClass('name')" @click="toggleMetricSort('name')">服务器</th>
                <th class="col-num" :class="thSortClass('uptime')" @click="toggleMetricSort('uptime')">运行时间</th>
                <th class="col-num" :class="thSortClass('cpu')" @click="toggleMetricSort('cpu')">CPU</th>
                <th class="col-num" :class="thSortClass('memory')" @click="toggleMetricSort('memory')">内存</th>
                <th class="col-num" :class="thSortClass('memoryTotal')" @click="toggleMetricSort('memoryTotal')">内存总量</th>
                <th class="col-num" :class="thSortClass('disk')" @click="toggleMetricSort('disk')">磁盘</th>
                <th class="col-num" :class="thSortClass('netIn')" @click="toggleMetricSort('netIn')">下载带宽</th>
                <th class="col-num" :class="thSortClass('netOut')" @click="toggleMetricSort('netOut')">上传带宽</th>
                <th class="col-num" :class="thSortClass('diskRead')" @click="toggleMetricSort('diskRead')">磁盘读</th>
                <th class="col-num" :class="thSortClass('diskWrite')" @click="toggleMetricSort('diskWrite')">磁盘写</th>
                <th class="col-num" :class="thSortClass('connections')" @click="toggleMetricSort('connections')">连接数</th>
                <th class="col-num" :class="thSortClass('tcpTimeWait')" @click="toggleMetricSort('tcpTimeWait')">TCP_tw</th>
                <th class="col-num" :class="thSortClass('cpuCores')" @click="toggleMetricSort('cpuCores')">CPU核</th>
              </tr>
            </thead>
            <tbody>
              <tr
                v-for="srv in monitorServers"
                :key="srv.id"
                class="metric-row"
                :class="{ 'metric-row--high': serverIsHigh(srv) }"
                @click="openServerChart(srv)"
              >
                <td class="col-server">
                  <div class="server-cell">
                    <span class="ops-dot" :class="srv.status === 'online' ? 'ops-dot--ok' : srv.status === 'warning' ? 'ops-dot--warn' : 'ops-dot--faint'" />
                    <span class="ops-mono server-cell-name">{{ srv.name }}</span>
                    <span class="ops-mono-tag server-cell-host">
                      {{ srv.host }}
                      <button
                        class="ip-copy-btn"
                        :class="{ 'ip-copy-btn--done': copiedHostId === srv.id }"
                        :title="copiedHostId === srv.id ? '已复制' : '复制 IP'"
                        @click.stop="copyHostIp(srv)"
                      >
                        <component :is="copiedHostId === srv.id ? Check : Copy" :size="11" />
                      </button>
                    </span>
                  </div>
                </td>
                <td class="col-num ops-mono">{{ srv.uptime || '-' }}</td>
                <td class="col-num">
                  <span class="pct-val" :class="pctTone(srv.cpu, thresholds.cpu)">{{ srv.cpu }}%</span>
                </td>
                <td class="col-num">
                  <span class="pct-val" :class="pctTone(srv.memory, thresholds.memory)">{{ srv.memory }}%</span>
                </td>
                <td class="col-num ops-mono">{{ fmtMemory(srv.memoryTotalMb) }}</td>
                <td class="col-num">
                  <span class="pct-val" :class="pctTone(srv.disk, thresholds.disk)">{{ srv.disk }}%</span>
                </td>
                <td class="col-num">
                  <span class="pct-val" :class="bandwidthTone(srv)">{{ fmtBandwidth(srv.netIn) }}</span>
                </td>
                <td class="col-num">
                  <span class="pct-val" :class="bandwidthTone(srv)">{{ fmtBandwidth(srv.netOut) }}</span>
                </td>
                <td class="col-num ops-mono val-read">{{ fmtRate(srv.diskRead) }}</td>
                <td class="col-num ops-mono val-write">{{ fmtRate(srv.diskWrite) }}</td>
                <td class="col-num">
                  <span class="pct-val" :class="connTone(srv)">{{ srv.connections || '-' }}</span>
                </td>
                <td class="col-num ops-mono">{{ srv.tcpTimeWait || '-' }}</td>
                <td class="col-num ops-mono">{{ srv.cpuCores || '-' }}</td>
              </tr>
            </tbody>
          </table>
        </div>
        <div v-else class="ops-mono-tag chart-empty">{{ serverKeyword ? '无匹配的服务器' : '暂无在线服务器' }}</div>
      </div>
    </div>

    <!-- 数据源水位监控 -->
    <div class="ops-card monitor-card ds-monitor-card">
      <div class="card-head">
        <div class="card-head-left">
          <Database :size="15" class="ops-tone-accent" />
          <span class="ops-mono card-title">数据源水位</span>
          <span class="ops-mono-tag ops-text-faint">{{ monitorDatasources.length }} 个数据源</span>
        </div>
        <div class="card-head-right">
          <div class="head-search">
            <Search :size="12" class="head-search-icon" />
            <input
              v-model="dsKeyword"
              class="ops-input ops-mono head-search-input"
              placeholder="搜索名称 / IP"
            />
          </div>
          <div class="legend">
            <span class="legend-item"><span class="ops-dot ops-dot--ok" />正常</span>
            <span class="legend-item"><span class="ops-dot ops-dot--warn" />警告</span>
            <span class="legend-item"><span class="ops-dot ops-dot--danger" />危险</span>
          </div>
        </div>
      </div>
      <div v-if="monitorDatasources.length" class="metric-table-wrap">
        <table class="metric-table">
          <thead>
            <tr>
              <th class="col-server">数据源</th>
              <th class="col-num">类型</th>
              <th class="col-num">库</th>
              <th class="col-num">状态</th>
              <th class="col-num">连接使用率</th>
              <th class="col-num">连接数</th>
              <th class="col-num">执行线程／会话</th>
              <th class="col-num">QPS</th>
              <th class="col-num">慢查询</th>
              <th class="col-num">延迟</th>
            </tr>
          </thead>
          <tbody>
            <tr
              v-for="d in monitorDatasources"
              :key="d.id"
              class="metric-row"
              :class="{ 'metric-row--high': dsIsHigh(d) }"
              @click="openDsChart(d.id)"
            >
              <td class="col-server">
                <div class="server-cell">
                  <span class="ops-dot" :class="d.status === 'online' ? 'ops-dot--ok' : d.status === 'warning' ? 'ops-dot--warn' : 'ops-dot--faint'" />
                  <span class="ops-mono server-cell-name">{{ d.name }}</span>
                  <span class="ops-mono-tag server-cell-host">{{ d.dbType === 'sqlite' ? d.host : `${d.host}:${d.port}` }}</span>
                </div>
              </td>
              <td class="col-num ops-mono">{{ DB_TYPE_LABELS[d.dbType] ?? d.dbType }}</td>
              <td class="col-num ops-mono">{{ d.database || '-' }}</td>
              <td class="col-num"><Badge kind="status" :value="d.status" /></td>
              <td class="col-num">
                <span v-if="hasDbMetric(d, 'conn_used_pct')" class="pct-val" :class="dsConnTone(d.connUsedPct)">{{ d.connUsedPct }}%</span><span v-else>—</span>
              </td>
              <td class="col-num ops-mono">{{ hasDbMetric(d, 'active_conns') ? d.activeConns : '—' }}/{{ hasDbMetric(d, 'max_conns') ? d.maxConns : '—' }}</td>
              <td class="col-num">
                <span v-if="hasDbMetric(d, 'threads_running')" class="pct-val" :class="dsThreadsTone(d.threadsRunning)">{{ d.threadsRunning }}</span><span v-else>—</span>
              </td>
              <td class="col-num ops-mono">{{ hasDbMetric(d, 'qps') ? d.qps : '—' }}</td>
              <td class="col-num">
                <span v-if="hasDbMetric(d, 'slow_queries')" class="pct-val" :class="dsSlowTone(d.slowQueries)">{{ d.slowQueries }}</span><span v-else>—</span>
              </td>
              <td class="col-num ops-mono">{{ d.connected ? `${d.latencyMs}ms` : '-' }}</td>
            </tr>
          </tbody>
        </table>
      </div>
      <div v-else class="ops-mono-tag chart-empty">{{ dsKeyword ? '无匹配的数据源' : '暂无数据源，前往「数据源管理」添加' }}</div>
    </div>

    <!-- 最近告警 -->
    <div class="ops-card alert-card alert-section" :class="{ 'alert-section--empty': !recentAlerts.length }">
      <div class="card-head">
        <div class="card-head-left">
          <TriangleAlert :size="15" class="ops-tone-warn" />
          <span class="ops-mono card-title">最近告警</span>
        </div>
        <span class="ops-mono-tag ops-text-faint">{{ alerts.length }} 条</span>
      </div>
      <div class="alert-list">
        <div
          v-for="a in recentAlerts"
          :key="a.id"
          class="alert-item"
          @click="detailAlert = a"
        >
          <span class="ops-dot alert-dot" :class="`ops-dot--${alertMeta[a.level].tone}`" />
          <div class="alert-body">
            <div class="alert-head">
              <Badge kind="alert" :value="a.analyzeStatus ?? 'pending'" />
              <span class="ops-mono alert-server">{{ a.server }}</span>
              <span class="ops-mono-tag alert-time">{{ formatTime(a.ts) }}</span>
            </div>
            <p class="alert-message">{{ a.message }}</p>
            <p v-if="a.analyzeStatus === 'analyzing'" class="alert-analysis alert-analysis--running">
              智能体排查中…
            </p>
            <p v-else-if="a.analysis" class="alert-analysis">
              智能体分析：{{ analysisSummary(a) }}
            </p>
          </div>
          <ArrowUpRight :size="14" class="alert-arrow" />
        </div>
        <div v-if="!recentAlerts.length" class="alert-empty">暂无告警</div>
      </div>
      <div class="alert-foot">
        <button class="ops-btn-ghost alert-all-btn" @click="goto('alerts')">查看全部告警</button>
      </div>
    </div>

    <!-- 告警详情抽屉 -->
    <Drawer :open="!!detailAlert" title="告警详情" width="420px" @close="detailAlert = null">
      <div v-if="detailAlert" class="alert-detail">
        <div class="alert-detail-head">
          <Badge kind="alert" :value="detailAlert.analyzeStatus ?? 'pending'" />
          <component
            :is="alertMeta[detailAlert.level].icon"
            :size="14"
            :class="`ops-tone-${alertMeta[detailAlert.level].tone}`"
          />
        </div>
        <div class="ops-mono alert-detail-grid">
          <div>
            <div class="alert-detail-label">服务器</div>
            <div class="alert-detail-value">{{ detailAlert.server }}</div>
          </div>
          <div>
            <div class="alert-detail-label">级别</div>
            <div class="alert-detail-value">{{ detailAlert.level }}</div>
          </div>
          <div>
            <div class="alert-detail-label">时间</div>
            <div class="alert-detail-value">{{ formatTime(detailAlert.ts) }}</div>
          </div>
        </div>
        <div>
          <div class="ops-mono-tag alert-detail-section">告警内容</div>
          <p class="alert-detail-message">{{ detailAlert.message }}</p>
        </div>
        <div>
          <div class="ops-mono-tag alert-detail-section">智能体分析</div>
          <p v-if="detailAlert.analyzeStatus === 'analyzing'" class="alert-detail-analysis alert-detail-analysis--running">
            智能体排查中…
          </p>
          <p v-else-if="detailAlert.analysis" class="alert-detail-analysis">{{ detailAlert.analysis }}</p>
          <p v-else class="alert-detail-analysis alert-detail-analysis--running">暂无分析结果</p>
        </div>
        <div class="alert-detail-actions">
          <button class="ops-btn-primary alert-detail-action-btn" @click="gotoReport">
            <FileBarChart :size="13" /> 分析处理报告
          </button>
          <button class="ops-btn-primary alert-detail-action-btn" @click="openChatFromDetail">
            <Terminal :size="13" /> 对话运维
          </button>
        </div>
      </div>
    </Drawer>

    <!-- 服务器资源趋势弹窗 -->
    <Modal
      :open="!!selectedServerId"
      :title="selectedServer ? `${selectedServer.name} · 资源趋势` : ''"
      width="640px"
      @close="selectedServerId = null"
    >
      <div class="server-detail">
        <div v-if="selectedServer" class="server-detail-head">
          <span class="ops-dot" :class="selectedServer.status === 'online' ? 'ops-dot--ok' : selectedServer.status === 'warning' ? 'ops-dot--warn' : 'ops-dot--faint'" />
          <span class="ops-mono server-detail-name">{{ selectedServer.name }}</span>
          <span class="ops-mono-tag ops-text-faint server-detail-ip">
            {{ selectedServer.host }}
            <button
              class="ip-copy-btn"
              :class="{ 'ip-copy-btn--done': copiedDetailIp }"
              :title="copiedDetailIp ? '已复制' : '复制 IP'"
              @click="copyDetailIp"
            >
              <component :is="copiedDetailIp ? Check : Copy" :size="11" />
            </button>
          </span>
          <span class="ops-mono-tag legend-item"><span class="ops-dot ops-dot--accent" />CPU</span>
          <span class="ops-mono-tag legend-item"><span class="ops-dot ops-dot--warn" />内存</span>
          <span class="ops-mono-tag legend-item"><span class="ops-dot ops-dot--info" />下载</span>
          <span class="ops-mono-tag legend-item"><span class="ops-dot ops-dot--ok" />上传</span>
          <span class="ops-mono-tag legend-item"><span class="ops-dot io-dot--read" />IO读</span>
          <span class="ops-mono-tag legend-item"><span class="ops-dot io-dot--write" />IO写</span>
          <button class="ops-btn-primary server-detail-chat-btn" @click="openChatWithServer">
            <Terminal :size="13" /> 新建对话
          </button>
        </div>
        <div
          v-if="selectedLoading"
          class="ops-mono-tag chart-empty"
        >
          加载中…
        </div>
        <div
          v-else-if="!selectedMetrics.length"
          class="ops-mono-tag chart-empty"
        >
          暂无监控数据
        </div>
        <div
          v-else
          ref="chartRef"
          class="detail-chart-area"
          @mousemove="onChartMove"
          @mouseleave="onChartLeave"
        >
          <svg class="area-chart" viewBox="0 0 1000 200" preserveAspectRatio="none">
            <path :d="cpuAreaPath" class="area area--cpu" />
            <path :d="memAreaPath" class="area area--mem" />
            <path :d="netInAreaPath" class="area area--net-in" />
            <path :d="netOutAreaPath" class="area area--net-out" />
            <path :d="diskReadAreaPath" class="area area--disk-read" />
            <path :d="diskWriteAreaPath" class="area area--disk-write" />
            <line
              v-if="hoverLineX !== null"
              :x1="hoverLineX"
              :y1="0"
              :x2="hoverLineX"
              :y2="200"
              class="hover-line"
              vector-effect="non-scaling-stroke"
            />
          </svg>
          <div
            v-if="hoverData"
            ref="tooltipRef"
            class="chart-tooltip ops-card"
            :style="{ left: tooltipLeft + 'px' }"
          >
            <div class="ops-mono-tag tooltip-time">{{ hoverData.t }}</div>
            <div class="tooltip-row">
              <span class="ops-dot ops-dot--accent" />
              <span>CPU</span>
              <span class="tooltip-val">{{ hoverData.cpu }}%</span>
            </div>
            <div class="tooltip-row">
              <span class="ops-dot ops-dot--warn" />
              <span>内存</span>
              <span class="tooltip-val">{{ hoverData.mem }}%</span>
            </div>
            <div class="tooltip-row">
              <span class="ops-dot ops-dot--info" />
              <span>下载</span>
              <span class="tooltip-val">{{ fmtRate(hoverData.netInRaw) }}</span>
            </div>
            <div class="tooltip-row">
              <span class="ops-dot ops-dot--ok" />
              <span>上传</span>
              <span class="tooltip-val">{{ fmtRate(hoverData.netOutRaw) }}</span>
            </div>
            <div class="tooltip-row">
              <span class="ops-dot io-dot--read" />
              <span>磁盘读</span>
              <span class="tooltip-val">{{ fmtRate(hoverData.diskReadRaw) }}</span>
            </div>
            <div class="tooltip-row">
              <span class="ops-dot io-dot--write" />
              <span>磁盘写</span>
              <span class="tooltip-val">{{ fmtRate(hoverData.diskWriteRaw) }}</span>
            </div>
          </div>
        </div>
      </div>
    </Modal>
    <!-- 数据源趋势弹窗 -->
    <Modal
      :open="!!selectedDsId"
      :title="selectedDs ? `${selectedDs.name} · 数据源趋势` : ''"
      width="640px"
      @close="selectedDsId = null"
    >
      <div class="server-detail">
        <div v-if="selectedDs" class="server-detail-head">
          <span class="ops-dot" :class="selectedDs.status === 'online' ? 'ops-dot--ok' : selectedDs.status === 'warning' ? 'ops-dot--warn' : 'ops-dot--faint'" />
          <span class="ops-mono server-detail-name">{{ selectedDs.name }}</span>
          <span class="ops-mono-tag ops-text-faint">
            {{ selectedDs.dbType === 'sqlite' ? selectedDs.host : `${selectedDs.host}:${selectedDs.port}` }}
          </span>
          <span class="ops-mono-tag ops-text-faint">{{ DB_TYPE_LABELS[selectedDs.dbType] ?? selectedDs.dbType }}</span>
        </div>
        <DbMetricTrends :trends="selectedDsTrends" :loading="selectedDsLoading" :db-type="selectedDs?.dbType" />
      </div>
    </Modal>
  </div>
</template>

<style scoped lang="scss">
.dashboard {
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 0;
  overflow-x: hidden;
  overflow-y: auto;
}

.stat-grid {
  display: grid;
  grid-template-columns: repeat(5, minmax(0, 1fr));
  gap: 16px;
  flex-shrink: 0;

  @media (max-width: 1023px) {
    grid-template-columns: repeat(2, 1fr);
  }
}

.monitor-grid {
  margin-top: 16px;
  display: grid;
  grid-template-columns: 1fr;
  gap: 16px;
  flex: 0 0 auto;
}

.monitor-card {
  display: flex;
  min-width: 0;
  min-height: 0;
  flex-direction: column;
}

.monitor-card--empty {
  align-self: start;

  .chart-empty {
    flex: 0 0 auto;
    min-height: 160px;
  }
}

.ds-monitor-card {
  margin-top: 16px;
  flex-shrink: 0;
}

.card-head {
  display: flex;
  flex-shrink: 0;
  align-items: center;
  justify-content: space-between;
  border-bottom: 1px solid var(--app-line-dark);
  padding: 12px 20px;
}

.card-head-left {
  display: flex;
  align-items: center;
  gap: 8px;
}

.card-title {
  font-size: 14px;
  font-weight: 600;
  color: var(--app-text);
}

.card-head-right {
  display: flex;
  align-items: center;
  gap: 20px;
}

.head-search {
  position: relative;
  display: flex;
  align-items: center;
}

.head-search-icon {
  position: absolute;
  left: 8px;
  color: var(--app-text-tertiary);
  pointer-events: none;
}

.head-search .head-search-input {
  height: 24px;
  width: 160px;
  padding-left: 26px;
  font-size: 12px;
}

/* 表头点击排序：活动列高亮并显示方向箭头 */
.th-sort {
  cursor: pointer;
  user-select: none;

  &:hover {
    color: var(--app-text);
  }

  &--active,
  &--active:hover {
    color: var(--app-accent);
  }

  &--asc::after {
    content: '↑';
    margin-left: 4px;
  }

  &--desc::after {
    content: '↓';
    margin-left: 4px;
  }
}

.legend {
  display: flex;
  align-items: center;
  gap: 16px;
  font-size: 12px;
}

.legend-item {
  display: flex;
  align-items: center;
  gap: 6px;
  color: var(--app-text-secondary);
}

/* 资源监控表格：高度自适应内容，超出最大高度时内部滚动 */
.metric-table-wrap {
  flex: none;
  max-height: 360px;
  overflow: auto;
  /* 滚到边界时不把滚动链传递给外层页面（否则页面会跟着一起滚） */
  overscroll-behavior: contain;
}

.metric-table {
  width: 100%;
  min-width: 900px;
  border-collapse: collapse;
  font-size: 12px;

  th,
  td {
    padding: 8px 12px;
    text-align: left;
    border-bottom: 1px solid var(--app-line);
    white-space: nowrap;
  }

  th {
    position: sticky;
    top: 0;
    z-index: 1;
    /* 粘性表头必须是不透明背景：原先引用的 --app-bg-soft 未定义，整条声明失效导致滚动时透出下方行 */
    background: var(--app-white);
    font-size: 12px;
    font-weight: 600;
    color: var(--app-text-secondary);
    text-transform: uppercase;
    letter-spacing: 0.5px;
    border-bottom: 1px solid var(--app-line-dark);
  }

  td {
    color: var(--app-text-soft);
  }
}

.col-server {
  min-width: 200px;
  position: sticky;
  left: 0;
  z-index: 1;
  background: var(--app-white);
}

thead th.col-server {
  background: var(--app-white);
  z-index: 2;
}

.col-num {
  text-align: right !important;
  min-width: 78px;
}

.server-cell {
  display: flex;
  align-items: center;
  gap: 8px;
}

.server-cell-name {
  font-size: 12px;
  font-weight: 600;
  color: var(--app-text);
  max-width: 120px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.server-cell-host {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  color: var(--app-text-tertiary);
}

/* IP 复制按钮（资源监控表格 + 趋势弹窗共用） */
.ip-copy-btn {
  display: inline-grid;
  flex-shrink: 0;
  place-items: center;
  width: 16px;
  height: 16px;
  padding: 0;
  border: none;
  border-radius: 3px;
  background: transparent;
  color: var(--app-text-tertiary);
  cursor: pointer;
  transition: all 0.15s;

  &:hover {
    color: var(--app-text);
    background: var(--app-bg-hover);
  }

  &.ip-copy-btn--done,
  &.ip-copy-btn--done:hover {
    color: var(--app-success);
  }
}

.metric-row {
  cursor: pointer;
  transition: background 0.15s;

  &:hover {
    background: var(--app-bg-hover);

    .col-server {
      background: var(--app-bg-hover);
    }
  }

  &--high {
    background: rgba(var(--app-danger-rgb), 0.06);

    &:hover {
      background: rgba(var(--app-danger-rgb), 0.1);

      .col-server {
        background: rgba(var(--app-danger-rgb), 0.1);
      }
    }

    .col-server {
      background: rgba(var(--app-danger-rgb), 0.06);
    }
  }
}

.pct-cell {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  justify-content: flex-end;
}

.pct-bar {
  width: 60px;
  height: 6px;
  background: var(--app-line);
  border-radius: 3px;
  overflow: hidden;
  flex-shrink: 0;
}

.pct-fill {
  height: 100%;
  border-radius: 3px;
  transition: width 0.4s ease;

  &--accent {
    background: linear-gradient(to right, var(--app-accent), rgba(var(--app-accent-rgb), 0.5));
  }

  &--warn {
    background: linear-gradient(to right, var(--app-warning), rgba(var(--app-warning-rgb), 0.5));
  }

  &--info {
    background: linear-gradient(to right, var(--app-info), rgba(var(--app-info-rgb), 0.5));
  }
}

.pct-val {
  font-family: var(--app-code-font-family);
  font-variant-numeric: tabular-nums;
  font-size: 12px;
  color: var(--app-text);
  min-width: 34px;
  text-align: right;

  &.val-danger {
    color: var(--app-danger);
    font-weight: 600;
  }

  &.val-warn {
    color: var(--app-warning);
    font-weight: 600;
  }

  &.val-ok {
    color: var(--app-success);
  }
}

.val-read {
  color: var(--app-purple);
}
.val-write {
  color: var(--app-danger);
}

.chart-empty {
  display: grid;
  flex: 1;
  min-height: 160px;
  place-items: center;
  color: var(--app-text-tertiary);
}

/* ---------- 服务器趋势弹窗 ---------- */

.server-detail {
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.server-detail-head {
  display: flex;
  align-items: center;
  gap: 10px;
  flex-wrap: wrap;
}

.server-detail-name {
  font-size: 14px;
  font-weight: 600;
  color: var(--app-text);
}

.server-detail-ip {
  display: inline-flex;
  align-items: center;
  gap: 4px;
}

/* 弹窗内「新建对话」：靠右放置，窄屏时随头部换行 */
.server-detail-chat-btn {
  margin-left: auto;
  height: 26px;
  padding: 0 12px;
  font-size: 12px;
}

.legend-item {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: 12px;
  color: var(--app-text-secondary);
}

.detail-chart-area {
  position: relative;
  height: 200px;
}

.area-chart {
  width: 100%;
  height: 100%;
}

.area {
  &--cpu {
    fill: var(--app-accent);
    fill-opacity: 0.5;
  }
  &--mem {
    fill: var(--app-warning);
    fill-opacity: 0.45;
  }
  &--net-in {
    fill: var(--app-info);
    fill-opacity: 0.4;
  }
  &--net-out {
    fill: var(--app-success);
    fill-opacity: 0.35;
  }
  &--disk-read {
    fill: var(--app-purple);
    fill-opacity: 0.4;
  }
  &--disk-write {
    fill: var(--app-danger);
    fill-opacity: 0.35;
  }
}

.io-dot--read {
  background: var(--app-purple);
}

.io-dot--write {
  background: var(--app-danger);
}

.hover-line {
  stroke: var(--app-text);
  stroke-opacity: 0.3;
  stroke-width: 1;
  stroke-dasharray: 4 4;
}

.chart-tooltip {
  position: absolute;
  top: 24px;
  transform: translateX(-50%);
  z-index: 10;
  min-width: 140px;
  padding: 8px 12px;
  pointer-events: none;
  white-space: nowrap;

  .tooltip-time {
    margin-bottom: 6px;
    color: var(--app-text-tertiary);
  }
}

.tooltip-row {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 12px;
  color: var(--app-text-soft);

  .tooltip-val {
    margin-left: auto;
    font-family: var(--app-code-font-family);
    color: var(--app-text);
  }
}

.io-dot--read {
  background: var(--app-purple);
}

.io-dot--write {
  background: var(--app-danger);
}

.alert-card {
  display: flex;
  min-height: 0;
  flex-direction: column;
}

.alert-section {
  margin-top: 16px;
  flex-shrink: 0;
  max-height: 260px;
}

.alert-section--empty {
  .alert-list {
    flex: 0 0 auto;
    min-height: 100px;
  }
}

.alert-empty {
  display: grid;
  place-items: center;
  min-height: 100px;
  font-size: 12px;
  color: var(--app-text-tertiary);
}

.alert-list {
  min-height: 0;
  flex: 1;
  overflow-y: auto;
}

.alert-item {
  display: flex;
  cursor: pointer;
  align-items: flex-start;
  gap: 12px;
  padding: 12px 20px;
  border-bottom: 1px solid var(--app-line);
  transition: background 0.2s;

  &:last-child {
    border-bottom: none;
  }

  &:hover {
    background: var(--app-bg-hover);

    .alert-arrow {
      opacity: 1;
    }
  }
}

.alert-dot {
  margin-top: 4px;
  width: 8px;
  height: 8px;
}

.alert-body {
  min-width: 0;
  flex: 1;
}

.alert-head {
  display: flex;
  align-items: center;
  gap: 8px;
}

.alert-server {
  font-size: 12px;
  color: var(--app-text);
}

.alert-time {
  margin-left: auto;
  color: var(--app-text-tertiary);
}

.alert-message {
  margin: 4px 0 0;
  font-size: 12px;
  line-height: 1.6;
  color: var(--app-text-soft);
}

.alert-analysis {
  margin: 4px 0 0;
  border-left: 2px solid var(--app-line-dark);
  padding-left: 8px;
  font-size: 12px;
  line-height: 1.6;
  color: var(--app-text-secondary);
  white-space: pre-wrap;
  word-break: break-all;

  &--running {
    color: var(--app-text-tertiary);
  }
}

.alert-arrow {
  margin-top: 4px;
  color: var(--app-text-tertiary);
  opacity: 0;
  transition: opacity 0.2s;
}

.alert-foot {
  flex-shrink: 0;
  border-top: 1px solid var(--app-line-dark);
  padding: 12px;
}

.alert-all-btn {
  height: 32px;
  width: 100%;
  font-size: 12px;
}

/* ---------- 告警详情抽屉 ---------- */

.alert-detail {
  display: flex;
  flex-direction: column;
  gap: 16px;
}

.alert-detail-head {
  display: flex;
  align-items: center;
  gap: 8px;
}

.alert-detail-grid {
  display: grid;
  grid-template-columns: repeat(2, 1fr);
  gap: 12px;
  font-size: 12px;
}

.alert-detail-label {
  color: var(--app-text-tertiary);
}

.alert-detail-value {
  color: var(--app-text);
}

.alert-detail-section {
  margin-bottom: 8px;
  color: var(--app-text-secondary);
}

.alert-detail-message {
  margin: 0;
  font-size: 12px;
  line-height: 1.7;
  color: var(--app-text-soft);
  white-space: pre-wrap;
  word-break: break-all;
  max-height: 300px;
  overflow-y: auto;
}

.alert-detail-analysis {
  margin: 0;
  border-left: 2px solid var(--app-line-dark);
  padding-left: 8px;
  font-size: 12px;
  line-height: 1.7;
  color: var(--app-text-secondary);
  white-space: pre-wrap;
  word-break: break-all;
  max-height: 300px;
  overflow-y: auto;

  &--running {
    color: var(--app-text-tertiary);
  }
}

.alert-detail-actions {
  display: flex;
  gap: 8px;
}

.alert-detail-action-btn {
  flex: 1;
  height: 36px;
  font-size: 12px;
}
</style>
