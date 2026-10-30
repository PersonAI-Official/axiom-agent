<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { ElMessage } from 'element-plus'
import {
    Activity,
    AlertTriangle,
    Boxes,
    CircleCheck,
    MessagesSquare,
    MoreVertical,
    Pencil,
    Play,
    PlugZap,
    Plus,
    RefreshCw,
    ScanSearch,
    Search,
    Trash2,
    X,
} from 'lucide-vue-next'
import PageHeader from '../components/PageHeader.vue'
import StatCard from '../components/StatCard.vue'
import ResourceDetailDrawer from '../components/ResourceDetailDrawer.vue'
import ResourceUpsertDialog from '../components/ResourceUpsertDialog.vue'
import ResourceDiscoverDialog from '../components/ResourceDiscoverDialog.vue'
import { useOpsChatStore } from '../stores/chat'
import { useOpsNavStore } from '../stores/nav'
import resourceApi, {
    type ResourceFilter,
    type ResourceListItem,
    type TopologyGraph,
    type TopologyGraphNode,
    type ResourceProfile,
    type ResourceStatus,
    type ResourceSummary,
} from '@/api/moudels/resource'

/**
 * 中间件与应用管理（15-中间件与应用管理设计 §5）
 *
 * 页面定位：非主机、非 SQL 数据源的运维资产统一入口。
 * 列表按「问题清单」组织——每行只给 1 个诊断指标 + 微图，先回答"哪里不对"，
 * 再让人点进详情看全量指标；不做成"指标大表格"，避免每类中间件指标异构导致列无效。
 */
const route = useRoute()
const router = useRouter()
const chat = useOpsChatStore()
const opsNav = useOpsNavStore()
const resources = ref<ResourceListItem[]>([])
const summary = ref<ResourceSummary | null>(null)
const profiles = ref<ResourceProfile[]>([])
const loading = ref(false)
const refreshing = ref(false)
const failure = (e: unknown) => ElMessage.error(String((e as Error)?.message ?? e))
const success = (text: string) => ElMessage.success(text)

const keyword = ref('')
const kind = ref<'' | 'middleware' | 'app'>('')
const typeCode = ref('')
const status = ref<'' | ResourceStatus>('')
const onlyProblem = ref(false)
/** 承载主机筛选（多选）：值为主机 id，空数组 = 全部主机 */
const hostFilter = ref<string[]>([])

/**
 * 承载主机筛选选项：主机 id → 名称。
 *
 * 只列真正承载了资产的服务器：来源是「资源列表的主机」+「拓扑里 runs_on 边指向的主机」，
 * 与表格「承载主机」列同源，选中后不会出现没有资产的主机。
 * 资源列表本身受其它筛选影响，故选项只增不减：切换类型 / 状态时已选主机不会从下拉里消失。
 */
const hostOptions = ref<Array<{ id: string; name: string }>>([])

function rememberHosts(entries: Array<{ id?: string | null; name?: string | null }>) {
    const known = new Map(hostOptions.value.map((item) => [item.id, item.name]))
    for (const entry of entries) {
        const id = (entry.id ?? '').trim()
        if (!id) continue
        const name = (entry.name ?? '').trim()
        if (name) known.set(id, name)
        else if (!known.has(id)) known.set(id, id)
    }
    hostOptions.value = [...known]
        .map(([id, name]) => ({ id, name }))
        .sort((a, b) => a.name.localeCompare(b.name))
}

const detailOpen = ref(false)
const detailId = ref<string | null>(null)
const upsertOpen = ref(false)
const editing = ref<ResourceListItem | null>(null)
/** 从「仅观测」行点「纳管」时预填到新增弹窗 */
const createPreset = ref<{ typeCode: string; name: string; address: string; serverId: string } | null>(null)
const discoverOpen = ref(false)

const apps = computed(() => resources.value.filter((item) => item.kind === 'app'))

const statusOptions: Array<{ key: '' | ResourceStatus; label: string }> = [
    { key: '', label: '全部状态' },
    { key: 'offline', label: '不可达' },
    { key: 'warning', label: '告警中' },
    { key: 'online', label: '正常' },
    { key: 'unknown', label: '待采集' },
]

const kindOptions: Array<{ key: '' | 'middleware' | 'app' | 'agent'; label: string }> = [
    { key: '', label: '全部资产' },
    { key: 'middleware', label: '中间件' },
    { key: 'app', label: '应用' },
    { key: 'agent', label: '监控组件' },
]

/** 类型下拉只列当前 kind 下的类型，避免选了「应用」却出现 Redis */
const typeOptions = computed(() =>
    profiles.value.filter((profile) => !kind.value || profile.kind === kind.value)
)

