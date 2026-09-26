import { defineStore } from 'pinia'
import { ref, computed } from 'vue'
import apiList from '@/api/apiList'
import type datasourceApi from '@/api/moudels/datasource'
import type {
    AddDatasourcePayload,
    OpsDatasource,
    OpsDatasourceMetric,
    OpsSqlExecRecord,
    UpdateDatasourcePayload,
} from '@/api/moudels/datasource'
import { parseMetricTime } from './servers'

const $api = apiList as { datasource: typeof datasourceApi }

/** 数据源资产；availableMetrics 记录本次采样实际提供的指标。 */
export interface Datasource {
    id: string
    name: string
    dbType: string
    host: string
    port: number
    database: string
    username: string
    authType: string
    sslMode: string
    driverParams: string
    tags: string[]
    location: string
    status: 'online' | 'warning' | 'offline'
    lastConnectedAt?: string
    groupId: string
    /** 连接使用率 %（最新采样 conn_used_pct） */
    connUsedPct: number
    /** 当前连接数 / 连接上限 */
    activeConns: number
    maxConns: number
    /** SQL 执行线程水位（threads_running） */
    threadsRunning: number
    qps: number
    slowQueries: number
    /** 探测延迟 ms */
    latencyMs: number
    /** 是否连通（最新采样 connected；无采样视为 0） */
    connected: number
    availableMetrics: string[]
}

/** 趋势序列点（datasource_metric_series 派生，详情抽屉/仪表盘趋势用） */
export interface DbMetricTrendPoint {
    t: string
    activeConns: number
    threadsRunning: number
    qps: number
    slowQueries: number
    connUsedPct: number
    latencyMs: number
    availableMetrics: string[]
}

function metricKeys(metric?: OpsDatasourceMetric): string[] {
    if (!metric) return []
    try {
        const extra = JSON.parse(metric.extraJson || '{}') as { available_metrics?: string[] }
        if (Array.isArray(extra.available_metrics)) return extra.available_metrics
    } catch { /* legacy metrics have no availability marker */ }
    return ['active_conns', 'max_conns', 'threads_running', 'qps', 'slow_queries', 'latency_ms']
}

export function hasDbMetric(ds: Pick<Datasource, 'availableMetrics'>, key: string): boolean {
    if (key === 'conn_used_pct') return ds.availableMetrics.includes('active_conns') && ds.availableMetrics.includes('max_conns')
    if (key === 'qps' || key === 'slow_queries') return ds.availableMetrics.includes(key)
    if (key === 'latency_ms') return ds.availableMetrics.includes('latency_ms') || ds.availableMetrics.length > 0
    return ds.availableMetrics.includes(key)
}

/** 数据源详情扩展 */
export interface DatasourceDetail extends Datasource {
    /** 近 60 分钟指标趋势序列 */
    trends: DbMetricTrendPoint[]
    /** 最近 SQL 执行记录 */
    recentSql: {
        id: string
        ts: number
        sqlText: string
        sqlType: string
        risk: string
        status: string
        operator: string
        duration: number
        rowsAffected?: number
    }[]
}

export type AddDatasourceInput = AddDatasourcePayload
export type EditDatasourceInput = Omit<UpdateDatasourcePayload, 'id'>

/** 后端 PO → 前端 Datasource（合并最新指标水位） */
function toDatasource(po: OpsDatasource, latest?: OpsDatasourceMetric): Datasource {
    return {
        id: po.id,
        name: po.name || po.host,
        dbType: po.dbType,
        host: po.host,
        port: po.port,
        database: po.database,
        username: po.username,
        authType: po.authType,
        sslMode: po.sslMode,
        driverParams: po.driverParams,
        tags: po.tags ? po.tags.split(',').filter(Boolean) : [],
        location: po.location,
        status: po.status,
        lastConnectedAt: po.lastConnectedAt,
        groupId: po.groupId || '',
        connUsedPct: latest ? Math.round(latest.connUsedPct * 10) / 10 : 0,
        activeConns: latest?.activeConns ?? 0,
        maxConns: latest?.maxConns ?? 0,
        threadsRunning: latest?.threadsRunning ?? 0,
        qps: latest ? Math.round(latest.qps * 10) / 10 : 0,
        slowQueries: latest?.slowQueries ?? 0,
        latencyMs: latest ? Math.round(latest.latencyMs) : 0,
        connected: latest?.connected ?? 0,
        availableMetrics: metricKeys(latest),
    }
}

/** 采样点 → 趋势序列点 */
export function toDbTrendPoint(p: OpsDatasourceMetric): DbMetricTrendPoint {
    const d = new Date(parseMetricTime(p.createTime))
    const t = `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`
    return {
        t,
        activeConns: p.activeConns,
        threadsRunning: p.threadsRunning,
        qps: Math.round(p.qps * 10) / 10,
        slowQueries: p.slowQueries,
        connUsedPct: Math.round(p.connUsedPct * 10) / 10,
        latencyMs: Math.round(p.latencyMs),
        availableMetrics: metricKeys(p),
    }
}

