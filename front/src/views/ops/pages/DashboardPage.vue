<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted } from 'vue'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { useOpsNavStore, type OpsPage } from '../stores/nav'
import {
    Server as ServerIcon,
    Cpu,
    MemoryStick,
    HardDrive,
    TriangleAlert,
    MessagesSquare,
    PlusCircle,
    Activity,
    ArrowUpRight,
    CircleAlert,
    Info,
} from 'lucide-vue-next'
import PageHeader from '../components/PageHeader.vue'
import StatCard from '../components/StatCard.vue'
import Badge from '../components/Badge.vue'
import ResourceBar from '../components/ResourceBar.vue'
import apiList from '@/api/apiList'
import type opsApi from '@/api/moudels/ops'
import { useOpsServersStore, parseMetricTime, toMetricPoint } from '../stores/servers'
import { formatTime } from '../meta'
import type { Alert, MetricPoint } from '../types'

const $api = apiList as { ops: typeof opsApi }

const opsNav = useOpsNavStore()
const servers = useOpsServersStore()
const s = servers.stats

// 真实数据：告警列表 + 第一台在线服务器的近 60 分钟指标序列
const alerts = ref<Alert[]>([])
const metrics = ref<MetricPoint[]>([])

async function loadDashboard() {
    const alertPos = await $api.ops.alertList().catch(() => [])
    const nameByServerId = new Map(servers.servers.map((srv) => [srv.id, srv.name]))
    alerts.value = alertPos.map((a) => ({
        id: a.id,
        ts: parseMetricTime(a.updateTime ?? a.createTime),
        level: a.level,
        server: nameByServerId.get(a.serverId) ?? a.serverId,
        message: a.message,
        analyzeStatus: a.analyzeStatus,
        analysis: a.analysis,
    }))

    // 最小改动方案：图表展示第一台在线（或告警）服务器的采样序列，无服务器/无采样时为空
    const target =
        servers.servers.find((srv) => srv.status === 'online') ??
        servers.servers.find((srv) => srv.status === 'warning')
    if (!target) {
        metrics.value = []
        return
    }
    const series = await $api.ops.metricSeries(target.id, 60).catch(() => [])
    metrics.value = series.map(toMetricPoint)
}

let refreshTimer: ReturnType<typeof setInterval> | undefined
let unlistenAnalyzed: UnlistenFn | undefined
onMounted(async () => {
    if (!servers.servers.length) {
        await servers.load().catch(() => {})
    }
    await loadDashboard()
    refreshTimer = setInterval(loadDashboard, 60_000)
    // 阶段 5：自动排查完成事件，立即刷新告警分析摘要（60s 定时刷新兜底）
    unlistenAnalyzed = await listen('ops_alert_analyzed', () => {
        loadDashboard().catch(() => {})
    })
})
onUnmounted(() => {
    if (refreshTimer) clearInterval(refreshTimer)
    unlistenAnalyzed?.()
})

// 智能体分析摘要：截断 100 字，点击展开整段
const expandedAnalysis = ref<Set<string>>(new Set())

function toggleAnalysis(id: string) {
    const next = new Set(expandedAnalysis.value)
    if (next.has(id)) {
        next.delete(id)
    } else {
        next.add(id)
    }
    expandedAnalysis.value = next
}

function analysisSummary(a: Alert): string {
    const text = a.analysis ?? ''
    if (expandedAnalysis.value.has(a.id) || text.length <= 100) return text
    return `${text.slice(0, 100)}…`
}

const cpuTrend = computed(() => metrics.value.map((m) => m.cpu))
const memTrend = computed(() => metrics.value.map((m) => m.memory))
const netTrend = computed(() => metrics.value.map((m) => m.net))
const diskTrend = computed(() => metrics.value.map((m) => m.disk))

/** 网络值归一化（KB/s → 相对百分比，以系列最大值为 100%），避免与 CPU/内存百分比混排时超高 */
const netMax = computed(() => Math.max(1, ...metrics.value.map((m) => m.net)))
function netHeight(v: number): number {
    return Math.round((v / netMax.value) * 100)
}
const onlineTrend = [4, 5, 5, 4, 5, 5, 5, 5, 5, 4, 5, 5]

const topServers = computed(() =>
    [...servers.servers].sort((a, b) => b.memory - a.memory).slice(0, 4)
)

const alertMeta: Record<Alert['level'], { tone: 'danger' | 'warn' | 'info'; icon: typeof Info }> = {
    critical: { tone: 'danger', icon: CircleAlert },
    warning: { tone: 'warn', icon: TriangleAlert },
    info: { tone: 'info', icon: Info },
}

function goto(page: OpsPage) {
    opsNav.go(page)
}
</script>