function currentFilter(): ResourceFilter {
    return {
        keyword: keyword.value.trim() || undefined,
        kind: kind.value || undefined,
        typeCode: typeCode.value || undefined,
        status: status.value || undefined,
    }
}

const isProblem = (item: ResourceListItem) =>
    item.status === 'offline' || item.status === 'warning' || item.alertCount > 0

/** 目标主机命中：未选主机 = 全部命中（客户端过滤，和「只看有问题的」同一口径） */
const hostMatched = (serverId: string | undefined) =>
    !hostFilter.value.length || hostFilter.value.includes(serverId ?? '')

const visibleResources = computed(() =>
    resources.value.filter((item) => (!onlyProblem.value || isProblem(item)) && hostMatched(item.serverId))
)


/** 承载主机可能多个（K8s 负载分布在多节点）：表格里只显示第一个 +N，完整值放 tooltip */
function compactHosts(value: string | undefined, limit = 1): string {
    const parts = (value ?? '').split('/').map((part) => part.trim()).filter(Boolean)
    if (!parts.length) return '—'
    if (parts.length <= limit) return parts.join(' / ')
    return `${parts[0]} +${parts.length - limit}`
}
/** 拓扑图里的「自动发现、尚未纳管」节点：主机应用 + K8s 负载 */
const discovered = ref<TopologyGraph>({ nodes: [], edges: [], message: '' })
const showUnmanaged = ref(true)

/** 从「进程名 :端口」里取端口（拓扑节点名形如 redis-sentinel :26379） */
function portFromName(name: string): number {
    const match = name.match(/:\s*(\d{2,5})\s*$/)
    return match ? Number(match[1]) : 0
}

/** 观测进程能直接纳管的类型：有采集器才给「纳管」，其余保持只读观察 */
function manageableTypeCode(node: TopologyGraphNode): string {
    if (node.kind === 'workload') return ''
    if (node.subKind === 'agent') return 'exporter'
    const lower = node.name.toLowerCase()
    const port = portFromName(node.name)
    if (lower.includes('sentinel') || port === 26379) return 'redis-sentinel'
    if (lower.startsWith('java') || lower.includes('java ') || port === 8080) return 'java-app'
    if (
        lower.includes('exporter') ||
        lower.includes('vmagent') ||
        [9100, 9104, 9113, 9114, 9121, 9153, 9187, 9256, 9273, 9308, 8429].includes(port)
    ) {
        return 'exporter'
    }
    return ''
}

const discoveredRows = computed(() => {
    const servers = new Map(
        discovered.value.nodes
            .filter((node) => node.kind === 'server')
            .map((node) => [node.id, { name: node.name, host: node.sub || '' }])
    )
    const hosts = new Map<string, string[]>()
    const hostIds = new Map<string, string[]>()
    const hostAddress = new Map<string, string>()
    const depCount = new Map<string, number>()
    for (const edge of discovered.value.edges) {
        if (edge.edgeKind === 'runs_on') {
            const server = servers.get(edge.to)
            if (!server) continue
            const names = hosts.get(edge.from) ?? []
            if (!names.includes(server.name)) names.push(server.name)
            hosts.set(edge.from, names)
            const ids = hostIds.get(edge.from) ?? []
            if (!ids.includes(edge.to)) ids.push(edge.to)
            hostIds.set(edge.from, ids)
            if (server.host && !hostAddress.has(edge.from)) hostAddress.set(edge.from, server.host)
        }
        if (edge.edgeKind === 'depends') {
            depCount.set(edge.from, (depCount.get(edge.from) ?? 0) + 1)
        }
    }
    return discovered.value.nodes
        .filter((node) => node.kind === 'app' || node.kind === 'workload')
        .map((node) => {
            const port = portFromName(node.name)
            const host = hostAddress.get(node.id) ?? ''
            return {
                id: node.id,
                name: node.name,
                kind: node.kind,
                kindLabel:
                    node.kind === 'workload'
                        ? 'K8s 负载'
                        : node.subKind === 'agent'
                            ? '监控组件'
                            : node.subKind === 'middleware'
                                ? '中间件进程'
                                : '主机应用',
                sub: node.sub,
                hosts: (hosts.get(node.id) ?? []).join(' / '),
                /** 多承载主机（K8s 负载跨节点）按 id 保存，供主机筛选精确命中 */
                hostIds: hostIds.get(node.id) ?? [],
                deps: depCount.get(node.id) ?? 0,
                typeCode: manageableTypeCode(node),
                serverId: hostIds.get(node.id)?.[0] ?? node.serverId ?? '',
                address: host && port ? `${host}:${port}` : '',
            }
        })
        .sort((a, b) => a.kind.localeCompare(b.kind) || a.name.localeCompare(b.name))
})

