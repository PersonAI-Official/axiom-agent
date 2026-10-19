<script setup lang="ts">
import { ref, computed, onMounted } from 'vue'
import { ElMessage } from 'element-plus'
import apiList from '@/api/apiList'
import type opsApi from '@/api/moudels/ops'
import type { OpsMetricSeries } from '@/api/moudels/ops'
import Sparkline from '../components/Sparkline.vue'
import MultiSeriesChart, { CHART_PALETTE } from '../components/MultiSeriesChart.vue'

/**
 * 指标查询面板：指标名搜索（原生数据源发现全部指标名）+ 预设常用起点 + 自定义 PromQL。
 * 结果按序列卡片全量展示（可滚动），卡片内标签可点选下钻（重建 {k="v"} 选择器）。
 * 定位：基于指标数据源的中间件与应用可观测，区别于服务器 SSH 采集与数据库 SQL 指标。
 */
const $api = apiList as { ops: typeof opsApi }
const loading = ref(false)
const promql = ref('')
// 缺省近 5 分钟（Grafana 惯例）：点预设直接出趋势图；即时只看最新值（无图）
const range = ref(5)
const series = ref<OpsMetricSeries[]>([])
const queried = ref(false)
const activePreset = ref('')

// 指标名发现（原生数据源；业务封装端点不支持 → 隐藏搜索）
const metricNames = ref<string[]>([])
const namesAvailable = ref(false)
const nameFilter = ref('')

const filteredNames = computed(() => {
    const f = nameFilter.value.trim().toLowerCase()
    if (!f) return []
    return metricNames.value.filter((n) => n.toLowerCase().includes(f)).slice(0, 100)
})

const ranges = [
    { label: '即时', minutes: 0 },
    { label: '近 5 分钟', minutes: 5 },
    { label: '近 1 小时', minutes: 60 },
    { label: '近 6 小时', minutes: 360 },
]

/** 预设指标面板库：标准 exporter 指标名，作为常用起点，可在此基础上改 PromQL */
const presetGroups: Array<{ label: string; presets: Array<{ label: string; query: string }> }> = [
    {
        label: '目标存活',
        presets: [
            { label: '各 job 存活数', query: 'sum(up) by (job)' },
            { label: '存活目标数', query: 'sum(up)' },
        ],
    },
    {
        label: '节点',
        presets: [
            { label: 'CPU 使用率 %', query: '100 - avg(rate(node_cpu_seconds_total{mode="idle"}[5m])) * 100' },
            { label: '内存使用率 %', query: '100 * (1 - node_memory_MemAvailable_bytes / node_memory_MemTotal_bytes)' },
            { label: '磁盘使用率 %（各挂载点）', query: '100 * (1 - node_filesystem_avail_bytes{fstype!~"tmpfs|overlay"} / node_filesystem_size_bytes{fstype!~"tmpfs|overlay"})' },
            { label: '负载（1 分钟）', query: 'node_load1' },
        ],
    },
    {
        label: '容器',
        presets: [
            { label: 'CPU 使用率 %（各容器）', query: 'sum(rate(container_cpu_usage_seconds_total{name!=""}[5m])) by (name) * 100' },
            { label: '内存使用 MB（各容器）', query: 'sum(container_memory_usage_bytes{name!=""}) by (name) / 1024 / 1024' },
        ],
    },
    {
        label: '中间件',
        presets: [
            { label: 'Redis 连接数', query: 'redis_connected_clients' },
            { label: 'Redis 内存 MB', query: 'redis_memory_used_bytes / 1024 / 1024' },
            { label: 'Redis 命中率 %', query: '100 * rate(redis_keyspace_hits_total[5m]) / (rate(redis_keyspace_hits_total[5m]) + rate(redis_keyspace_misses_total[5m]))' },
            { label: 'MySQL 连接数', query: 'mysql_global_status_threads_connected' },
            { label: 'MySQL QPS', query: 'rate(mysql_global_status_queries[5m])' },
            { label: 'MySQL 慢查询/秒', query: 'rate(mysql_global_status_slow_queries[5m])' },
            { label: 'Kafka 未同步分区', query: 'kafka_server_replicamanager_underreplicatedpartitions' },
            { label: 'Nginx 活跃连接', query: 'nginx_connections_active' },
            { label: 'Nginx QPS', query: 'rate(nginx_http_requests_total[5m])' },
        ],
    },
    {
        label: '业务应用',
        presets: [
            { label: 'HTTP QPS（各接口）', query: 'sum(rate(http_server_requests_seconds_count[5m])) by (uri)' },
            { label: 'HTTP P95 延迟 s', query: 'histogram_quantile(0.95, sum(rate(http_server_requests_seconds_bucket[5m])) by (le, uri))' },
            { label: 'HTTP 5xx 错误率 %', query: '100 * sum(rate(http_server_requests_seconds_count{status=~"5.."}[5m])) / sum(rate(http_server_requests_seconds_count[5m]))' },
            { label: 'JVM 堆内存 MB（各应用）', query: 'sum(jvm_memory_used_bytes{area="heap"}) by (application) / 1024 / 1024' },
        ],
    },
]

