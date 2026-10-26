<script setup lang="ts">
/**
 * 依赖拓扑（全局）
 *
 * 三层固定列，不做力导向：运维排查时稳定的位置比动画重要。
 *   服务器  ←RUNS_ON──  应用 / K8s 工作负载  ──DEPENDS_ON──▶  中间件
 * 默认只显示「有关系的」节点（41 台服务器、136 个工作负载里大部分是空节点），
 * 关掉开关才展开全量；点击节点看它依赖谁、被谁依赖。
 */
import { computed, nextTick, onMounted, ref, watch } from 'vue'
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
const onlyConnected = ref(true)
const keyword = ref('')
const hoveredId = ref('')
const selectedId = ref('')
type ViewMode = 'columns' | 'tree' | 'table' | 'network' | 'circle'
const viewMode = ref<ViewMode>('tree')
const expanded = ref<Set<string>>(new Set())

const viewTabs: Array<{ key: ViewMode; label: string; hint: string }> = [
    { key: 'tree', label: '树形', hint: '按服务器展开，适合数据多时逐层看' },
    { key: 'table', label: '关系表', hint: '每条关系一行，可搜索筛选' },
    { key: 'columns', label: '分栏图', hint: '服务器 / 应用 / 中间件三列连线' },
    { key: 'network', label: '网状图', hint: '自由布局，看整体聚集；节点可拖动' },
    { key: 'circle', label: '环形图', hint: '节点排在圆周上，看谁被依赖最多' },
]

const viewHint = computed(() => viewTabs.find((tab) => tab.key === viewMode.value)?.hint ?? '')

/* ---------- 节点类型颜色：五种类型一眼区分 ---------- */
type NodeType = 'server' | 'middleware' | 'app' | 'process' | 'workload'
const TYPE_COLORS: Record<NodeType, string> = {
    server: '#6b7280',
    middleware: '#2f80ed',
    app: '#2fa98b',
    process: '#c78f2e',
    workload: '#7c6cf0',
}
const TYPE_LABELS: Record<NodeType, string> = {
    server: '服务器',
    middleware: '中间件',
    app: '应用',
    process: '中间件进程',
    workload: 'K8s 负载',
}

function nodeType(node: TopologyGraphNode): NodeType {
    if (node.kind === 'server') return 'server'
    if (node.kind === 'workload') return 'workload'
    if (node.kind === 'resource') return node.subKind === 'app' ? 'app' : 'middleware'
    return node.subKind === 'middleware' ? 'process' : 'app'
}

function nodeColor(node: TopologyGraphNode) {
    return TYPE_COLORS[nodeType(node)]
}

function nodeTypeClass(node: TopologyGraphNode) {
    return `type-${nodeType(node)}`
}

function colorOfId(id: string) {
    const node = nodeById.value.get(id)
    return node ? nodeColor(node) : '#9aa0aa'
}

function typeOfId(id: string): NodeType {
    const node = nodeById.value.get(id)
    return node ? nodeType(node) : 'app'
}

function badgeClass(label: string) {
    if (label === '服务器') return 'type-server'
    if (label === '中间件' || label === 'K8s 负载') return label === '中间件' ? 'type-middleware' : 'type-workload'
    if (label === '应用资源' || label === '主机应用') return 'type-app'
    if (label === '中间件进程') return 'type-process'
    return 'type-app'
}

async function load() {
    loading.value = true
    errorText.value = ''
    try {
        graph.value = await resourceApi.topology()
        if (!expanded.value.size) {
            const firstServer = graph.value.nodes.find((node) => node.kind === 'server')
            if (firstServer) expanded.value = new Set([firstServer.id])
        }
    } catch (e) {
        errorText.value = String((e as Error)?.message ?? e)
        graph.value = { nodes: [], edges: [], message: '' }
    } finally {
        loading.value = false
    }
}
onMounted(load)


const nodeById = computed(() => new Map(graph.value.nodes.map((node) => [node.id, node])))
const serverNameById = computed(
    () => new Map(graph.value.nodes.filter((n) => n.kind === 'server').map((n) => [n.id, n.name])),
)

/** 每个节点运行在哪台服务器（部署边转成节点副标题，不画线） */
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

/** 「有关联」= 有依赖边或部署边 */
const connectedIds = computed(() => {
    const set = new Set<string>()
    for (const edge of graph.value.edges) {
        set.add(edge.from)
        set.add(edge.to)
    }
    return set
})

/** 每个节点命中的边（两个方向算同一片关系网） */
const edgesByNode = computed(() => {
    const map = new Map<string, TopologyGraphEdge[]>()
    for (const edge of graph.value.edges) {
        map.set(edge.from, [...(map.get(edge.from) ?? []), edge])
        map.set(edge.to, [...(map.get(edge.to) ?? []), edge])
    }
    return map
})

/** 当前展示的节点：按列分流 + 过滤 */
const visibleNodes = computed(() => {
    const kw = keyword.value.trim().toLowerCase()
    return graph.value.nodes.filter((node) => {
        if (onlyConnected.value && !connectedIds.value.has(node.id)) return false
        if (!kw) return true
        return (
            node.name.toLowerCase().includes(kw) ||
            node.sub.toLowerCase().includes(kw) ||
            node.kind.includes(kw)
        )
    })
})

/** 每个服务器承载的中间件（按类型汇总） */
const resourcesByServer = computed(() => {
    const map = new Map<string, TopologyGraphNode[]>()
    for (const node of graph.value.nodes) {
        if (node.kind !== 'resource' || !node.serverId) continue
        const list = map.get(node.serverId) ?? []
        list.push(node)
        map.set(node.serverId, list)
    }
    return map
})

/** 服务器直接部署的应用 / 工作负载数量（来自 RUNS_ON） */
const holdingsByServer = computed(() => {
    const map = new Map<string, { apps: number; workloads: number }>()
    for (const edge of graph.value.edges) {
        if (edge.edgeKind !== 'runs_on') continue
        const from = nodeById.value.get(edge.from)
        if (!from) continue
        const current = map.get(edge.to) ?? { apps: 0, workloads: 0 }
        if (from.kind === 'app') current.apps += 1
        if (from.kind === 'workload') current.workloads += 1
        map.set(edge.to, current)
    }
    return map
})