/** 合并成一张表：纳管资产在前，自动发现（未纳管）在后 */
const mergedRows = computed(() => {
    const rows: Array<
        | { key: string; type: 'managed'; item: ResourceListItem }
        | { key: string; type: 'discovered'; row: (typeof discoveredRows.value)[number] }
    > = visibleResources.value.map((item) => ({ key: `m:${item.id}`, type: 'managed', item }))
    const filtered = Boolean(kind.value || typeCode.value || status.value || onlyProblem.value)
    if (!showUnmanaged.value || filtered) return rows
    const kw = keyword.value.trim().toLowerCase()
    // 已经在「纳管资产」里的同名同地址对象不再重复列成「仅观测」
    // （自动纳管成功后，拓扑里仍留着原始进程节点）
    const managedAddresses = new Set(
        visibleResources.value.map((item) => item.address.trim()).filter(Boolean)
    )
    const managedNames = new Set(
        visibleResources.value.map((item) => `${item.serverName ?? ''}|${item.name.trim()}`)
    )
    for (const row of discoveredRows.value) {
        if (kw && !`${row.name} ${row.hosts}`.toLowerCase().includes(kw)) continue
        // 仅观测对象同样按承载主机过滤：多主机负载命中任一选中主机即保留
        if (hostFilter.value.length && !row.hostIds.some((id) => hostFilter.value.includes(id))) continue
        if (row.address && managedAddresses.has(row.address)) continue
        if (managedNames.has(`${row.hosts.split(' / ')[0] ?? ''}|${row.name.trim()}`)) continue
        rows.push({ key: `d:${row.id}`, type: 'discovered', row })
    }
    return rows
})

const unmanagedCount = computed(() => mergedRows.value.filter((row) => row.type === 'discovered').length)

async function loadAll(showLoading = true) {
    if (showLoading) loading.value = true
    try {
        const [list, stat, graph] = await Promise.all([
            resourceApi.list(currentFilter()),
            resourceApi.summary(),
            resourceApi.topology().catch(() => ({ nodes: [], edges: [], message: '' }) as TopologyGraph),
        ])
        resources.value = list
        summary.value = stat
        discovered.value = graph
        // 只把「部署在上面的主机」纳入筛选项：runs_on 边覆盖纳管资源、观测进程与 K8s 负载
        const carryingHostIds = new Set(
            graph.edges.filter((edge) => edge.edgeKind === 'runs_on').map((edge) => edge.to)
        )
        rememberHosts([
            ...list.map((item) => ({ id: item.serverId, name: item.serverName })),
            ...graph.nodes
                .filter((node) => node.kind === 'server' && carryingHostIds.has(node.id))
                .map((node) => ({ id: node.id, name: node.name })),
        ])
    } catch (e) {
        failure(e)
    } finally {
        loading.value = false
    }
}

async function refreshCollect() {
    refreshing.value = true
    try {
        await resourceApi.collectAll()
        window.setTimeout(() => loadAll(false), 1500)
    } catch (e) {
        failure(e)
    } finally {
        refreshing.value = false
    }
}

function onDetailMissing() {
    detailOpen.value = false
    if (typeof route.query.id === 'string') void router.replace({ query: {} })
    ElMessage.warning('该资源不存在或已被删除，已关闭详情')
}

function openDetail(item: ResourceListItem) {
    detailId.value = item.id
    detailOpen.value = true
}

function openCreate() {
    editing.value = null
    createPreset.value = null
    upsertOpen.value = true
}

/** 仅观测对象 → 带类型 / 名称 / 地址的无损预填，用户补凭证后保存即可 */
function openCreateFromObserved(row: (typeof discoveredRows.value)[number]) {
    if (!row.typeCode) return
    editing.value = null
    createPreset.value = {
        typeCode: row.typeCode,
        name: row.name,
        address: row.address,
        serverId: row.serverId,
    }
    upsertOpen.value = true
}

/* 行内操作菜单：参考服务器管理，Teleport 到 body + fixed 定位，避免被卡片 overflow 裁剪 */
const menuId = ref<string | null>(null)
const MENU_WIDTH = 148
const MENU_HEIGHT = 128
const menuPos = ref<{ left: number; top?: number; bottom?: number }>({ left: 0 })
const menuStyle = computed(() => {
    const style: Record<string, string> = { left: `${menuPos.value.left}px` }
    if (menuPos.value.top !== undefined) style.top = `${menuPos.value.top}px`
    if (menuPos.value.bottom !== undefined) style.bottom = `${menuPos.value.bottom}px`
    return style
})