<template>
  <div class="dashboard">
    <PageHeader
      eyebrow="// overview"
      title="运维仪表盘"
      subtitle="实时掌控服务器集群状态、资源水位与告警事件"
    >
      <template #actions>
        <button class="ops-btn-ghost header-btn" @click="goto('servers')">
          <ServerIcon :size="14" />
          服务器管理
        </button>
        <button class="ops-btn-primary header-btn" @click="goto('chat')">
          <MessagesSquare :size="14" />
          对话运维
        </button>
      </template>
    </PageHeader>

    <!-- 统计卡 -->
    <div class="stat-grid">
      <StatCard
        label="服务器总数"
        :value="s.total"
        unit="台"
        :icon="ServerIcon"
        tone="accent"
        :trend="onlineTrend"
        :foot="`在线 ${s.online} · 离线 ${s.offline} · 告警 ${s.warning}`"
      />
      <StatCard
        label="平均 CPU"
        :value="s.avgCpu"
        unit="%"
        :icon="Cpu"
        tone="info"
        :trend="cpuTrend"
        foot="近 1 小时趋势"
      />
      <StatCard
        label="平均内存"
        :value="s.avgMem"
        unit="%"
        :icon="MemoryStick"
        :tone="s.avgMem >= 75 ? 'warn' : 'accent'"
        :trend="memTrend"
        foot="近 1 小时趋势"
      />
      <StatCard
        label="平均磁盘"
        :value="s.avgDisk"
        unit="%"
        :icon="HardDrive"
        :tone="s.avgDisk >= 75 ? 'warn' : 'accent'"
        :trend="diskTrend"
        foot="近 1 小时趋势"
      />
    </div>

    <!-- 监控 + 告警 -->
    <div class="monitor-grid">
      <!-- 监控图表 -->
      <div class="ops-card monitor-card">
        <div class="card-head">
          <div class="card-head-left">
            <Activity :size="15" class="ops-tone-accent" />
            <span class="ops-mono card-title">资源监控</span>
            <span class="ops-mono-tag ops-text-faint">近 60min</span>
          </div>
          <div class="legend">
            <span class="legend-item"><span class="ops-dot ops-dot--accent" />CPU</span>
            <span class="legend-item"><span class="ops-dot ops-dot--warn" />内存</span>
            <span class="legend-item"><span class="ops-dot ops-dot--info" />网络</span>
          </div>
        </div>
        <!-- 条形图 -->
        <div class="chart-area">
          <div class="chart-bars">
            <div v-for="(m, i) in metrics" :key="i" class="bar-col">
              <div class="bar-group">
                <div class="bar bar--accent" :style="{ height: m.cpu + '%' }" :title="`CPU ${m.cpu}%`" />
                <div class="bar bar--warn" :style="{ height: m.memory + '%' }" :title="`内存 ${m.memory}%`" />
                <div class="bar bar--info" :style="{ height: netHeight(m.net) + '%' }" :title="`网络 ${m.net} KB/s`" />
              </div>
              <span class="ops-mono-tag bar-label">{{ m.t }}</span>
            </div>
          </div>
        </div>
        <!-- Top 主机 -->
        <div class="top-hosts">
          <div class="ops-mono-tag top-hosts-label">资源占用 TOP 主机</div>
          <div class="top-hosts-list">
            <div v-for="srv in topServers" :key="srv.id" class="top-host-row">
              <div class="top-host-name">
                <span class="ops-dot" :class="srv.status === 'online' ? 'ops-dot--ok' : srv.status === 'warning' ? 'ops-dot--warn' : 'ops-dot--faint'" />
                <span class="ops-mono name-text">{{ srv.name }}</span>
              </div>
              <div class="top-host-bar"><ResourceBar :value="srv.cpu" label="CPU" compact /></div>
              <div class="top-host-bar"><ResourceBar :value="srv.memory" label="MEM" compact /></div>
              <div class="top-host-bar"><ResourceBar :value="srv.disk" label="DISK" compact /></div>
            </div>
          </div>
        </div>
      </div>

      <!-- 告警 -->
      <div class="ops-card alert-card">
        <div class="card-head">
          <div class="card-head-left">
            <TriangleAlert :size="15" class="ops-tone-warn" />
            <span class="ops-mono card-title">最近告警</span>
          </div>
          <span class="ops-mono-tag ops-text-faint">{{ alerts.length }} 条</span>
        </div>
        <div class="alert-list">
          <div
            v-for="a in alerts"
            :key="a.id"
            class="alert-item"
            @click="goto('chat')"
          >
            <span class="ops-dot alert-dot" :class="`ops-dot--${alertMeta[a.level].tone}`" />
            <div class="alert-body">
              <div class="alert-head">
                <Badge kind="exec" :value="a.level === 'critical' ? 'blocked' : 'pending'" />
                <span class="ops-mono alert-server">{{ a.server }}</span>
                <span class="ops-mono-tag alert-time">{{ formatTime(a.ts) }}</span>
              </div>
              <p class="alert-message">{{ a.message }}</p>
              <p v-if="a.analyzeStatus === 'analyzing'" class="alert-analysis alert-analysis--running">
                智能体排查中…
              </p>
              <p v-else-if="a.analysis" class="alert-analysis" @click.stop="toggleAnalysis(a.id)">
                智能体分析：{{ analysisSummary(a) }}
              </p>
            </div>
            <ArrowUpRight :size="14" class="alert-arrow" />
          </div>
        </div>
        <div class="alert-foot">
          <button class="ops-btn-ghost alert-all-btn" @click="goto('audit')">查看全部审计</button>
        </div>
      </div>
    </div>

    <!-- 快捷入口 -->
    <div class="quick-grid">
      <button class="ops-card ops-scanline quick-card quick-card--accent" @click="goto('chat')">
        <div class="quick-top">
          <div class="quick-icon quick-icon--accent">
            <MessagesSquare :size="17" />
          </div>
          <ArrowUpRight :size="16" class="quick-arrow" />
        </div>
        <div class="ops-mono quick-title">对话运维</div>
        <p class="quick-desc">用自然语言指挥服务器，自动生成安全命令</p>
      </button>

      <button class="ops-card quick-card quick-card--warn" @click="goto('servers')">
        <div class="quick-top">
          <div class="quick-icon quick-icon--warn">
            <PlusCircle :size="17" />
          </div>
          <ArrowUpRight :size="16" class="quick-arrow" />
        </div>
        <div class="ops-mono quick-title">新增服务器</div>
        <p class="quick-desc">接入主机、配置 SSH 凭证、连接测试</p>
      </button>

      <button class="ops-card quick-card quick-card--info" @click="goto('servers')">
        <div class="quick-top">
          <div class="quick-icon quick-icon--info">
            <ServerIcon :size="17" />
          </div>
          <ArrowUpRight :size="16" class="quick-arrow" />
        </div>
        <div class="ops-mono quick-title">资产清单</div>
        <p class="quick-desc">查看全部主机状态、分组与资源水位</p>
      </button>
    </div>
  </div>
