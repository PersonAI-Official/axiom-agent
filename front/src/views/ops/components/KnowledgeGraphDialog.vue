<script setup lang="ts">
import { ref, computed, watch, nextTick, onBeforeUnmount } from 'vue'
import {
    X,
    Network,
    Server,
    Boxes,
    TriangleAlert,
    Terminal,
    FileCog,
    UserRound,
    Lightbulb,
    RotateCcw,
    Loader2,
} from 'lucide-vue-next'
import { useOpsKgStore } from '../stores/kg'
import type { KGNode } from '../types'
import type { OpsTone } from '../meta'

const props = defineProps<{ open: boolean }>()
const emit = defineEmits<{ close: [] }>()

const store = useOpsKgStore()

// 图谱数据（从 store 派生，异步加载后响应式更新）
const graph = computed(() => ({ nodes: store.nodes, edges: store.edges }))

// 节点数据查表
const nodeById = computed(() => store.nodeById)

// 邻接表（无向），用于弹簧力与详情面板的关联节点
const adjacency = computed(() => {
    const m = new Map<string, string[]>()
    for (const e of store.edges) {
        if (!m.has(e.source)) m.set(e.source, [])
        if (!m.has(e.target)) m.set(e.target, [])
        m.get(e.source)!.push(e.target)
        m.get(e.target)!.push(e.source)
    }
    return m
})

// 已知节点类型元数据：标签、色调、图标（后端 type 为自由字符串，未知类型回退默认）
const knownTypeMeta: Record<string, { label: string; tone: OpsTone; icon: any }> = {
    server: { label: '服务器', tone: 'accent', icon: Server },
    service: { label: '服务', tone: 'info', icon: Boxes },
    issue: { label: '问题', tone: 'danger', icon: TriangleAlert },
    command: { label: '命令', tone: 'warn', icon: Terminal },
    config: { label: '配置', tone: 'faint', icon: FileCog },
    user: { label: '用户', tone: 'ok', icon: UserRound },
    concept: { label: '概念', tone: 'info', icon: Lightbulb },
}

// 色调 → 皮肤变量映射
const toneVar: Record<OpsTone, { rgb: string; color: string }> = {
    accent: { rgb: 'var(--app-accent-rgb)', color: 'var(--app-accent)' },
    info: { rgb: 'var(--app-info-rgb)', color: 'var(--app-info)' },
    warn: { rgb: 'var(--app-warning-rgb)', color: 'var(--app-warning)' },
    danger: { rgb: 'var(--app-danger-rgb)', color: 'var(--app-danger)' },
    ok: { rgb: 'var(--app-success-rgb)', color: 'var(--app-success)' },
    faint: { rgb: 'var(--app-text-rgb)', color: 'var(--app-text-secondary)' },
}

function buildVisual(tm: { label: string; tone: OpsTone; icon: any }) {
    const v = toneVar[tm.tone]
    return {
        label: tm.label,
        tone: tm.tone,
        icon: tm.icon,
        color: v.color,
        bg: `rgba(${v.rgb}, 0.14)`,
        border: `rgba(${v.rgb}, 0.5)`,
    }
}

// 已知类型的可视样式表
const typeVisualMap: Record<string, ReturnType<typeof buildVisual>> = {}
for (const [k, tm] of Object.entries(knownTypeMeta)) {
    typeVisualMap[k] = buildVisual(tm)
}

// 未知类型默认样式
const defaultVisual = buildVisual({ label: '节点', tone: 'info', icon: Network })

function vis(type: string) {
    return typeVisualMap[type] ?? defaultVisual
}

// ---------- 力导向仿真 ----------
interface SimNode {
    id: string
    x: number
    y: number
    vx: number
    vy: number
    pinned: boolean
}

const REPULSION = 6000
const SPRING_LEN = 110
const SPRING_K = 0.03
const CENTER_K = 0.012
const DAMPING = 0.86
const VMAX = 30

const canvasRef = ref<HTMLElement>()
const width = ref(900)
const height = ref(620)
const panX = ref(0)
const panY = ref(0)
const zoom = ref(1)
const selectedId = ref<string | null>(null)

const simNodes = ref<SimNode[]>([])
const simMap = computed(() => new Map<string, SimNode>(simNodes.value.map((n) => [n.id, n])))

