<script setup lang="ts">
import { ref, computed, onMounted } from 'vue'
import {
    Search,
    Filter,
    Eye,
    ShieldCheck,
    Terminal,
    CircleAlert,
    Ban,
} from 'lucide-vue-next'
import PageHeader from '../components/PageHeader.vue'
import Badge from '../components/Badge.vue'
import Modal from '../components/Modal.vue'
import { useOpsAuditStore } from '../stores/audit'
import { riskMeta, execMeta, formatFullTime } from '../meta'
import type { RiskLevel, ExecStatus, AuditLog, AuditTargetType } from '../types'

const store = useOpsAuditStore()
const detailOpen = ref(false)
const activeId = ref<string | null>(null)

onMounted(() => {
    store.load().catch(() => {})
})

const active = computed<AuditLog | undefined>(() =>
    activeId.value ? store.logs.find((l) => l.id === activeId.value) : undefined
)

const riskOptions: RiskLevel[] = ['safe', 'low', 'medium', 'high', 'critical']
const statusOptions: ExecStatus[] = ['success', 'failed', 'blocked', 'cancelled']
const targetTypeOptions: { value: AuditTargetType; label: string }[] = [
    { value: 'server', label: '服务器' },
    { value: 'database', label: '数据库' },
    { value: 'local', label: '本地' },
]

function openDetail(id: string) {
    activeId.value = id
    detailOpen.value = true
}
</script>