</template>

<style scoped lang="scss">
.dashboard {
  display: flex;
  flex-direction: column;
  min-height: 100%;
}

.header-btn {
  height: 36px;
  padding: 0 12px;
  font-size: 12px;
}

.stat-grid {
  display: grid;
  grid-template-columns: repeat(2, 1fr);
  gap: 16px;
  flex-shrink: 0;

  @media (min-width: 1024px) {
    grid-template-columns: repeat(4, 1fr);
  }
}

.monitor-grid {
  margin-top: 16px;
  display: grid;
  grid-template-columns: 1fr;
  gap: 16px;
  flex: 1;
  min-height: 0;

  @media (min-width: 1024px) {
    grid-template-columns: 2fr 1fr;
  }
}

.monitor-card {
  display: flex;
  min-width: 0;
  min-height: 0;
  flex-direction: column;
}

.card-head {
  display: flex;
  flex-shrink: 0;
  align-items: center;
  justify-content: space-between;
  border-bottom: 1px solid var(--app-line-dark);
  padding: 12px 20px;
}

.card-head-left {
  display: flex;
  align-items: center;
  gap: 8px;
}

.card-title {
  font-size: 14px;
  font-weight: 600;
  color: var(--app-text);
}

.legend {
  display: flex;
  align-items: center;
  gap: 16px;
  font-size: 11px;
}

.legend-item {
  display: flex;
  align-items: center;
  gap: 6px;
  color: var(--app-text-secondary);
}

.chart-area {
  display: flex;
  min-height: 0;
  flex: 1;
  flex-direction: column;
  padding: 20px;
}

.chart-bars {
  display: flex;
  min-height: 0;
  flex: 1;
  align-items: flex-end;
  gap: 8px;
}

.bar-col {
  display: flex;
  height: 100%;
  min-width: 0;
  flex: 1;
  flex-direction: column;
  align-items: center;
  justify-content: flex-end;
  gap: 4px;
}

.bar-group {
  display: flex;
  width: 100%;
  flex: 1;
  align-items: flex-end;
  justify-content: center;
  gap: 2px;
}

.bar {
  width: 6px;
  border-radius: 3px 3px 0 0;
  transition: opacity 0.2s;

  &--accent { background: rgba(var(--app-accent-rgb), 0.7); }
  &--accent:hover { background: var(--app-accent); }
  &--warn { background: rgba(var(--app-warning-rgb), 0.7); }
  &--warn:hover { background: var(--app-warning); }
  &--info { background: rgba(var(--app-info-rgb), 0.7); }
  &--info:hover { background: var(--app-info); }
}

