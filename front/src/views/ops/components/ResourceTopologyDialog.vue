<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { Link2, RefreshCw, Trash2 } from 'lucide-vue-next'
import Modal from './Modal.vue'
import resourceApi, {
    type ResourceListItem,
    type ResourceTopology,
    type ResourceTopologyEdge,
    type ResourceTopologyNode,
} from '@/api/moudels/resource'

/**
 * 依赖拓扑视图
 *
 * 只画 DEPENDS_ON 边（A → B = A 依赖 B）；承载主机 / 归属应用是一跳字段，不在这里画，
 * 避免图变成"什么关系都往上堆"的意大利面。布局用固定列网格，不做力导向：
 * 运维排查时稳定的位置比"动画好看"更重要。
 */
const props = defineProps<{ open: boolean; allResources: ResourceListItem[] }>()
const emit = defineEmits<{ close: [] }>()

const graph = ref<ResourceTopology>({ nodes: [], edges: [] })
const loading = ref(false)
const errorText = ref('')
const fromId = ref('')
const toId = ref('')
const busy = ref(false)

async function load() {
    loading.value = true
    errorText.value = ''
    try {
        graph.value = await resourceApi.topology()
    } catch (e) {
        errorText.value = String((e as Error)?.message ?? e)
        graph.value = { nodes: [], edges: [] }
    } finally {
        loading.value = false
    }
}

watch(() => props.open, (open) => {
    if (open) load()
}, { immediate: true })

const NODE_W = 176
const NODE_H = 52
const COL_GAP = 60
const ROW_GAP = 22
const BAND_GAP = 40
const PADDING = 28

/** 按类型分列：同一列 = 同一种中间件类型，横向顺序稳定 */
const MAX_COLS = 4
const layout = computed(() => {
    const columns = new Map<string, ResourceTopologyNode[]>()
    for (const node of graph.value.nodes) {
        const list = columns.get(node.typeCode) ?? []
        list.push(node)
        columns.set(node.typeCode, list)
    }
    // 节点多的类型排前面；超过 4 列就折到下一"行带"，避免一长条横向滚动
    const ordered = [...columns.entries()].sort((a, b) => b[1].length - a[1].length)
    const bands: Array<Array<ResourceTopologyNode[]>> = []
    for (let i = 0; i < ordered.length; i += MAX_COLS) {
        bands.push(ordered.slice(i, i + MAX_COLS).map(([, nodes]) => nodes))
    }

    const positions = new Map<string, { x: number; y: number }>()
    let yCursor = PADDING
    let widthCols = 1
    for (const band of bands) {
        const rows = Math.max(1, ...band.map((nodes) => nodes.length))
        widthCols = Math.max(widthCols, band.length)
        band.forEach((nodes, colIndex) => {
            nodes.forEach((node, rowIndex) => {
                positions.set(node.id, {
                    x: PADDING + colIndex * (NODE_W + COL_GAP),
                    y: yCursor + rowIndex * (NODE_H + ROW_GAP),
                })
            })
        })
        yCursor += rows * (NODE_H + ROW_GAP) - ROW_GAP + BAND_GAP
    }

    const width = PADDING * 2 + widthCols * NODE_W + (widthCols - 1) * COL_GAP
    const height = Math.max(PADDING * 2 + NODE_H, yCursor - BAND_GAP + PADDING)
    return { positions, width, height }
})

const edgesWithPath = computed(() =>
    graph.value.edges
        .map((edge) => {
            const a = layout.value.positions.get(edge.from)
            const b = layout.value.positions.get(edge.to)
            if (!a || !b) return null
            const x1 = a.x + NODE_W
            const y1 = a.y + NODE_H / 2
            const x2 = b.x
            const y2 = b.y + NODE_H / 2
            // 同一行的依赖若走直线会全程压在节点卡片下（卡片白底把线盖住），
            // 因此同高时向下绕出一个弧：从右侧下半绕到左侧下半，行间空白处才看得见。
            const dip = Math.abs(y1 - y2) < 1 ? NODE_H + 24 : 0
            return {
                edge,
                d: `M${x1},${y1} C${x1},${y1 + dip} ${x2},${y2 + dip} ${x2},${y2}`,
            }
        })
        .filter((item): item is { edge: ResourceTopologyEdge; d: string } => item !== null)
)