/** 服务器承载的应用 / 负载节点列表 */
const hostedByServer = computed(() => {
    const map = new Map<string, TopologyGraphNode[]>()
    for (const edge of graph.value.edges) {
        if (edge.edgeKind !== 'runs_on') continue
        const from = nodeById.value.get(edge.from)
        if (!from) continue
        if (from.kind !== 'app' && from.kind !== 'workload') continue
        const list = map.get(edge.to) ?? []
        if (!list.some((node) => node.id === from.id)) list.push(from)
        map.set(edge.to, list)
    }
    for (const list of map.values()) list.sort((a, b) => a.name.localeCompare(b.name))
    return map
})

/** 节点依赖了几个中间件（树形/表格里显示数量） */
const depCountByNode = computed(() => {
    const map = new Map<string, number>()
    for (const edge of graph.value.edges) {
        if (edge.edgeKind !== 'depends') continue
        map.set(edge.from, (map.get(edge.from) ?? 0) + 1)
    }
    return map
})

function toggleExpanded(id: string) {
    const next = new Set(expanded.value)
    if (next.has(id)) next.delete(id)
    else next.add(id)
    expanded.value = next
}

function expandAll() {
    const ids = new Set<string>()
    for (const server of graph.value.nodes) {
        if (server.kind !== 'server') continue
        ids.add(server.id)
        for (const child of hostedByServer.value.get(server.id) ?? []) ids.add(child.id)
        for (const child of resourcesByServer.value.get(server.id) ?? []) ids.add(child.id)
    }
    expanded.value = ids
}

function collapseAll() {
    expanded.value = new Set()
}

interface TreeRow {
    key: string
    nodeId: string
    depth: number
    name: string
    sub: string
    badge: string
    count?: number
    expandable: boolean
    expanded: boolean
}

const treeRows = computed(() => {
    const rows: TreeRow[] = []
    const kw = keyword.value.trim().toLowerCase()
    const match = (node: TopologyGraphNode) =>
        !kw || node.name.toLowerCase().includes(kw) || node.sub.toLowerCase().includes(kw)
    const servers = graph.value.nodes
        .filter((node) => node.kind === 'server')
        .sort((a, b) => a.name.localeCompare(b.name))
    for (const server of servers) {
        const resources = resourcesByServer.value.get(server.id) ?? []
        const hosted = hostedByServer.value.get(server.id) ?? []
        const total = resources.length + hosted.length
        const relevant = match(server) || resources.some(match) || hosted.some(match)
        if (onlyConnected.value && !connectedIds.value.has(server.id)) continue
        if (!relevant) continue
        const isOpen = expanded.value.has(server.id)
        rows.push({
            key: `server:${server.id}`,
            nodeId: server.id,
            depth: 0,
            name: server.name,
            sub: server.sub,
            badge: '服务器',
            count: total,
            expandable: true,
            expanded: isOpen,
        })
        if (!isOpen) continue
        for (const resource of resources) {
            if (!match(resource) && kw) continue
            rows.push({
                key: `res:${resource.id}`,
                nodeId: resource.id,
                depth: 1,
                name: resource.name,
                sub: resource.sub,
                badge: tagLabel(resource),
                count: depCountByNode.value.get(resource.id),
                expandable: true,
                expanded: expanded.value.has(resource.id),
            })
        }
        for (const child of hosted) {
            if (!match(child) && kw) continue
            rows.push({
                key: `child:${child.id}`,
                nodeId: child.id,
                depth: 1,
                name: child.name,
                sub: hostLabel(child),
                badge: tagLabel(child),
                count: depCountByNode.value.get(child.id),
                expandable: true,
                expanded: expanded.value.has(child.id),
            })
        }
    }
    return rows
})

/** 树形视图展开节点时，它依赖的中间件行 */
const treeDeps = computed(() => {
    const map = new Map<string, Array<{ id: string; label: string; origin: string }>>()
    for (const edge of graph.value.edges) {
        if (edge.edgeKind !== 'depends') continue
        const target = nodeById.value.get(edge.to)
        if (!target) continue
        const list = map.get(edge.from) ?? []
        list.push({ id: target.id, label: target.name, origin: edge.origin })
        map.set(edge.from, list)
    }
    return map
})

interface TableRow {
    key: string
    fromId: string
    fromName: string
    fromBadge: string
    relation: string
    toId: string
    toName: string
    toBadge: string
    host: string
    origin: string
}

const tableRows = computed(() => {
    const kw = keyword.value.trim().toLowerCase()
    const rows: TableRow[] = []
    for (const edge of graph.value.edges) {
        const from = nodeById.value.get(edge.from)
        const to = nodeById.value.get(edge.to)
        if (!from || !to) continue
        const row: TableRow = {
            key: `${edge.edgeKind}:${edge.from}:${edge.to}`,
            fromId: from.id,
            fromName: from.name,
            fromBadge: tagLabel(from),
            relation: edge.edgeKind === 'depends' ? '依赖' : '部署',
            toId: to.id,
            toName: to.name,
            toBadge: tagLabel(to),
            host: edge.edgeKind === 'depends' ? hostLabel(from) : '',
            origin: edge.edgeKind === 'runs_on' ? '部署' : originLabel(edge.origin),
        }
        if (kw && !`${row.fromName} ${row.toName} ${row.host} ${row.fromBadge} ${row.toBadge}`.toLowerCase().includes(kw)) continue
        rows.push(row)
    }
    rows.sort((a, b) => a.fromBadge.localeCompare(b.fromBadge) || a.fromName.localeCompare(b.fromName) || a.relation.localeCompare(b.relation))
    return rows
})

function serverAssets(serverId: string): string {
    const resources = resourcesByServer.value.get(serverId) ?? []
    const holdings = holdingsByServer.value.get(serverId)
    const parts: string[] = []
    if (resources.length) parts.push(`中间件 ${resources.map((r) => r.sub).filter((v, i, a) => a.indexOf(v) === i).slice(0, 3).join(' / ')}`)
    if (holdings?.apps) parts.push(`应用 ${holdings.apps}`)
    if (holdings?.workloads) parts.push(`负载 ${holdings.workloads}`)
    return parts.length ? parts.join(' · ') : '无承载资产'
}

const COL_X = { server: 16, middle: 376, resource: 736 }
const NODE_W = 304
const NODE_H = 68
const ROW_GAP = 12
const HEADER_H = 34
const PAD = 16

