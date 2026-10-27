<script setup lang="ts">
/**
 * 依赖拓扑（全局）
 *
 * 只保留两种总览视图：
 *  - 网状图：力导向自由布局，看整体聚集与孤岛
 *  - 环形图：节点排圆周、弦表示依赖，看谁被依赖最多
 * 两个视图都支持滚轮缩放、拖空白平移、复位；明细点节点在右侧面板看。
 */
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { Network, RefreshCw, Search, X } from 'lucide-vue-next'
import PageHeader from '../components/PageHeader.vue'
import resourceApi, {
    type TopologyGraph,
    type TopologyGraphEdge,
    type TopologyGraphNode,
} from '@/api/moudels/resource'

const graph = ref<TopologyGraph>({ nodes: [], edges: [], message: '' })
const loading = ref(false)
const errorText = ref('')
const excludeOrphans = ref(true)
const keyword = ref('')
const selectedServers = ref<string[]>([])
const selectedTypes = ref<NodeType[]>([])
const selectedOrigins = ref<string[]>([])
const hoveredId = ref('')
const selectedId = ref('')

type ViewMode = 'network' | 'circle'
const viewMode = ref<ViewMode>('network')
const viewTabs: Array<{ key: ViewMode; label: string; hint: string }> = [
    { key: 'network', label: '网状图', hint: '自由布局，看整体聚集；滚轮缩放、拖空白平移' },
    { key: 'circle', label: '环形图', hint: '节点排在圆周上，看谁被依赖最多' },
]
const viewHint = computed(() => viewTabs.find((tab) => tab.key === viewMode.value)?.hint ?? '')

async function load() {
    loading.value = true
    errorText.value = ''
    try {
        graph.value = await resourceApi.topology()
    } catch (e) {
        errorText.value = String((e as Error)?.message ?? e)
        graph.value = { nodes: [], edges: [], message: '' }
    } finally {
        loading.value = false
    }
}
onMounted(load)

const nodeById = computed(() => new Map(graph.value.nodes.map((node) => [node.id, node])))

const serverOptions = computed(() =>
    graph.value.nodes
        .filter((node) => node.kind === 'server')
        .map((node) => ({ id: node.id, name: node.name }))
        .sort((a, b) => a.name.localeCompare(b.name))
)

const typeOptions: Array<{ value: NodeType; label: string }> = [
    { value: 'server', label: '服务器' },
    { value: 'middleware', label: '中间件' },
    { value: 'app', label: '主机应用 / 应用资源' },
    { value: 'process', label: '中间件进程' },
    { value: 'agent', label: '监控组件' },
    { value: 'workload', label: 'K8s 负载' },
]

const originOptions = [
    { value: 'auto', label: '自动依赖' },
    { value: 'k8s', label: 'K8s 依赖' },
    { value: 'manual', label: '人工依赖' },
    { value: 'deploy', label: '部署' },
]
const serverNameById = computed(
    () => new Map(graph.value.nodes.filter((n) => n.kind === 'server').map((n) => [n.id, n.name]))
)

/* ---------- 节点类型颜色 ---------- */
type NodeType = 'server' | 'middleware' | 'app' | 'process' | 'agent' | 'workload'
const TYPE_COLORS: Record<NodeType, string> = {
    server: '#6b7280',
    middleware: '#2f80ed',
    app: '#2fa98b',
    process: '#c78f2e',
    agent: '#0891b2',
    workload: '#7c6cf0',
}

function nodeType(node: TopologyGraphNode): NodeType {
    if (node.kind === 'server') return 'server'
    if (node.kind === 'workload') return 'workload'
    if (node.kind === 'resource') {
        if (node.subKind === 'app') return 'app'
        if (node.subKind === 'agent') return 'agent'
        return 'middleware'
    }
    if (node.subKind === 'middleware') return 'process'
    if (node.subKind === 'agent') return 'agent'
    return 'app'
}

function nodeColor(node: TopologyGraphNode) {
    return TYPE_COLORS[nodeType(node)]
}

function typeOfId(id: string): NodeType {
    const node = nodeById.value.get(id)
    return node ? nodeType(node) : 'app'
}

function kindLabel(node: TopologyGraphNode) {
    if (node.kind === 'server') return '服务器'
    if (node.kind === 'workload') return 'K8s 负载'
    if (node.kind === 'resource') {
        if (node.subKind === 'app') return '应用资源'
        if (node.subKind === 'agent') return '监控组件'
        return '中间件'
    }
    if (node.subKind === 'middleware') return '中间件进程'
    if (node.subKind === 'agent') return '监控组件'
    return '主机应用'
}

function statusLabel(node: TopologyGraphNode) {
    switch (node.status) {
    case 'online':
        return '正常'
    case 'warning':
        return '告警中'
    case 'offline':
        return '不可达'
    default:
        return node.kind === 'server' ? '未知' : '未采集'
    }
}

function originLabel(origin: string) {
    if (origin === 'k8s') return 'K8s'
    if (origin === 'auto') return '自动'
    if (origin === 'manual') return '人工'
    return origin
}

function nameOf(id: string) {
    return nodeById.value.get(id)?.name ?? id
}

/** 每个服务器承载的中间件 */
const resourcesByServer = computed(() => {
    const map = new Map<string, TopologyGraphNode[]>()
    for (const node of graph.value.nodes) {
        if (node.kind !== 'resource' || !node.serverId) continue
        const list = map.get(node.serverId) ?? []
        list.push(node)
        map.set(node.serverId, list)
    }
    for (const list of map.values()) list.sort((a, b) => a.name.localeCompare(b.name))
    return map
})

/** 服务器承载的应用 / 负载节点 */
const hostedByServer = computed(() => {
    const map = new Map<string, TopologyGraphNode[]>()
    for (const edge of graph.value.edges) {
        if (edge.edgeKind !== 'runs_on') continue
        const from = nodeById.value.get(edge.from)
        if (!from || (from.kind !== 'app' && from.kind !== 'workload')) continue
        const list = map.get(edge.to) ?? []
        if (!list.some((node) => node.id === from.id)) list.push(from)
        map.set(edge.to, list)
    }
    for (const list of map.values()) list.sort((a, b) => a.name.localeCompare(b.name))
    return map
})

/** 节点部署在哪些服务器（K8s 负载可能多台） */
const hostsByNode = computed(() => {
    const map = new Map<string, string[]>()
    for (const edge of graph.value.edges) {
        if (edge.edgeKind !== 'runs_on') continue
        const name = serverNameById.value.get(edge.to)
        if (!name) continue
        const list = map.get(edge.from) ?? []
        if (!list.includes(name)) list.push(name)
        map.set(edge.from, list)
    }
    return map
})