const nodeById = computed(() => new Map(graph.value.nodes.map((node) => [node.id, node])))

/** 拓扑节点只有 typeCode，没有中文类型名；从列表数据里补一个，缺失时退回大写代号 */
const typeLabelById = computed(() => {
    const map = new Map<string, string>()
    for (const item of props.allResources) map.set(item.id, item.typeLabel)
    for (const node of graph.value.nodes) {
        if (!map.has(node.id)) map.set(node.id, node.typeCode.toUpperCase())
    }
    return map
})

/** SVG 文本不会自动省略：按显示宽度截断（CJK 记 2 个宽度单位） */
function truncate(name: string, limit = 22) {
    let units = 0
    let out = ''
    for (const char of name) {
        units += /[\u4e00-\u9fa5]/.test(char) ? 2 : 1
        if (units > limit) return `${out.slice(0, -1)}…`
        out += char
    }
    return out
}

function statusColor(status: string) {
    if (status === 'online') return 'var(--app-success)'
    if (status === 'warning') return 'var(--app-warning)'
    if (status === 'offline') return 'var(--app-danger)'
    return 'var(--app-gray-3)'
}

async function addEdge() {
    if (!fromId.value || !toId.value || fromId.value === toId.value) {
        errorText.value = '请选择两个不同的资源（从左到右表示「前者依赖后者」）'
        return
    }
    busy.value = true
    errorText.value = ''
    try {
        await resourceApi.dependencyAdd(fromId.value, toId.value)
        fromId.value = ''
        toId.value = ''
        await load()
    } catch (e) {
        errorText.value = String((e as Error)?.message ?? e)
    } finally {
        busy.value = false
    }
}

async function removeEdge(edge: ResourceTopologyEdge) {
    busy.value = true
    try {
        await resourceApi.dependencyRemove(edge.from, edge.to)
        await load()
    } catch (e) {
        errorText.value = String((e as Error)?.message ?? e)
    } finally {
        busy.value = false
    }
}

const kindOptions = computed(() => props.allResources.filter((item) => item.kind !== 'app'))
</script>

