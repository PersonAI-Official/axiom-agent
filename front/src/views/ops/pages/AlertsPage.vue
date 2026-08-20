<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted } from 'vue'
import { useRouter } from 'vue-router'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { ElMessage } from 'element-plus'
import { Eye, FileBarChart, Filter, Database, Server, RotateCcw } from 'lucide-vue-next'
import PageHeader from '../components/PageHeader.vue'
import Badge from '../components/Badge.vue'
import Drawer from '../components/Drawer.vue'
import apiList from '@/api/apiList'
import type opsApi from '@/api/moudels/ops'
import { useOpsServersStore, parseMetricTime } from '../stores/servers'
import { useOpsDatasourcesStore } from '../stores/datasources'
import { formatFullTime } from '../meta'
import type { Alert, AlertAnalyzeStatus } from '../types'

const $api = apiList as { ops: typeof opsApi }
const servers = useOpsServersStore()
const datasources = useOpsDatasourcesStore()
const router = useRouter()

/** 告警来源类型：server=服务器告警，database=数据源（数据库）告警（server_id 即 datasource_id） */
type AlertKind = 'server' | 'database'

/** 列表行模型：在共享 Alert 上补充来源 id 与类型（用于筛选与名称解析） */
interface AlertRow extends Alert {
    serverId: string
    kind: AlertKind
}

// 告警级别元数据
const levelMeta: Record<Alert['level'], { label: string; tone: 'danger' | 'warn' | 'info' }> = {
    critical: { label: '严重', tone: 'danger' },
    warning: { label: '警告', tone: 'warn' },
    info: { label: '提示', tone: 'info' },
}

const levelOptions = Object.keys(levelMeta) as Alert['level'][]
const statusOptions: AlertAnalyzeStatus[] = ['pending', 'analyzing', 'done', 'failed', 'skipped']

// 全部告警（未恢复 + 最近已恢复），时间倒序；含服务器告警与数据源（数据库）告警
const alerts = ref<AlertRow[]>([])

// 筛选
const serverFilter = ref<'all' | string>('all')
const kindFilter = ref<'all' | AlertKind>('all')
const levelFilter = ref<'all' | Alert['level']>('all')
const statusFilter = ref<'all' | AlertAnalyzeStatus>('all')
const resolvedFilter = ref<'all' | 0 | 1>('all')

const unresolvedCount = computed(() => alerts.value.filter((a) => (a.resolved ?? 0) === 0).length)
const resolvedCount = computed(() => alerts.value.filter((a) => (a.resolved ?? 0) === 1).length)

const filtered = computed(() =>
    alerts.value.filter((a) => {
        if (serverFilter.value !== 'all' && a.serverId !== serverFilter.value) return false
        if (kindFilter.value !== 'all' && a.kind !== kindFilter.value) return false
        if (levelFilter.value !== 'all' && a.level !== levelFilter.value) return false
        if (statusFilter.value !== 'all' && a.analyzeStatus !== statusFilter.value) return false
        if (resolvedFilter.value !== 'all' && (a.resolved ?? 0) !== resolvedFilter.value) return false
        return true
    })
)

// 后端 analyze_status 为自由字符串，非法值回退 pending，避免徽标映射失败
function toAlertStatus(v: string | undefined): AlertAnalyzeStatus {
    return v === 'analyzing' || v === 'done' || v === 'failed' || v === 'skipped' ? v : 'pending'
}

async function load() {
    // includeResolved=true：未恢复 + 最近 50 条已恢复
    const list = await $api.ops.alertList(undefined, true).catch(() => [])
    const nameByServerId = new Map(servers.servers.map((s) => [s.id, s.name]))
    const nameByDatasourceId = new Map(datasources.datasources.map((d) => [d.id, d.name]))
    alerts.value = list
        .map((a) => {
            // 数据源告警的 server_id 即 datasource_id：优先按数据源匹配，否则按服务器匹配
            const isDb = nameByDatasourceId.has(a.serverId)
            return {
                id: a.id,
                ts: parseMetricTime(a.createTime ?? a.updateTime),
                level: a.level,
                serverId: a.serverId,
                kind: (isDb ? 'database' : 'server') as AlertKind,
                server: nameByDatasourceId.get(a.serverId) ?? nameByServerId.get(a.serverId) ?? a.serverId,
                message: a.message,
                analyzeStatus: toAlertStatus(a.analyzeStatus),
                analysis: a.analysis,
                resolved: a.resolved,
            }
        })
        .sort((x, y) => y.ts - x.ts)
}