const layout = computed(() => {
    const columns: Record<'server' | 'middle' | 'resource', TopologyGraphNode[]> = {
        server: [],
        middle: [],
        resource: [],
    }
    for (const node of visibleNodes.value) {
        if (node.kind === 'server') columns.server.push(node)
        else if (node.kind === 'resource') columns.resource.push(node)
        else columns.middle.push(node)
    }
    // 列内顺序稳定：应用在前、工作负载在后；同类按名称
    columns.middle.sort((a, b) =>
        a.kind === b.kind ? a.name.localeCompare(b.name) : a.kind === 'app' ? -1 : 1,
    )
    columns.server.sort((a, b) => a.name.localeCompare(b.name))
    columns.resource.sort((a, b) => a.sub.localeCompare(b.sub) || a.name.localeCompare(b.name))

    const positions = new Map<string, { x: number; y: number }>()
    let rows = 0
    for (const key of ['server', 'middle', 'resource'] as const) {
        const x = COL_X[key]
        columns[key].forEach((node, index) => {
            positions.set(node.id, { x, y: HEADER_H + PAD + index * (NODE_H + ROW_GAP) })
        })
        rows = Math.max(rows, columns[key].length)
    }
    return {
        positions,
        width: COL_X.resource + NODE_W + PAD * 2 + 48,
        height: HEADER_H + PAD * 2 + Math.max(rows, 1) * (NODE_H + ROW_GAP),
        counts: {
            server: columns.server.length,
            middle: columns.middle.length,
            resource: columns.resource.length,
        },
    }
})

/** 屏幕坐标系里的节点矩形（连线路由用） */
function boxOf(nodeId: string) {
    const pos = layout.value.positions.get(nodeId)
    if (!pos) return null
    return { x: pos.x, y: pos.y, w: NODE_W, h: NODE_H, cy: pos.y + NODE_H / 2 }
}

const edgePaths = computed(() => {
    const out: Array<{ edge: TopologyGraphEdge; d: string; key: string }> = []
    for (const edge of graph.value.edges) {
        const fromNode = nodeById.value.get(edge.from)
        if (edge.edgeKind !== 'depends') {
            // 部署边：应用 / K8s 负载 → 服务器，画出来服务器才有关系；
            // 资源的部署位置已经写进服务器卡片里，不再从右列横穿整张图。
            if (!fromNode || (fromNode.kind !== 'app' && fromNode.kind !== 'workload')) continue
            const a = boxOf(edge.from)
            const b = boxOf(edge.to)
            if (!a || !b) continue
            out.push({
                edge,
                key: `runs_on:${edge.from}:${edge.to}`,
                d: `M${a.x},${a.cy} C${a.x - 36},${a.cy} ${b.x + b.w + 36},${b.cy} ${b.x + b.w},${b.cy}`,
            })
            continue
        }
        const a = boxOf(edge.from)
        const b = boxOf(edge.to)
        if (!a || !b) continue
        if (a.x === b.x) {
            // 同一列的资源互相依赖：从列右侧绕出去，避免长线横穿中间列
            const xr = a.x + a.w + 34
            out.push({
                edge,
                key: `${edge.edgeKind}:${edge.from}:${edge.to}:${edge.origin}`,
                d: `M${a.x + a.w},${a.cy} C${xr},${a.cy} ${xr},${b.cy} ${b.x + b.w},${b.cy}`,
            })
            continue
        }
        const x1 = a.x + a.w
        const y1 = a.cy
        const x2 = b.x
        const y2 = b.cy
        const dx = Math.max(24, Math.abs(x2 - x1) * 0.45)
        out.push({
            edge,
            key: `${edge.edgeKind}:${edge.from}:${edge.to}:${edge.origin}`,
            d: `M${x1},${y1} C${x1 + dx},${y1} ${x2 - dx},${y2} ${x2},${y2}`,
        })
    }
    return out
})

/** hover / 选中时高亮相关节点，其余压暗 */
const activeIds = computed(() => {
    const id = hoveredId.value || selectedId.value
    if (!id) return null
    const set = new Set<string>([id])
    for (const edge of edgesByNode.value.get(id) ?? []) {
        set.add(edge.from)
        set.add(edge.to)
    }
    return set
})

function isActiveNode(id: string) {
    return !activeIds.value || activeIds.value.has(id)
}

function isActiveEdge(edge: TopologyGraphEdge) {
    if (!activeIds.value) return true
    return activeIds.value.has(edge.from) && activeIds.value.has(edge.to)
}

const selected = computed(() => (selectedId.value ? nodeById.value.get(selectedId.value) ?? null : null))

/** 选中服务器时：本机承载的中间件 / 应用 / 负载 */
const selectedHosted = computed(() => {
    const node = selected.value
    if (!node || node.kind !== 'server') return [] as TopologyGraphNode[]
    const hosted = [...(resourcesByServer.value.get(node.id) ?? [])]
    for (const edge of graph.value.edges) {
        if (edge.edgeKind === 'runs_on' && edge.to === node.id) {
            const from = nodeById.value.get(edge.from)
            if (from) hosted.push(from)
        }
    }
    return hosted
})

const selectedLinks = computed(() => {
    const id = selectedId.value
    if (!id) return { upstream: [], downstream: [], hosts: [] }
    const upstream: TopologyGraphEdge[] = []
    const downstream: TopologyGraphEdge[] = []
    const hosts: string[] = []
    for (const edge of graph.value.edges) {
        if (edge.edgeKind === 'depends' && edge.to === id) upstream.push(edge)
        if (edge.edgeKind === 'depends' && edge.from === id) downstream.push(edge)
        if (edge.edgeKind === 'runs_on' && edge.from === id) {
            const name = serverNameById.value.get(edge.to)
            if (name) hosts.push(name)
        }
    }
    return { upstream, downstream, hosts }
})

function nameOf(id: string) {
    return nodeById.value.get(id)?.name ?? id
}

/** 当前筛选下可见的节点集合（网状图/环形图） */
const visibleNodeIds = computed(() => {
    const kw = keyword.value.trim().toLowerCase()
    const set = new Set<string>()
    for (const node of graph.value.nodes) {
        if (onlyConnected.value && !connectedIds.value.has(node.id)) continue
        if (kw) {
            const text = `${node.name} ${node.sub}`.toLowerCase()
            if (!text.includes(kw)) continue
        }
        set.add(node.id)
    }
    return set
})

const networkNodes = computed(() => graph.value.nodes.filter((node) => visibleNodeIds.value.has(node.id)))
const networkEdges = computed(() =>
    graph.value.edges.filter((edge) => visibleNodeIds.value.has(edge.from) && visibleNodeIds.value.has(edge.to))
)

