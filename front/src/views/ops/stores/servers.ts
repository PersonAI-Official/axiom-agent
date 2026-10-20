import { defineStore } from 'pinia'
import { ref, computed } from 'vue'
import apiList from '@/api/apiList'
import type opsApi from '@/api/moudels/ops'
import type { OpsMetricPoint, OpsServer, OpsServerService } from '@/api/moudels/ops'
import type { MetricPoint, Server, ServerDetail } from '../types'
import { mockServerDetails } from '../mock'

const $api = apiList as { ops: typeof opsApi }

function parseDisks(json?: string): NonNullable<Server['disks']> {
    try {
        const disks = JSON.parse(json || '[]')
        return Array.isArray(disks) ? disks.filter((disk) =>
            typeof disk.device === 'string' && typeof disk.mount === 'string'
            && Number.isFinite(disk.totalMb) && Number.isFinite(disk.usage)) : []
    } catch {
        return []
    }
}

/** 采样时间（UTC "YYYY-MM-DD HH:MM:SS"）→ 前端 ms */
export function parseMetricTime(createTime?: string): number {
    if (!createTime) return Date.now()
    const ms = Date.parse(createTime.replace(' ', 'T') + 'Z')
    return Number.isNaN(ms) ? Date.now() : ms
}

/** 本地时间字符串（"YYYY-MM-DD HH:MM:SS"）→ 前端 ms（schedule_task 等以本地时间落库的字段，不能按 UTC 解析） */
export function parseLocalTime(createTime?: string): number {
    if (!createTime) return Date.now()
    const ms = Date.parse(createTime.replace(' ', 'T'))
    return Number.isNaN(ms) ? Date.now() : ms
}

/** 后端采样 PO → 前端图表序列点 */
export function toMetricPoint(p: OpsMetricPoint): MetricPoint {
    const d = new Date(parseMetricTime(p.createTime))
    const t = `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`
    return {
        t,
        cpu: Math.round(p.cpu),
        memory: Math.round(p.memory),
        disk: Math.round(p.disk),
        netIn: Math.round(p.netIn),
        netOut: Math.round(p.netOut),
        diskRead: Math.round(p.diskRead),
        diskWrite: Math.round(p.diskWrite),
    }
}

export interface AddServerInput {
  name: string
  host: string
  port: number
  username: string
  authType: 'password' | 'privateKey' | 'plugin'
  credential: string
  tags: string[]
  location?: string
}

/** 编辑服务器：未传 credential 时沿用原凭证；authType 变更时连接方式随之切换 */
export interface EditServerInput {
  name: string
  host: string
  port: number
  username: string
  authType?: 'password' | 'privateKey' | 'plugin'
  credential?: string
  tags: string[]
  location?: string
}

/** 秒数 → 人类可读运行时间（如 "12.52 week"、"3 day"） */
export function formatUptime(seconds: number): string {
    if (!seconds || seconds <= 0) return '-'
    const week = seconds / (86400 * 7)
    if (week >= 1) return `${week.toFixed(2)} week`
    const day = seconds / 86400
    if (day >= 1) return `${day.toFixed(1)} day`
    const hour = seconds / 3600
    if (hour >= 1) return `${hour.toFixed(1)} hr`
    const min = seconds / 60
    return `${Math.floor(min)} min`
}

