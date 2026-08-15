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
import type { Alert, AlertAnalyzeStatus, MetricPoint } from '../types'

const $api = apiList as { ops: typeof opsApi }

const opsNav = useOpsNavStore()
const servers = useOpsServersStore()
const s = servers.stats

// 真实数据：告警列表 + 第一台在线服务器的近 60 分钟指标序列
const alerts = ref<Alert[]>([])
const metrics = ref<MetricPoint[]>([])

// 后端 analyze_status 为自由字符串，非法值回退 pending，避免徽标映射失败
function toAlertStatus(v: string | undefined): AlertAnalyzeStatus {
    return v === 'analyzing' || v === 'done' || v === 'failed' || v === 'skipped' ? v : 'pending'
}

async function loadDashboard() {
    const alertPos = await $api.ops.alertList().catch(() => [])
    const nameByServerId = new Map(servers.servers.map((srv) => [srv.id, srv.name]))
    alerts.value = alertPos.map((a) => ({
        id: a.id,
        ts: parseMetricTime(a.updateTime ?? a.createTime),
        level: a.level,
        server: nameByServerId.get(a.serverId) ?? a.serverId,
        message: a.message,
        analyzeStatus: toAlertStatus(a.analyzeStatus),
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

// ─── 堆叠面积图 ──────────────────────────────────────────────
const VB_W = 1000
const VB_H = 200

interface StackPoint {
    i: number
    t: string
    cpu: number
    mem: number
    net: number
    netRaw: number
    cpuBase: number
    cpuTop: number
    memBase: number
    memTop: number
    netBase: number
    netTop: number
}

const stackedData = computed<StackPoint[]>(() => {
    if (!metrics.value.length) return []
    return metrics.value.map((m, i) => {
        const cpu = m.cpu
        const mem = m.memory
        const net = netHeight(m.net)
        return {
            i,
            t: m.t,
            cpu,
            mem,
            net,
            netRaw: m.net,
            cpuBase: 0,
            cpuTop: cpu,
            memBase: cpu,
            memTop: cpu + mem,
            netBase: cpu + mem,
            netTop: cpu + mem + net,
        }
    })
})

/** 堆叠总高的最大值（含 10% 顶部留白），用于 Y 轴缩放 */
const stackMax = computed(() => {
    if (!stackedData.value.length) return 100
    const max = Math.max(...stackedData.value.map((d) => d.netTop))
    return Math.max(100, max * 1.1)
})

function xAt(i: number, count: number): number {
    if (count <= 1) return 0
    return (i / (count - 1)) * VB_W
}

function yAt(value: number): number {
    return VB_H - (value / stackMax.value) * VB_H
}

function buildAreaPath(
    data: StackPoint[],
    baseKey: 'cpuBase' | 'memBase' | 'netBase',
    topKey: 'cpuTop' | 'memTop' | 'netTop',
): string {
    if (!data.length) return ''
    const count = data.length
    let path = `M ${xAt(0, count)} ${yAt(data[0][topKey])}`
    for (let i = 1; i < count; i++) {
        path += ` L ${xAt(i, count)} ${yAt(data[i][topKey])}`
    }
    for (let i = count - 1; i >= 0; i--) {
        path += ` L ${xAt(i, count)} ${yAt(data[i][baseKey])}`
    }
    return path + ' Z'
}

const cpuAreaPath = computed(() => buildAreaPath(stackedData.value, 'cpuBase', 'cpuTop'))
const memAreaPath = computed(() => buildAreaPath(stackedData.value, 'memBase', 'memTop'))
const netAreaPath = computed(() => buildAreaPath(stackedData.value, 'netBase', 'netTop'))

// ─── hover 交互 ──────────────────────────────────────────────
const hoverIndex = ref<number | null>(null)
const tooltipLeft = ref(0)
const chartRef = ref<HTMLElement | null>(null)

function onChartMove(e: MouseEvent) {
    const el = chartRef.value
    if (!el) return
    const rect = el.getBoundingClientRect()
    const count = stackedData.value.length
    if (!count) return
    const ratio = Math.max(0, Math.min(1, (e.clientX - rect.left) / rect.width))
    hoverIndex.value = Math.round(ratio * (count - 1))
    tooltipLeft.value = (hoverIndex.value / Math.max(1, count - 1)) * rect.width
}

function onChartLeave() {
    hoverIndex.value = null
}

const hoverData = computed(() => {
    if (hoverIndex.value === null) return null
    return stackedData.value[hoverIndex.value] ?? null
})

const hoverLineX = computed(() => {
    if (hoverIndex.value === null) return null
    return xAt(hoverIndex.value, stackedData.value.length)
})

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
    />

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
        <!-- 堆叠面积图 -->
        <div
          ref="chartRef"
          class="chart-area"
          @mousemove="onChartMove"
          @mouseleave="onChartLeave"
        >
          <svg class="area-chart" viewBox="0 0 1000 200" preserveAspectRatio="none">
            <path :d="cpuAreaPath" class="area area--cpu" />
            <path :d="memAreaPath" class="area area--mem" />
            <path :d="netAreaPath" class="area area--net" />
            <line
              v-if="hoverLineX !== null"
              :x1="hoverLineX"
              :y1="0"
              :x2="hoverLineX"
              :y2="200"
              class="hover-line"
              vector-effect="non-scaling-stroke"
            />
          </svg>
          <!-- hover tooltip -->
          <div
            v-if="hoverData"
            class="chart-tooltip ops-card"
            :style="{ left: tooltipLeft + 'px' }"
          >
            <div class="ops-mono-tag tooltip-time">{{ hoverData.t }}</div>
            <div class="tooltip-row">
              <span class="ops-dot ops-dot--accent" />
              <span>CPU</span>
              <span class="tooltip-val">{{ hoverData.cpu }}%</span>
            </div>
            <div class="tooltip-row">
              <span class="ops-dot ops-dot--warn" />
              <span>内存</span>
              <span class="tooltip-val">{{ hoverData.mem }}%</span>
            </div>
            <div class="tooltip-row">
              <span class="ops-dot ops-dot--info" />
              <span>网络</span>
              <span class="tooltip-val">{{ hoverData.netRaw }} KB/s</span>
            </div>
          </div>
          <div v-if="!metrics.length" class="ops-mono-tag chart-empty">
            暂无监控数据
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
                <Badge kind="alert" :value="a.analyzeStatus ?? 'pending'" />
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
  </div>
</template>

<style scoped lang="scss">
.dashboard {
  display: flex;
  flex-direction: column;
  min-height: 100%;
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
  position: relative;
  display: flex;
  min-height: 0;
  flex: 1;
  flex-direction: column;
  padding: 20px;
}

.area-chart {
  width: 100%;
  height: 100%;
}

.area {
  &--cpu {
    fill: var(--app-accent);
    fill-opacity: 0.45;
  }
  &--mem {
    fill: var(--app-warning);
    fill-opacity: 0.4;
  }
  &--net {
    fill: var(--app-info);
    fill-opacity: 0.35;
  }
}

.hover-line {
  stroke: var(--app-text);
  stroke-opacity: 0.3;
  stroke-width: 1;
  stroke-dasharray: 4 4;
}

.chart-tooltip {
  position: absolute;
  top: 24px;
  transform: translateX(-50%);
  z-index: 10;
  min-width: 140px;
  padding: 8px 12px;
  pointer-events: none;
  white-space: nowrap;

  .tooltip-time {
    margin-bottom: 6px;
    color: var(--app-text-tertiary);
  }
}

.tooltip-row {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 12px;
  color: var(--app-text-soft);

  .tooltip-val {
    margin-left: auto;
    font-family: var(--app-code-font-family);
    color: var(--app-text);
  }
}

.chart-empty {
  position: absolute;
  inset: 0;
  display: grid;
  place-items: center;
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
</style>