const NET_W = 860
const NET_H = 760
const networkPos = ref<Map<string, { x: number; y: number }>>(new Map())
const draggingId = ref('')
const networkSvg = ref<SVGSVGElement | null>(null)

/** 简单力导向：斥力 + 边弹簧 + 向心力，跑 260 轮后固定下来（不引入布局库） */
function computeNetworkLayout() {
    const nodes = networkNodes.value
    if (!nodes.length) {
        networkPos.value = new Map()
        return
    }
    const positions = nodes.map((node, index) => {
        const angle = (index / nodes.length) * Math.PI * 2
        const radius = Math.min(NET_W, NET_H) * 0.32
        return { id: node.id, x: NET_W / 2 + Math.cos(angle) * radius, y: NET_H / 2 + Math.sin(angle) * radius }
    })
    const indexById = new Map(positions.map((pos, index) => [pos.id, index]))
    const links = networkEdges.value
        .filter((edge) => edge.edgeKind === 'depends')
        .map((edge) => ({ a: indexById.get(edge.from), b: indexById.get(edge.to) }))
        .filter((link): link is { a: number; b: number } => link.a !== undefined && link.b !== undefined)
    const centerX = NET_W / 2
    const centerY = NET_H / 2
    const repulsion = 9000
    const springLength = 105
    for (let round = 0; round < 260; round += 1) {
        for (let i = 0; i < positions.length; i += 1) {
            for (let j = i + 1; j < positions.length; j += 1) {
                const a = positions[i]
                const b = positions[j]
                let dx = a.x - b.x
                let dy = a.y - b.y
                let dist = Math.hypot(dx, dy)
                if (dist < 1) {
                    dx = Math.random() - 0.5
                    dy = Math.random() - 0.5
                    dist = 1
                }
                if (dist > 320) continue
                const force = repulsion / (dist * dist)
                const fx = (dx / dist) * Math.min(force, 4)
                const fy = (dy / dist) * Math.min(force, 4)
                a.x += fx
                a.y += fy
                b.x -= fx
                b.y -= fy
            }
        }
        for (const link of links) {
            const a = positions[link.a]
            const b = positions[link.b]
            const dx = b.x - a.x
            const dy = b.y - a.y
            const dist = Math.max(1, Math.hypot(dx, dy))
            const force = (dist - springLength) * 0.02
            const fx = (dx / dist) * force
            const fy = (dy / dist) * force
            a.x += fx
            a.y += fy
            b.x -= fx
            b.y -= fy
        }
        for (const pos of positions) {
            pos.x += (centerX - pos.x) * 0.002
            pos.y += (centerY - pos.y) * 0.002
        }
    }
    const xs = positions.map((pos) => pos.x)
    const ys = positions.map((pos) => pos.y)
    const minX = Math.min(...xs)
    const maxX = Math.max(...xs)
    const minY = Math.min(...ys)
    const maxY = Math.max(...ys)
    const padding = 56
    const scaleX = (NET_W - padding * 2) / Math.max(1, maxX - minX)
    const scaleY = (NET_H - padding * 2) / Math.max(1, maxY - minY)
    const scale = Math.min(scaleX, scaleY, 1.6)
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
    if (!draggingId.value || !networkSvg.value) return
    const rect = networkSvg.value.getBoundingClientRect()
    const x = ((event.clientX - rect.left) / rect.width) * NET_W
    const y = ((event.clientY - rect.top) / rect.height) * NET_H
    const next = new Map(networkPos.value)
    next.set(draggingId.value, { x, y })
    networkPos.value = next
}

function endNetworkDrag() {
    draggingId.value = ''
}

/* ---------- 环形布局：按类型分扇区，越靠外越按被依赖次数排序 ---------- */
const circleNodes = computed(() =>
    graph.value.nodes.filter(
        (node) => visibleNodeIds.value.has(node.id) && node.kind !== 'server'
    )
)

const inDegree = computed(() => {
    const map = new Map<string, number>()
    for (const edge of graph.value.edges) {
        if (edge.edgeKind !== 'depends') continue
        if (!visibleNodeIds.value.has(edge.from) || !visibleNodeIds.value.has(edge.to)) continue
        map.set(edge.to, (map.get(edge.to) ?? 0) + 1)
    }
    return map
})

const CIRCLE_SIZE = 780
const CIRCLE_RADIUS = 306

const circleLayout = computed(() => {
    const groups: NodeType[] = ['workload', 'process', 'app', 'middleware']
    const ordered: TopologyGraphNode[] = []
    for (const type of groups) {
        ordered.push(
            ...circleNodes.value
                .filter((node) => nodeType(node) === type)
                .sort((a, b) => (inDegree.value.get(b.id) ?? 0) - (inDegree.value.get(a.id) ?? 0) || a.name.localeCompare(b.name))
        )
    }
    const positions = new Map<string, { x: number; y: number; type: NodeType }>()
    const total = ordered.length
    if (!total) return { positions, labels: [] as Array<{ x: number; y: number; text: string; anchor: string }> }
    const gap = 8
    const usable = 360 - gap * groups.length
    let cursor = -90
    const counts = groups.map((type) => ordered.filter((node) => nodeType(node) === type).length)
    let index = 0
    for (let groupIndex = 0; groupIndex < groups.length; groupIndex += 1) {
        const count = counts[groupIndex]
        if (!count) continue
        const span = usable / total
        for (let k = 0; k < count; k += 1) {
            const node = ordered[index]
            const angle = ((cursor + span * (k + 0.5)) * Math.PI) / 180
            positions.set(node.id, {
                x: CIRCLE_SIZE / 2 + Math.cos(angle) * CIRCLE_RADIUS,
                y: CIRCLE_SIZE / 2 + Math.sin(angle) * CIRCLE_RADIUS,
                type: nodeType(node),
            })
            index += 1
        }
        cursor += span * count + gap
    }
    return { positions, labels: [] as Array<{ x: number; y: number; text: string; anchor: string }> }
})

function circlePoint(id: string) {
    return circleLayout.value.positions.get(id) ?? { x: CIRCLE_SIZE / 2, y: CIRCLE_SIZE / 2, type: 'middleware' as NodeType }
}

function circleNodeRadius(node: TopologyGraphNode) {
    const degree = inDegree.value.get(node.id) ?? 0
    return 6 + Math.min(14, degree * 2.6)
}

