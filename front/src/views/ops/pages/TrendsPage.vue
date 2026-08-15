<script setup lang="ts">
import { ref, computed, onMounted, watch } from 'vue'
import { ElMessage } from 'element-plus'
import {
    LineChart as LineChartIcon,
    TrendingUp,
    TrendingDown,
    Minus,
    Cpu,
    MemoryStick,
    HardDrive,
    Activity,
    Zap,
    RefreshCw,
    Sparkles,
    AlertTriangle,
    ArrowDownUp,
    Gauge,
} from 'lucide-vue-next'
import PageHeader from '../components/PageHeader.vue'
import Badge from '../components/Badge.vue'
import apiList from '@/api/apiList'
import type opsApi from '@/api/moudels/ops'
import type {
    CapacityAdvice,
    MetricSeriesPoint,
    OpsPredictionResult,
} from '@/api/moudels/ops'
import { useOpsServersStore } from '../stores/servers'

const $api = apiList as { ops: typeof opsApi }
const servers = useOpsServersStore()

/** 指标元数据 */
const metricMeta: Record<
    string,
    { label: string; icon: typeof Cpu; unit: string; tone: 'accent' | 'info' | 'warn' | 'danger' }
> = {
    cpu: { label: 'CPU', icon: Cpu, unit: '%', tone: 'accent' },
    memory: { label: '内存', icon: MemoryStick, unit: '%', tone: 'info' },
    disk: { label: '磁盘', icon: HardDrive, unit: '%', tone: 'warn' },
    disk_read: { label: '磁盘读', icon: HardDrive, unit: 'KB/s', tone: 'info' },
    disk_write: { label: '磁盘写', icon: HardDrive, unit: 'KB/s', tone: 'accent' },
    net_in: { label: '网络下载', icon: ArrowDownUp, unit: 'KB/s', tone: 'info' },
    net_out: { label: '网络上传', icon: ArrowDownUp, unit: 'KB/s', tone: 'accent' },
    net_latency: { label: '网络延迟', icon: Gauge, unit: 'ms', tone: 'warn' },
    net_loss: { label: '网络丢包', icon: Gauge, unit: '%', tone: 'danger' },
}
const metricOptions = [
    'cpu',
    'memory',
    'disk',
    'disk_read',
    'disk_write',
    'net_in',
    'net_out',
    'net_latency',
    'net_loss',
]

/** 粒度：daily / monthly / yearly */
type Granularity = 'daily' | 'monthly' | 'yearly'
const granularity = ref<Granularity>('daily')

const selectedServerId = ref<string>('')
const selectedMetric = ref<string>('disk')

/** 聚合时序数据 */
const series = ref<MetricSeriesPoint[]>([])
const loading = ref(false)

/** 服务器名称映射 */
const serverNameMap = computed(() => new Map(servers.servers.map((s) => [s.id, s.name])))

/** 计算时间范围 */
function rangeLabel(g: Granularity): { from: string; to: string } {
    const now = new Date()
    const p = (n: number) => String(n).padStart(2, '0')
    const to = `${now.getFullYear()}-${p(now.getMonth() + 1)}-${p(now.getDate())}`
    if (g === 'daily') {
        // 近 30 天
        const fromD = new Date(now.getTime() - 30 * 86400_000)
        const from = `${fromD.getFullYear()}-${p(fromD.getMonth() + 1)}-${p(fromD.getDate())}`
        return { from, to }
    }
    if (g === 'monthly') {
        // 近 12 个月
        const fromD = new Date(now.getFullYear(), now.getMonth() - 11, 1)
        const from = `${fromD.getFullYear()}-${p(fromD.getMonth() + 1)}-01`
        return { from, to }
    }
    // yearly：近 5 年
    return { from: `${now.getFullYear() - 4}-01-01`, to }
}