let unlistenAnalyzed: UnlistenFn | undefined
onMounted(async () => {
    if (!servers.servers.length) {
        await servers.load().catch(() => {})
    }
    if (!datasources.datasources.length) {
        await datasources.load().catch(() => {})
    }
    await load()
    // 智能体排查完成事件，立即刷新排查结论
    unlistenAnalyzed = await listen('ops_alert_analyzed', () => {
        load().catch(() => {})
    })
})
onUnmounted(() => {
    unlistenAnalyzed?.()
})

// 详情抽屉
const detailAlert = ref<AlertRow | null>(null)

function analysisSummary(a: Alert): string {
    const text = a.analysis ?? ''
    return text.length <= 60 ? text : `${text.slice(0, 60)}…`
}

// 跳转到对应的告警分析处理报告（报表中心对应页签，携带 alertId 精确打开该告警的报告）
function gotoReport() {
    const a = detailAlert.value
    if (!a) return
    const d = new Date(a.ts)
    const date = `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`
    router.push({
        name: 'ops-reports',
        query: { type: a.kind === 'database' ? 'db_alert' : 'alert', date, alertId: a.id },
    })
    detailAlert.value = null
}

// 重新触发排查：排查失败且结论含「可重新触发」补录文案（如排查被应用重启中断）时展示
const retrying = ref(false)

function canRetry(a: AlertRow): boolean {
    return a.analyzeStatus === 'failed' && (a.analysis ?? '').includes('可重新触发')
}

async function retryAnalyze() {
    const a = detailAlert.value
    if (!a || retrying.value) return
    retrying.value = true
    try {
        await $api.ops.alertRetryAnalysis(a.id)
        ElMessage.success('已重新触发排查')
        detailAlert.value = null
        await load()
    } catch {
        /* invokeCommand 已统一弹错 */
    } finally {
        retrying.value = false
    }
}
</script>