/** 节点归属的服务器：服务器是自身，资源/应用取 serverId，负载取所有 RUNS_ON 主机 */
const serverIdsByNode = computed(() => {
    const map = new Map<string, Set<string>>()
    const add = (nodeId: string, serverId: string) => {
        const set = map.get(nodeId) ?? new Set<string>()
        set.add(serverId)
        map.set(nodeId, set)
    }
    for (const node of graph.value.nodes) {
        if (node.kind === 'server') add(node.id, node.id)
        if (node.serverId) add(node.id, node.serverId)
    }
    for (const edge of graph.value.edges) {
        if (edge.edgeKind === 'runs_on') add(edge.from, edge.to)
    }
    return map
})

const connectedIds = computed(() => {
    const set = new Set<string>()
    for (const edge of graph.value.edges) {
        set.add(edge.from)
        set.add(edge.to)
    }
    return set
})

const visibleNodeIds = computed(() => {
    const kw = keyword.value.trim().toLowerCase()
    const serverFilter = new Set(selectedServers.value)
    const typeFilter = new Set(selectedTypes.value)
    const set = new Set<string>()
    for (const node of graph.value.nodes) {
        // 排除孤儿：没有任何一条边（依赖 / 部署都没有）的节点不入图
        if (excludeOrphans.value && !connectedIds.value.has(node.id)) continue
        if (typeFilter.size && !typeFilter.has(nodeType(node))) continue
        if (serverFilter.size) {
            const hosts = serverIdsByNode.value.get(node.id) ?? new Set<string>()
            const inServer = node.kind === 'server' ? serverFilter.has(node.id) : [...hosts].some((id) => serverFilter.has(id))
            if (!inServer) continue
        }
        if (kw) {
            const text = `${node.name} ${node.sub}`.toLowerCase()
            if (!text.includes(kw)) continue
        }
        set.add(node.id)
    }
    // 选中节点的上下文始终上图：点服务器要能看到「本机承载」的所有负载，
    // 即使它们因为「只看有依赖的」/类型筛选被暂时隐藏
    const focusId = selectedId.value
    if (focusId) {
        set.add(focusId)
        for (const edge of graph.value.edges) {
            if (edge.from === focusId) set.add(edge.to)
            else if (edge.to === focusId) set.add(edge.from)
        }
        for (const node of graph.value.nodes) {
            if (node.serverId === focusId) set.add(node.id)
        }
    }
    return set
})

/** 依赖来源筛选：空 = 全部；部署边用 deploy */
function edgeOriginVisible(edge: TopologyGraphEdge) {
    if (!selectedOrigins.value.length) return true
    const key = edge.edgeKind === 'runs_on' ? 'deploy' : edge.origin
    return selectedOrigins.value.includes(key)
}

const networkNodes = computed(() => graph.value.nodes.filter((node) => visibleNodeIds.value.has(node.id)))
const networkEdges = computed(() =>
    graph.value.edges.filter(
        (edge) =>
            visibleNodeIds.value.has(edge.from) &&
            visibleNodeIds.value.has(edge.to) &&
            edgeOriginVisible(edge)
    )
)

const activeIds = computed(() => {
    const id = hoveredId.value || selectedId.value
    if (!id) return null
    const set = new Set<string>([id])
    for (const edge of graph.value.edges) {
        if (edge.from !== id && edge.to !== id) continue
        set.add(edge.from)
        set.add(edge.to)
        const owner = nodeById.value.get(edge.to)?.serverId
        if (owner) set.add(owner)
    }
    // 服务器：本机承载的节点全部算相关
    for (const node of graph.value.nodes) {
        if (node.serverId === id) set.add(node.id)
    }
    return set
})

/** hover / 选中时只标当前节点和它的依赖邻居，不把整台主机的负载标签全弹出来 */
const labelFocusIds = computed(() => {
    const id = hoveredId.value || selectedId.value
    if (!id) return null
    const set = new Set<string>([id])
    for (const edge of graph.value.edges) {
        if (edge.edgeKind !== 'depends') continue
        if (edge.from === id) set.add(edge.to)
        if (edge.to === id) set.add(edge.from)
    }
    return set
})

/**
 * 204 个节点时标签会糊满画布，默认只标服务器；
 * 放大到 135% 才显示全部节点名，hover / 选中只显示当前节点和依赖邻居。
 */
function showNetworkLabel(node: TopologyGraphNode) {
    if (activeIds.value) return labelFocusIds.value?.has(node.id) ?? false
    if (netView.value.scale >= 1.35) return true
    return node.kind === 'server'
}

function isActiveNode(id: string) {
    return !activeIds.value || activeIds.value.has(id)
}

function isActiveEdge(edge: TopologyGraphEdge) {
    if (!activeIds.value) return true
    return activeIds.value.has(edge.from) && activeIds.value.has(edge.to)
}

/** 部署边数量最多，默认压得很淡，只作为「这台机器上跑了什么」的底纹 */
function edgeOpacity(edge: TopologyGraphEdge) {
    const deploy = edge.edgeKind === 'runs_on'
    if (!activeIds.value) return deploy ? 0.1 : 0.55
    if (!isActiveEdge(edge)) return 0.03
    return deploy ? 0.4 : 0.95
}

/* ---------- 缩放 / 平移 ---------- */
const netView = ref({ scale: 1, x: 0, y: 0 })
const circleView = ref({ scale: 1, x: 0, y: 0 })
const networkSvg = ref<SVGSVGElement | null>(null)
const circleSvg = ref<SVGSVGElement | null>(null)

// 环形图坐标系直接取 SVG 的 CSS 像素尺寸，避免固定 viewBox 在宽屏里留白
let circleObserver: ResizeObserver | null = null
watch(circleSvg, (el) => {
    circleObserver?.disconnect()
    if (!el || typeof ResizeObserver === 'undefined') return
    circleObserver = new ResizeObserver((entries) => {
        const rect = entries[0]?.contentRect
        if (!rect || rect.width < 40 || rect.height < 40) return
        const next = { w: Math.round(rect.width), h: Math.round(rect.height) }
        if (next.w !== circleBox.value.w || next.h !== circleBox.value.h) circleBox.value = next
    })
    circleObserver.observe(el)
})
onUnmounted(() => circleObserver?.disconnect())
const panState = ref<{ mode: ViewMode; startX: number; startY: number; x: number; y: number } | null>(null)

function viewOf(mode: ViewMode) {
    return mode === 'network' ? netView : circleView
}

function svgOf(mode: ViewMode) {
    return mode === 'network' ? networkSvg.value : circleSvg.value
}

function resetView(mode: ViewMode) {
    viewOf(mode).value = { scale: 1, x: 0, y: 0 }
}

function zoomPercent(mode: ViewMode) {
    return Math.round(viewOf(mode).value.scale * 100)
}