<template>
  <div class="audit-page">
    <PageHeader
      eyebrow="// audit"
      title="审计日志"
      subtitle="全链路操作记录——何时、在哪台机器、执行了什么、结果如何"
    >
      <template #actions>
        <span class="ops-mono-tag ops-text-faint">共 {{ store.total }} 条</span>
      </template>
    </PageHeader>

    <!-- 过滤栏 -->
    <div class="ops-card filter-bar">
      <div class="search-box">
        <Search :size="14" class="search-icon" />
        <input
          v-model="store.kw"
          class="ops-input ops-mono search-input"
          placeholder="搜索命令 / 服务器 / 解释…"
        />
      </div>
      <div class="filter-group">
        <button
          class="filter-chip"
          :class="store.targetType === 'all' ? 'filter-chip--active' : ''"
          @click="store.targetType = 'all'"
        >全部类型</button>
        <button
          v-for="t in targetTypeOptions"
          :key="t.value"
          class="filter-chip"
          :class="store.targetType === t.value ? 'filter-chip--active' : ''"
          @click="store.targetType = store.targetType === t.value ? 'all' : t.value"
        >
          {{ t.label }}
        </button>
      </div>
      <div class="filter-group">
        <Filter :size="13" class="ops-text-faint" />
        <button
          class="filter-chip"
          :class="!store.risk ? 'filter-chip--active' : ''"
          @click="store.risk = null"
        >全部风险</button>
        <button
          v-for="r in riskOptions"
          :key="r"
          class="filter-chip"
          :class="store.risk === r ? 'filter-chip--active' : ''"
          @click="store.risk = store.risk === r ? null : r"
        >
          <span class="ops-dot" :class="`ops-dot--${riskMeta[r].tone}`" />
          {{ riskMeta[r].label }}
        </button>
      </div>
      <div class="filter-group">
        <button
          class="filter-chip"
          :class="!store.status ? 'filter-chip--active' : ''"
          @click="store.status = null"
        >全部状态</button>
        <button
          v-for="st in statusOptions"
          :key="st"
          class="filter-chip"
          :class="store.status === st ? 'filter-chip--active' : ''"
          @click="store.status = store.status === st ? null : st"
        >
          {{ execMeta[st].label }}
        </button>
      </div>
    </div>

    <!-- 日志表格（表头固定，仅表格区域纵向滚动） -->
    <div class="ops-card table-card">
      <div class="table-scroll">
        <table class="log-table">
        <thead>
          <tr>
            <th class="ops-mono-tag">时间</th>
            <th class="ops-mono-tag">服务器</th>
            <th class="ops-mono-tag">命令</th>
            <th class="ops-mono-tag">解释</th>
            <th class="ops-mono-tag">风险</th>
            <th class="ops-mono-tag">执行方式</th>
            <th class="ops-mono-tag">结果</th>
            <th class="ops-mono-tag">耗时</th>
            <th class="ops-mono-tag th-right">详情</th>
          </tr>
        </thead>
        <tbody>
          <tr
            v-for="log in store.filtered"
            :key="log.id"
            class="log-row"
            @click="openDetail(log.id)"
          >
            <td class="ops-mono cell-nowrap cell-soft">{{ formatFullTime(log.ts) }}</td>
            <td class="ops-mono cell-soft">{{ log.server }}</td>
            <td class="cmd-cell">
              <code class="ops-mono cmd-text">{{ log.command }}</code>
            </td>
            <td class="expl-cell">
              <span class="expl-text">{{ log.explanation }}</span>
            </td>
            <td><Badge kind="risk" :value="log.risk" /></td>
            <td><Badge kind="strategy" :value="log.execStrategy" /></td>
            <td><Badge kind="exec" :value="log.status" /></td>
            <td class="ops-mono cell-nowrap cell-muted">
              {{ log.status === 'blocked' || log.status === 'cancelled' ? '—' : log.duration + 'ms' }}
            </td>
            <td class="td-right">
              <button class="icon-btn" @click.stop="openDetail(log.id)">
                <Eye :size="14" />
              </button>
            </td>
          </tr>
        </tbody>
        </table>
        <div v-if="!store.filtered.length" class="empty-row">
          无匹配的审计记录
        </div>
      </div>
      <div class="table-foot">
        <span>显示 {{ store.filtered.length }} / {{ store.total }} 条</span>
        <span class="ops-mono-tag">click row → 回放</span>
      </div>
    </div>

    <!-- 详情回放 -->
    <Modal :open="detailOpen" title="操作详情回放" width="620px" @close="detailOpen = false">
      <div v-if="active" class="detail-stack">
        <!-- 概览 -->
        <div class="ops-card detail-card">
          <div class="detail-card-head">
            <div class="badge-group">
              <Badge kind="risk" :value="active.risk" />
              <Badge kind="strategy" :value="active.execStrategy" />
              <Badge kind="exec" :value="active.status" />
            </div>
            <span class="ops-mono-tag ops-text-faint">{{ active.id }}</span>
          </div>
          <div class="ops-mono detail-grid">
            <div>
              <div class="detail-label">时间</div>
              <div class="detail-value">{{ formatFullTime(active.ts) }}</div>
            </div>
            <div>
              <div class="detail-label">服务器</div>
              <div class="detail-value">{{ active.server }}</div>
            </div>
            <div>
              <div class="detail-label">耗时</div>
              <div class="detail-value">{{ active.status === 'blocked' || active.status === 'cancelled' ? '—' : active.duration + 'ms' }}</div>
            </div>
            <div>
              <div class="detail-label">解释</div>
              <div class="detail-value">{{ active.explanation }}</div>
            </div>
          </div>
        </div>

        <!-- 命令 -->
        <div class="cmd-panel">
          <div class="cmd-panel-head">
            <Terminal :size="13" class="ops-tone-accent" />
            <span class="ops-mono-tag ops-text-muted">执行命令</span>
          </div>
          <pre class="ops-mono ops-cursor-block cmd-content">{{ active.command }}</pre>
        </div>

        <!-- 错误内容（执行失败） / 取消原因（用户取消执行） -->
        <div
          v-if="(active.status === 'failed' || active.status === 'cancelled') && active.output"
          class="cmd-panel"
        >
          <div class="cmd-panel-head">
            <CircleAlert v-if="active.status === 'failed'" :size="13" class="ops-tone-danger" />
            <Ban v-else :size="13" class="ops-text-faint" />
            <span class="ops-mono-tag ops-text-muted">
              {{ active.status === 'failed' ? '错误内容' : '取消原因' }}
            </span>
            <span
              v-if="active.status === 'failed' && active.exitCode !== undefined"
              class="ops-mono-tag ops-text-faint"
            >exit={{ active.exitCode }}</span>
          </div>
          <pre
            class="ops-mono cmd-content"
            :class="active.status === 'failed' ? 'output-content--error' : 'output-content--muted'"
          >{{ active.output }}</pre>
        </div>

        <!-- 安全说明 -->
        <div class="safety-note">
          <div class="safety-line">
            <ShieldCheck :size="13" class="safety-icon" :class="`ops-tone-${riskMeta[active.risk].tone}`" />
            <span>{{ riskMeta[active.risk].desc }}</span>
          </div>
        </div>
      </div>
    </Modal>
  </div>
</template>

<style scoped lang="scss">
// 页面整体不滚动：填充外层高度，仅表格区域纵向滚动
.audit-page {
  display: flex;
  flex-direction: column;
  height: 100%;
  overflow: hidden;
}

.filter-bar {
  flex-shrink: 0;
  margin-bottom: 16px;
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 12px;
  padding: 12px;
}

.search-box {
  position: relative;
  min-width: 240px;
  flex: 1;
}