const circleEdges = computed(() =>
    graph.value.edges.filter(
        (edge) =>
            edge.edgeKind === 'depends' &&
            visibleNodeIds.value.has(edge.from) &&
            visibleNodeIds.value.has(edge.to)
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
    const center = CIRCLE_SIZE / 2
    return `M${a.x},${a.y} Q${center},${center} ${b.x},${b.y}`
}

function circleLabel(node: TopologyGraphNode) {
    const p = circlePoint(node.id)
    const dx = p.x - CIRCLE_SIZE / 2
    const anchor = dx >= 0 ? 'start' : 'end'
    return { x: p.x + (dx >= 0 ? 10 : -10), y: p.y + 3, anchor }
}

const topDependents = computed(() =>
    [...inDegree.value.entries()]
        .map(([id, count]) => ({ id, name: nodeById.value.get(id)?.name ?? id, count, type: typeOfId(id) }))
        .sort((a, b) => b.count - a.count)
        .slice(0, 6)
        .filter((item) => item.count > 0)
)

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

const stats = computed(() => {
    const nodes = graph.value.nodes
    return {
        servers: nodes.filter((n) => n.kind === 'server').length,
        processes: nodes.filter((n) => n.kind === 'app' && n.subKind === 'middleware').length,
        apps: nodes.filter((n) => n.kind === 'app' && n.subKind !== 'middleware').length,
        workloads: nodes.filter((n) => n.kind === 'workload').length,
        resources: nodes.filter((n) => n.kind === 'resource').length,
        depends: graph.value.edges.filter((e) => e.edgeKind === 'depends').length,
        runsOn: graph.value.edges.filter((e) => e.edgeKind === 'runs_on').length,
    }
})

/** 节点运行主机：优先部署边，其次资源/应用自带的 serverId */
function hostLabel(node: TopologyGraphNode): string {
    const hosts = hostsByNode.value.get(node.id) ?? []
    if (hosts.length) {
        return hosts.slice(0, 2).join(' / ') + (hosts.length > 2 ? ` 等 ${hosts.length} 台` : '')
    }
    if (node.serverId) return serverNameById.value.get(node.serverId) ?? ''
    return ''
}

function selectNode(node: TopologyGraphNode) {
    selectedId.value = selectedId.value === node.id ? '' : node.id
}

function kindLabel(kind: string) {
    return kind === 'server'
        ? '服务器'
        : kind === 'resource'
            ? '中间件 / 应用资源'
            : kind === 'workload'
                ? 'K8s 工作负载'
                : '主机应用'
}

/** 节点右上角标签：按细分类别标「中间件 / 应用资源 / 中间件进程 / 主机应用」 */
function tagLabel(node: TopologyGraphNode) {
    if (node.kind === 'server') return '服务器'
    if (node.kind === 'workload') return 'K8s 负载'
    if (node.kind === 'resource') return node.subKind === 'app' ? '应用资源' : '中间件'
    return node.subKind === 'middleware' ? '中间件进程' : '主机应用'
}

function originLabel(origin: string) {
    if (origin === 'k8s') return 'K8s'
    if (origin === 'auto') return '自动'
    if (origin === 'manual') return '人工'
    return origin
}
</script>

<template>
  <div class="topology-page">
    <PageHeader
      eyebrow="// dependency graph"
      title="依赖拓扑"
      subtitle="服务器 → 进程 / 应用 / 负载 → 中间件：自动发现的整体部署与依赖关系"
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
      <span><b>{{ stats.workloads }}</b> K8s 工作负载</span>
      <span><b>{{ stats.resources }}</b> 中间件 / 资源</span>
      <span><b>{{ stats.depends }}</b> 依赖边</span>
      <span><b>{{ stats.runsOn }}</b> 部署边</span>
    </div>

    <div class="ops-card topo-toolbar">
      <div class="search-box">
        <Search :size="14" class="search-icon" />
        <input v-model="keyword" class="ops-input ops-mono search-input" placeholder="搜索服务器 / 应用 / 中间件" />
      </div>
      <label class="filter-check ops-mono-tag">
        <input v-model="onlyConnected" type="checkbox" />
        <span>只看有关联的节点</span>
      </label>
      <div class="topo-legend ops-mono-tag">
        <span class="legend-item"><i class="legend-line auto"></i>自动（连接观测）</span>
        <span class="legend-item"><i class="legend-line k8s"></i>K8s（对象引用）</span>
        <span class="legend-item"><i class="legend-line manual"></i>人工</span>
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
    <div v-else-if="!visibleNodes.length && !loading" class="ops-card topo-empty">当前筛选下没有节点</div>

    <div v-else class="topo-main">
      <div v-if="viewMode === 'columns'" class="topo-scroll">
        <div class="topo-canvas" :style="{ width: `${layout.width}px`, height: `${layout.height}px` }">
          <div class="topo-col-head" :style="{ left: `${COL_X.server}px` }">服务器</div>
          <div class="topo-col-head" :style="{ left: `${COL_X.middle}px` }">进程 / 应用 / 负载</div>
          <div class="topo-col-head" :style="{ left: `${COL_X.resource}px` }">中间件</div>

          <svg class="topo-edges" :width="layout.width" :height="layout.height">
            <defs>
              <marker id="topo-arrow-auto" viewBox="0 0 8 8" refX="7" refY="4" markerWidth="7" markerHeight="7" orient="auto-start-reverse">
                <path d="M0,0 L8,4 L0,8 z" fill="#3fbf9f" />
              </marker>
              <marker id="topo-arrow-k8s" viewBox="0 0 8 8" refX="7" refY="4" markerWidth="7" markerHeight="7" orient="auto-start-reverse">
                <path d="M0,0 L8,4 L0,8 z" fill="#8b7cf6" />
              </marker>
              <marker id="topo-arrow-manual" viewBox="0 0 8 8" refX="7" refY="4" markerWidth="7" markerHeight="7" orient="auto-start-reverse">
                <path d="M0,0 L8,4 L0,8 z" fill="#d9a03f" />
              </marker>
              <marker id="topo-arrow-runs" viewBox="0 0 8 8" refX="7" refY="4" markerWidth="7" markerHeight="7" orient="auto-start-reverse">
                <path d="M0,0 L8,4 L0,8 z" fill="#8a8f98" />
              </marker>
            </defs>
            <path
              v-for="item in edgePaths"
              :key="item.key"
              :d="item.d"
              :marker-end="`url(#topo-arrow-${item.edge.edgeKind === 'runs_on' ? 'runs' : item.edge.origin})`"
              class="topo-edge"
              :class="[
                `origin-${item.edge.origin}`,
                { 'is-faded': !isActiveEdge(item.edge), 'is-runs': item.edge.edgeKind === 'runs_on' },
              ]"
            />
          </svg>

          <div
            v-for="node in visibleNodes"
            :key="node.id"
            class="topo-node"
            :class="[
              `kind-${node.kind}`,
              nodeTypeClass(node),
              {
                'is-selected': selectedId === node.id,
                'is-faded': !isActiveNode(node.id),
              },
            ]"
            :style="`left:${layout.positions.get(node.id)?.x}px; top:${layout.positions.get(node.id)?.y}px`"
            @mouseenter="hoveredId = node.id"
            @mouseleave="hoveredId = ''"
            @click="selectNode(node)"
          >
            <div class="node-head">
              <span class="node-dot" :class="`status-${node.status}`"></span>
              <span class="node-name" :title="node.name">{{ node.name }}</span>
              <span class="node-tag" :class="nodeTypeClass(node)">{{ tagLabel(node) }}</span>
            </div>
            <div class="node-sub">
              <template v-if="node.kind === 'app'">{{ hostLabel(node) || '未识别运行主机' }}</template>
              <template v-else>
                {{ node.sub }}
                <template v-if="hostLabel(node)"> · {{ hostLabel(node) }}</template>
              </template>
            </div>
            <div v-if="node.kind === 'server'" class="node-assets" :title="serverAssets(node.id)">
              {{ serverAssets(node.id) }}
            </div>
          </div>
        </div>
      </div>

      <!-- 树形：服务器 → 承载资产 → 依赖的中间件，逐层展开 -->
      <div v-else-if="viewMode === 'tree'" class="tree-panel ops-card">
        <div class="tree-tools">
          <button class="ops-btn-ghost" @click="expandAll">全部展开</button>
          <button class="ops-btn-ghost" @click="collapseAll">全部收起</button>
          <span class="tree-total ops-mono-tag">{{ stats.servers }} 台服务器 · {{ treeRows.length }} 行</span>
        </div>
        <div class="tree-scroll">
          <div v-if="!treeRows.length" class="empty-row">当前筛选下没有服务器</div>
          <template v-for="row in treeRows" :key="row.key">
            <div class="tree-row" :class="`depth-${row.depth}`" @click="selectNode(row.nodeId)">
              <span class="tree-caret">
                <button v-if="row.expandable" class="caret-btn" @click.stop="toggleExpanded(row.nodeId)">
                  {{ row.expanded ? '▾' : '▸' }}
                </button>
              </span>
              <span class="type-dot" :style="{ background: colorOfId(row.nodeId) }"></span>
              <span class="tree-name">{{ row.name }}</span>
              <span class="tree-badge" :class="badgeClass(row.badge)">{{ row.badge }}</span>
              <span class="tree-sub">{{ row.sub }}</span>
              <span v-if="row.count" class="tree-count ops-mono-tag">{{ row.count }}</span>
            </div>
            <template v-if="row.expandable && row.expanded">
              <div
                v-for="dep in treeDeps.get(row.nodeId) ?? []"
                :key="`dep:${row.nodeId}:${dep.id}`"
                class="tree-row dep-row"
                :class="`depth-${row.depth + 1}`"
                @click="selectNode(dep.id)"
              >
                <span class="tree-caret"></span>
                <span class="dep-arrow">↳</span>
                <span class="tree-name">{{ dep.label }}</span>
                <span
                  class="tree-badge"
                  :class="dep.origin === 'k8s' ? 'type-workload' : dep.origin === 'auto' ? 'type-app' : 'type-process'"
                >{{ dep.origin === 'k8s' ? 'K8s 引用' : dep.origin === 'auto' ? '自动发现' : '人工' }}</span>
              </div>
            </template>
          </template>
        </div>
      </div>

      <!-- 关系表：一条关系一行，适合按列扫 -->
      <div v-else-if="viewMode === 'table'" class="table-panel ops-card">
        <div class="table-scroll">
          <table class="topo-table">
            <thead>
              <tr>
                <th>来源</th>
                <th>类型</th>
                <th>关系</th>
                <th>目标</th>
                <th>目标类型</th>
                <th>运行主机</th>
                <th>判定</th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="row in tableRows" :key="row.key" @click="selectNode(row.fromId)">
                <td class="t-name">{{ row.fromName }}</td>
                <td><span class="tree-badge" :class="badgeClass(row.fromBadge)">{{ row.fromBadge }}</span></td>
                <td><span class="rel-tag" :class="row.relation === '部署' ? 'rel-runs' : 'rel-dep'">{{ row.relation }}</span></td>
                <td class="t-name">{{ row.toName }}</td>
                <td><span class="tree-badge" :class="badgeClass(row.toBadge)">{{ row.toBadge }}</span></td>
                <td class="t-mono">{{ row.host || '—' }}</td>
                <td><span class="tree-badge" :class="row.origin === 'K8s' ? 'type-workload' : row.origin === '部署' ? 'type-server' : row.origin === '人工' ? 'type-process' : 'type-app'">{{ row.origin }}</span></td>
              </tr>
            </tbody>
          </table>
          <div v-if="!tableRows.length" class="empty-row">当前筛选下没有关系</div>
        </div>
        <div class="table-foot"><span>共 {{ tableRows.length }} 条关系</span></div>
      </div>

      <!-- 网状图：力导向自由布局 -->
      <div v-else-if="viewMode === 'network'" class="network-panel ops-card">
        <div class="map-tools">
          <span class="ops-mono-tag">节点 {{ networkNodes.length }} · 关系 {{ networkEdges.length }}</span>
          <span class="map-hint">拖动节点可挪位置，点节点看详情</span>
        </div>
        <svg
          ref="networkSvg"
          class="network-svg"
          :viewBox="`0 0 ${NET_W} ${NET_H}`"
          @pointermove="onNetworkMove"
          @pointerup="endNetworkDrag"
          @pointerleave="endNetworkDrag"
        >
          <line
            v-for="edge in networkEdges"
            :key="`net:${edge.edgeKind}:${edge.from}:${edge.to}`"
            :x1="networkPoint(edge.from).x"
            :y1="networkPoint(edge.from).y"
            :x2="networkPoint(edge.to).x"
            :y2="networkPoint(edge.to).y"
            :stroke="edgeColor(edge)"
            :stroke-dasharray="edge.edgeKind === 'runs_on' ? '4 4' : undefined"
            :stroke-opacity="isActiveEdge(edge) ? 0.6 : 0.06"
            stroke-width="1.2"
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
              :fill-opacity="isActiveNode(node.id) ? 0.9 : 0.25"
              :stroke="selectedId === node.id ? '#111827' : '#ffffff'"
              stroke-width="1.5"
            />
            <text
              :x="networkPoint(node.id).x"
              :y="networkPoint(node.id).y + networkNodeRadius(node) + 11"
              class="network-label"
              :class="{ dim: !isActiveNode(node.id) }"
            >{{ node.name }}</text>
          </g>
        </svg>
      </div>

      <!-- 环形图：节点排圆周，弦表示依赖；圆越大 = 被依赖越多 -->
      <div v-else-if="viewMode === 'circle'" class="circle-panel ops-card">
        <div class="map-tools">
          <span class="ops-mono-tag">节点 {{ circleNodes.length }} · 依赖 {{ circleEdges.length }}</span>
          <span class="map-hint">圆越大 = 被依赖越多；弦越密 = 这块依赖越重</span>
        </div>
        <svg class="circle-svg" :viewBox="`0 0 ${CIRCLE_SIZE} ${CIRCLE_SIZE}`">
          <circle
            :cx="CIRCLE_SIZE / 2"
            :cy="CIRCLE_SIZE / 2"
            :r="CIRCLE_RADIUS"
            fill="none"
            stroke="var(--app-line-dark)"
            stroke-dasharray="2 4"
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
              v-if="(inDegree.get(node.id) ?? 0) > 0 || hoveredId === node.id || selectedId === node.id"
              :x="circleLabel(node).x"
              :y="circleLabel(node).y"
              :text-anchor="circleLabel(node).anchor"
              class="circle-label"
              :class="{ dim: !isActiveNode(node.id) }"
            >{{ node.name }}</text>
          </g>
        </svg>
        <div class="circle-rank">
          <span class="rank-head ops-mono-tag">被依赖最多</span>
          <button v-for="item in topDependents" :key="item.id" class="rank-item" @click="selectNode(item.id)">
            <i class="type-dot" :style="{ background: item.type ? TYPE_COLORS[item.type] : '#9aa0aa' }"></i>
            {{ item.name }} <b>{{ item.count }}</b>
          </button>
        </div>
      </div>

      <aside v-if="selected" class="topo-side ops-card">
        <div class="side-head">
          <div>
            <div class="side-name">{{ selected.name }}</div>
            <div class="side-sub">{{ kindLabel(selected.kind) }} · {{ selected.sub }}</div>
          </div>
          <button class="side-close" @click="selectedId = ''"><X :size="14" /></button>
        </div>
        <div v-if="selectedHosted.length" class="side-block">
          <div class="side-label">本机承载（{{ selectedHosted.length }}）</div>
          <div v-for="item in selectedHosted" :key="item.id" class="side-row side-link" @click="selectNode(item.id)">
            <span>{{ item.name }}</span>
            <span class="side-origin">{{ kindLabel(item.kind) }}</span>
          </div>
        </div>
        <div v-if="selectedLinks.hosts.length" class="side-block">
          <div class="side-label">运行在</div>
          <div v-for="host in selectedLinks.hosts" :key="host" class="side-row">{{ host }}</div>
        </div>
        <div v-if="selectedLinks.upstream.length" class="side-block">
          <div class="side-label">上游（谁依赖它）</div>
          <div v-for="edge in selectedLinks.upstream" :key="`${edge.from}-${edge.to}`" class="side-row">
            <span>{{ nameOf(edge.from) }}</span>
            <span class="side-origin">{{ originLabel(edge.origin) }}</span>
          </div>
        </div>
        <div v-if="selectedLinks.downstream.length" class="side-block">
          <div class="side-label">下游（它依赖谁）</div>
          <div v-for="edge in selectedLinks.downstream" :key="`${edge.from}-${edge.to}`" class="side-row">
            <span>{{ nameOf(edge.to) }}</span>
            <span class="side-origin">{{ originLabel(edge.origin) }}</span>
          </div>
        </div>
        <div v-if="!selectedLinks.hosts.length && !selectedLinks.upstream.length && !selectedLinks.downstream.length" class="side-block side-empty">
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
  flex: 0 0 260px;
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
  border-color: var(--app-line-dark);
  border-top-style: dashed;
}