function zoomAt(mode: ViewMode, clientX: number, clientY: number, factor: number) {
    const svg = svgOf(mode)
    const ctm = svg?.getScreenCTM()
    if (!svg || !ctm) return
    const point = svg.createSVGPoint()
    point.x = clientX
    point.y = clientY
    const local = point.matrixTransform(ctm.inverse())
    const current = viewOf(mode).value
    const scale = Math.min(4, Math.max(0.4, current.scale * factor))
    const k = scale / current.scale
    viewOf(mode).value = {
        scale,
        x: local.x - (local.x - current.x) * k,
        y: local.y - (local.y - current.y) * k,
    }
}

function onWheel(event: WheelEvent, mode: ViewMode) {
    event.preventDefault()
    zoomAt(mode, event.clientX, event.clientY, event.deltaY < 0 ? 1.12 : 0.9)
}

function zoomButton(mode: ViewMode, factor: number) {
    const svg = svgOf(mode)
    if (!svg) return
    const rect = svg.getBoundingClientRect()
    zoomAt(mode, rect.left + rect.width / 2, rect.top + rect.height / 2, factor)
}

function startPan(event: PointerEvent, mode: ViewMode) {
    if (event.button !== 0) return
    const current = viewOf(mode).value
    panState.value = { mode, startX: event.clientX, startY: event.clientY, x: current.x, y: current.y }
    ;(event.currentTarget as Element).setPointerCapture?.(event.pointerId)
}

function onPanMove(event: PointerEvent) {
    const state = panState.value
    if (!state) return
    const svg = svgOf(state.mode)
    const ctm = svg?.getScreenCTM()
    if (!svg || !ctm) return
    const current = viewOf(state.mode).value
    viewOf(state.mode).value = {
        scale: current.scale,
        x: state.x + (event.clientX - state.startX) / ctm.a,
        y: state.y + (event.clientY - state.startY) / ctm.d,
    }
}

function endPan() {
    panState.value = null
}

function transformOf(mode: ViewMode) {
    const view = viewOf(mode).value
    return `translate(${view.x},${view.y}) scale(${view.scale})`
}

/* ---------- 网状图：力导向自由布局 ---------- */
const NET_W = 860
const NET_H = 760
const networkPos = ref<Map<string, { x: number; y: number }>>(new Map())
const draggingId = ref('')

/**
 * 网状图布局：以「承载主机」为中心的簇状布局，再做短程力导向消解重叠。
 *
 * 之前只按 DEPENDS_ON 做弹簧，runs_on（部署关系）不参与，导致：
 * - K8s 负载、中间件、服务器各自被斥力推到一边，同类型堆在一起；
 * - 节点只看依赖，跟「跑在哪台机器上」无关，图上读不出部署结构。
 *
 * 现在：
 * 1. 服务器均匀铺在椭圆轨道上作为锚点；
 * 2. 每台服务器承载的负载 / 资源 / 应用，初始放在它周围（runs_on 决定归属）；
 * 3. 迭代时保留依赖弹簧、部署弹簧、主机锚定和碰撞排斥，节点不重叠；
 * 4. 无承载主机的节点放在中心备用轨道，避免全挤到服务器上。
 */
function computeNetworkLayout() {
    const nodes = networkNodes.value
    if (!nodes.length) {
        networkPos.value = new Map()
        return
    }
    const servers = nodes.filter((node) => node.kind === 'server')
    const centerX = NET_W / 2
    const centerY = NET_H / 2
    const radiusX = NET_W * 0.4
    const radiusY = NET_H * 0.4

    const serverTarget = new Map<string, { x: number; y: number }>()
    servers.forEach((server, index) => {
        const angle = (index / Math.max(1, servers.length)) * Math.PI * 2 - Math.PI / 2
        serverTarget.set(server.id, {
            x: centerX + Math.cos(angle) * radiusX,
            y: centerY + Math.sin(angle) * radiusY,
        })
    })

    /** 节点归属主机：runs_on 边优先，其次 node.serverId */
    const ownerOf = new Map<string, string>()
    for (const edge of networkEdges.value) {
        if (edge.edgeKind !== 'runs_on') continue
        if (serverTarget.has(edge.to)) ownerOf.set(edge.from, edge.to)
    }
    for (const node of nodes) {
        if (!ownerOf.has(node.id) && node.serverId && serverTarget.has(node.serverId)) {
            ownerOf.set(node.id, node.serverId)
        }
    }

    const siblings = new Map<string, string[]>()
    for (const node of nodes) {
        if (node.kind === 'server') continue
        const owner = ownerOf.get(node.id)
        if (!owner) continue
        const list = siblings.get(owner) ?? []
        list.push(node.id)
        siblings.set(owner, list)
    }

    const positions = nodes.map((node) => {
        const target = serverTarget.get(node.id)
        if (target) return { id: node.id, x: target.x, y: target.y }
        const owner = ownerOf.get(node.id)
        const ownerPoint = owner ? serverTarget.get(owner) : undefined
        const index = owner ? (siblings.get(owner) ?? []).indexOf(node.id) : -1
        if (ownerPoint && index >= 0) {
            const count = Math.max(1, siblings.get(owner)?.length ?? 1)
            const angle = (index / count) * Math.PI * 2
            const radius = 26 + Math.min(46, index * 7)
            return {
                id: node.id,
                x: ownerPoint.x + Math.cos(angle) * radius,
                y: ownerPoint.y + Math.sin(angle) * radius,
            }
        }
        // 无承载主机：围绕中心的备用环，按节点序错开
        const angle = (nodes.indexOf(node) / Math.max(1, nodes.length)) * Math.PI * 2
        return {
            id: node.id,
            x: centerX + Math.cos(angle) * (radiusX * 0.45),
            y: centerY + Math.sin(angle) * (radiusY * 0.45),
        }
    })

    const indexById = new Map(positions.map((pos, index) => [pos.id, index]))
    const depends = networkEdges.value
        .filter((edge) => edge.edgeKind === 'depends')
        .map((edge) => ({ a: indexById.get(edge.from), b: indexById.get(edge.to) }))
        .filter((link): link is { a: number; b: number } => link.a !== undefined && link.b !== undefined)
    const deploys = networkEdges.value
        .filter((edge) => edge.edgeKind === 'runs_on')
        .map((edge) => ({ a: indexById.get(edge.from), b: indexById.get(edge.to) }))
        .filter((link): link is { a: number; b: number } => link.a !== undefined && link.b !== undefined)

    const minGap = 20
    const anchorOf = new Map<number, { x: number; y: number }>()
    for (const [id, point] of serverTarget) {
        const index = indexById.get(id)
        if (index !== undefined) anchorOf.set(index, point)
    }

    for (let round = 0; round < 240; round += 1) {
        // 短程斥力 + 碰撞：所有节点至少隔开 minGap，近邻再额外推开
        for (let i = 0; i < positions.length; i += 1) {
            for (let j = i + 1; j < positions.length; j += 1) {
                const a = positions[i]
                const b = positions[j]
                let dx = a.x - b.x
                let dy = a.y - b.y
                let dist = Math.hypot(dx, dy)
                if (dist < 0.8) {
                    // 确定性抖动，避免完全重合时随机跳动
                    const angle = ((i + 1) * (j + 3) * 37) % 360
                    dx = Math.cos(angle)
                    dy = Math.sin(angle)
                    dist = 0.8
                }
                if (dist > 150) continue
                const force = dist < minGap ? (minGap - dist) * 0.55 : 2400 / (dist * dist)
                const fx = (dx / dist) * Math.min(force, 5)
                const fy = (dy / dist) * Math.min(force, 5)
                a.x += fx
                a.y += fy
                b.x -= fx
                b.y -= fy
            }
        }
        // 依赖弹簧（业务调用链）
        for (const link of depends) {
            const a = positions[link.a]
            const b = positions[link.b]
            const dx = b.x - a.x
            const dy = b.y - a.y
            const dist = Math.max(1, Math.hypot(dx, dy))
            const force = (dist - 96) * 0.018
            const fx = (dx / dist) * force
            const fy = (dy / dist) * force
            a.x += fx
            a.y += fy
            b.x -= fx
            b.y -= fy
        }
        // 部署弹簧：同主机的节点聚成簇，但比依赖弹簧弱，允许碰撞力把它撑开
        for (const link of deploys) {
            const a = positions[link.a]
            const b = positions[link.b]
            const dx = b.x - a.x
            const dy = b.y - a.y
            const dist = Math.max(1, Math.hypot(dx, dy))
            const force = (dist - 46) * 0.012
            const fx = (dx / dist) * force
            const fy = (dy / dist) * force
            a.x += fx
            a.y += fy
            b.x -= fx
            b.y -= fy
        }
        // 服务器锚定在椭圆轨道上，保证整体骨架稳定
        for (const [index, target] of anchorOf) {
            const pos = positions[index]
            pos.x += (target.x - pos.x) * 0.06
            pos.y += (target.y - pos.y) * 0.06
        }
    }

    const xs = positions.map((pos) => pos.x)
    const ys = positions.map((pos) => pos.y)
    const minX = Math.min(...xs)
    const maxX = Math.max(...xs)
    const minY = Math.min(...ys)
    const maxY = Math.max(...ys)
    const padding = 60
    const scale = Math.min(
        (NET_W - padding * 2) / Math.max(1, maxX - minX),
        (NET_H - padding * 2) / Math.max(1, maxY - minY)
    )
    const result = new Map<string, { x: number; y: number }>()
    for (const pos of positions) {
        result.set(pos.id, {
            x: padding + (pos.x - minX) * scale,
            y: padding + (pos.y - minY) * scale,
        })
    }
    networkPos.value = result
}