.search-icon {
  position: absolute;
  left: 12px;
  top: 50%;
  transform: translateY(-50%);
  color: var(--app-text-tertiary);
  pointer-events: none;
}

.search-input {
  padding-left: 36px;
  font-size: 14px;
}

.filter-group {
  display: flex;
  align-items: center;
  gap: 6px;
}

.filter-chip {
  display: flex;
  align-items: center;
  gap: 6px;
  border-radius: var(--app-radius-xs);
  border: 1px solid var(--app-line-dark);
  background: transparent;
  padding: 6px 10px;
  font-family: var(--app-code-font-family);
  font-size: 12px;
  color: var(--app-text-secondary);
  cursor: pointer;
  transition: color 0.2s, border-color 0.2s, background 0.2s;

  &:hover {
    color: var(--app-text);
  }

  &--active {
    border-color: rgba(var(--app-accent-rgb), 0.4);
    background: rgba(var(--app-accent-rgb), 0.1);
    color: var(--app-accent);
  }
}

.table-card {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
}

.table-scroll {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
}

.log-table {
  width: 100%;
  font-size: 14px;
  border-collapse: collapse;

  thead th {
    position: sticky;
    top: 0;
    z-index: 1;
    background: var(--app-white);
  }

  th {
    border-bottom: 1px solid var(--app-line-dark);
    padding: 12px 16px;
    text-align: left;
    font-weight: 500;
    color: var(--app-text-secondary);
  }

  td {
    padding: 12px 16px;
    border-bottom: 1px solid var(--app-line);
  }

  tbody tr:last-child td {
    border-bottom: none;
  }
}

.th-right {
  text-align: right !important;
}

.td-right {
  text-align: right;
}

.log-row {
  cursor: pointer;
  transition: background 0.2s;

  &:hover {
    background: var(--app-bg-hover);
  }
}

.cell-nowrap {
  white-space: nowrap;
}

.cell-soft {
  font-size: 12px;
  color: var(--app-text-soft);
}

.cell-muted {
  font-size: 12px;
  color: var(--app-text-secondary);
}

.expl-cell {
  max-width: 220px;
}

.expl-text {
  display: block;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 12px;
  color: var(--app-text-soft);
}

.cmd-cell {
  max-width: 280px;
}

.cmd-text {
  display: block;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 12px;
  color: var(--app-accent);
}

.icon-btn {
  display: inline-grid;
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
    color: var(--app-accent);
  }
}

.empty-row {
  padding: 48px 16px;
  text-align: center;
  font-size: 14px;
  color: var(--app-text-secondary);
}

.table-foot {
  flex-shrink: 0;
  display: flex;
  align-items: center;
  justify-content: space-between;
  border-top: 1px solid var(--app-line-dark);
  padding: 12px 16px;
  font-size: 12px;
  color: var(--app-text-secondary);
}

.detail-stack {
  display: flex;
  flex-direction: column;
  gap: 20px;
}

.detail-card {
  padding: 16px;
}

.detail-card-head {
  margin-bottom: 12px;
  display: flex;
  align-items: center;
  justify-content: space-between;
}

.badge-group {
  display: flex;
  align-items: center;
  gap: 8px;
}

.detail-grid {
  display: grid;
  grid-template-columns: repeat(2, 1fr);
  gap: 12px;
  font-size: 12px;
}

.detail-label {
  color: var(--app-text-tertiary);
}

.detail-value {
  color: var(--app-text);
}

.cmd-panel {
  overflow: hidden;
  border-radius: var(--app-radius-sm);
  border: 1px solid var(--app-line-dark);
  background: var(--app-bg-muted);
}

.cmd-panel-head {
  display: flex;
  align-items: center;
  gap: 8px;
  border-bottom: 1px solid var(--app-line-dark);
  padding: 8px 12px;
}

.cmd-content {
  overflow-x: auto;
  padding: 10px 12px;
  font-size: 13px;
  line-height: 1.6;
  color: var(--app-accent);
  margin: 0;
  white-space: pre-wrap;
  word-break: break-all;
}

.output-content--error {
  color: var(--app-danger);
  max-height: 240px;
  overflow-y: auto;
}

.output-content--muted {
  color: var(--app-text-secondary);
  max-height: 240px;
  overflow-y: auto;
}

.safety-note {
  border-radius: var(--app-radius-xs);
  border: 1px solid var(--app-line-dark);
  background: var(--app-bg-muted);
  padding: 10px 12px;
}

.safety-line {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  font-size: 12px;
  color: var(--app-text-secondary);
}

.safety-icon {
  margin-top: 2px;
  flex-shrink: 0;
}
</style>