function toggleMenu(id: string, e: MouseEvent) {
    if (menuId.value === id) {
        menuId.value = null
        return
    }
    const rect = (e.currentTarget as HTMLElement).getBoundingClientRect()
    const left = Math.max(8, rect.right - MENU_WIDTH)
    const spaceBelow = window.innerHeight - rect.bottom
    if (spaceBelow >= MENU_HEIGHT + 8 || rect.top < MENU_HEIGHT + 8) {
        menuPos.value = { left, top: rect.bottom + 4 }
    } else {
        menuPos.value = { left, bottom: window.innerHeight - rect.top + 4 }
    }
    menuId.value = id
}

function openEdit(item: ResourceListItem) {
    editing.value = item
    createPreset.value = null
    upsertOpen.value = true
}

async function quickTest(item: ResourceListItem) {
    try {
        const result = await resourceApi.test(item.id)
        if (result.ok) {
            success(
                `${item.name} 检测成功：${result.samples
                    .slice(0, 4)
                    .map((s) => `${s.label} ${Number(s.value.toFixed(1))}${s.unit}`)
                    .join(' · ')}`,
            )
        } else {
            failure(new Error(`${item.name} 检测失败：${result.statusText}`))
        }
        await loadAll()
    } catch (e) {
        failure(e)
    }
}

/**
 * 便捷排查：新建会话（自动绑定承载主机）→ 跳到会话页 → 发送带上下文的排查请求。
 * 上下文由后端组装（资源 / 主机 / 最新指标 / 阈值 / 采集日志 / 告警），
 * 智能体据此可直接对该主机执行只读排查命令。
 */
async function openChat(item: ResourceListItem) {
    if (openingChat.value) return
    openingChat.value = true
    try {
        const context = await resourceApi.chatContext(item.id)
        await chat.newSession(context.serverIds, context.title)
        opsNav.go('chat')
        await chat.send(context.content)
    } catch (e) {
        failure(e)
    } finally {
        openingChat.value = false
    }
}

const openingChat = ref(false)

async function removeResource(item: ResourceListItem) {
    if (!window.confirm(`确认删除资源「${item.name}」？其指标、规则、采集日志与告警将一并清理。`)) return
    try {
        await resourceApi.remove(item.id)
        if (detailId.value === item.id) detailOpen.value = false
        await loadAll(false)
        success(`已删除 ${item.name}`)
    } catch (e) {
        failure(e)
    }
}

function onDeleted(id: string) {
    if (detailId.value === id) detailOpen.value = false
    loadAll(false)
}

function onSelectRelated(id: string) {
    detailId.value = id
    detailOpen.value = true
}

function statusText(item: ResourceListItem) {
    if (!item.enabled) return '已停用'
    switch (item.status) {
    case 'online':
        return '正常'
    case 'warning':
        return '告警中'
    case 'offline':
        return '不可达'
    default:
        return '待采集'
    }
}

function statusDot(item: ResourceListItem) {
    if (!item.enabled) return 'ops-dot--faint'
    switch (item.status) {
    case 'online':
        return 'ops-dot--ok'
    case 'warning':
        return 'ops-dot--warn'
    case 'offline':
        return 'ops-dot--danger'
    default:
        return 'ops-dot--faint'
    }
}

function formatMetric(value: number | null | undefined, unit: string, precision = 1) {
    if (value == null || !Number.isFinite(value)) return '—'
    return `${value.toFixed(precision)}${unit}`
}

interface DiagnosticLine {
    key: string
    label: string
    unit: string
    precision: number
    value: number | null | undefined
}

/// 诊断指标行：优先用后端多诊断指标；老数据退回单指标字段
function diagnosticLines(item: ResourceListItem): DiagnosticLine[] {
    const list = item.diagnostics ?? []
    if (list.length) {
        return list.map((d) => ({ key: d.key, label: d.label, unit: d.unit, precision: d.precision ?? 1, value: d.value }))
    }
    if (!item.diagnosticLabel) return []
    return [{
        key: item.diagnosticKey,
        label: item.diagnosticLabel,
        unit: item.diagnosticUnit,
        precision: 1,
        value: item.diagnosticValue,
    }]
}

let timer: number | undefined