/** 图例行：颜色与图表一致（按序列下标取模），点色块显隐，标签可下钻 */
const legendRows = computed(() =>
    series.value.map((s, i) => {
        const last = s.points[s.points.length - 1]
        const metricName = s.labels.find(([k]) => k === '__name__')?.[1] ?? ''
        const tagPairs = s.labels.filter(([k]) => k !== '__name__')
        return {
            idx: i,
            name: s.labels.length ? s.labels.map(([k, v]) => `${k}=${v}`).join(', ') : '（无标签）',
            color: CHART_PALETTE[i % CHART_PALETTE.length],
            metricName,
            tags: tagPairs.slice(0, 8),
            overflow: Math.max(tagPairs.length - 8, 0),
            latest: last ? (Number.isFinite(last[1]) ? String(Math.round(last[1] * 10000) / 10000) : String(last[1])) : '—',
            pointCount: s.points.length,
        }
    }),
)

const chartSeries = computed(() =>
    series.value.map((s) => ({
        name: s.labels.length ? s.labels.map(([k, v]) => `${k}=${v}`).join(', ') : '（无标签）',
        points: s.points,
    })),
)

const hasChart = computed(() => range.value > 0 && chartSeries.value.some((s) => s.points.length > 1))

// 我的常用：收藏 + 最近查询（localStorage 持久化）—— 预设是起步模板，常用由使用积累
const FAV_KEY = 'obs.metric.favorites'
const HIST_KEY = 'obs.metric.history'
const favorites = ref<string[]>([])
const history = ref<string[]>([])

function loadStored() {
    try {
        favorites.value = JSON.parse(localStorage.getItem(FAV_KEY) ?? '[]')
        history.value = JSON.parse(localStorage.getItem(HIST_KEY) ?? '[]')
    } catch {
        favorites.value = []
        history.value = []
    }
}

function isFavorite(q: string): boolean {
    return favorites.value.includes(q)
}

function toggleFavorite() {
    const q = promql.value.trim()
    if (!q) return
    favorites.value = isFavorite(q) ? favorites.value.filter((f) => f !== q) : [q, ...favorites.value].slice(0, 20)
    localStorage.setItem(FAV_KEY, JSON.stringify(favorites.value))
}

function removeFavorite(q: string) {
    favorites.value = favorites.value.filter((f) => f !== q)
    localStorage.setItem(FAV_KEY, JSON.stringify(favorites.value))
}

function rememberQuery(q: string) {
    history.value = [q, ...history.value.filter((h) => h !== q)].slice(0, 8)
    localStorage.setItem(HIST_KEY, JSON.stringify(history.value))
}

loadStored()

const hiddenIds = ref<number[]>([])