function initLayout() {
    const cx = width.value / 2
    const cy = height.value / 2
    const r = Math.min(width.value, height.value) * 0.3
    const nodes = graph.value.nodes
    simNodes.value = nodes.map((nd, i) => {
        const angle = (i / nodes.length) * Math.PI * 2
        return {
            id: nd.id,
            x: cx + Math.cos(angle) * r + (Math.random() - 0.5) * 30,
            y: cy + Math.sin(angle) * r + (Math.random() - 0.5) * 30,
            vx: 0,
            vy: 0,
            pinned: false,
        }
    })
    panX.value = 0
    panY.value = 0
    zoom.value = 1
    restTicks = 0
}

// 仿真主循环：库仑斥力 + 弹簧引力 + 向心引力 + 阻尼
function step(): boolean {
    const nodes = simNodes.value
    const n = nodes.length
    if (!n) return false
    const cx = width.value / 2
    const cy = height.value / 2
    const map = simMap.value
    let moved = false
    for (let i = 0; i < n; i++) {
        const a = nodes[i]
        let fx = 0
        let fy = 0
        // 节点间斥力
        for (let j = 0; j < n; j++) {
            if (i === j) continue
            const b = nodes[j]
            let dx = a.x - b.x
            let dy = a.y - b.y
            let dist2 = dx * dx + dy * dy
            if (dist2 < 1) {
                dx = (i - j) * 0.5
                dy = (Math.random() - 0.5)
                dist2 = dx * dx + dy * dy || 1
            }
            const dist = Math.sqrt(dist2)
            const f = REPULSION / dist2
            fx += (dx / dist) * f
            fy += (dy / dist) * f
        }
        // 边的弹簧力
        const neighbors = adjacency.value.get(a.id)
        if (neighbors) {
            for (const otherId of neighbors) {
                const b = map.get(otherId)
                if (!b) continue
                const dx = b.x - a.x
                const dy = b.y - a.y
                const dist = Math.sqrt(dx * dx + dy * dy) || 0.01
                const f = (dist - SPRING_LEN) * SPRING_K
                fx += (dx / dist) * f
                fy += (dy / dist) * f
            }
        }
        // 向心引力
        fx += (cx - a.x) * CENTER_K
        fy += (cy - a.y) * CENTER_K

        if (a.pinned) continue
        a.vx = (a.vx + fx) * DAMPING
        a.vy = (a.vy + fy) * DAMPING
        const sp = Math.hypot(a.vx, a.vy)
        if (sp > VMAX) {
            a.vx = (a.vx / sp) * VMAX
            a.vy = (a.vy / sp) * VMAX
        }
        const nx = a.x + a.vx
        const ny = a.y + a.vy
        if (Math.abs(nx - a.x) > 0.05 || Math.abs(ny - a.y) > 0.05) {
            a.x = nx
            a.y = ny
            moved = true
        }
    }
    return moved
}

let rafId = 0
let restTicks = 0

function tick() {
    const moved = step()
    if (moved) {
        restTicks = 0
    } else {
        restTicks++
        if (restTicks > 40) {
            rafId = 0
            return
        }
    }
    rafId = requestAnimationFrame(tick)
}

function ensureRunning() {
    if (rafId) return
    restTicks = 0
    rafId = requestAnimationFrame(tick)
}

function stopSim() {
    if (rafId) cancelAnimationFrame(rafId)
    rafId = 0
}

// ---------- 交互：拖拽节点 / 平移 / 缩放 ----------
interface Interaction {
    type: 'node' | 'pan'
    moved: boolean
    downX: number
    downY: number
    id?: string
    offX?: number
    offY?: number
    origPanX?: number
    origPanY?: number
}
let interaction: Interaction | null = null

function toSim(clientX: number, clientY: number) {
    const rect = canvasRef.value!.getBoundingClientRect()
    const sx = clientX - rect.left
    const sy = clientY - rect.top
    return { x: (sx - panX.value) / zoom.value, y: (sy - panY.value) / zoom.value }
}