onMounted(async () => {
    try {
        profiles.value = await resourceApi.profiles()
    } catch {
        profiles.value = []
    }
    await loadAll()
    // 从服务器详情「承载资源」跳过来时自动展开详情（?id=xxx）
    const queryId = typeof route.query.id === 'string' ? route.query.id : ''
    if (queryId) {
        if (resources.value.some((item) => item.id === queryId)) {
            detailId.value = queryId
            detailOpen.value = true
        } else {
            ElMessage.warning('该资源不存在或已被删除，已跳过打开详情')
            void router.replace({ query: {} })
        }
    }
    // 采集周期 60s，页面每 60s 轻量刷新一次（不打断详情抽屉的独立请求）
    timer = window.setInterval(() => loadAll(false), 60_000)
})

onBeforeUnmount(() => {
    if (timer) window.clearInterval(timer)
})
</script>

<template>
  <div class="resources-page" @click="menuId = null">
    <PageHeader
      eyebrow="// middleware & app"
      title="中间件与应用"
      subtitle="中间件与业务应用的统一运维入口：采集、告警与依赖关系"
    >
      <template #actions>
        <button class="ops-btn-ghost header-btn" :disabled="refreshing" @click="refreshCollect">
          <RefreshCw :size="14" :class="{ 'ops-animate-spin': refreshing }" />
          {{ refreshing ? '采集中…' : '立即刷新' }}
        </button>
        <button class="ops-btn-ghost header-btn" @click="discoverOpen = true">
          <ScanSearch :size="14" />
          自动发现
        </button>
        <button class="ops-btn-primary header-btn" @click="openCreate">
          <Plus :size="14" />
          新增资源
        </button>
      </template>
    </PageHeader>

    <!-- 状态卡 -->
    <div class="stat-grid">
      <StatCard
        label="纳管资产"
        :value="summary?.total ?? 0"
        unit="个"
        :icon="Boxes"
        tone="accent"
        :foot="`中间件 ${summary?.middlewareTotal ?? 0} · 应用 ${summary?.appTotal ?? 0} · 待采集 ${summary?.unknown ?? 0}`"
      />
      <StatCard label="正常" :value="summary?.online ?? 0" unit="个" :icon="CircleCheck" tone="ok" />
      <StatCard
        label="告警中"
        :value="summary?.warning ?? 0"
        unit="个"
        :icon="AlertTriangle"
        :tone="(summary?.warning ?? 0) > 0 ? 'warn' : 'ok'"
      />
      <StatCard
        label="不可达"
        :value="summary?.offline ?? 0"
        unit="个"
        :icon="PlugZap"
        :tone="(summary?.offline ?? 0) > 0 ? 'danger' : 'ok'"
      />
    </div>

    <!-- 筛选 -->
    <div class="ops-card filter-bar">
      <div class="search-box">
        <Search :size="14" class="search-icon" />
        <input
          v-model="keyword"
          class="ops-input ops-mono search-input"
          placeholder="搜索名称 / 地址"
          @keyup.enter="loadAll(false)"
        />
      </div>
      <el-select v-model="kind" class="filter-select" placeholder="资产类型" @change="typeCode = ''; loadAll(false)">
        <el-option v-for="opt in kindOptions" :key="opt.key" :label="opt.label" :value="opt.key" />
      </el-select>
      <el-select v-model="typeCode" class="filter-select" placeholder="具体类型" clearable @change="loadAll(false)">
        <el-option v-for="opt in typeOptions" :key="opt.typeCode" :label="opt.label" :value="opt.typeCode" />
      </el-select>
      <el-select v-model="status" class="filter-select" placeholder="状态" @change="loadAll(false)">
        <el-option v-for="opt in statusOptions" :key="opt.key" :label="opt.label" :value="opt.key" />
      </el-select>
      <el-select
        v-model="hostFilter"
        class="filter-select filter-select--host"
        multiple
        filterable
        clearable
        collapse-tags
        collapse-tags-tooltip
        placeholder="承载主机"
        aria-label="按承载主机筛选"
      >
        <el-option v-for="host in hostOptions" :key="host.id" :label="host.name" :value="host.id" />
      </el-select>
      <label class="filter-check ops-mono-tag">
        <input v-model="onlyProblem" type="checkbox" />
        <span>只看有问题的</span>
      </label>
      <label class="filter-check ops-mono-tag" title="同时展示依赖拓扑里发现、但还没有采集器的进程 / 应用 / K8s 负载">
        <input v-model="showUnmanaged" type="checkbox" />
        <span>显示仅观测</span>
      </label>
      <button class="ops-btn-ghost header-btn" :disabled="loading" @click="loadAll()">
        <RefreshCw :size="14" :class="{ 'ops-animate-spin': loading }" />
        刷新
      </button>
    </div>

    <!-- 问题清单 -->
    <div class="ops-card table-card">
      <div class="table-scroll">
      <table class="asset-table">
        <thead>
          <tr>
            <th class="ops-mono-tag">状态</th>
            <th class="ops-mono-tag">名称 / 类型</th>
            <th class="ops-mono-tag">地址</th>
            <th class="ops-mono-tag">诊断指标</th>
            <th class="ops-mono-tag">承载主机</th>
            <th class="ops-mono-tag th-right">操作</th>
          </tr>
        </thead>
        <tbody>
          <tr
            v-for="entry in mergedRows"
            :key="entry.key"
            class="asset-row"
            :class="
              entry.type === 'managed'
                ? { 'is-problem': isProblem(entry.item), 'is-disabled': !entry.item.enabled }
                : 'is-unmanaged'
            "
            @click="entry.type === 'managed' && openDetail(entry.item)"
          >
            <template v-if="entry.type === 'managed'">
            <td>
              <span class="status-cell">
                <span class="ops-dot" :class="statusDot(entry.item)" />
                <span class="status-text">{{ statusText(entry.item) }}</span>
                <span
                  v-if="entry.item.needsAuth"
                  class="auth-badge"
                  title="采集已连通但鉴权失败，点击补充账号/密码"
                  @click.stop="openEdit(entry.item)"
                >需认证</span>
                <span v-if="entry.item.dataPlane !== 'collect'" class="plane-badge ops-mono-tag">{{ entry.item.dataPlaneLabel }}</span>
                <span
                  v-if="entry.item.alertCount"
                  class="alert-badge"
                  :class="{ critical: entry.item.status === 'offline' }"
                  :title="`${entry.item.alertCount} 个未恢复告警`"
                  @click.stop="openDetail(entry.item)"
                >
                  <AlertTriangle :size="11" />{{ entry.item.alertCount }}
                </span>
              </span>
            </td>
            <td>
              <div class="name-cell">
                <span class="name">{{ entry.item.name }}</span>
                <span class="sub ops-mono-tag">
                  {{ entry.item.typeLabel }}
                  <template v-if="entry.item.kind === 'app'"> · {{ entry.item.memberCount }} 个实例</template>
                  <template v-else-if="entry.item.kind === 'middleware' && entry.item.appName"> · 归属 {{ entry.item.appName }}</template>
                </span>
              </div>
            </td>
            <td class="ops-mono addr">{{ entry.item.address || '—' }}</td>
            <td>
              <div v-if="diagnosticLines(entry.item).length" class="metric-list">
                <div
                  v-for="(diag, index) in diagnosticLines(entry.item)"
                  :key="diag.key"
                  class="metric-line"
                  :class="{ 'metric-line--primary': index === 0 }"
                >
                  <span class="metric-label">{{ diag.label }}</span>
                  <span
                    class="metric-value"
                    :class="{
                      'ops-tone-danger': entry.item.status === 'offline' && index === 0,
                      'ops-tone-warn': entry.item.status === 'warning' && index === 0,
                    }"
                  >
                    {{ formatMetric(diag.value, '', diag.precision)
                    }}<small v-if="diag.unit" class="metric-unit">{{ diag.unit }}</small>
                  </span>
                </div>
              </div>
              <span v-else class="ops-mono-tag ops-text-faint">仅探活</span>
            </td>
            <td class="host-cell">
              <span class="ops-mono-tag host-text" :title="entry.item.serverName || '—'">{{ compactHosts(entry.item.serverName) }}</span>
            </td>
            <td class="th-right">
              <div class="row-actions" @click.stop>
                <button
                    class="icon-btn"
                    title="会话：让智能体排查这个中间件"
                    :disabled="openingChat"
                    @click="openChat(entry.item)"
                >
                    <MessagesSquare :size="14" />
                </button>
                <button class="icon-btn" title="更多操作" @click="toggleMenu(entry.item.id, $event)">
                    <MoreVertical :size="14" />
                </button>
                <Teleport to="body">
                  <div v-if="menuId === entry.item.id" class="ops-card context-menu" :style="menuStyle">
                    <button class="menu-item" @click="menuId = null; quickTest(entry.item)">
                      <Play :size="13" /> 立即检测
                    </button>
                    <button class="menu-item" @click="menuId = null; openEdit(entry.item)">
                      <Pencil :size="13" /> 编辑
                    </button>
                    <div class="menu-divider" />
                    <button class="menu-item menu-item--danger" @click="menuId = null; removeResource(entry.item)">
                      <Trash2 :size="13" /> 删除
                    </button>
                  </div>
                </Teleport>
              </div>
            </td>
            </template>
            <template v-else>
              <td>
                <span class="status-cell">
                  <span class="ops-dot" />
                  <span class="status-text">仅观测</span>
                  <span class="plane-badge ops-mono-tag">自动发现</span>
                </span>
              </td>
              <td>
                <div class="name-cell">
                  <span class="name">{{ entry.row.name }}</span>
                  <span class="sub ops-mono-tag">
                    {{ entry.row.kindLabel }} ·
                    {{ entry.row.kind === 'workload' ? 'K8s 对象引用' : '连接观测' }}
                  </span>
                </div>
              </td>
              <td class="ops-mono addr">{{ entry.row.address || '—' }}</td>
              <td><span class="ops-mono-tag">依赖 {{ entry.row.deps || 0 }} 个中间件</span></td>
              <td class="host-cell">
                <span class="ops-mono-tag host-text" :title="entry.row.hosts || '—'">{{ compactHosts(entry.row.hosts) }}</span>
              </td>
              <td class="th-right">
                <button
                  v-if="entry.row.typeCode"
                  class="ops-btn-ghost header-btn observed-action"
                  title="用这个进程的地址 / 端口新建资源，补凭证后即可采集"
                  @click.stop="openCreateFromObserved(entry.row)"
                >
                  纳管
                </button>
                <span v-else class="ops-mono-tag ops-text-faint">—</span>
              </td>
            </template>
          </tr>
        </tbody>
      </table>
      </div>

      <div v-if="loading && !resources.length" class="empty-row">加载中…</div>
      <div v-else-if="!mergedRows.length" class="empty-row">
        <template v-if="hostFilter.length">所选承载主机下没有匹配的资产：换个主机，或清除「承载主机」筛选</template>
        <template v-else-if="onlyProblem">当前没有异常资产，全部采集正常</template>
        <template v-else>
          还没有纳管任何中间件：点「自动发现」从已采集主机的服务基线里导入，或手动「新增资源」
        </template>
      </div>

      <div class="table-foot">
        <span>
          共 {{ visibleResources.length }} 个纳管资产<template v-if="unmanagedCount">，另有 {{ unmanagedCount }} 个仅观测对象</template>
        </span>
      </div>
    </div>

    <ResourceDetailDrawer
      :open="detailOpen"
      :resource-id="detailId"
      :all-resources="resources"
      @close="detailOpen = false"
      @missing="onDetailMissing"
      @edit="openEdit"
      @deleted="onDeleted"
      @select="onSelectRelated"
    />

    <ResourceUpsertDialog
      :open="upsertOpen"
      :profiles="profiles"
      :editing="editing"
      :apps="apps"
      :preset="createPreset"
      @close="upsertOpen = false"
      @saved="loadAll(false)"
    />

    <ResourceDiscoverDialog :open="discoverOpen" @close="discoverOpen = false" @imported="loadAll(false)" />
  </div>