async function loadSeries() {
    if (!selectedServerId.value) {
        series.value = []
        return
    }
    loading.value = true
    try {
        const { from, to } = rangeLabel(granularity.value)
        const sid = selectedServerId.value
        const m = selectedMetric.value
        if (granularity.value === 'daily') {
            series.value = await $api.ops.metricDailySeries(sid, m, from, to)
        } else if (granularity.value === 'monthly') {
            series.value = await $api.ops.metricMonthlySeries(sid, m, from, to)
        } else {
            series.value = await $api.ops.metricYearlySeries(sid, m, from, to)
        }
    } catch {
        series.value = []
    } finally {
        loading.value = false
    }
}

/** Y 轴最大值（用于柱状图归一） */
const seriesMax = computed(() => {
    const m = series.value.reduce((a, p) => Math.max(a, p.max), 0)
    return Math.max(m, 1)
})

/* ---------- 预测结果 ---------- */
const predictions = ref<OpsPredictionResult[]>([])
const predLoading = ref(false)

async function loadPredictions() {
    predLoading.value = true
    try {
        predictions.value = await $api.ops.predictionAll()
    } catch {
        predictions.value = []
    } finally {
        predLoading.value = false
    }
}

/** 趋势元数据 */
const trendMeta: Record<string, { label: string; tone: 'ok' | 'danger' | 'faint'; icon: typeof Minus }> = {
    up: { label: '上升', tone: 'danger', icon: TrendingUp },
    down: { label: '下降', tone: 'ok', icon: TrendingDown },
    stable: { label: '平稳', tone: 'faint', icon: Minus },
}

/** 预警预测：磁盘将在阈值天数内耗尽 */
const alertPredictions = computed(() =>
    predictions.value.filter(
        (p) => p.forecastDays != null && (p.forecastDays as number) > 0 && (p.forecastDays as number) <= 14
    )
)

/** 按服务器分组的预测 */
const predictionsByServer = computed(() => {
    const map = new Map<string, OpsPredictionResult[]>()
    for (const p of predictions.value) {
        if (!map.has(p.serverId)) map.set(p.serverId, [])
        map.get(p.serverId)!.push(p)
    }
    return [...map.entries()].map(([serverId, items]) => ({
        serverId,
        serverName: serverNameMap.value.get(serverId) ?? serverId,
        items,
    }))
})

async function runPrediction() {
    try {
        await $api.ops.predictionRun()
        ElMessage.success('预测任务已触发')
        setTimeout(loadPredictions, 1500)
    } catch {
        /* invokeCommand 已统一弹错 */
    }
}

async function aggregateNow() {
    try {
        await $api.ops.metricAggregateNow()
        ElMessage.success('聚合任务已触发')
        setTimeout(loadSeries, 1500)
    } catch {
        /* invokeCommand 已统一弹错 */
    }
}

/* ---------- 容量建议 ---------- */
const capacity = ref<CapacityAdvice | null>(null)
const capacityOpen = ref(false)
const capacityLoading = ref(false)

async function loadCapacity() {
    capacityLoading.value = true
    try {
        capacity.value = await $api.ops.analysisCapacity()
        capacityOpen.value = true
    } catch {
        /* invokeCommand 已统一弹错 */
    } finally {
        capacityLoading.value = false
    }
}

/** 解析预测 detail JSON */
function parseDetail(detail?: string): Record<string, unknown> | null {
    if (!detail) return null
    try {
        return JSON.parse(detail)
    } catch {
        return null
    }
}

onMounted(async () => {
    if (!servers.servers.length) await servers.load().catch(() => {})
    if (servers.servers.length && !selectedServerId.value) {
        selectedServerId.value = servers.servers[0].id
    }
    await Promise.all([loadSeries(), loadPredictions()])
})

watch([selectedServerId, selectedMetric, granularity], () => loadSeries())
</script>