.topo-main {
  display: flex;
  gap: 12px;
  flex: 1;
  min-height: 0;
}

.topo-scroll {
  flex: 1;
  min-width: 0;
  overflow: auto;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-card);
  background: var(--app-white);
}

.topo-canvas {
  position: relative;
  background-image: radial-gradient(var(--app-border) 1px, transparent 1px);
  background-size: 22px 22px;
}

.topo-col-head {
  position: absolute;
  top: 10px;
  height: 20px;
  font-family: var(--app-font-mono, monospace);
  font-size: 11px;
  letter-spacing: 0.08em;
  text-transform: uppercase;
  color: var(--app-text-muted);
}

.topo-edges {
  position: absolute;
  inset: 0;
  pointer-events: none;
}

.topo-edge {
  fill: none;
  stroke-width: 1.4;
  opacity: 0.55;

  &.origin-auto {
    stroke: #3fbf9f;
  }

  &.origin-k8s {
    stroke: #8b7cf6;
  }

  &.origin-manual {
    stroke: #d9a03f;
  }

  &.is-runs {
    stroke: var(--app-line-dark);
    stroke-dasharray: 4 4;
    opacity: 0.5;
  }

  &.is-faded {
    opacity: 0.08;
  }
}

.topo-node {
  position: absolute;
  width: 304px;
  height: 68px;
  padding: 8px 10px;
  box-sizing: border-box;
  border: 1px solid var(--app-line-dark);
  border-left-width: 3px;
  border-radius: 8px;
  background: var(--app-white);
  cursor: pointer;
  transition: opacity 0.12s ease, border-color 0.12s ease;

  &:hover {
    border-color: var(--app-accent);
  }

  &.is-selected {
    border-color: var(--app-accent);
    box-shadow: 0 0 0 1px var(--app-accent);
  }

  &.is-faded {
    opacity: 0.28;
  }

  &.kind-server {
    border-left-color: var(--app-line-dark);
  }

  &.kind-resource {
    border-left-color: var(--app-accent);
  }

  &.kind-app {
    border-left-color: #3fbf9f;
  }

  &.kind-workload {
    border-left-color: #8b7cf6;
  }
}