</template>
<style scoped lang="scss">
.stat-grid {
  margin-bottom: 16px;
  display: grid;
  grid-template-columns: repeat(2, 1fr);
  gap: 16px;

  @media (min-width: 1024px) {
    grid-template-columns: repeat(4, 1fr);
  }
}

/* ---------- 筛选条 ---------- */

.filter-bar {
  margin-bottom: 12px;
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 12px;
  padding: 12px;
}

.search-box {
  position: relative;
  flex: 1 1 220px;
  min-width: 200px;
}

.search-icon {
  position: absolute;
  left: 12px;
  top: 50%;
  transform: translateY(-50%);
  color: var(--app-text-tertiary);
  pointer-events: none;
}

.search-box .search-input {
  padding-left: 36px;
  font-size: 14px;
}

.filter-select {
  flex: 0 0 150px;
  width: 150px;
}

/* 承载主机名普遍偏长，给多选标签留更宽的位置 */
.filter-select--host {
  flex: 0 0 190px;
  width: 190px;
}

.filter-check {
  display: inline-flex;
  flex-shrink: 0;
  align-items: center;
  gap: 6px;
  font-size: 12px;
  color: var(--app-text-secondary);
  cursor: pointer;

  input {
    width: 14px;
    height: 14px;
    accent-color: var(--app-accent);
  }
}