// 数据库安全管理：数据源资产对接 datasource_* 命令
export const useOpsDatasourcesStore = defineStore('opsDatasources', () => {
    const datasources = ref<Datasource[]>([])
    const keyword = ref('')
    const selectedTags = ref<string[]>([])
    const selectedStatuses = ref<string[]>([])
    const selectedLocations = ref<string[]>([])
    const selectedTypes = ref<string[]>([])
    const activeGroupId = ref<string | null>(null)

    const tags = computed(() => {
        const set = new Set<string>()
        datasources.value.forEach((d) => d.tags.forEach((t) => set.add(t)))
        return [...set]
    })

    const locations = computed(() => [...new Set(datasources.value.map((d) => d.location).filter(Boolean))])

    const filtered = computed(() => {
        const kw = keyword.value.trim().toLowerCase()
        return datasources.value.filter((d) => {
            const matchKw =
                !kw ||
                d.name.toLowerCase().includes(kw) ||
                d.host.toLowerCase().includes(kw) ||
                d.database.toLowerCase().includes(kw) ||
                d.dbType.toLowerCase().includes(kw)
            const matchTag = !selectedTags.value.length || selectedTags.value.some((tag) => d.tags.includes(tag))
            const matchStatus = !selectedStatuses.value.length || selectedStatuses.value.includes(d.status)
            const matchType = !selectedTypes.value.length || selectedTypes.value.includes(d.dbType)
            const matchLocation = !selectedLocations.value.length || selectedLocations.value.some((location) =>
                location === '__unset__' ? !d.location : d.location === location)
            const gid = activeGroupId.value
            const matchGroup = !gid
                || (gid === '__ungrouped__' ? !d.groupId : d.groupId === gid)
            return matchKw && matchTag && matchStatus && matchType && matchLocation && matchGroup
        })
    })

    const stats = computed(() => {
        const total = datasources.value.length
        // warning（告警）= 采集成功（连接可达）但存在未恢复告警，计入在线
        const online = datasources.value.filter((d) => d.status !== 'offline').length
        const warning = datasources.value.filter((d) => d.status === 'warning').length
        const offline = datasources.value.filter((d) => d.status === 'offline').length
        return { total, online, warning, offline }
    })

    async function load() {
        const [list, latest] = await Promise.all([
            $api.datasource.list(),
            $api.datasource.metricLatest().catch(() => [] as OpsDatasourceMetric[]),
        ])
        const latestByDs = new Map(latest.map((m) => [m.datasourceId, m]))
        datasources.value = list.map((po) => toDatasource(po, latestByDs.get(po.id)))
    }

    /** 详情：近 60 分钟指标趋势 + 最近 5 条 SQL 执行记录 */
    async function detail(id: string): Promise<DatasourceDetail | undefined> {
        const ds = datasources.value.find((d) => d.id === id)
        if (!ds) return undefined
        const [series, sqlPage] = await Promise.all([
            $api.datasource.metricSeries(id, 60).catch(() => [] as OpsDatasourceMetric[]),
            $api.datasource
                .sqlList({ datasourceId: id, page: 1, size: 5 })
                .catch(() => null),
        ])
        return {
            ...ds,
            trends: series.map(toDbTrendPoint),
            recentSql: sqlPage
                ? sqlPage.records.map((r: OpsSqlExecRecord) => ({
                    id: r.id,
                    ts: parseMetricTime(r.createTime),
                    sqlText: r.sqlText,
                    sqlType: r.sqlType,
                    risk: r.risk,
                    status: r.status,
                    operator: r.operator,
                    duration: r.duration,
                    rowsAffected: r.rowsAffected,
                }))
                : [],
        }
    }

    async function add(input: AddDatasourceInput): Promise<Datasource> {
        const po = await $api.datasource.add(input)
        await load()
        return toDatasource(po)
    }

    /** 批量导入：逐条走 add（后端自动加密凭证并触发连接测试），单条失败跳过，返回成功条数 */
    async function importMany(items: AddDatasourceInput[]): Promise<number> {
        let count = 0
        for (const item of items) {
            try {
                await $api.datasource.add(item)
                count += 1
            } catch {
                /* 单条失败不中断后续导入 */
            }
        }
        await load()
        return count
    }

    async function update(id: string, input: EditDatasourceInput) {
        // 后端部分更新：未传 credential 时保留原加密凭证
        await $api.datasource.update({ id, ...input })
        await load()
    }

    async function remove(id: string) {
        await $api.datasource.remove(id)
        await load()
    }

    async function testConnection(id: string) {
        const result = await $api.datasource.testConnection(id)
        await load()
        return result
    }

    /** 手动触发立即采集一次（默认全部） */
    async function refresh(id?: string) {
        const result = await $api.datasource.refresh(id)
        await load()
        return result
    }

    function setStatus(id: string, status: Datasource['status']) {
        const d = datasources.value.find((x) => x.id === id)
        if (d) d.status = status
    }

    return {
        datasources,
        keyword,
        selectedTags,
        selectedStatuses,
        selectedLocations,
        selectedTypes,
        locations,
        activeGroupId,
        tags,
        filtered,
        stats,
        load,
        detail,
        add,
        importMany,
        update,
        remove,
        testConnection,
        refresh,
        setStatus,
    }
})