<template>
  <div>
    <PageHeader
      eyebrow="// alerts"
      title="全部告警"
      subtitle="服务器与数据库告警事件——级别、排查状态与智能体分析结论"
    >
      <template #actions>
        <span class="ops-mono-tag ops-text-faint">
          共 {{ alerts.length }} 条 · 未恢复 {{ unresolvedCount }} · 已恢复 {{ resolvedCount }}
        </span>
      </template>
    </PageHeader>

    <!-- 过滤栏 -->
    <div class="ops-card filter-bar">
      <div class="filter-group">
        <button
          class="filter-chip"
          :class="kindFilter === 'all' ? 'filter-chip--active' : ''"
          @click="kindFilter = 'all'"
        >全部类型</button>
        <button
          class="filter-chip"
          :class="kindFilter === 'server' ? 'filter-chip--active' : ''"
          @click="kindFilter = kindFilter === 'server' ? 'all' : 'server'"
        >
          <Server :size="12" />
          服务器
        </button>
        <button
          class="filter-chip"
          :class="kindFilter === 'database' ? 'filter-chip--active' : ''"
          @click="kindFilter = kindFilter === 'database' ? 'all' : 'database'"
        >
          <Database :size="12" />
          数据库
        </button>
      </div>
      <select v-model="serverFilter" class="ops-input ops-mono form-select">
        <option value="all">全部对象</option>
        <optgroup v-if="servers.servers.length" label="服务器">
          <option v-for="s in servers.servers" :key="s.id" :value="s.id">{{ s.name }}</option>
        </optgroup>
        <optgroup v-if="datasources.datasources.length" label="数据库">
          <option v-for="d in datasources.datasources" :key="d.id" :value="d.id">{{ d.name }}</option>
        </optgroup>
      </select>
      <div class="filter-group">
        <Filter :size="13" class="ops-text-faint" />
        <button
          class="filter-chip"
          :class="levelFilter === 'all' ? 'filter-chip--active' : ''"
          @click="levelFilter = 'all'"
        >全部级别</button>
        <button
          v-for="l in levelOptions"
          :key="l"
          class="filter-chip"
          :class="levelFilter === l ? 'filter-chip--active' : ''"
          @click="levelFilter = levelFilter === l ? 'all' : l"
        >
          <span class="ops-dot" :class="`ops-dot--${levelMeta[l].tone}`" />
          {{ levelMeta[l].label }}
        </button>
      </div>
      <div class="filter-group">
        <button
          class="filter-chip"
          :class="statusFilter === 'all' ? 'filter-chip--active' : ''"
          @click="statusFilter = 'all'"
        >全部状态</button>
        <button
          v-for="st in statusOptions"
          :key="st"
          class="filter-chip"
          :class="statusFilter === st ? 'filter-chip--active' : ''"
          @click="statusFilter = statusFilter === st ? 'all' : st"
        >{{ st }}</button>
      </div>
      <div class="filter-group">
        <button
          class="filter-chip"
          :class="resolvedFilter === 'all' ? 'filter-chip--active' : ''"
          @click="resolvedFilter = 'all'"
        >全部</button>
        <button
          class="filter-chip"
          :class="resolvedFilter === 0 ? 'filter-chip--active' : ''"
          @click="resolvedFilter = resolvedFilter === 0 ? 'all' : 0"
        >未恢复</button>
        <button
          class="filter-chip"
          :class="resolvedFilter === 1 ? 'filter-chip--active' : ''"
          @click="resolvedFilter = resolvedFilter === 1 ? 'all' : 1"
        >已恢复</button>
      </div>
    </div>

    <!-- 告警表格 -->
    <div class="ops-card table-card">
      <table class="alert-table">
        <thead>
          <tr>
            <th class="ops-mono-tag">时间</th>
            <th class="ops-mono-tag">对象</th>
            <th class="ops-mono-tag">级别</th>
            <th class="ops-mono-tag">状态</th>
            <th class="ops-mono-tag">告警内容</th>
            <th class="ops-mono-tag">排查结论</th>
            <th class="ops-mono-tag th-right">详情</th>
          </tr>
        </thead>
        <tbody>
          <tr
            v-for="a in filtered"
            :key="a.id"
            class="alert-row"
            :class="{ 'alert-row--resolved': a.resolved === 1 }"
            @click="detailAlert = a"
          >
            <td class="ops-mono cell-nowrap cell-soft">{{ formatFullTime(a.ts) }}</td>
            <td class="ops-mono cell-soft">
              <span class="source-cell">
                <component :is="a.kind === 'database' ? Database : Server" :size="12" class="source-icon" />
                {{ a.server }}
              </span>
            </td>
            <td>
              <span class="level-cell">
                <span class="ops-dot" :class="`ops-dot--${levelMeta[a.level].tone}`" />
                <span class="level-label" :class="`level-label--${levelMeta[a.level].tone}`">
                  {{ levelMeta[a.level].label }}
                </span>
              </span>
            </td>
            <td><Badge kind="alert" :value="a.analyzeStatus ?? 'pending'" /></td>
            <td class="msg-cell">
              <span class="msg-text" :title="a.message">{{ a.message }}</span>
            </td>
            <td class="analysis-cell">
              <span v-if="a.analysis" class="analysis-text" :title="a.analysis">
                {{ analysisSummary(a) }}
              </span>
              <span v-else class="ops-text-faint">—</span>
            </td>
            <td class="td-right">
              <button class="icon-btn" @click.stop="detailAlert = a">
                <Eye :size="14" />
              </button>
            </td>
          </tr>
        </tbody>
      </table>
      <div v-if="!filtered.length" class="empty-row">无匹配的告警记录</div>
      <div class="table-foot">
        <span>显示 {{ filtered.length }} / {{ alerts.length }} 条</span>
        <span class="ops-mono-tag">click row → 详情</span>
      </div>
    </div>

    <!-- 告警详情抽屉 -->
    <Drawer :open="!!detailAlert" title="告警详情" width="440px" @close="detailAlert = null">
      <div v-if="detailAlert" class="alert-detail">
        <div class="alert-detail-head">
          <Badge kind="alert" :value="detailAlert.analyzeStatus ?? 'pending'" />
          <span
            v-if="detailAlert.resolved === 1"
            class="resolved-tag"
          >已恢复</span>
          <span
            v-else
            class="resolved-tag resolved-tag--open"
          >未恢复</span>
        </div>
        <div class="ops-mono alert-detail-grid">
          <div>
            <div class="alert-detail-label">类型</div>
            <div class="alert-detail-value">{{ detailAlert.kind === 'database' ? '数据库' : '服务器' }}</div>
          </div>
          <div>
            <div class="alert-detail-label">{{ detailAlert.kind === 'database' ? '数据源' : '服务器' }}</div>
            <div class="alert-detail-value">{{ detailAlert.server }}</div>
          </div>
          <div>
            <div class="alert-detail-label">级别</div>
            <div class="alert-detail-value level-value" :class="`level-value--${levelMeta[detailAlert.level].tone}`">
              {{ levelMeta[detailAlert.level].label }}
            </div>
          </div>
          <div>
            <div class="alert-detail-label">时间</div>
            <div class="alert-detail-value">{{ formatFullTime(detailAlert.ts) }}</div>
          </div>
          <div>
            <div class="alert-detail-label">告警 ID</div>
            <div class="alert-detail-value">{{ detailAlert.id }}</div>
          </div>
        </div>
        <div>
          <div class="ops-mono-tag alert-detail-section">告警内容</div>
          <div class="detail-message">{{ detailAlert.message }}</div>
        </div>
        <div v-if="detailAlert.analysis">
          <div class="ops-mono-tag alert-detail-section">智能体排查结论</div>
          <div class="detail-analysis">{{ detailAlert.analysis }}</div>
        </div>
        <button
          v-if="canRetry(detailAlert)"
          class="ops-btn-ghost alert-detail-report-btn"
          :disabled="retrying"
          @click="retryAnalyze"
        >
          <RotateCcw :size="13" />
          {{ retrying ? '触发中…' : '重新触发排查' }}
        </button>
        <button class="ops-btn-primary alert-detail-report-btn" @click="gotoReport">
          <FileBarChart :size="13" />
          分析处理报告
        </button>
      </div>
    </Drawer>
  </div>