function onWindowPointerMove(e: PointerEvent) {
    if (!interaction) return
    if (interaction.type === 'node' && interaction.id != null) {
        const node = simMap.value.get(interaction.id)
        if (node) {
            const { x, y } = toSim(e.clientX, e.clientY)
            node.x = x + (interaction.offX ?? 0)
            node.y = y + (interaction.offY ?? 0)
        }
    } else if (interaction.type === 'pan') {
        panX.value = (interaction.origPanX ?? 0) + (e.clientX - interaction.downX)
        panY.value = (interaction.origPanY ?? 0) + (e.clientY - interaction.downY)
    }
    if (!interaction.moved && Math.hypot(e.clientX - interaction.downX, e.clientY - interaction.downY) > 4) {
        interaction.moved = true
    }
}

function onWindowPointerUp() {
    if (interaction) {
        if (interaction.type === 'node' && !interaction.moved && interaction.id) {
            selectedId.value = interaction.id
        } else if (interaction.type === 'pan' && !interaction.moved) {
            selectedId.value = null
        }
    }
    interaction = null
    window.removeEventListener('pointermove', onWindowPointerMove)
    window.removeEventListener('pointerup', onWindowPointerUp)
}

function onNodePointerDown(e: PointerEvent, id: string) {
    e.stopPropagation()
    e.preventDefault()
    const node = simMap.value.get(id)
    if (!node) return
    const { x, y } = toSim(e.clientX, e.clientY)
    node.pinned = true
    interaction = {
        type: 'node',
        moved: false,
        downX: e.clientX,
        downY: e.clientY,
        id,
        offX: node.x - x,
        offY: node.y - y,
    }
    ensureRunning()
    window.addEventListener('pointermove', onWindowPointerMove)
    window.addEventListener('pointerup', onWindowPointerUp)
}

function onBgPointerDown(e: PointerEvent) {
    interaction = {
        type: 'pan',
        moved: false,
        downX: e.clientX,
        downY: e.clientY,
        origPanX: panX.value,
        origPanY: panY.value,
    }
    window.addEventListener('pointermove', onWindowPointerMove)
    window.addEventListener('pointerup', onWindowPointerUp)
}

function onWheel(e: WheelEvent) {
    const rect = canvasRef.value!.getBoundingClientRect()
    const sx = e.clientX - rect.left
    const sy = e.clientY - rect.top
    const factor = Math.exp(-e.deltaY * 0.0015)
    const newZoom = Math.min(2.5, Math.max(0.4, zoom.value * factor))
    const simX = (sx - panX.value) / zoom.value
    const simY = (sy - panY.value) / zoom.value
    panX.value = sx - simX * newZoom
    panY.value = sy - simY * newZoom
    zoom.value = newZoom
}

function resetLayout() {
    selectedId.value = null
    initLayout()
    ensureRunning()
}

function onKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape') emit('close')
}

// ---------- 画布尺寸 / 生命周期 ----------
let ro: ResizeObserver | null = null

function setupCanvas() {
    const el = canvasRef.value
    if (!el) return
    width.value = el.clientWidth || 900
    height.value = el.clientHeight || 620
    if (store.nodes.length) initLayout()
    ensureRunning()
    ro = new ResizeObserver(() => {
        const e = canvasRef.value
        if (!e) return
        const w = e.clientWidth
        const h = e.clientHeight
        if (w) width.value = w
        if (h) height.value = h
    })
    ro.observe(el)
    window.addEventListener('keydown', onKeydown)
}

function teardownCanvas() {
    stopSim()
    if (ro) {
        ro.disconnect()
        ro = null
    }
    interaction = null
    window.removeEventListener('pointermove', onWindowPointerMove)
    window.removeEventListener('pointerup', onWindowPointerUp)
    window.removeEventListener('keydown', onKeydown)
}

watch(
    () => props.open,
    async (val) => {
        if (val) {
            await store.load()
            nextTick(setupCanvas)
        } else {
            teardownCanvas()
            selectedId.value = null
            store.clearDetail()
        }
    },
)

// 选中节点变化时异步加载详情（content 全文 + 带方向的邻居）
watch(selectedId, (id) => {
    if (id) store.loadNodeDetail(id)
    else store.clearDetail()
})

// 图谱数据变化时（搜索/重新加载）重新初始化布局
watch(
    () => store.nodes,
    (nodes) => {
        if (props.open && nodes.length) {
            initLayout()
            ensureRunning()
        }
    },
)

onBeforeUnmount(teardownCanvas)