function toggleSeries(idx: number) {
    hiddenIds.value = hiddenIds.value.includes(idx)
        ? hiddenIds.value.filter((i) => i !== idx)
        : [...hiddenIds.value, idx]
}

async function run() {
    if (!promql.value.trim()) {
        ElMessage.warning('请输入 PromQL 查询')
        return
    }
    try {
        loading.value = true
        // 已保存的全局指标源（原生/业务封装自适应）；业务失败由 invokeCommand 统一弹错
        const res = await $api.ops.metricQuery(promql.value.trim(), range.value || undefined)
        series.value = res ?? []
        hiddenIds.value = []
        queried.value = true
        rememberQuery(promql.value.trim())
        if (!series.value.length) ElMessage.info('查询成功：无匹配序列')
    } catch {
        /* invokeCommand 已统一弹错（解析失败会带响应体片段） */
    } finally {
        loading.value = false
    }
}

/** 点选预设：填入 PromQL 并立即执行 */
function runPreset(p: { label: string; query: string }) {
    promql.value = p.query
    activePreset.value = p.label
    run()
}

/** 点选指标名：即时查询该指标 */
function runName(name: string) {
    promql.value = name
    run()
}

/** 点选我的常用（收藏/历史） */
function runFavorite(q: string) {
    promql.value = q
    run()
}

function shortQuery(q: string): string {
    return q.length > 26 ? `${q.slice(0, 26)}…` : q
}

/** tag 下钻：以该序列的 __name__ + 点选标签重建简单查询（不改写表达式，语义可预期） */
function drill(row: (typeof legendRows.value)[number], k: string, v: string) {
    if (!row.metricName) return
    promql.value = k === '__name__' ? v : `${row.metricName}{${k}="${v}"}`
    run()
}

onMounted(async () => {
    // 原生数据源拉取全部指标名（业务封装端点不支持 → 保持隐藏，提示直接输入）
    try {
        const res = await $api.ops.metricNames()
        metricNames.value = res?.names ?? []
        namesAvailable.value = metricNames.value.length > 0
    } catch {
        namesAvailable.value = false
    }
})
</script>

