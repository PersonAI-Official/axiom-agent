<script setup lang="ts">
/**
 * 依赖拓扑（全局）
 *
 * 三层固定列，不做力导向：运维排查时稳定的位置比动画重要。
 *   服务器  ←RUNS_ON──  应用 / K8s 工作负载  ──DEPENDS_ON──▶  中间件
 * 默认只显示「有关系的」节点（41 台服务器、136 个工作负载里大部分是空节点），
 * 关掉开关才展开全量；点击节点看它依赖谁、被谁依赖。
 */
import { computed, onMounted, ref } from 'vue'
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
      <span><b>{{ stats.servers }}</b> 服务器</span>
      <span><b>{{ stats.apps }}</b> 主机应用</span>
      <span><b>{{ stats.processes }}</b> 中间件进程</span>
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

    <div v-if="graph.message" class="ops-card topo-empty">{{ graph.message }}</div>
    <div v-else-if="errorText" class="ops-card topo-empty">加载失败：{{ errorText }}</div>
    <div v-else-if="!visibleNodes.length && !loading" class="ops-card topo-empty">当前筛选下没有节点</div>

    <div v-else class="topo-main">
      <div class="topo-scroll">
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
              <span class="node-tag">{{ tagLabel(node) }}</span>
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
</style>