// ---------- 派生渲染数据 ----------
const viewTransform = computed(
    () => `translate(${panX.value} ${panY.value}) scale(${zoom.value})`,
)
const layerStyle = computed(() => ({
    transform: `translate(${panX.value}px, ${panY.value}px) scale(${zoom.value})`,
    transformOrigin: '0 0',
}))

const nodeList = computed(() =>
    simNodes.value.map((sim) => {
        const kg = nodeById.value.get(sim.id)
        if (!kg) return null
        return { sim, kg, vis: vis(kg.type) }
    }).filter(Boolean) as { sim: SimNode; kg: KGNode; vis: ReturnType<typeof vis> }[],
)

const edgeList = computed(() =>
    graph.value.edges.map((e, i) => {
        const s = simMap.value.get(e.source)
        const t = simMap.value.get(e.target)
        const active = !!selectedId.value && (e.source === selectedId.value || e.target === selectedId.value)
        return {
            i,
            x1: s?.x ?? 0,
            y1: s?.y ?? 0,
            x2: t?.x ?? 0,
            y2: t?.y ?? 0,
            active,
        }
    }),
)

const highlightIds = computed(() => {
    const id = selectedId.value
    if (!id) return new Set<string>()
    const s = new Set<string>([id])
    const neighbors = adjacency.value.get(id)
    if (neighbors) neighbors.forEach((nb) => s.add(nb))
    return s
})

const selectedNode = computed(() => (selectedId.value ? nodeById.value.get(selectedId.value) ?? null : null))

const neighbors = computed(() => {
    const id = selectedId.value
    if (!id) return [] as { node: KGNode; label: string }[]
    const result: { node: KGNode; label: string }[] = []
    for (const e of store.edges) {
        if (e.source === id) {
            const n = nodeById.value.get(e.target)
            if (n) result.push({ node: n, label: e.label ?? e.type })
        } else if (e.target === id) {
            const n = nodeById.value.get(e.source)
            if (n) result.push({ node: n, label: e.label ?? e.type })
        }
    }
    return result
})

function badgeStyle(type: string) {
    const v = vis(type)
    return { color: v.color, background: v.bg, borderColor: v.border }
}
</script>