</template>

<style scoped lang="scss">
.filter-bar {
  margin-bottom: 16px;
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 12px;
  padding: 12px;
}

.form-select {
  width: auto;
  min-width: 160px;
  padding: 6px 10px;
  font-size: 12px;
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
  overflow: hidden;
}

.alert-table {
  width: 100%;
  font-size: 14px;
  border-collapse: collapse;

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

.alert-row {
  cursor: pointer;
  transition: background 0.2s;

  &:hover {
    background: var(--app-bg-hover);
  }

  &--resolved {
    opacity: 0.6;
  }
}

.cell-nowrap {
  white-space: nowrap;
}

.source-cell {
  display: inline-flex;
  align-items: center;
  gap: 5px;
}

.source-icon {
  color: var(--app-text-tertiary);
  flex-shrink: 0;
}

.cell-soft {
  font-size: 12px;
  color: var(--app-text-soft);
}

.level-cell {
  display: inline-flex;
  align-items: center;
  gap: 6px;
}

.level-label {
  font-size: 12px;

  &--danger { color: var(--app-danger); }
  &--warn { color: var(--app-warning); }
  &--info { color: var(--app-info); }
}

.msg-cell {
  max-width: 320px;
}

.msg-text {
  display: block;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 12px;
  color: var(--app-text-soft);
}

.analysis-cell {
  max-width: 280px;
}

.analysis-text {
  display: block;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 12px;
  color: var(--app-text-secondary);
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
  display: flex;
  align-items: center;
  justify-content: space-between;
  border-top: 1px solid var(--app-line-dark);
  padding: 12px 16px;
  font-size: 12px;
  color: var(--app-text-secondary);
}

/* ---------- 告警详情抽屉 ---------- */

.alert-detail {
  display: flex;
  flex-direction: column;
  gap: 16px;
}

.alert-detail-head {
  display: flex;
  align-items: center;
  gap: 8px;
}

.resolved-tag {
  border-radius: var(--app-radius-xs);
  border: 1px solid;
  padding: 2px 6px;
  font-family: var(--app-code-font-family);
  font-size: 12px;
  color: var(--app-success);
  background: rgba(var(--app-success-rgb), 0.1);
  border-color: rgba(var(--app-success-rgb), 0.3);

  &--open {
    color: var(--app-warning);
    background: rgba(var(--app-warning-rgb), 0.1);
    border-color: rgba(var(--app-warning-rgb), 0.4);
  }
}

.alert-detail-grid {
  display: grid;
  grid-template-columns: repeat(2, 1fr);
  gap: 12px;
  font-size: 12px;
}

.alert-detail-label {
  color: var(--app-text-tertiary);
}

.alert-detail-value {
  color: var(--app-text);
}

.level-value {
  font-weight: 600;

  &--danger { color: var(--app-danger); }
  &--warn { color: var(--app-warning); }
  &--info { color: var(--app-info); }
}

.alert-detail-section {
  margin-bottom: 8px;
  color: var(--app-text-secondary);
}

.detail-message {
  border-left: 2px solid var(--app-line-dark);
  padding-left: 8px;
  font-size: 12px;
  line-height: 1.6;
  color: var(--app-text);
  white-space: pre-wrap;
  word-break: break-all;
  max-height: 300px;
  overflow-y: auto;
}

.detail-analysis {
  border-left: 2px solid rgba(var(--app-accent-rgb), 0.4);
  padding-left: 8px;
  font-size: 12px;
  line-height: 1.7;
  color: var(--app-text-secondary);
  white-space: pre-wrap;
  word-break: break-all;
  max-height: 300px;
  overflow-y: auto;
}

.alert-detail-report-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 6px;
  height: 32px;
  font-size: 12px;
}
</style>