/** 后端资产 PO → 前端 Server（ip 映射 host；latest 存在时合并最新指标水位，无数据保持 0） */
function toServer(po: OpsServer, latest?: OpsMetricPoint): Server {
    const uptimeSec = latest?.uptimeSeconds ?? 0
    return {
        id: po.id,
        name: po.name || po.host,
        host: po.host,
        ip: po.host,
        port: po.port,
        username: po.username,
        authType: po.authType,
        status: po.status,
        distro: po.distro,
        tags: po.tags ? po.tags.split(',').filter(Boolean) : [],
        cpu: latest ? Math.round(latest.cpu) : 0,
        memory: latest ? Math.round(latest.memory) : 0,
        disk: latest ? Math.round(latest.disk) : 0,
        netIn: latest ? Math.round(latest.netIn) : 0,
        netOut: latest ? Math.round(latest.netOut) : 0,
        diskRead: latest ? Math.round(latest.diskRead) : 0,
        diskWrite: latest ? Math.round(latest.diskWrite) : 0,
        uptimeSeconds: uptimeSec,
        cpuCores: latest?.cpuCores ?? 0,
        memoryTotalMb: latest?.memoryTotalMb ?? 0,
        diskTotalMb: latest?.diskTotalMb ?? 0,
        physicalMemoryMb: latest?.physicalMemoryMb ?? 0,
        disks: parseDisks(latest?.disksJson),
        connections: latest?.connections ?? 0,
        tcpTimeWait: latest?.tcpTimeWait ?? 0,
        maxConns: latest?.maxConns ?? 0,
        maxBandwidth: latest?.maxBandwidth ?? 0,
        uptime: formatUptime(uptimeSec),
        location: po.location,
        groupId: po.groupId || '',
        notifyChannelIds: po.notifyChannelIds || '',
        // 已废弃：服务器级指标源不再参与采集（采集恒为 SSH），仅为兼容后端返回保留原样透传
        metricSource: po.metricSource || '',
        metricInstance: po.metricInstance || '',
    }
}