<template>
  <div class="trends-page">
    <PageHeader
      eyebrow="// analytics"
      title="趋势分析"
      subtitle="指标聚合趋势、容量预测与异常预警"
    >
      <template #actions>
        <button class="ops-btn-ghost header-btn" :disabled="loading" @click="loadSeries">
          <RefreshCw :size="14" />
          刷新
        </button>
        <button class="ops-btn-ghost header-btn" @click="aggregateNow">
          <Activity :size="14" />
          立即聚合
        </button>
        <button class="ops-btn-ghost header-btn" @click="runPrediction">
          <Sparkles :size="14" />
          执行预测
        </button>
        <button class="ops-btn-primary header-btn" :disabled="capacityLoading" @click="loadCapacity">
          <Zap :size="14" />
          AI 容量建议
        </button>
      </template>
    </PageHeader>

    <!-- 预警卡 -->
    <div v-if="alertPredictions.length" class="ops-card alert-banner">
      <AlertTriangle :size="16" class="ops-tone-warn" />
      <div class="alert-banner-body">
        <div class="ops-mono alert-banner-title">
          {{ alertPredictions.length }} 项容量预警
        </div>
        <div class="alert-banner-list">
          <span
            v-for="p in alertPredictions.slice(0, 5)"
            :key="p.id"
            class="alert-banner-chip"
          >
            {{ serverNameMap.get(p.serverId) ?? p.serverId }}
            · {{ metricMeta[p.metric]?.label ?? p.metric }}
            · 约 {{ Math.round(p.forecastDays as number) }} 天达阈值
          </span>
        </div>
      </div>
    </div>

    <!-- 趋势图表区 -->
    <div class="ops-card chart-card">
      <div class="card-head">
        <div class="card-head-left">
          <LineChartIcon :size="15" class="ops-tone-accent" />
          <span class="ops-mono card-title">指标趋势</span>
        </div>
        <div class="card-head-right">
          <select v-model="selectedServerId" class="ops-input ops-mono form-select chart-select">
            <option v-for="s in servers.servers" :key="s.id" :value="s.id">{{ s.name }}</option>
          </select>
          <select v-model="selectedMetric" class="ops-input ops-mono form-select chart-select">
            <option v-for="m in metricOptions" :key="m" :value="m">{{ metricMeta[m].label }}</option>
          </select>
          <div class="granularity-toggle">
            <button
              class="gran-btn"
              :class="{ 'gran-btn--active': granularity === 'daily' }"
              @click="granularity = 'daily'"
            >日</button>
            <button
              class="gran-btn"
              :class="{ 'gran-btn--active': granularity === 'monthly' }"
              @click="granularity = 'monthly'"
            >月</button>
            <button
              class="gran-btn"
              :class="{ 'gran-btn--active': granularity === 'yearly' }"
              @click="granularity = 'yearly'"
            >年</button>
          </div>
        </div>
      </div>
      <div class="chart-body">
        <div v-if="loading" class="chart-empty">加载中…</div>
        <div v-else-if="!series.length" class="chart-empty">暂无聚合数据（指标采集后整点/次日生成）</div>
        <div v-else class="chart-bars">
          <div v-for="(p, i) in series" :key="i" class="bar-col" :title="`${p.label}: avg ${p.avg.toFixed(1)}% / max ${p.max.toFixed(1)}%`">
            <div class="bar-group">
              <div class="bar bar--avg" :style="{ height: (p.avg / seriesMax * 100) + '%' }" />
              <div class="bar bar--max" :style="{ height: (p.max / seriesMax * 100) + '%' }" />
            </div>
            <span class="ops-mono-tag bar-label">{{ p.label.slice(granularity === 'daily' ? 5 : 0) }}</span>
          </div>
        </div>
        <div v-if="series.length" class="chart-legend">
          <span class="legend-item"><span class="ops-dot ops-dot--accent" />平均</span>
          <span class="legend-item"><span class="ops-dot ops-dot--warn" />峰值</span>
          <span class="ops-mono-tag ops-text-faint">p95 / min 详见 hover</span>
        </div>
      </div>
    </div>

    <!-- 预测结果 -->
    <div class="ops-card pred-card">
      <div class="card-head">
        <div class="card-head-left">
          <Sparkles :size="15" class="ops-tone-accent" />
          <span class="ops-mono card-title">预测结果</span>
          <span class="ops-mono-tag ops-text-faint">{{ predictions.length }} 项</span>
        </div>
      </div>
      <div v-if="predLoading" class="chart-empty">加载中…</div>
      <div v-else-if="!predictions.length" class="chart-empty">
        暂无预测结果，点击「执行预测」生成（需积累至少 7 天日级聚合数据）
      </div>
      <div v-else class="pred-grid">
        <div
          v-for="grp in predictionsByServer"
          :key="grp.serverId"
          class="ops-card pred-server-card"
        >
          <div class="pred-server-head">
            <span class="ops-dot ops-dot--accent" />
            <span class="ops-mono pred-server-name">{{ grp.serverName }}</span>
          </div>
          <div class="pred-item-list">
            <div v-for="p in grp.items" :key="p.id" class="pred-item">
              <div class="pred-item-left">
                <component
                  :is="metricMeta[p.metric]?.icon ?? Activity"
                  :size="14"
                    :class="`ops-tone-${metricMeta[p.metric]?.tone ?? 'faint'}`"
                />
                <span class="ops-mono pred-item-metric">{{ metricMeta[p.metric]?.label ?? p.metric }}</span>
              </div>
              <div class="pred-item-right">
                <span
                  v-if="trendMeta[p.trend]"
                  class="pred-trend"
                  :class="`pred-trend--${trendMeta[p.trend].tone}`"
                >
                  <component :is="trendMeta[p.trend].icon" :size="12" />
                  {{ trendMeta[p.trend].label }}
                </span>
                <span v-if="p.forecastDays != null" class="ops-mono-tag pred-forecast">
                  约 {{ Math.round(p.forecastDays) }} 天达阈值
                </span>
                <span class="ops-mono-tag pred-conf">
                  置信度 {{ Math.round(p.confidence * 100) }}%
                </span>
              </div>
            </div>
          </div>
        </div>
      </div>
    </div>

    <!-- 容量建议弹窗 -->
    <div v-if="capacityOpen" class="capacity-mask" @click="capacityOpen = false">
      <div class="ops-card capacity-modal" @click.stop>
        <div class="card-head">
          <div class="card-head-left">
            <Zap :size="15" class="ops-tone-accent" />
            <span class="ops-mono card-title">AI 容量建议</span>
          </div>
          <button class="head-icon-btn" @click="capacityOpen = false">✕</button>
        </div>
        <div v-if="!capacity || !capacity.items.length" class="chart-empty">
          暂无容量建议（所有服务器磁盘容量充足）
        </div>
        <div v-else class="capacity-list">
          <div v-for="(item, i) in capacity.items" :key="i" class="capacity-item">
            <div class="capacity-item-head">
              <span class="ops-mono capacity-server">{{ item.serverName }}</span>
              <Badge kind="exec" :value="item.trend === 'up' ? 'pending' : 'success'" />
            </div>
            <div class="ops-mono-tag capacity-meta">
              {{ metricMeta[item.metric]?.label ?? item.metric }} · 约 {{ Math.round(item.forecastDays) }} 天达阈值 · 置信度 {{ Math.round(item.confidence * 100) }}%
            </div>
            <p class="capacity-suggestion">{{ item.suggestion }}</p>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped lang="scss">