/* ---------- 表格 ---------- */

.table-card {
  overflow: hidden;
}

.asset-table {
  width: 100%;
  font-size: 14px;
  border-collapse: collapse;

  th {
    border-bottom: 1px solid var(--app-line-dark);
    padding: 12px 16px;
    text-align: left;
    font-weight: 500;
    color: var(--app-text-secondary);
    white-space: nowrap;
  }

  td {
    padding: 10px 16px;
    border-bottom: 1px solid var(--app-line);
    vertical-align: middle;
  }

  tbody tr:last-child td {
    border-bottom: none;
  }
}

.th-right {
  text-align: right;
}

.asset-row {
  cursor: pointer;

  &:hover td {
    background: var(--app-bg-hover);
  }

  &.is-problem td:first-child {
    box-shadow: inset 2px 0 0 var(--app-danger);
  }

  &.is-disabled {
    opacity: 0.55;
  }
}

.status-cell {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  white-space: nowrap;

  .status-text {
    font-size: 13px;
  }

  .auth-badge {
    font-size: 10px;
    line-height: 16px;
    padding: 0 6px;
    border: 1px solid color-mix(in srgb, var(--app-warning) 45%, transparent);
    border-radius: 999px;
    color: var(--app-warning);
    background: color-mix(in srgb, var(--app-warning) 12%, transparent);
    cursor: pointer;

    &:hover {
      background: color-mix(in srgb, var(--app-warning) 20%, transparent);
    }
  }

  .plane-badge {
    font-size: 10px;
    padding: 1px 6px;
    border: 1px solid var(--app-line-dark);
    border-radius: 999px;
    color: var(--app-text-tertiary);
  }
}