function networkPoint(id: string) {
    return networkPos.value.get(id) ?? { x: NET_W / 2, y: NET_H / 2 }
}

function networkNodeRadius(node: TopologyGraphNode) {
    if (node.kind === 'server') return 12
    if (node.kind === 'workload') return 7
    if (node.kind === 'resource') return 9
    return 7.5
}

function startNetworkDrag(event: PointerEvent, id: string) {
    draggingId.value = id
    ;(event.currentTarget as Element).setPointerCapture?.(event.pointerId)
}

function onNetworkMove(event: PointerEvent) {
    if (!draggingId.value) {
        onPanMove(event)
        return
    }
    const svg = networkSvg.value
    const ctm = svg?.getScreenCTM()
    if (!svg || !ctm) return
    const point = svg.createSVGPoint()
    point.x = event.clientX
    point.y = event.clientY
    const local = point.matrixTransform(ctm.inverse())
    const next = new Map(networkPos.value)
    const view = netView.value
    next.set(draggingId.value, { x: (local.x - view.x) / view.scale, y: (local.y - view.y) / view.scale })
    networkPos.value = next
}

function endNetworkDrag() {
    draggingId.value = ''
    endPan()
}

/* ---------- 环形图 ---------- */
const circleNodes = computed(() => graph.value.nodes.filter((node) => visibleNodeIds.value.has(node.id)))

const inDegree = computed(() => {
    const map = new Map<string, number>()
    for (const edge of graph.value.edges) {
        if (edge.edgeKind !== 'depends') continue
        if (!visibleNodeIds.value.has(edge.from) || !visibleNodeIds.value.has(edge.to)) continue
        map.set(edge.to, (map.get(edge.to) ?? 0) + 1)
    }
    return map
})

/** 环形图按 SVG 实际像素尺寸铺满容器（宽屏时用椭圆环，不浪费两侧空间） */
const circleBox = ref({ w: 1160, h: 700 })
const circleRx = computed(() => circleBox.value.w * 0.44)
const circleRy = computed(() => circleBox.value.h * 0.44)

/**
 * 环形图排序：按「服务器 + 它承载的节点」成段排列。
 *
 * 之前按节点类型分段（服务器一段、负载一段……），部署线全是通过圆心的长弦，
 * 一屏 243 条根本画不清晰，看起来像只有几条依赖线。
 * 现在同一台机器的节点相邻，部署关系变成圆周上的短连线；
 * 业务依赖仍然穿圆心，少数几条反而更突出。
 */
const circleLayout = computed(() => {
    const nodes = circleNodes.value
    const serverNodes = nodes
        .filter((node) => node.kind === 'server')
        .sort((a, b) => a.name.localeCompare(b.name))
    const serverIds = new Set(serverNodes.map((node) => node.id))
    const ownerOf = new Map<string, string>()
    for (const edge of graph.value.edges) {
        if (edge.edgeKind !== 'runs_on' || !serverIds.has(edge.to)) continue
        ownerOf.set(edge.from, edge.to)
    }
    for (const node of nodes) {
        if (!ownerOf.has(node.id) && node.serverId && serverIds.has(node.serverId)) {
            ownerOf.set(node.id, node.serverId)
        }
    }
    const hosted = new Map<string, TopologyGraphNode[]>()
    const unassigned: TopologyGraphNode[] = []
    for (const node of nodes) {
        if (node.kind === 'server') continue
        const owner = ownerOf.get(node.id)
        if (!owner) {
            unassigned.push(node)
            continue
        }
        const list = hosted.get(owner) ?? []
        list.push(node)
        hosted.set(owner, list)
    }
    const ordered: TopologyGraphNode[] = []
    for (const server of serverNodes) {
        ordered.push(server)
        const children = (hosted.get(server.id) ?? []).sort(
            (a, b) =>
                (inDegree.value.get(b.id) ?? 0) - (inDegree.value.get(a.id) ?? 0) ||
                a.name.localeCompare(b.name)
        )
        ordered.push(...children)
    }
    ordered.push(
        ...unassigned.sort(
            (a, b) =>
                (inDegree.value.get(b.id) ?? 0) - (inDegree.value.get(a.id) ?? 0) ||
                a.name.localeCompare(b.name)
        )
    )
    const positions = new Map<string, { x: number; y: number; type: NodeType }>()
    const total = ordered.length
    if (!total) return { positions }
    for (let index = 0; index < total; index += 1) {
        const node = ordered[index]
        const angle = ((index / total) * 360 - 90) * (Math.PI / 180)
        positions.set(node.id, {
            x: circleBox.value.w / 2 + Math.cos(angle) * circleRx.value,
            y: circleBox.value.h / 2 + Math.sin(angle) * circleRy.value,
            type: nodeType(node),
        })
    }
    return { positions }
})