<template>
  <Teleport to="body">
    <Transition name="ops-fade">
      <div v-if="open" class="ops-root kg-mask">
        <div class="mask" @click="emit('close')" />
        <div class="ops-card kg-dialog">
          <!-- 头部 -->
          <header class="kg-header">
            <div class="kg-title-wrap">
              <Network :size="16" class="ops-tone-accent" />
              <span class="ops-mono title">图谱记忆</span>
              <span class="ops-mono-tag ops-text-faint">Knowledge Graph</span>
            </div>
            <button class="close-btn" @click="emit('close')">
              <X :size="16" />
            </button>
          </header>

          <div class="kg-body">
            <!-- 画布区 -->
            <section class="kg-canvas-wrap">
              <div class="kg-toolbar">
                <div class="kg-legend">
                  <span
                    v-for="(tm, key) in knownTypeMeta"
                    :key="key"
                    class="kg-legend-item"
                  >
                    <span class="kg-legend-dot" :style="{ background: vis(key).color }" />
                    {{ tm.label }}
                  </span>
                </div>
                <div class="kg-actions">
                  <span class="ops-mono-tag kg-hint">拖动节点 · 滚轮缩放 · 拖拽空白平移</span>
                  <button class="ops-btn-ghost kg-reset-btn" @click="resetLayout">
                    <RotateCcw :size="13" />
                    重置布局
                  </button>
                </div>
              </div>

              <div
                ref="canvasRef"
                class="kg-canvas ops-bg-dots"
                @pointerdown="onBgPointerDown"
                @wheel.prevent="onWheel"
              >
                <svg class="kg-svg" :viewBox="`0 0 ${width} ${height}`" preserveAspectRatio="xMidYMid meet">
                  <g :transform="viewTransform">
                    <line
                      v-for="e in edgeList"
                      :key="'e' + e.i"
                      class="kg-edge"
                      :class="{ 'kg-edge--active': e.active }"
                      :x1="e.x1"
                      :y1="e.y1"
                      :x2="e.x2"
                      :y2="e.y2"
                    />
                  </g>
                </svg>

                <div class="kg-node-layer" :style="layerStyle">
                  <div
                    v-for="item in nodeList"
                    :key="item.sim.id"
                    class="kg-node"
                    :class="{
                      'kg-node--selected': item.sim.id === selectedId,
                      'kg-node--dim': !!selectedId && !highlightIds.has(item.sim.id),
                    }"
                    :style="{
                      left: item.sim.x + 'px',
                      top: item.sim.y + 'px',
                      color: item.vis.color,
                      background: item.vis.bg,
                      borderColor: item.vis.border,
                    }"
                    @pointerdown="onNodePointerDown($event, item.sim.id)"
                  >
                    <component :is="item.vis.icon" :size="15" :stroke-width="1.75" />
                    <span class="kg-node-label">{{ item.kg.label }}</span>
                  </div>
                </div>

                <!-- 图谱加载遮罩 -->
                <div v-if="store.loading" class="kg-canvas-loading">
                  <Loader2 :size="20" class="ops-spin" />
                  <span class="ops-text-faint">加载知识图谱…</span>
                </div>

                <!-- 空数据 / 错误提示 -->
                <div v-else-if="!store.nodes.length && store.error" class="kg-canvas-loading">
                  <TriangleAlert :size="20" class="ops-tone-danger" />
                  <span class="ops-text-faint">{{ store.error }}</span>
                </div>
                <div v-else-if="!store.nodes.length" class="kg-canvas-loading">
                  <Network :size="20" class="ops-text-faint" />
                  <span class="ops-text-faint">暂无图谱数据</span>
                </div>
              </div>
            </section>

            <!-- 详情面板 -->
            <aside class="kg-detail">
              <template v-if="selectedNode">
                <div class="kg-detail-head">
                  <span class="kg-badge" :style="badgeStyle(selectedNode.type)">
                    <component :is="vis(selectedNode.type).icon" :size="12" :stroke-width="2" />
                    {{ vis(selectedNode.type).label }}
                  </span>
                  <button class="kg-detail-close" title="清除选择" @click="selectedId = null">
                    <X :size="14" />
                  </button>
                </div>
                <h3 class="kg-detail-title">{{ selectedNode.label }}</h3>
                <p class="kg-detail-desc">{{ selectedNode.description }}</p>

                <div v-if="selectedNode.properties?.length" class="kg-section">
                  <div class="ops-mono-tag kg-section-label">属性</div>
                  <dl class="kg-prop-list">
                    <div v-for="p in selectedNode.properties" :key="p.key" class="kg-prop">
                      <dt>{{ p.key }}</dt>
                      <dd class="ops-mono">{{ p.value }}</dd>
                    </div>
                  </dl>
                </div>

                <!-- 节点全文（异步加载） -->
                <div v-if="store.detailLoading" class="kg-section">
                  <div class="ops-mono-tag kg-section-label">详情加载中…</div>
                  <div class="kg-loading-row">
                    <Loader2 :size="14" class="ops-spin" />
                    <span class="ops-text-faint">正在拉取节点全文</span>
                  </div>
                </div>
                <div v-else-if="store.nodeDetail?.content" class="kg-section">
                  <div class="ops-mono-tag kg-section-label">全文内容</div>
                  <div class="kg-content">{{ store.nodeDetail.content }}</div>
                </div>

                <div class="kg-section">
                  <div class="ops-mono-tag kg-section-label">关联节点 · {{ neighbors.length }}</div>
                  <div class="kg-conn-list">
                    <button
                      v-for="nb in neighbors"
                      :key="nb.node.id"
                      class="kg-conn-item"
                      @click="selectedId = nb.node.id"
                    >
                      <component
                        :is="vis(nb.node.type).icon"
                        :size="13"
                        :stroke-width="1.75"
                        :style="{ color: vis(nb.node.type).color }"
                      />
                      <span class="kg-conn-label">{{ nb.node.label }}</span>
                      <span class="kg-conn-rel">{{ nb.label }}</span>
                    </button>
                  </div>
                </div>
              </template>

              <template v-else>
                <div class="kg-empty">
                  <Network :size="28" class="ops-text-faint" />
                  <p class="kg-empty-title">点击节点查看详情</p>
                  <p class="kg-empty-desc">节点表示运维环境中的实体，连线表示它们之间的语义关系</p>
                  <div class="kg-stats">
                    <div class="kg-stat">
                      <span class="ops-mono kg-stat-num">{{ store.nodes.length }}</span>
                      <span class="ops-mono-tag ops-text-faint">节点</span>
                    </div>
                    <div class="kg-stat">
                      <span class="ops-mono kg-stat-num">{{ store.edges.length }}</span>
                      <span class="ops-mono-tag ops-text-faint">关系</span>
                    </div>
                  </div>
                </div>
              </template>
            </aside>
          </div>
        </div>
      </div>
    </Transition>
  </Teleport>
