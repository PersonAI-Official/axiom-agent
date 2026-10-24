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

const NODE_W = 132
const NODE_H = 42
const COL_GAP = 44
const ROW_GAP = 18
const PADDING = 24

/** 按类型分列：同一列 = 同一种中间件类型，横向顺序稳定 */
const layout = computed(() => {
    const columns = new Map<string, ResourceTopologyNode[]>()
    for (const node of graph.value.nodes) {
        const list = columns.get(node.typeCode) ?? []
        list.push(node)
        columns.set(node.typeCode, list)
    }
    const ordered = [...columns.entries()].sort((a, b) => b[1].length - a[1].length)
    const positions = new Map<string, { x: number; y: number }>()
    let maxRows = 0
    ordered.forEach(([, nodes], colIndex) => {
        nodes.forEach((node, rowIndex) => {
            positions.set(node.id, {
                x: PADDING + colIndex * (NODE_W + COL_GAP),
                y: PADDING + rowIndex * (NODE_H + ROW_GAP),
            })
        })
        maxRows = Math.max(maxRows, nodes.length)
    })
    const width = PADDING * 2 + Math.max(1, ordered.length) * NODE_W + (Math.max(1, ordered.length) - 1) * COL_GAP
    const height = PADDING * 2 + Math.max(1, maxRows) * NODE_H + (Math.max(1, maxRows) - 1) * ROW_GAP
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
        <button class="ops-btn-ghost" :disabled="loading" @click="load">
          <RefreshCw :size="13" /><span>刷新</span>
        </button>
      </div>

      <div v-if="errorText" class="msg err ops-mono-tag">{{ errorText }}</div>

      <div class="canvas-wrap ops-card" :style="{ minHeight: '260px' }">
        <div v-if="loading" class="empty ops-mono-tag">加载中…</div>
        <div v-else-if="!graph.nodes.length" class="empty ops-mono-tag">
          还没有可展示的资源节点：先新增中间件，再登记依赖关系
        </div>
        <svg v-else :viewBox="`0 0 ${layout.width} ${layout.height}`" class="canvas">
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
              rx="6"
              class="node-box"
            />
            <circle :cx="pos.x + 10" :cy="pos.y + NODE_H / 2" r="3" :fill="statusColor(nodeById.get(id)?.status ?? '')" />
            <text :x="pos.x + 20" :y="pos.y + NODE_H / 2 + 4" class="node-label">
              {{ nodeById.get(id)?.name ?? id }}
            </text>
          </g>
        </svg>
      </div>

      <div class="editor">
        <el-select v-model="fromId" size="small" placeholder="依赖方（A）" class="edge-select">
          <el-option v-for="item in kindOptions" :key="item.id" :label="`${item.name}（${item.typeLabel}）`" :value="item.id" />
        </el-select>
        <Link2 :size="14" class="ops-text-faint" />
        <el-select v-model="toId" size="small" placeholder="被依赖方（B）" class="edge-select">
          <el-option v-for="item in kindOptions" :key="item.id" :label="`${item.name}（${item.typeLabel}）`" :value="item.id" />
        </el-select>
        <button class="ops-btn-primary" :disabled="busy" @click="addEdge">新增依赖</button>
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
  gap: 10px;
}

.toolbar {
  display: flex;
  align-items: center;
  gap: 8px;
  .spacer { flex: 1; }
  .hint { color: var(--app-text-tertiary); font-size: 11px; }
}

.msg {
  font-size: 11px;
  &.err { color: var(--app-danger); }
}

.canvas-wrap {
  padding: 8px;
  overflow: auto;
}

.canvas {
  display: block;
  width: 100%;
  min-width: 520px;
}

.empty {
  padding: 80px 0;
  text-align: center;
  color: var(--app-text-tertiary);
}

.edge {
  fill: none;
  stroke: var(--app-text-tertiary);
  stroke-width: 1.2;
  opacity: 0.75;
}

.node-box {
  fill: var(--app-white);
  stroke: var(--app-line-dark);
}

.node-label {
  font-size: 10px;
  fill: var(--app-text);
  font-family: var(--app-code-font-family);
}

.editor {
  display: flex;
  align-items: center;
  gap: 8px;
  .edge-select { width: 240px; }
}

.edge-list {
  display: flex;
  flex-direction: column;
  gap: 4px;
  .list-label { color: var(--app-text-tertiary); font-size: 11px; }
}

.edge-row {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 12px;
  .spacer { flex: 1; }
}

.link-btn {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  border: none;
  background: transparent;
  font-size: 11px;
  cursor: pointer;
  color: var(--app-accent);
  &.danger { color: var(--app-danger); }
  &:disabled { opacity: 0.5; cursor: not-allowed; }
}
</style>