function circlePoint(id: string) {
    return circleLayout.value.positions.get(id) ?? {
        x: circleBox.value.w / 2,
        y: circleBox.value.h / 2,
        type: 'middleware' as NodeType,
    }
}

function showCircleLabel(node: TopologyGraphNode) {
    if (activeIds.value) return isActiveNode(node.id)
    if (circleNodes.value.length <= 90) {
        return node.kind === 'server' || (inDegree.value.get(node.id) ?? 0) > 0
    }
    return node.kind === 'server' || (inDegree.value.get(node.id) ?? 0) > 0
}

function circleNodeRadius(node: TopologyGraphNode) {
    if (node.kind === 'server') return 9
    return 6 + Math.min(14, (inDegree.value.get(node.id) ?? 0) * 2.6)
}

function circleLabel(node: TopologyGraphNode) {
    const p = circlePoint(node.id)
    const dx = p.x - circleBox.value.w / 2
    // 右侧节点标签朝圆内放，避免宽屏下贴边被裁掉
    return { x: p.x + (dx >= 0 ? -10 : 10), y: p.y + 3, anchor: dx >= 0 ? 'end' : 'start' }
}

const circleEdges = computed(() =>
    graph.value.edges.filter(
        (edge) =>
            edge.edgeKind === 'depends' &&
            visibleNodeIds.value.has(edge.from) &&
            visibleNodeIds.value.has(edge.to) &&
            edgeOriginVisible(edge)
    )
)

const circleDeployEdges = computed(() =>
    graph.value.edges.filter(
        (edge) =>
            edge.edgeKind === 'runs_on' &&
            visibleNodeIds.value.has(edge.from) &&
            visibleNodeIds.value.has(edge.to) &&
            edgeOriginVisible(edge)
    )
)

function edgeColor(edge: TopologyGraphEdge) {
    if (edge.edgeKind === 'runs_on') return '#9aa0aa'
    if (edge.origin === 'k8s') return '#7c6cf0'
    if (edge.origin === 'manual') return '#c78f2e'
    return '#2fa98b'
}

function chordPath(edge: TopologyGraphEdge) {
    const a = circlePoint(edge.from)
    const b = circlePoint(edge.to)
    const centerX = circleBox.value.w / 2
    const centerY = circleBox.value.h / 2
    return `M${a.x},${a.y} Q${centerX},${centerY} ${b.x},${b.y}`
}

const topDependents = computed(() =>
    [...inDegree.value.entries()]
        .map(([id, count]) => ({ id, name: nodeById.value.get(id)?.name ?? id, count, type: typeOfId(id) }))
        .filter((item) => item.count > 0)
        .sort((a, b) => b.count - a.count)
        .slice(0, 6)
)

/* ---------- 选中详情 ---------- */
const selected = computed(() => (selectedId.value ? nodeById.value.get(selectedId.value) ?? null : null))

const selectedHosted = computed(() => {
    const node = selected.value
    if (!node || node.kind !== 'server') return [] as TopologyGraphNode[]
    return [...(resourcesByServer.value.get(node.id) ?? []), ...(hostedByServer.value.get(node.id) ?? [])]
})

const selectedRelations = computed(() => {
    const id = selectedId.value
    const hosts: string[] = []
    const upstream: TopologyGraphEdge[] = []
    const downstream: TopologyGraphEdge[] = []
    if (!id) return { hosts, upstream, downstream }
    for (const edge of graph.value.edges) {
        if (edge.edgeKind === 'runs_on' && edge.from === id) {
            const name = serverNameById.value.get(edge.to)
            if (name) hosts.push(name)
        }
        if (edge.edgeKind === 'depends' && edge.to === id) upstream.push(edge)
        if (edge.edgeKind === 'depends' && edge.from === id) downstream.push(edge)
    }
    return { hosts, upstream, downstream }
})

const stats = computed(() => {
    const nodes = graph.value.nodes
    return {
        servers: nodes.filter((n) => n.kind === 'server').length,
        apps: nodes.filter((n) => n.kind === 'app' && n.subKind !== 'middleware' && n.subKind !== 'agent').length,
        processes: nodes.filter((n) => n.kind === 'app' && n.subKind === 'middleware').length,
        agents: nodes.filter((n) => n.kind === 'app' && n.subKind === 'agent').length,
        workloads: nodes.filter((n) => n.kind === 'workload').length,
        resources: nodes.filter((n) => n.kind === 'resource').length,
        depends: graph.value.edges.filter((e) => e.edgeKind === 'depends').length,
        runsOn: graph.value.edges.filter((e) => e.edgeKind === 'runs_on').length,
    }
})

function selectNode(id: string) {
    selectedId.value = selectedId.value === id ? '' : id
}

watch(
    [networkNodes, networkEdges],
    async () => {
        if (viewMode.value !== 'network') return
        await nextTick()
        computeNetworkLayout()
    },
    { immediate: true }
)

watch(viewMode, async (mode) => {
    if (mode !== 'network') return
    await nextTick()
    computeNetworkLayout()
})
</script>

