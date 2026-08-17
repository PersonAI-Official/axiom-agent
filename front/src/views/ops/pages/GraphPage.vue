<script setup lang="ts">
import { computed, watch, nextTick, onMounted, onBeforeUnmount } from 'vue'
import {
    X,
    Network,
    Brain,
    MessagesSquare,
    UserRound,
    Database,
    BookOpen,
    Folder,
    Calendar,
    CalendarDays,
    CalendarClock,
    FileText,
    User,
    FolderKanban,
    Lightbulb,
    Scale,
    Zap,
    TriangleAlert,
    RotateCcw,
    Loader2,
} from 'lucide-vue-next'
import PageHeader from '../components/PageHeader.vue'
import { useOpsKgStore } from '../stores/kg'
import { useG6ForceLayout } from '../composables/useG6ForceLayout'
import type { KGNode } from '../types'
import type { OpsTone } from '../meta'

defineOptions({ name: 'OpsGraphPage' })

const store = useOpsKgStore()

// 图谱数据（从 store 派生，异步加载后响应式更新）
const graph = computed(() => ({ nodes: store.nodes, edges: store.edges }))

// 节点数据查表
const nodeById = computed(() => store.nodeById)

// 已知节点类型元数据：标签、色调、图标（后端 type 为自由字符串，未知类型回退默认）
const knownTypeMeta: Record<string, { label: string; tone: OpsTone; icon: any }> = {
    LongTermMemory: { label: '长期记忆', tone: 'accent', icon: Brain },
    DialogueRecord: { label: '对话记录', tone: 'info', icon: MessagesSquare },
    UserProfile: { label: '用户画像', tone: 'ok', icon: UserRound },
    FactMemory: { label: '事实记忆', tone: 'warn', icon: Database },
    ExperienceMemory: { label: '经验库', tone: 'accent', icon: BookOpen },
    DialogueWorkspace: { label: '工作空间', tone: 'info', icon: Folder },
    DialogueYear: { label: '年份', tone: 'faint', icon: Calendar },
    DialogueMonth: { label: '月份', tone: 'faint', icon: CalendarDays },
    DialogueDay: { label: '日期', tone: 'faint', icon: CalendarClock },
    DialogueSummary: { label: '对话摘要', tone: 'info', icon: FileText },
    Person: { label: '人物', tone: 'ok', icon: User },
    Project: { label: '项目', tone: 'accent', icon: FolderKanban },
    Concept: { label: '概念', tone: 'info', icon: Lightbulb },
    Rule: { label: '规则', tone: 'warn', icon: Scale },
    Action: { label: '行为', tone: 'danger', icon: Zap },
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

// G6 力导向画布（替换原自绘 useForceLayout，节点/连线样式与旧版一致）
const { canvasRef, selectedId, resetLayout, setupCanvas, teardownCanvas } = useG6ForceLayout({
    graph,
    resolveVisual: vis,
})

// ---------- 画布尺寸 / 生命周期 ----------
onMounted(async () => {
    await store.load()
    nextTick(() => {
        setupCanvas()
    })
})

// 选中节点变化时异步加载详情（content 全文 + 带方向的邻居）
watch(selectedId, (id) => {
    if (id) store.loadNodeDetail(id)
    else store.clearDetail()
})

onBeforeUnmount(() => {
    teardownCanvas()
    selectedId.value = null
    store.clearDetail()
})

// ---------- 派生渲染数据 ----------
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
  <div class="graph-page">
    <PageHeader
      eyebrow="Knowledge Graph"
      title="图谱记忆"
      subtitle="运维实体与语义关系的知识图谱"
    />

    <div class="ops-card kg-card">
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
              <span class="ops-mono-tag kg-hint">点击节点查看详情 · 滚轮缩放 · 拖拽节点/空白</span>
              <button class="ops-btn-ghost kg-reset-btn" @click="resetLayout">
                <RotateCcw :size="13" />
                重置布局
              </button>
            </div>
          </div>

          <div class="kg-canvas ops-bg-dots">
            <div ref="canvasRef" class="kg-g6-host" />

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
</template>

<style scoped lang="scss">
.graph-page {
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 0;
}

.kg-card {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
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
  font-size: 12px;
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
  touch-action: none;
  user-select: none;
}

/* G6 画布宿主 */
.kg-g6-host {
  position: absolute;
  inset: 0;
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
  font-size: 12px;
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
    font-size: 12px;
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
  font-size: 12px;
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