.bar-label {
  flex-shrink: 0;
  color: var(--app-text-tertiary);
}

.top-hosts {
  flex-shrink: 0;
  border-top: 1px solid var(--app-line-dark);
  padding: 12px 20px;
}

.top-hosts-label {
  margin-bottom: 10px;
  color: var(--app-text-secondary);
}

.top-hosts-list {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.top-host-row {
  display: flex;
  align-items: center;
  gap: 16px;
}

.top-host-name {
  display: flex;
  flex-shrink: 0;
  width: 160px;
  align-items: center;
  gap: 8px;
}

.name-text {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 12px;
  color: var(--app-text);
}

.top-host-bar {
  min-width: 0;
  flex: 1;
}

.alert-card {
  display: flex;
  min-height: 0;
  flex-direction: column;
}

.alert-list {
  min-height: 0;
  flex: 1;
  overflow-y: auto;
}

.alert-item {
  display: flex;
  cursor: pointer;
  align-items: flex-start;
  gap: 12px;
  padding: 12px 20px;
  border-bottom: 1px solid var(--app-line);
  transition: background 0.2s;

  &:last-child {
    border-bottom: none;
  }

  &:hover {
    background: var(--app-bg-hover);

    .alert-arrow {
      opacity: 1;
    }
  }
}

.alert-dot {
  margin-top: 4px;
  width: 8px;
  height: 8px;
}

.alert-body {
  min-width: 0;
  flex: 1;
}

.alert-head {
  display: flex;
  align-items: center;
  gap: 8px;
}

.alert-server {
  font-size: 12px;
  color: var(--app-text);
}

.alert-time {
  margin-left: auto;
  color: var(--app-text-tertiary);
}

.alert-message {
  margin: 4px 0 0;
  font-size: 12px;
  line-height: 1.6;
  color: var(--app-text-soft);
}

.alert-analysis {
  margin: 4px 0 0;
  border-left: 2px solid var(--app-line-dark);
  padding-left: 8px;
  font-size: 11px;
  line-height: 1.6;
  color: var(--app-text-secondary);
  cursor: pointer;
  white-space: pre-wrap;
  word-break: break-all;

  &--running {
    cursor: default;
    color: var(--app-text-tertiary);
  }
}

.alert-arrow {
  margin-top: 4px;
  color: var(--app-text-tertiary);
  opacity: 0;
  transition: opacity 0.2s;
}

.alert-foot {
  flex-shrink: 0;
  border-top: 1px solid var(--app-line-dark);
  padding: 12px;
}

.alert-all-btn {
  height: 32px;
  width: 100%;
  font-size: 12px;
}

.quick-grid {
  margin-top: 16px;
  display: grid;
  flex-shrink: 0;
  grid-template-columns: 1fr;
  gap: 16px;

  @media (min-width: 640px) {
    grid-template-columns: repeat(3, 1fr);
  }
}

.quick-card {
  position: relative;
  overflow: hidden;
  padding: 16px;
  text-align: left;
  cursor: pointer;
  transition: border-color 0.2s;

  &--accent:hover { border-color: rgba(var(--app-accent-rgb), 0.4); }
  &--warn:hover { border-color: rgba(var(--app-warning-rgb), 0.4); }
  &--info:hover { border-color: rgba(var(--app-info-rgb), 0.4); }
}

.quick-top {
  display: flex;
  align-items: center;
  justify-content: space-between;
}

.quick-icon {
  display: grid;
  place-items: center;
  width: 36px;
  height: 36px;
  border-radius: var(--app-radius-xs);
  border: 1px solid;

  &--accent {
    background: rgba(var(--app-accent-rgb), 0.1);
    color: var(--app-accent);
    border-color: rgba(var(--app-accent-rgb), 0.25);
  }
  &--warn {
    background: rgba(var(--app-warning-rgb), 0.1);
    color: var(--app-warning);
    border-color: rgba(var(--app-warning-rgb), 0.25);
  }
  &--info {
    background: rgba(var(--app-info-rgb), 0.1);
    color: var(--app-info);
    border-color: rgba(var(--app-info-rgb), 0.25);
  }
}

.quick-arrow {
  color: var(--app-text-tertiary);
  transition: color 0.2s;
}

.quick-card--accent:hover .quick-arrow { color: var(--app-accent); }
.quick-card--warn:hover .quick-arrow { color: var(--app-warning); }
.quick-card--info:hover .quick-arrow { color: var(--app-info); }

.quick-title {
  margin-top: 12px;
  font-size: 14px;
  font-weight: 600;
  color: var(--app-text);
}

.quick-desc {
  margin: 4px 0 0;
  font-size: 12px;
  color: var(--app-text-secondary);
}
</style>