<template>
  <div class="metric-query-panel">
    <!-- 预设指标面板库：分类点选即查 -->
    <div class="preset-area">
      <div v-for="g in presetGroups" :key="g.label" class="preset-group">
        <span class="preset-group-label">{{ g.label }}</span>
        <div class="preset-chips">
          <button
            v-for="p in g.presets"
            :key="p.query"
            class="preset-chip"
            :class="{ 'preset-chip--active': activePreset === p.label }"
            :disabled="loading"
            @click="runPreset(p)"
          >{{ p.label }}</button>
        </div>
      </div>
    </div>

    <!-- 我的常用：收藏 + 最近查询，使用中积累，替代写死的预设枚举 -->
    <div v-if="favorites.length || history.length" class="preset-group">
      <span class="preset-group-label">我的常用</span>
      <div class="preset-chips">
        <span v-for="q in favorites" :key="`f-${q}`" class="fav-chip-wrap">
          <button
            class="preset-chip preset-chip--fav"
            :disabled="loading"
            :title="q"
            @click="runFavorite(q)"
          >{{ shortQuery(q) }}</button>
          <button class="fav-remove" title="取消收藏" @click="removeFavorite(q)">×</button>
        </span>
        <button
          v-for="q in history"
          :key="`h-${q}`"
          class="preset-chip preset-chip--hist"
          :disabled="loading"
          :title="q"
          @click="runFavorite(q)"
        >{{ shortQuery(q) }}</button>
      </div>
    </div>

    <!-- 指标名搜索：原生数据源发现全部指标名，以数据源为准不做硬编码枚举 -->
    <div v-if="namesAvailable" class="preset-group name-search-group">
      <span class="preset-group-label">指标搜索</span>
      <div class="name-search-box">
        <el-input
          v-model="nameFilter"
          placeholder="输入指标名关键字过滤（如 redis、http、node_），点选即查"
          clearable
          size="small"
        />
        <div v-if="filteredNames.length" class="name-chips">
          <button
            v-for="n in filteredNames"
            :key="n"
            class="preset-chip name-chip"
            :disabled="loading"
            @click="runName(n)"
          >{{ n }}</button>
        </div>
        <div v-else-if="nameFilter.trim()" class="name-hint">无匹配指标名</div>
        <div v-else class="name-hint">共 {{ metricNames.length }} 个指标名，输入关键字过滤</div>
      </div>
    </div>
    <div v-else class="name-fallback">
      业务封装端点不提供指标名发现：用上方预设或直接输入 PromQL；查询结果中的标签可点选下钻
    </div>

    <el-form label-width="140px" label-position="left" :disabled="loading" class="query-form">
      <el-form-item label="自定义 PromQL">
        <el-input
          v-model="promql"
          placeholder='在预设基础上修改，或输入完整 PromQL，如：100 * (1 - node_memory_MemAvailable_bytes / node_memory_MemTotal_bytes)'
          clearable
          @keyup.enter="run"
        />
      </el-form-item>
      <el-form-item label="时间范围">
        <el-radio-group v-model="range">
          <el-radio-button v-for="r in ranges" :key="r.minutes" :value="r.minutes">{{ r.label }}</el-radio-button>
        </el-radio-group>
        <el-button type="primary" :loading="loading" class="run-btn" @click="run">执行查询</el-button>
        <button
          class="ops-btn-ghost run-btn fav-btn"
          :title="isFavorite(promql.trim()) ? '取消收藏' : '收藏当前 PromQL 到我的常用'"
          :disabled="loading || !promql.trim()"
          @click="toggleFavorite"
        >{{ isFavorite(promql.trim()) ? '★ 已收藏' : '☆ 收藏' }}</button>
      </el-form-item>
    </el-form>

    <div v-if="queried" class="result-block">
      <div class="result-meta">
        {{ series.length }} 条序列（全量展示，可滚动）
        <span v-if="hasChart">· 点图例色块显隐序列</span>
      </div>
      <MultiSeriesChart
        v-if="hasChart"
        :series="chartSeries"
        :hidden-ids="hiddenIds"
        :height="300"
        class="result-chart"
      />
      <div v-else class="chart-note">即时查询只看最新值；选择时间范围（如近 5 分钟）查看多序列趋势图</div>
      <div class="legend-list">
        <div
          v-for="r in legendRows"
          :key="r.idx"
          class="legend-row"
          :class="{ 'legend-row--off': hiddenIds.includes(r.idx) }"
        >
          <button
            class="legend-toggle"
            :title="hiddenIds.includes(r.idx) ? '显示该序列' : '隐藏该序列'"
            @click="toggleSeries(r.idx)"
          >
            <span class="legend-dot" :style="{ background: r.color }"></span>
          </button>
          <span class="ops-mono legend-name" :title="r.name">{{ r.name }}</span>
          <span class="ops-mono legend-latest">{{ r.latest }}</span>
          <div class="legend-tags">
            <button
              v-for="[k, v] in r.tags"
              :key="k"
              class="tag-chip"
              :title="`点击下钻：${r.metricName}{${k}=&quot;${v}&quot;}`"
              :disabled="loading"
              @click="drill(r, k, v)"
            >{{ k }}={{ v }}</button>
            <span v-if="r.overflow > 0" class="tag-more">+{{ r.overflow }}</span>
            <span v-if="!hasChart" class="tag-more">{{ r.pointCount }} 个采样点</span>
          </div>
        </div>
      </div>
    </div>
    <div v-else class="empty-tip">点选上方预设指标立即查询；时间范围决定折线图窗口（即时只看最新值）</div>
  </div>
</template>

<style scoped>
.metric-query-panel { padding: 8px 0; }