.trends-page {
  display: flex;
  flex-direction: column;
  gap: 16px;
  min-height: 100%;
}

.header-btn {
  height: 36px;
  padding: 0 12px;
  font-size: 12px;
}

.alert-banner {
  display: flex;
  align-items: flex-start;
  gap: 12px;
  border-color: rgba(var(--app-warning-rgb), 0.3);
  background: rgba(var(--app-warning-rgb), 0.06);
  padding: 14px 16px;
}

.alert-banner-title {
  font-size: 13px;
  font-weight: 600;
  color: var(--app-warning);
}

.alert-banner-list {
  margin-top: 6px;
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
}

.alert-banner-chip {
  border: 1px solid rgba(var(--app-warning-rgb), 0.3);
  border-radius: var(--app-radius-xs);
  padding: 3px 8px;
  font-family: var(--app-code-font-family, monospace);
  font-size: 11px;
  color: var(--app-warning);
}

.card-head {
  display: flex;
  flex-shrink: 0;
  align-items: center;
  justify-content: space-between;
  border-bottom: 1px solid var(--app-line-dark);
  padding: 12px 20px;
  gap: 12px;
}

.card-head-left {
  display: flex;
  align-items: center;
  gap: 8px;
}

.card-head-right {
  display: flex;
  align-items: center;
  gap: 8px;
}