<template>
  <div class="topology-page">
    <PageHeader
      eyebrow="// dependency graph"
      title="依赖拓扑"
      subtitle="自动发现的整体部署与依赖关系：服务器、进程、应用、K8s 负载与中间件"
    >
      <template #actions>
        <button class="ops-btn-ghost header-btn" :disabled="loading" @click="load">
          <RefreshCw :size="14" :class="{ 'ops-animate-spin': loading }" />
          刷新
        </button>
      </template>
    </PageHeader>

    <div class="topo-stats">
      <span><i class="type-dot type-server"></i><b>{{ stats.servers }}</b> 服务器</span>
      <span><i class="type-dot type-app"></i><b>{{ stats.apps }}</b> 主机应用</span>
      <span><i class="type-dot type-process"></i><b>{{ stats.processes }}</b> 中间件进程</span>
      <span><i class="type-dot type-agent"></i><b>{{ stats.agents }}</b> 监控组件</span>
      <span><i class="type-dot type-workload"></i><b>{{ stats.workloads }}</b> K8s 负载</span>
      <span><i class="type-dot type-middleware"></i><b>{{ stats.resources }}</b> 中间件</span>
      <span><b>{{ stats.depends }}</b> 依赖边</span>
      <span><b>{{ stats.runsOn }}</b> 部署边</span>
    </div>

    <div class="ops-card topo-toolbar">
      <div class="search-box">
        <Search :size="14" class="search-icon" />
        <input v-model="keyword" class="ops-input ops-mono search-input" placeholder="搜索服务器 / 应用 / 中间件" />
      </div>
      <el-select
        v-model="selectedServers"
        multiple
        collapse-tags
        collapse-tags-tooltip
        clearable
        filterable
        placeholder="服务器"
        size="small"
        class="filter-select"
      >
        <el-option v-for="item in serverOptions" :key="item.id" :label="item.name" :value="item.id" />
      </el-select>
      <el-select
        v-model="selectedTypes"
        multiple
        collapse-tags
        collapse-tags-tooltip
        clearable
        placeholder="节点类型"
        size="small"
        class="filter-select"
      >
        <el-option v-for="item in typeOptions" :key="item.value" :label="item.label" :value="item.value" />
      </el-select>
      <el-select
        v-model="selectedOrigins"
        multiple
        collapse-tags
        collapse-tags-tooltip
        clearable
        placeholder="依赖来源"
        size="small"
        class="filter-select"
      >
        <el-option v-for="item in originOptions" :key="item.value" :label="item.label" :value="item.value" />
      </el-select>
      <label class="filter-check ops-mono-tag" title="隐藏没有任何依赖或部署连线的孤立节点">
        <input v-model="excludeOrphans" type="checkbox" />
        <span>排除孤儿</span>
      </label>
      <div class="topo-legend ops-mono-tag">
        <span class="legend-item"><i class="legend-line auto"></i>自动依赖</span>
        <span class="legend-item"><i class="legend-line k8s"></i>K8s 依赖</span>
        <span class="legend-item"><i class="legend-line manual"></i>人工依赖</span>
        <span class="legend-item"><i class="legend-line runs"></i>部署</span>
      </div>
    </div>

    <div class="view-tabs">
      <button
        v-for="tab in viewTabs"
        :key="tab.key"
        class="view-tab"
        :class="{ active: viewMode === tab.key }"
        @click="viewMode = tab.key"
      >
        {{ tab.label }}
      </button>
      <span class="view-hint">{{ viewHint }}</span>
    </div>

    <div v-if="graph.message" class="ops-card topo-empty">{{ graph.message }}</div>
    <div v-else-if="errorText" class="ops-card topo-empty">加载失败：{{ errorText }}</div>
    <div v-else-if="!networkNodes.length && !loading" class="ops-card topo-empty">当前筛选下没有节点</div>

    <div v-else class="topo-main">
      <!-- 网状图 -->
      <div v-if="viewMode === 'network'" class="network-panel ops-card">
        <div class="map-tools">
          <span class="ops-mono-tag">节点 {{ networkNodes.length }} · 关系 {{ networkEdges.length }}</span>
          <span class="map-hint">拖动节点可挪位置，拖空白处平移；放大到 135% 显示全部节点名</span>
          <div class="zoom-ctl">
            <button class="zoom-btn" title="缩小" @click="zoomButton('network', 0.85)">−</button>
            <span class="zoom-value ops-mono-tag">{{ zoomPercent('network') }}%</span>
            <button class="zoom-btn" title="放大" @click="zoomButton('network', 1.18)">+</button>
            <button class="zoom-reset" @click="resetView('network')">复位</button>
          </div>
        </div>
        <svg
          ref="networkSvg"
          class="network-svg"
          :viewBox="`0 0 ${NET_W} ${NET_H}`"
          @wheel.prevent="onWheel($event, 'network')"
          @pointerdown="startPan($event, 'network')"
          @pointermove="onNetworkMove"
          @pointerup="endNetworkDrag"
          @pointerleave="endNetworkDrag"
        >
          <g :transform="transformOf('network')">
            <line
              v-for="edge in networkEdges"
              :key="`net:${edge.edgeKind}:${edge.from}:${edge.to}`"
              :x1="networkPoint(edge.from).x"
              :y1="networkPoint(edge.from).y"
              :x2="networkPoint(edge.to).x"
              :y2="networkPoint(edge.to).y"
              :stroke="edgeColor(edge)"
              :stroke-dasharray="edge.edgeKind === 'runs_on' ? '4 4' : undefined"
              :stroke-opacity="edgeOpacity(edge)"
              :stroke-width="activeIds && isActiveEdge(edge) ? 1.7 : 1.1"
            />
            <g
              v-for="node in networkNodes"
              :key="node.id"
              class="network-node"
              :class="{ 'is-on': isActiveNode(node.id) }"
              @pointerdown.stop="startNetworkDrag($event, node.id)"
              @click="selectNode(node.id)"
              @mouseenter="hoveredId = node.id"
              @mouseleave="hoveredId = ''"
            >
              <circle
                :cx="networkPoint(node.id).x"
                :cy="networkPoint(node.id).y"
                :r="networkNodeRadius(node)"
                :fill="nodeColor(node)"
                :fill-opacity="activeIds ? (isActiveNode(node.id) ? 0.95 : 0.1) : 0.88"
                :stroke="selectedId === node.id ? '#111827' : '#ffffff'"
                :stroke-width="selectedId === node.id ? 2.2 : 1.5"
              />
              <text
                v-if="showNetworkLabel(node)"
                :x="networkPoint(node.id).x"
                :y="networkPoint(node.id).y + networkNodeRadius(node) + 11"
                class="network-label"
                :class="{ dim: !isActiveNode(node.id) }"
              >{{ node.name }}</text>
            </g>
          </g>
        </svg>
      </div>

      <!-- 环形图 -->
      <div v-else class="circle-panel ops-card">
        <div class="map-tools">
          <span class="ops-mono-tag">节点 {{ circleNodes.length }}（服务器 {{ stats.servers }}） · 依赖 {{ circleEdges.length }} · 部署 {{ circleDeployEdges.length }}</span>
          <span class="map-hint">同一台机器的节点相邻排列：虚线沿圆周是部署关系，彩色弦穿圆心是业务依赖；圆越大 = 被依赖越多</span>
          <div class="zoom-ctl">
            <button class="zoom-btn" title="缩小" @click="zoomButton('circle', 0.85)">−</button>
            <span class="zoom-value ops-mono-tag">{{ zoomPercent('circle') }}%</span>
            <button class="zoom-btn" title="放大" @click="zoomButton('circle', 1.18)">+</button>
            <button class="zoom-reset" @click="resetView('circle')">复位</button>
          </div>
        </div>
        <svg
          ref="circleSvg"
          class="circle-svg"
          :viewBox="`0 0 ${circleBox.w} ${circleBox.h}`"
          @wheel.prevent="onWheel($event, 'circle')"
          @pointerdown="startPan($event, 'circle')"
          @pointermove="onPanMove"
          @pointerup="endPan"
          @pointerleave="endPan"
        >
          <g :transform="transformOf('circle')">
            <ellipse
              :cx="circleBox.w / 2"
              :cy="circleBox.h / 2"
              :rx="circleRx"
              :ry="circleRy"
              fill="none"
              stroke="var(--app-line-dark)"
              stroke-dasharray="2 4"
            />
            <path
              v-for="edge in circleDeployEdges"
              :key="`circle-deploy:${edge.from}:${edge.to}`"
              :d="chordPath(edge)"
              fill="none"
              stroke="#9aa0aa"
              :stroke-opacity="activeIds ? (isActiveEdge(edge) ? 0.7 : 0.05) : 0.3"
              :stroke-width="activeIds && isActiveEdge(edge) ? 1.4 : 1"
              stroke-dasharray="3 3"
            />
            <path
              v-for="edge in circleEdges"
              :key="`circle:${edge.from}:${edge.to}`"
              :d="chordPath(edge)"
              fill="none"
              :stroke="edgeColor(edge)"
              :stroke-opacity="isActiveEdge(edge) ? 0.45 : 0.05"
              stroke-width="1.1"
            />
            <g
              v-for="node in circleNodes"
              :key="node.id"
              class="circle-node"
              @pointerdown.stop
              @click="selectNode(node.id)"
              @mouseenter="hoveredId = node.id"
              @mouseleave="hoveredId = ''"
            >
              <circle
                :cx="circlePoint(node.id).x"
                :cy="circlePoint(node.id).y"
                :r="circleNodeRadius(node)"
                :fill="nodeColor(node)"
                :fill-opacity="isActiveNode(node.id) ? 0.95 : 0.3"
                :stroke="selectedId === node.id ? '#111827' : '#ffffff'"
                stroke-width="1.5"
              />
              <text
                v-if="showCircleLabel(node)"
                :x="circleLabel(node).x"
                :y="circleLabel(node).y"
                :text-anchor="circleLabel(node).anchor"
                class="circle-label"
                :class="{ dim: !isActiveNode(node.id) }"
              >{{ node.name }}</text>
            </g>
          </g>
        </svg>
        <div class="circle-rank">
          <span class="rank-head ops-mono-tag">被依赖最多</span>
          <button v-for="item in topDependents" :key="item.id" class="rank-item" @click="selectNode(item.id)">
            <i class="type-dot" :style="{ background: TYPE_COLORS[item.type] }"></i>
            {{ item.name }} <b>{{ item.count }}</b>
          </button>
        </div>
      </div>

      <aside v-if="selected" class="topo-side ops-card">
        <div class="side-head">
          <div>
            <div class="side-name">{{ selected.name }}</div>
            <div class="side-sub">{{ kindLabel(selected) }} · {{ selected.sub }}</div>
            <div class="side-status" :class="`is-${selected.status || 'unknown'}`">
              <i class="status-dot" />
              {{ statusLabel(selected) }}
            </div>
          </div>
          <button class="side-close" @click="selectedId = ''"><X :size="14" /></button>
        </div>
        <div v-if="selectedHosted.length" class="side-block">
          <div class="side-label">本机承载（{{ selectedHosted.length }}）</div>
          <div v-for="item in selectedHosted" :key="item.id" class="side-row side-link" @click="selectNode(item.id)">
            <span>{{ item.name }}</span>
            <span class="side-origin">{{ kindLabel(item) }}</span>
          </div>
        </div>
        <div v-if="selectedRelations.hosts.length" class="side-block">
          <div class="side-label">运行在</div>
          <div v-for="host in selectedRelations.hosts" :key="host" class="side-row">{{ host }}</div>
        </div>
        <div v-if="selectedRelations.upstream.length" class="side-block">
          <div class="side-label">上游（谁依赖它）</div>
          <div v-for="edge in selectedRelations.upstream" :key="`${edge.from}-${edge.to}`" class="side-row side-link" @click="selectNode(edge.from)">
            <span>{{ nameOf(edge.from) }}</span>
            <span class="side-origin">{{ originLabel(edge.origin) }}</span>
          </div>
        </div>
        <div v-if="selectedRelations.downstream.length" class="side-block">
          <div class="side-label">下游（它依赖谁）</div>
          <div v-for="edge in selectedRelations.downstream" :key="`${edge.from}-${edge.to}`" class="side-row side-link" @click="selectNode(edge.to)">
            <span>{{ nameOf(edge.to) }}</span>
            <span class="side-origin">{{ originLabel(edge.origin) }}</span>
          </div>
        </div>
        <div v-if="!selectedHosted.length && !selectedRelations.hosts.length && !selectedRelations.upstream.length && !selectedRelations.downstream.length" class="side-block side-empty">
          暂无关系
        </div>
      </aside>
    </div>
  </div>