</template>

<style scoped lang="scss">
.kg-mask {
  position: fixed;
  inset: 0;
  z-index: 2000;
  display: grid;
  place-items: center;
  padding: 16px;
  background: transparent;
}

.mask {
  position: absolute;
  inset: 0;
  background: var(--app-mask);
}

.kg-dialog {
  position: relative;
  display: flex;
  flex-direction: column;
  width: min(1200px, 94vw);
  height: min(760px, 88vh);
  overflow: hidden;
}

.kg-header {
  display: flex;
  flex-shrink: 0;
  align-items: center;
  justify-content: space-between;
  height: 48px;
  border-bottom: 1px solid var(--app-line-dark);
  padding: 0 20px;
}

.kg-title-wrap {
  display: flex;
  align-items: center;
  gap: 8px;
}

.title {
  font-size: 14px;
  font-weight: 600;
  color: var(--app-text);
}

.close-btn {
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
}

.kg-body {
  flex: 1;
  min-height: 0;
  display: flex;
}

/* 画布区 */
.kg-canvas-wrap {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  border-right: 1px solid var(--app-line-dark);
}

.kg-toolbar {
  display: flex;
  flex-shrink: 0;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
  border-bottom: 1px solid var(--app-line-dark);
  padding: 10px 16px;
}

.kg-legend {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 12px;
}

.kg-legend-item {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  font-size: 11px;
  color: var(--app-text-secondary);
}

.kg-legend-dot {
  width: 8px;
  height: 8px;
  border-radius: 50%;
  flex-shrink: 0;
}

.kg-actions {
  display: flex;
  align-items: center;
  gap: 12px;
}

.kg-hint {
  color: var(--app-text-tertiary);
}

.kg-reset-btn {
  height: 28px;
  padding: 0 10px;
  font-size: 12px;
  gap: 5px;
}

.kg-canvas {
  position: relative;
  flex: 1;
  min-height: 0;
  overflow: hidden;
  cursor: grab;
  touch-action: none;
  user-select: none;

  &:active {
    cursor: grabbing;
  }
}

.kg-canvas-loading {
  position: absolute;
  inset: 0;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 8px;
  background: var(--app-bg-overlay, rgba(0, 0, 0, 0.2));
  font-size: 12px;
  z-index: 10;
}

.ops-spin {
  animation: ops-spin 1s linear infinite;
}

@keyframes ops-spin {
  to {
    transform: rotate(360deg);
  }
}

.kg-svg {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
  pointer-events: none;
}

.kg-edge {
  stroke: var(--app-line-dark);
  stroke-width: 1;
  transition: stroke 0.2s, stroke-width 0.2s, opacity 0.2s;

  &--active {
    stroke: var(--app-accent);
    stroke-width: 1.6;
    opacity: 1;
  }
}

.kg-node-layer {
  position: absolute;
  inset: 0;
  pointer-events: none;
}

.kg-node {
  position: absolute;
  display: flex;
  width: 40px;
  height: 40px;
  align-items: center;
  justify-content: center;
  border: 1px solid;
  border-radius: 50%;
  transform: translate(-50%, -50%);
  cursor: grab;
  pointer-events: auto;
  touch-action: none;
  user-select: none;
  transition: box-shadow 0.18s, transform 0.18s, opacity 0.18s;

  &:active {
    cursor: grabbing;
  }

  &:hover {
    box-shadow: 0 0 0 3px rgba(var(--app-accent-rgb), 0.18);
  }

  &--selected {
    box-shadow: 0 0 0 3px rgba(var(--app-accent-rgb), 0.35);
    z-index: 2;
  }

  &--dim {
    opacity: 0.32;
  }
}

.kg-node-label {
  position: absolute;
  top: calc(100% + 5px);
  left: 50%;
  transform: translateX(-50%);
  white-space: nowrap;
  font-family: var(--app-code-font-family);
  font-size: 11px;
  color: var(--app-text);
  background: var(--app-white);
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-xs);
  padding: 1px 6px;
  pointer-events: none;
}