.card-title {
  font-size: 14px;
  font-weight: 600;
  color: var(--app-text);
}

.chart-select {
  height: 30px;
  width: auto;
  min-width: 110px;
  font-size: 12px;
  padding: 0 8px;
}

.granularity-toggle {
  display: flex;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-xs);
  overflow: hidden;
}

.gran-btn {
  border: none;
  background: transparent;
  padding: 6px 12px;
  font-size: 12px;
  color: var(--app-text-secondary);
  cursor: pointer;

  &--active {
    background: rgba(var(--app-accent-rgb), 0.1);
    color: var(--app-accent);
  }
}

.chart-body {
  padding: 20px;
  min-height: 240px;
}

.chart-bars {
  display: flex;
  align-items: flex-end;
  gap: 4px;
  height: 220px;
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

  &--avg { background: rgba(var(--app-accent-rgb), 0.7); }
  &--avg:hover { background: var(--app-accent); }
  &--max { background: rgba(var(--app-warning-rgb), 0.7); }
  &--max:hover { background: var(--app-warning); }
}

.bar-label {
  flex-shrink: 0;
  color: var(--app-text-tertiary);
  font-size: 9px;
}

.chart-legend {
  margin-top: 12px;
  display: flex;
  gap: 16px;
  font-size: 11px;
}

.legend-item {
  display: flex;
  align-items: center;
  gap: 6px;
  color: var(--app-text-secondary);
}

.chart-empty {
  padding: 60px 0;
  text-align: center;
  font-size: 13px;
  color: var(--app-text-tertiary);
}

.pred-grid {
  padding: 16px 20px;
  display: grid;
  grid-template-columns: 1fr;
  gap: 12px;

  @media (min-width: 900px) {
    grid-template-columns: repeat(2, 1fr);
  }
}

.pred-server-card {
  padding: 14px;
}

.pred-server-head {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-bottom: 10px;
}

.pred-server-name {
  font-size: 13px;
  font-weight: 600;
  color: var(--app-text);
}

.pred-item-list {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.pred-item {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  border-top: 1px solid var(--app-line);
  padding-top: 8px;
}

.pred-item-left {
  display: flex;
  align-items: center;
  gap: 8px;
}

.pred-item-metric {
  font-size: 12px;
  color: var(--app-text);
}

.pred-item-right {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
  justify-content: flex-end;
}

.pred-trend {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  font-family: var(--app-code-font-family, monospace);
  font-size: 11px;
  font-weight: 600;

  &--ok { color: var(--app-ok, #22c55e); }
  &--danger { color: var(--app-danger, #ef4444); }
  &--faint { color: var(--app-text-tertiary); }
}

.pred-forecast {
  color: var(--app-warning);
}

.pred-conf {
  color: var(--app-text-tertiary);
}

.head-icon-btn {
  display: inline-grid;
  place-items: center;
  width: 28px;
  height: 28px;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-xs);
  background: transparent;
  color: var(--app-text-secondary);
  cursor: pointer;

  &:hover {
    color: var(--app-text);
  }
}

.capacity-mask {
  position: fixed;
  inset: 0;
  z-index: 1000;
  display: grid;
  place-items: center;
  background: rgba(0, 0, 0, 0.45);
  padding: 24px;
}

.capacity-modal {
  width: 100%;
  max-width: 640px;
  max-height: 80vh;
  overflow-y: auto;
}

.capacity-list {
  padding: 16px 20px;
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.capacity-item {
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-xs);
  padding: 12px;
}

.capacity-item-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  margin-bottom: 4px;
}

.capacity-server {
  font-size: 13px;
  font-weight: 600;
  color: var(--app-text);
}

.capacity-meta {
  color: var(--app-text-tertiary);
}

.capacity-suggestion {
  margin: 8px 0 0;
  font-size: 13px;
  line-height: 1.6;
  color: var(--app-text-soft);
}
</style>