</template>

<style scoped lang="scss">
.topology-page {
  display: flex;
  flex-direction: column;
  gap: 12px;
  min-height: 100%;
}

.topo-stats {
  display: flex;
  flex-wrap: wrap;
  gap: 18px;
  padding: 2px 2px 0;
  color: var(--app-text-muted);
  font-size: 12px;

  b {
    color: var(--app-text);
    font-size: 14px;
    margin-right: 3px;
  }
}

.topo-toolbar {
  display: flex;
  align-items: center;
  gap: 16px;
  padding: 8px 12px;
  flex-wrap: wrap;
}

.search-box {
  position: relative;
  display: flex;
  align-items: center;
  flex: 0 0 250px;
}

.search-icon {
  position: absolute;
  left: 9px;
  color: var(--app-text-muted);
  pointer-events: none;
}

.search-input {
  width: 100%;
  height: 30px;
  padding-left: 28px;
}

.filter-select {
  width: 150px;
  flex: 0 0 150px;
}

.filter-check {
  display: flex;
  align-items: center;
  gap: 6px;
  cursor: pointer;
  user-select: none;
}

.topo-legend {
  display: flex;
  gap: 14px;
  margin-left: auto;
  color: var(--app-text-muted);
}

.legend-item {
  display: inline-flex;
  align-items: center;
  gap: 5px;
}

.legend-line {
  display: inline-block;
  width: 18px;
  height: 0;
  border-top: 2px solid;
}

.legend-line.auto {
  border-color: #3fbf9f;
}

.legend-line.k8s {
  border-color: #8b7cf6;
}

.legend-line.manual {
  border-color: #d9a03f;
}