/* 详情面板 */
.kg-detail {
  display: flex;
  width: 300px;
  flex-shrink: 0;
  flex-direction: column;
  gap: 16px;
  overflow-y: auto;
  padding: 18px 18px 22px;
  background: var(--app-bg-muted);
}

.kg-detail-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
}

.kg-badge {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  border: 1px solid;
  border-radius: var(--app-radius-xs);
  padding: 3px 8px;
  font-family: var(--app-code-font-family);
  font-size: 11px;
  letter-spacing: 0.04em;
}

.kg-detail-close {
  display: grid;
  place-items: center;
  width: 24px;
  height: 24px;
  border: none;
  border-radius: var(--app-radius-xs);
  background: transparent;
  color: var(--app-text-tertiary);
  cursor: pointer;

  &:hover {
    background: var(--app-bg-hover);
    color: var(--app-text);
  }
}

.kg-detail-title {
  margin: 0;
  font-size: 17px;
  font-weight: 600;
  color: var(--app-text);
  line-height: 1.35;
  word-break: break-word;
}

.kg-detail-desc {
  margin: 0;
  font-size: 12.5px;
  line-height: 1.65;
  color: var(--app-text-soft);
}

.kg-section {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.kg-section-label {
  color: var(--app-text-tertiary);
}

.kg-prop-list {
  margin: 0;
  display: flex;
  flex-direction: column;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-xs);
  background: var(--app-white);
  overflow: hidden;
}

.kg-prop {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 7px 10px;
  border-bottom: 1px solid var(--app-line);

  &:last-child {
    border-bottom: none;
  }

  dt {
    font-size: 11px;
    color: var(--app-text-tertiary);
    flex-shrink: 0;
  }

  dd {
    margin: 0;
    font-size: 12px;
    color: var(--app-text);
    text-align: right;
    word-break: break-all;
  }
}

.kg-conn-list {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.kg-conn-item {
  display: flex;
  align-items: center;
  gap: 8px;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-xs);
  background: var(--app-white);
  padding: 7px 10px;
  cursor: pointer;
  transition: border-color 0.18s, background 0.18s;

  &:hover {
    border-color: rgba(var(--app-accent-rgb), 0.4);
    background: var(--app-bg-hover);
  }
}

.kg-conn-label {
  font-size: 12.5px;
  color: var(--app-text);
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.kg-conn-rel {
  flex-shrink: 0;
  font-family: var(--app-code-font-family);
  font-size: 10px;
  color: var(--app-text-tertiary);
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-xs);
  padding: 1px 5px;
}

/* 空状态 */
.kg-empty {
  display: flex;
  flex: 1;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 8px;
  text-align: center;
}

.kg-empty-title {
  margin: 6px 0 0;
  font-size: 14px;
  font-weight: 600;
  color: var(--app-text);
}

.kg-empty-desc {
  margin: 0;
  font-size: 12px;
  line-height: 1.6;
  color: var(--app-text-tertiary);
  max-width: 220px;
}

.kg-stats {
  display: flex;
  gap: 24px;
  margin-top: 14px;
}

.kg-stat {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 2px;
}

.kg-stat-num {
  font-size: 20px;
  font-weight: 700;
  color: var(--app-accent);
}

.kg-loading-row {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 6px 0;
  font-size: 12px;
}

.kg-content {
  font-size: 12px;
  line-height: 1.6;
  color: var(--app-text-secondary);
  white-space: pre-wrap;
  word-break: break-word;
  max-height: 240px;
  overflow-y: auto;
  padding: 6px 8px;
  background: var(--app-bg-soft, rgba(0, 0, 0, 0.04));
  border-radius: 6px;
}

.ops-fade-enter-active,
.ops-fade-leave-active {
  transition: opacity 0.2s ease;
}
.ops-fade-enter-from,
.ops-fade-leave-to {
  opacity: 0;
}

@media (max-width: 720px) {
  .kg-body {
    flex-direction: column;
  }

  .kg-canvas-wrap {
    border-right: none;
    border-bottom: 1px solid var(--app-line-dark);
  }

  .kg-detail {
    width: 100%;
    max-height: 40%;
  }
}
</style>