// 服务器运维模式：服务器资产对接 ops_server_* 命令
export const useOpsServersStore = defineStore('opsServers', () => {
    const servers = ref<Server[]>([])
    const keyword = ref('')
    const selectedTags = ref<string[]>([])
    const selectedStatuses = ref<Server['status'][]>([])
    const selectedLocations = ref<string[]>([])
    const activeGroupId = ref<string | null>(null)

    const tags = computed(() => {
        const set = new Set<string>()
        servers.value.forEach((s) => s.tags.forEach((t) => set.add(t)))
        return [...set]
    })

    const locations = computed(() => [...new Set(servers.value.map((s) => s.location).filter(Boolean))])

    const filtered = computed(() => {
        const kw = keyword.value.trim().toLowerCase()
        return servers.value.filter((s) => {
            const matchKw =
        !kw ||
        s.name.toLowerCase().includes(kw) ||
        s.ip.includes(kw) ||
        s.distro.toLowerCase().includes(kw)
            const matchTag = !selectedTags.value.length || selectedTags.value.some((tag) => s.tags.includes(tag))
            const matchStatus = !selectedStatuses.value.length || selectedStatuses.value.includes(s.status)
            const matchLocation = !selectedLocations.value.length || selectedLocations.value.some((location) =>
                location === '__unset__' ? !s.location : s.location === location
            )
            const gid = activeGroupId.value
            const matchGroup = !gid
                || (gid === '__ungrouped__' ? !s.groupId : s.groupId === gid)
            return matchKw && matchTag && matchStatus && matchLocation && matchGroup
        })
    })

    const stats = computed(() => {
        const total = servers.value.length
        // warning（告警）= 采集成功（主机可达）但存在未恢复告警，计入在线
        const online = servers.value.filter((s) => s.status !== 'offline').length
        const warning = servers.value.filter((s) => s.status === 'warning').length
        const offline = servers.value.filter((s) => s.status === 'offline').length
        const avgCpu = Math.round(
            servers.value.reduce((a, s) => a + s.cpu, 0) / (total || 1)
        )
        const avgMem = Math.round(
            servers.value.reduce((a, s) => a + s.memory, 0) / (total || 1)
        )
        const avgDisk = Math.round(
            servers.value.reduce((a, s) => a + s.disk, 0) / (total || 1)
        )
        return { total, online, warning, offline, avgCpu, avgMem, avgDisk }
    })

    async function load() {
        const [list, latest] = await Promise.all([
            $api.ops.serverList(),
            $api.ops.metricLatest().catch(() => [] as OpsMetricPoint[]),
        ])
        const latestByServer = new Map(latest.map((m) => [m.serverId, m]))
        servers.value = list.map((po) => toServer(po, latestByServer.get(po.id)))
    }

    async function detail(id: string): Promise<ServerDetail | undefined> {
        const server = servers.value.find((s) => s.id === id)
        if (!server) return undefined
        // 指标：近 60 分钟真实采样序列；服务/容器：采集器基线；最近操作：审计日志（ops_audit_list 按 serverId 取前 5）
        const [series, serviceRows, auditPage] = await Promise.all([
            $api.ops.metricSeries(id, 60).catch(() => [] as OpsMetricPoint[]),
            $api.ops.serviceList(id).catch(() => [] as OpsServerService[]),
            $api.ops.auditList({ serverId: id, page: 1, size: 5 }).catch(() => null),
        ])
        const mock = mockServerDetails[id]
        return {
            ...server,
            services: serviceRows
                .filter((r) => r.installType === 'direct')
                .map((r) => ({
                    id: r.id,
                    name: r.name,
                    status: (r.status === 'running' || r.status === 'failed' ? r.status : 'stopped') as 'running' | 'stopped' | 'failed',
                    uptime: r.statusText,
                    probeUrl: r.probeUrl,
                })),
            containers: serviceRows
                .filter((r) => r.installType !== 'direct')
                .map((r) => ({
                    id: r.id,
                    name: r.name,
                    runtime: r.installType,
                    status: (r.status === 'running' || r.status === 'failed' ? r.status : 'stopped') as 'running' | 'stopped' | 'failed',
                    statusText: r.statusText,
                    probeUrl: r.probeUrl,
                })),
            recentOps: auditPage
                ? auditPage.records.map((r) => ({
                    ts: parseMetricTime(r.createTime),
                    action: r.command,
                    user: r.operator,
                }))
                : (mock?.recentOps ?? []),
            metrics: series.map(toMetricPoint),
        }
    }

    async function add(input: AddServerInput): Promise<Server> {
        // 凭证直存后端 ops_server.credential，前端不落库、接口返回已脱敏
        const po = await $api.ops.serverAdd({
            name: input.name,
            host: input.host,
            port: input.port,
            username: input.username,
            authType: input.authType,
            credential: input.credential,
            tags: input.tags,
            location: input.location,
        })
        await load()
        return toServer(po)
    }

    /** 批量导入：后端逐条落库（跳过缺失必填项），返回成功导入数量 */
    async function importMany(inputs: AddServerInput[]): Promise<number> {
        const count = await $api.ops.serverImport(
            inputs.map((i) => ({
                name: i.name,
                host: i.host,
                port: i.port,
                username: i.username,
                authType: i.authType,
                credential: i.credential,
                tags: i.tags,
                location: i.location,
            })),
        )
        await load()
        return count
    }

    async function remove(id: string) {
        await $api.ops.serverDelete(id)
        await load()
    }

    async function update(id: string, input: EditServerInput) {
        // 后端部分更新：未传 credential（或空）时保留原凭证；authType 变更时切换连接方式
        await $api.ops.serverUpdate({
            id,
            name: input.name,
            host: input.host,
            port: input.port,
            username: input.username,
            tags: input.tags,
            location: input.location,
            authType: input.authType,
            credential: input.credential,
        })
        await load()
    }

    async function testConnection(id: string) {
        const result = await $api.ops.serverTestConnection(id)
        await load()
        return result
    }

    function setStatus(id: string, status: Server['status']) {
        const s = servers.value.find((x) => x.id === id)
        if (s) s.status = status
    }

    return {
        servers,
        keyword,
        selectedTags,
        selectedStatuses,
        selectedLocations,
        activeGroupId,
        tags,
        locations,
        filtered,
        stats,
        load,
        detail,
        add,
        importMany,
        remove,
        update,
        testConnection,
        setStatus,
    }
})