.node-head {
  display: flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
}

.node-dot {
  flex: 0 0 auto;
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: var(--app-text-muted);

  &.status-online {
    background: #46b97f;
  }

  &.status-warning {
    background: #d9a03f;
  }

  &.status-offline {
    background: #d9695a;
  }
}

.node-name {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 13px;
  font-weight: 600;
  color: var(--app-text);
}

.node-tag {
  flex: 0 0 auto;
  font-family: var(--app-font-mono, monospace);
  font-size: 9px;
  color: var(--app-text-muted);
  border: 1px solid var(--app-line-dark);
  border-radius: 3px;
  padding: 0 3px;
  line-height: 14px;
}

.node-assets {
  margin-top: 3px;
  font-family: var(--app-font-mono, monospace);
  font-size: 9.5px;
  color: var(--app-text-muted);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.node-sub {
  margin-top: 4px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 11px;
  color: var(--app-text-muted);
}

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
}

.side-origin {
  flex: 0 0 auto;
  font-family: var(--app-font-mono, monospace);
  font-size: 9px;
  color: var(--app-text-muted);
}

.side-empty {
  color: var(--app-text-muted);
  font-size: 12px;
}

.topo-empty {
  padding: 24px;
  color: var(--app-text-muted);
  font-size: 13px;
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

.type-dot.type-process {
  background: #c78f2e;
}

.type-dot.type-workload {
  background: #7c6cf0;
}

.topo-node {
  &.type-server {
    border-left-color: #6b7280;
  }

  &.type-middleware {
    border-left-color: #2f80ed;
  }

  &.type-app {
    border-left-color: #2fa98b;
  }

  &.type-process {
    border-left-color: #c78f2e;
  }

  &.type-workload {
    border-left-color: #7c6cf0;
  }
}

.node-tag.type-server {
  color: #6b7280;
  border-color: #d5d8dd;
}

.node-tag.type-middleware {
  color: #2f80ed;
  border-color: #bcd6fb;
  background: #f2f7ff;
}

.node-tag.type-app {
  color: #23896f;
  border-color: #b7e3d7;
  background: #f1faf7;
}

.node-tag.type-process {
  color: #a5741f;
  border-color: #ecd9b3;
  background: #fdf8ee;
}

.node-tag.type-workload {
  color: #6455e0;
  border-color: #cfc8fb;
  background: #f4f2ff;
}

.tree-badge {
  flex: 0 0 auto;
  font-family: var(--app-font-mono, monospace);
  font-size: 9px;
  line-height: 15px;
  padding: 0 4px;
  border: 1px solid var(--app-line-dark);
  border-radius: 3px;
  color: var(--app-text-muted);

  &.type-server {
    color: #6b7280;
    border-color: #d5d8dd;
  }

  &.type-middleware {
    color: #2f80ed;
    border-color: #bcd6fb;
    background: #f2f7ff;
  }

  &.type-app {
    color: #23896f;
    border-color: #b7e3d7;
    background: #f1faf7;
  }

  &.type-process {
    color: #a5741f;
    border-color: #ecd9b3;
    background: #fdf8ee;
  }

  &.type-workload {
    color: #6455e0;
    border-color: #cfc8fb;
    background: #f4f2ff;
  }
}

/* ---------- 树形 ---------- */
.tree-panel {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
}

.tree-tools {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 8px 12px;
  border-bottom: 1px solid var(--app-line);
}

.tree-total {
  margin-left: auto;
}

.tree-scroll {
  flex: 1;
  overflow: auto;
  padding: 4px 0 12px;
}

.tree-row {
  display: flex;
  align-items: center;
  gap: 8px;
  min-height: 34px;
  padding: 0 14px;
  border-bottom: 1px dashed var(--app-line);
  cursor: pointer;

  &:hover {
    background: var(--app-hover);
  }

  &.depth-1 {
    padding-left: 40px;
    background: color-mix(in srgb, var(--app-white) 60%, transparent);
  }

  &.depth-2 {
    padding-left: 66px;
  }
}

.tree-caret {
  flex: 0 0 16px;
  display: inline-flex;
  justify-content: center;
}

.caret-btn {
  border: none;
  background: transparent;
  color: var(--app-text-muted);
  cursor: pointer;
  font-size: 12px;
  padding: 0;
  width: 16px;
}

.tree-name {
  font-size: 12.5px;
  font-weight: 600;
  color: var(--app-text);
  max-width: 280px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.tree-sub {
  font-family: var(--app-font-mono, monospace);
  font-size: 10.5px;
  color: var(--app-text-muted);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.tree-count {
  margin-left: auto;
}

.dep-row .tree-name {
  font-weight: 500;
  color: var(--app-text-muted);
}

.dep-arrow {
  flex: 0 0 16px;
  color: var(--app-text-muted);
  font-size: 11px;
  text-align: center;
}

/* ---------- 关系表 ---------- */
.table-panel {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
}

.table-panel .table-scroll {
  flex: 1;
  overflow: auto;
}

.topo-table {
  width: 100%;
  border-collapse: collapse;
  font-size: 12px;

  th {
    position: sticky;
    top: 0;
    z-index: 1;
    text-align: left;
    font-family: var(--app-font-mono, monospace);
    font-size: 10px;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--app-text-muted);
    background: var(--app-white);
    padding: 8px 12px;
    border-bottom: 1px solid var(--app-line-dark);
    white-space: nowrap;
  }

  td {
    padding: 8px 12px;
    border-bottom: 1px dashed var(--app-line);
    color: var(--app-text);
  }

  tbody tr {
    cursor: pointer;

    &:hover {
      background: var(--app-hover);
    }
  }
}

.t-name {
  font-weight: 600;
  max-width: 260px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.t-mono {
  font-family: var(--app-font-mono, monospace);
  font-size: 10.5px;
  color: var(--app-text-muted);
}

.rel-tag {
  font-family: var(--app-font-mono, monospace);
  font-size: 10px;
  padding: 1px 5px;
  border-radius: 3px;
}

.rel-dep {
  color: #2fa98b;
  background: #eefaf6;
}

.rel-runs {
  color: #6b7280;
  background: #f3f4f6;
}

/* ---------- 网状图 / 环形图 ---------- */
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

.network-svg {
  flex: 0 0 auto;
  width: 100%;
  height: calc(100vh - 340px);
  min-height: 400px;
  touch-action: none;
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
  height: calc(100vh - 390px);
  min-height: 380px;
  max-width: 900px;
  margin: 0 auto;
  display: block;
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
</style>