.preset-area { display: flex; flex-direction: column; gap: 8px; margin-bottom: 14px; }
.preset-group { display: flex; align-items: flex-start; gap: 10px; }
.preset-group-label {
  flex: 0 0 64px;
  font-size: 12px;
  color: var(--app-text-tertiary);
  line-height: 26px;
}
.preset-chips { display: flex; flex-wrap: wrap; gap: 6px; }
.preset-chip {
  height: 26px;
  padding: 0 10px;
  font-size: 12px;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-xs, 4px);
  background: transparent;
  color: var(--app-text-secondary);
  cursor: pointer;
}
.preset-chip:hover { border-color: var(--app-accent); color: var(--app-accent); }
.preset-chip--active {
  border-color: var(--app-accent);
  background: rgba(var(--app-accent-rgb, 59 130 246), 0.1);
  color: var(--app-accent);
}
.preset-chip:disabled { opacity: 0.5; cursor: default; }

.fav-chip-wrap { position: relative; display: inline-flex; align-items: center; }
.preset-chip--fav {
  border-color: rgba(var(--app-accent-rgb, 59 130 246), 0.5);
  color: var(--app-accent);
  padding-right: 20px;
}
.fav-remove {
  position: absolute;
  right: 2px;
  top: 50%;
  transform: translateY(-50%);
  border: none;
  background: transparent;
  color: var(--app-text-tertiary);
  font-size: 12px;
  line-height: 1;
  cursor: pointer;
  padding: 2px;
}
.fav-remove:hover { color: var(--app-danger, #ef4444); }
.preset-chip--hist { border-style: dashed; color: var(--app-text-tertiary); }
.fav-btn { margin-left: 8px; }

.query-form { margin-top: 4px; }
.run-btn { margin-left: 12px; }

.name-search-group { margin-top: 10px; margin-bottom: 12px; }
.name-search-box { flex: 1; display: flex; flex-direction: column; gap: 6px; }
.name-chips {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  max-height: 96px;
  overflow: auto;
}
.name-chip { font-family: var(--el-font-family, monospace); }
.name-hint { font-size: 12px; color: var(--app-text-tertiary); }
.name-fallback { font-size: 12px; color: var(--app-text-tertiary); margin: 6px 0 10px; }

.result-block { margin-top: 16px; }
.result-meta { font-size: 12px; color: var(--el-text-color-secondary); margin-bottom: 8px; }

.result-chart { margin-bottom: 12px; }
.chart-note { font-size: 12px; color: var(--app-text-tertiary); margin-bottom: 10px; }

.legend-list {
  display: flex;
  flex-direction: column;
  gap: 4px;
  max-height: 420px;
  overflow: auto;
}
.legend-row {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 4px 6px;
  border-radius: 4px;
}
.legend-row:hover { background: rgba(127, 127, 127, 0.06); }
.legend-row--off { opacity: 0.4; }
.legend-toggle {
  flex: 0 0 auto;
  border: none;
  background: transparent;
  cursor: pointer;
  padding: 2px;
}
.legend-dot { display: block; width: 10px; height: 10px; border-radius: 2px; }
.legend-name {
  flex: 1 1 240px;
  font-size: 12px;
  color: var(--app-text-secondary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.legend-latest {
  flex: 0 0 90px;
  text-align: right;
  font-size: 12px;
  font-weight: 600;
  font-variant-numeric: tabular-nums;
}
.legend-tags {
  flex: 2 1 320px;
  display: flex;
  flex-wrap: wrap;
  gap: 4px;
  justify-content: flex-end;
}
.tag-chip {
  height: 20px;
  padding: 0 6px;
  font-size: 11px;
  border: 1px solid var(--app-line-dark);
  border-radius: 3px;
  background: transparent;
  color: var(--app-text-tertiary);
  cursor: pointer;
  max-width: 220px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.tag-chip:hover { border-color: var(--app-accent); color: var(--app-accent); }
.tag-chip:disabled { opacity: 0.5; cursor: default; }
.tag-more { font-size: 11px; color: var(--app-text-tertiary); line-height: 20px; }

.empty-tip { margin-top: 16px; font-size: 13px; color: var(--el-text-color-placeholder); }
</style>