.name-cell {
  display: flex;
  flex-direction: column;
  gap: 3px;
  min-width: 0;

  .name {
    font-weight: 600;
    color: var(--app-text);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .sub {
    font-size: 11px;
    color: var(--app-text-tertiary);
  }
}

.addr {
  font-size: 12px;
  color: var(--app-text-secondary);
  white-space: nowrap;
}

// 诊断指标：两列小表（标签左对齐、数值紧跟其后），多指标时数值起始位置对齐
.metric-list {
  display: grid;
  grid-template-columns: auto 1fr;
  column-gap: 8px;
  row-gap: 3px;
  align-items: baseline;
  white-space: nowrap;
}

.metric-line {
  display: contents;
}

.metric-label {
  font-size: 10px;
  color: var(--app-text-tertiary);
}

.metric-value {
  font-size: 12px;
  font-weight: 500;
  color: var(--app-text-muted);
  font-variant-numeric: tabular-nums;
}

.metric-unit {
  margin-left: 1px;
  font-size: 9px;
  font-weight: 500;
  color: var(--app-text-tertiary);
}

.metric-line--primary .metric-value {
  font-size: 13.5px;
  font-weight: 650;
  color: var(--app-text);
}

.alert-badge {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  padding: 1px 8px;
  border-radius: 999px;
  border: 1px solid var(--app-warning);
  color: var(--app-warning);
  font-size: 12px;

  &.critical {
    border-color: var(--app-danger);
    color: var(--app-danger);
  }
}

.host-cell {
  max-width: 170px;
}

.host-text {
  display: inline-block;
  max-width: 168px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  vertical-align: bottom;
  font-size: 12px;
  color: var(--app-text-tertiary);
}

.row-actions {
  display: inline-flex;
  align-items: center;
  gap: 2px;
}

.context-menu {
  position: fixed;
  z-index: 2000;
  width: 148px;
  overflow: hidden;
  padding: 4px 0;
  background: var(--app-white);
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-card);
  box-shadow: 0 8px 24px rgba(var(--app-black-rgb), 0.12);
}

.menu-item {
  display: flex;
  width: 100%;
  align-items: center;
  gap: 8px;
  border: none;
  background: transparent;
  padding: 6px 12px;
  font-size: 12px;
  color: var(--app-text-soft);
  cursor: pointer;

  &:hover {
    background: var(--app-bg-hover);
  }
}

.menu-item--danger {
  color: var(--app-danger);
}

.menu-divider {
  height: 1px;
  margin: 4px 0;
  background: var(--app-line-dark);
}

.icon-btn {
  display: grid;
  place-items: center;
  width: 28px;
  height: 28px;
  border: none;
  border-radius: var(--app-radius-xs);
  background: transparent;
  color: var(--app-text-secondary);
  cursor: pointer;

  &:hover {
    background: var(--app-bg-hover);
    color: var(--app-text);
  }

  &.danger:hover {
    color: var(--app-danger);
  }
}

.empty-row {
  padding: 48px 16px;
  text-align: center;
  font-size: 14px;
  color: var(--app-text-secondary);
}

.table-foot {
  display: flex;
  align-items: center;
  justify-content: space-between;
  border-top: 1px solid var(--app-line-dark);
  padding: 12px 16px;
  font-size: 12px;
  color: var(--app-text-secondary);
}

</style>