.legend-line.runs {
  border-color: #9aa0aa;
  border-top-style: dashed;
}

/* ---------- 视图切换 ---------- */
.view-tabs {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
}

.view-tab {
  height: 28px;
  padding: 0 12px;
  border: 1px solid var(--app-line-dark);
  border-radius: 5px;
  background: var(--app-white);
  color: var(--app-text-muted);
  font-size: 12px;
  cursor: pointer;
  transition: color 0.12s ease, border-color 0.12s ease, background 0.12s ease;

  &:hover {
    color: var(--app-text);
    border-color: var(--app-accent);
  }

  &.active {
    color: var(--app-white);
    border-color: var(--app-accent);
    background: var(--app-accent);
  }
}

.view-hint {
  font-size: 11px;
  color: var(--app-text-muted);
  margin-left: 4px;
}

/* ---------- 节点类型颜色 ---------- */
.type-dot {
  width: 7px;
  height: 7px;
  border-radius: 50%;
  display: inline-block;
  margin-right: 4px;
  vertical-align: 1px;
}

.type-dot.type-server {
  background: #6b7280;
}

.type-dot.type-middleware {
  background: #2f80ed;
}

.type-dot.type-app {
  background: #2fa98b;
}

.type-dot.type-agent {
  background: #0891b2;
}

.type-dot.type-process {
  background: #c78f2e;
}

.type-dot.type-workload {
  background: #7c6cf0;
}

/* ---------- 网状图 / 环形图 ---------- */
.topo-main {
  display: flex;
  gap: 12px;
  flex: 1;
  min-height: 0;
}

.network-panel,
.circle-panel {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
  padding: 0 0 8px;
}

.map-tools {
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 8px 12px;
  border-bottom: 1px solid var(--app-line);
}

.map-hint {
  font-size: 11px;
  color: var(--app-text-muted);
}

.zoom-ctl {
  margin-left: auto;
  display: flex;
  align-items: center;
  gap: 4px;
}

.zoom-btn {
  width: 24px;
  height: 24px;
  border: 1px solid var(--app-line-dark);
  border-radius: 4px;
  background: var(--app-white);
  color: var(--app-text);
  cursor: pointer;
  font-size: 14px;
  line-height: 1;

  &:hover {
    border-color: var(--app-accent);
  }
}

.zoom-value {
  min-width: 38px;
  text-align: center;
}

.zoom-reset {
  height: 24px;
  padding: 0 8px;
  margin-left: 2px;
  border: 1px solid var(--app-line-dark);
  border-radius: 4px;
  background: var(--app-white);
  color: var(--app-text-muted);
  font-size: 11px;
  cursor: pointer;

  &:hover {
    border-color: var(--app-accent);
    color: var(--app-text);
  }
}

.network-svg {
  flex: 0 0 auto;
  width: 100%;
  height: calc(100vh - 350px);
  min-height: 400px;
  touch-action: none;
  cursor: grab;

  &:active {
    cursor: grabbing;
  }
}

.network-node {
  cursor: grab;

  &:active {
    cursor: grabbing;
  }
}

.network-label {
  font-size: 11px;
  fill: var(--app-text-muted);
  text-anchor: middle;
  pointer-events: none;

  &.dim {
    opacity: 0.15;
  }
}

.circle-svg {
  flex: 0 0 auto;
  width: 100%;
  height: calc(100vh - 350px);
  min-height: 380px;
  display: block;
  touch-action: none;
  cursor: grab;

  &:active {
    cursor: grabbing;
  }
}

.circle-node {
  cursor: pointer;
}

.circle-label {
  font-size: 11.5px;
  fill: var(--app-text-muted);

  &.dim {
    opacity: 0.15;
  }
}

.circle-rank {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 6px;
  padding: 6px 14px 10px;
  border-top: 1px dashed var(--app-line);
}

.rank-head {
  margin-right: 2px;
}

.rank-item {
  display: inline-flex;
  align-items: center;
  gap: 2px;
  height: 24px;
  padding: 0 8px;
  border: 1px solid var(--app-line-dark);
  border-radius: 4px;
  background: var(--app-white);
  color: var(--app-text);
  font-size: 11px;
  cursor: pointer;

  &:hover {
    border-color: var(--app-accent);
  }

  b {
    color: var(--app-text-muted);
    margin-left: 2px;
  }
}

/* ---------- 右侧详情 ---------- */
.topo-side {
  flex: 0 0 300px;
  padding: 12px;
  align-self: flex-start;
  max-height: 100%;
  overflow: auto;
}

.side-head {
  display: flex;
  justify-content: space-between;
  gap: 8px;
  padding-bottom: 10px;
  border-bottom: 1px solid var(--app-line);
}

.side-name {
  font-size: 14px;
  font-weight: 650;
  color: var(--app-text);
  word-break: break-all;
}

.side-sub {
  margin-top: 3px;
  font-size: 11px;
  color: var(--app-text-muted);
}

.side-status {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  margin-top: 6px;
  padding: 1px 8px;
  border-radius: 999px;
  font-size: 11px;
  background: var(--app-bg);
  color: var(--app-text-muted);

  .status-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: #9ca3af;
  }

  &.is-online {
    color: #1f8a5b;
    background: rgba(34, 160, 107, 0.1);

    .status-dot {
      background: #22a06b;
    }
  }

  &.is-warning {
    color: #b45309;
    background: rgba(217, 119, 6, 0.12);

    .status-dot {
      background: #d97706;
    }
  }

  &.is-offline {
    color: #b91c1c;
    background: rgba(220, 38, 38, 0.1);

    .status-dot {
      background: #dc2626;
    }
  }
}

.side-close {
  flex: 0 0 auto;
  height: 22px;
  width: 22px;
  display: grid;
  place-items: center;
  border: 1px solid var(--app-line-dark);
  border-radius: 4px;
  background: transparent;
  color: var(--app-text-muted);
  cursor: pointer;
}

.side-block {
  margin-top: 12px;
}

.side-label {
  font-family: var(--app-font-mono, monospace);
  font-size: 10px;
  letter-spacing: 0.06em;
  text-transform: uppercase;
  color: var(--app-text-muted);
  margin-bottom: 6px;
}

.side-row {
  display: flex;
  justify-content: space-between;
  gap: 10px;
  padding: 5px 0;
  font-size: 12px;
  color: var(--app-text);
  border-bottom: 1px dashed var(--app-line);

  &.side-link {
    cursor: pointer;

    &:hover {
      color: var(--app-accent);
    }
  }
}

.side-origin {
  flex: 0 0 auto;
  font-family: var(--app-font-mono, monospace);
  font-size: 9px;
  color: var(--app-text-muted);
}

.topo-empty {
  padding: 24px;
  color: var(--app-text-muted);
  font-size: 13px;
}
</style>