<template>
  <Modal :open="open" title="依赖拓扑" width="920px" @close="emit('close')">
    <div class="topology">
      <div class="toolbar">
        <span class="ops-mono-tag hint">箭头 A → B：A 依赖 B（B 故障会顺着箭头反查影响面）</span>
        <div class="spacer" />
        <button class="ops-btn-ghost header-btn" :disabled="loading" @click="load">
          <RefreshCw :size="13" /><span>刷新</span>
        </button>
      </div>

      <div v-if="errorText" class="msg err ops-mono-tag">{{ errorText }}</div>

      <div class="canvas-wrap ops-card">
        <div v-if="loading" class="empty ops-mono-tag">加载中…</div>
        <div v-else-if="!graph.nodes.length" class="empty ops-mono-tag">
          还没有可展示的资源节点：先新增中间件，再登记依赖关系
        </div>
        <svg
          v-else
          :viewBox="`0 0 ${layout.width} ${layout.height}`"
          :width="layout.width"
          :height="layout.height"
          class="canvas"
        >
          <path
            v-for="item in edgesWithPath"
            :key="`${item.edge.from}-${item.edge.to}`"
            :d="item.d"
            class="edge"
            marker-end="url(#arrow)"
          />
          <defs>
            <marker id="arrow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse">
              <path d="M 0 0 L 10 5 L 0 10 z" fill="var(--app-text-tertiary)" />
            </marker>
          </defs>
          <g v-for="[id, pos] in layout.positions" :key="id">
            <rect
              :x="pos.x"
              :y="pos.y"
              :width="NODE_W"
              :height="NODE_H"
              rx="8"
              class="node-box"
            />
            <circle :cx="pos.x + 14" :cy="pos.y + NODE_H / 2" r="3.5" :fill="statusColor(nodeById.get(id)?.status ?? '')" />
            <text :x="pos.x + 26" :y="pos.y + 22" class="node-label">
              {{ truncate(nodeById.get(id)?.name ?? id) }}
            </text>
            <text :x="pos.x + 26" :y="pos.y + 38" class="node-sub">
              {{ truncate(typeLabelById.get(id) ?? '', 26) }}
            </text>
          </g>
        </svg>
      </div>

      <div class="editor">
        <el-select v-model="fromId" placeholder="依赖方（A）" class="edge-select">
          <el-option v-for="item in kindOptions" :key="item.id" :label="`${item.name}（${item.typeLabel}）`" :value="item.id" />
        </el-select>
        <Link2 :size="14" class="ops-text-faint" />
        <el-select v-model="toId" placeholder="被依赖方（B）" class="edge-select">
          <el-option v-for="item in kindOptions" :key="item.id" :label="`${item.name}（${item.typeLabel}）`" :value="item.id" />
        </el-select>
        <button class="ops-btn-primary header-btn" :disabled="busy" @click="addEdge">新增依赖</button>
      </div>

      <div v-if="graph.edges.length" class="edge-list">
        <div class="ops-mono-tag list-label">已有依赖（{{ graph.edges.length }}）</div>
        <div v-for="edge in graph.edges" :key="`${edge.from}-${edge.to}`" class="edge-row">
          <span class="ops-mono">{{ nodeById.get(edge.from)?.name ?? edge.from }}</span>
          <span class="ops-mono-tag ops-text-faint">→ 依赖</span>
          <span class="ops-mono">{{ nodeById.get(edge.to)?.name ?? edge.to }}</span>
          <div class="spacer" />
          <button class="link-btn danger" :disabled="busy" @click="removeEdge(edge)">
            <Trash2 :size="12" /><span>解除</span>
          </button>
        </div>
      </div>
    </div>
  </Modal>
</template>

<style scoped lang="scss">
.topology {
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.toolbar {
  display: flex;
  align-items: center;
  gap: 8px;

  .spacer { flex: 1; }
  .hint { color: var(--app-text-secondary); font-size: 12px; }
}

.msg {
  border-radius: var(--app-radius-xs);
  border: 1px solid rgba(var(--app-danger-rgb), 0.35);
  background: rgba(var(--app-danger-rgb), 0.08);
  padding: 8px 12px;
  font-size: 12px;
  color: var(--app-danger);
}

.canvas-wrap {
  padding: 12px;
  overflow: auto;
  min-height: 280px;
}

.canvas {
  display: block;
  max-width: none;
}

.empty {
  padding: 88px 16px;
  text-align: center;
  color: var(--app-text-secondary);
  font-size: 14px;
}

.edge {
  fill: none;
  stroke: var(--app-text-tertiary);
  stroke-width: 1.4;
  opacity: 0.8;
}

.node-box {
  fill: var(--app-bg-muted);
  stroke: var(--app-line-dark);
}

.node-label {
  font-size: 12px;
  font-weight: 500;
  fill: var(--app-text);
}

.node-sub {
  font-size: 10px;
  fill: var(--app-text-tertiary);
  font-family: var(--app-code-font-family);
  letter-spacing: 0.04em;
}

.editor {
  display: flex;
  align-items: center;
  gap: 8px;

  .edge-select { width: 260px; }
}

.edge-list {
  display: flex;
  flex-direction: column;
  gap: 6px;

  .list-label { color: var(--app-text-tertiary); font-size: 12px; }
}

.edge-row {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 13px;

  .spacer { flex: 1; }
}

.link-btn {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  border: none;
  background: transparent;
  font-size: 12px;
  cursor: pointer;
  color: var(--app-accent);

  &.danger { color: var(--app-danger); }
  &:disabled { opacity: 0.5; cursor: not-allowed; }
}
</style>
