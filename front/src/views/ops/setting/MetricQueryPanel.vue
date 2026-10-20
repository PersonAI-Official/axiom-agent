<script setup lang="ts">
import { ref, computed, onMounted } from 'vue'
import { ElMessage } from 'element-plus'
import apiList from '@/api/apiList'
import type opsApi from '@/api/moudels/ops'
import type { OpsMetricSeries } from '@/api/moudels/ops'
import MultiSeriesChart, { CHART_PALETTE } from '../components/MultiSeriesChart.vue'

/**
 * 指标查询面板（智能体驱动）：自然语言查指标（agent 生成 PromQL 并执行，回填可改）+
 * 指标名搜索（原生数据源发现）+ 我的常用（收藏/历史带自然语言标签）。
 * 定位：基于指标数据源的中间件与应用可观测，区别于服务器 SSH 采集与数据库 SQL 指标。
 */
const $api = apiList as { ops: typeof opsApi }
const loading = ref(false)
const promql = ref('')
// 缺省近 5 分钟（Grafana 惯例）：点预设直接出趋势图；即时只看最新值（无图）
const range = ref(5)
const series = ref<OpsMetricSeries[]>([])
const queried = ref(false)

// ─── 自然语言查询 ───────────────────────────────────────
const nlText = ref('')
const nlLoading = ref(false)
const nlExplain = ref('')
const promqlOrigin = ref<'nl' | 'manual'>('manual')
const lastQuestion = ref('')

// ─── 指标名发现（原生数据源） ──────────────────────────
const metricNames = ref<string[]>([])
const namesAvailable = ref(false)
const nameFilter = ref('')

const filteredNames = computed(() => {
    const f = nameFilter.value.trim().toLowerCase()
    if (!f) return []
    return metricNames.value.filter((n) => n.toLowerCase().includes(f)).slice(0, 100)
})

// ─── 我的常用（收藏/历史，自然语言标签） ────────────────
interface SavedQuery {
    label: string
    query: string
}
const FAV_KEY = 'obs.metric.favorites.v2'
const HIST_KEY = 'obs.metric.history.v2'
const favorites = ref<SavedQuery[]>([])
const history = ref<SavedQuery[]>([])

function loadStored() {
    const parse = (raw: string | null): SavedQuery[] => {
        try {
            const arr = JSON.parse(raw ?? '[]')
            // 兼容 v1 纯字符串格式
            return (Array.isArray(arr) ? arr : []).map((it: unknown) =>
                typeof it === 'string' ? { label: it, query: it } : (it as SavedQuery),
            )
        } catch {
            return []
        }
    }
    favorites.value = parse(localStorage.getItem(FAV_KEY))
    history.value = parse(localStorage.getItem(HIST_KEY))
}

function isFavorite(): boolean {
    return favorites.value.some((f) => f.query === promql.value.trim())
}

function toggleFavorite() {
    const q = promql.value.trim()
    if (!q) return
    if (isFavorite()) {
        favorites.value = favorites.value.filter((f) => f.query !== q)
    } else {
        // 自然语言来的查询用问题做标签，手写的用表达式本身
        const label = promqlOrigin.value === 'nl' && lastQuestion.value ? lastQuestion.value : q
        favorites.value = [{ label, query: q }, ...favorites.value].slice(0, 20)
    }
    localStorage.setItem(FAV_KEY, JSON.stringify(favorites.value))
}

function removeFavorite(f: SavedQuery) {
    favorites.value = favorites.value.filter((it) => it.query !== f.query)
    localStorage.setItem(FAV_KEY, JSON.stringify(favorites.value))
}

function rememberQuery(item: SavedQuery) {
    history.value = [item, ...history.value.filter((h) => h.query !== item.query)].slice(0, 8)
    localStorage.setItem(HIST_KEY, JSON.stringify(history.value))
}

loadStored()

/** 会话内指标上下文：最近一次结果的指标名与标签样例，供智能体生成查询参考 */
const recentContext = computed(() => {
    const names = new Set<string>()
    const tags: string[] = []
    for (const s of series.value) {
        const name = s.labels.find(([k]) => k === '__name__')?.[1]
        if (name) names.add(name)
        for (const [k, v] of s.labels) {
            if (k !== '__name__' && tags.length < 30) tags.push(`${k}=${v}`)
        }
    }
    return { metricNames: [...names], tagSamples: tags }
})

async function askNl() {
    const q = nlText.value.trim()
    if (!q) {
        ElMessage.warning('请描述要查询的指标，如：prod 环境 order-service 的 JVM 堆内存')
        return
    }
    try {
        nlLoading.value = true
        // 智能体生成 PromQL 并执行；已配置的指标源（原生/业务封装自适应）
        const res = await $api.ops.metricNlQuery(q, queried.value ? recentContext.value : undefined)
        promql.value = res.promql
        promqlOrigin.value = 'nl'
        lastQuestion.value = q
        nlExplain.value = res.explain
        series.value = res.series ?? []
        hiddenIds.value = []
        queried.value = true
        rememberQuery({ label: q, query: res.promql })
        if (!series.value.length) ElMessage.info('查询成功：无匹配序列')
    } catch {
        /* invokeCommand 已统一弹错 */
    } finally {
        nlLoading.value = false
    }
}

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

const chartSeries = computed(() => {
    const all = series.value
    const fullName = (s: OpsMetricSeries) =>
        s.labels.length ? s.labels.map(([k, v]) => `${k}=${v}`).join(', ') : '（无标签）'
    if (all.length <= 1) return all.map((s) => ({ name: fullName(s), points: s.points }))
    // 多序列：选区分度最高的标签做短名（值互不相同；优先 id），hover 与图例更可读
    const tagEntries = all.map((s) => s.labels.filter(([k]) => k !== '__name__'))
    const keys = [...new Set(tagEntries.flat().map(([k]) => k))]
    let bestKey = ''
    for (const k of keys) {
        const vals = tagEntries.map((tags) => tags.find(([tk]) => tk === k)?.[1] ?? '')
        if (new Set(vals).size === all.length && (k === 'id' || !bestKey)) bestKey = k
        if (bestKey === 'id') break
    }
    return all.map((s, i) => {
        if (bestKey) {
            const v = tagEntries[i].find(([tk]) => tk === bestKey)?.[1] ?? ''
            if (v) return { name: `${bestKey}=${v}`, points: s.points }
        }
        return { name: fullName(s), points: s.points }
    })
})

const hasChart = computed(() => range.value > 0 && chartSeries.value.some((s) => s.points.length > 1))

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
        promqlOrigin.value = 'manual'
        rememberQuery({ label: promql.value.trim(), query: promql.value.trim() })
        if (!series.value.length) ElMessage.info('查询成功：无匹配序列')
    } catch {
        /* invokeCommand 已统一弹错（解析失败会带响应体片段） */
    } finally {
        loading.value = false
    }
}

/** 点选指标名：填入并执行 */
function runName(name: string) {
    promql.value = name
    run()
}

/** 点选我的常用（收藏/历史） */
function runSaved(item: SavedQuery) {
    promql.value = item.query
    run()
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
    <!-- 自然语言查询：智能体生成 PromQL 并执行，避免人工编写 -->
    <div class="nl-bar">
      <el-input
        v-model="nlText"
        placeholder="用自然语言查指标，如：prod 环境 order-service 的 JVM 堆内存趋势"
        clearable
        @keyup.enter="askNl"
      />
      <el-button type="primary" :loading="nlLoading" @click="askNl">问一问</el-button>
    </div>
    <div v-if="nlExplain" class="nl-explain">智能体：{{ nlExplain }}</div>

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

    <!-- 我的常用：收藏 + 最近查询（自然语言标签），使用中积累 -->
    <div v-if="favorites.length || history.length" class="preset-group">
      <span class="preset-group-label">我的常用</span>
      <div class="preset-chips">
        <span v-for="f in favorites" :key="`f-${f.query}`" class="fav-chip-wrap">
          <button
            class="preset-chip preset-chip--fav"
            :disabled="loading"
            :title="`${f.label}\n${f.query}`"
            @click="runSaved(f)"
          >{{ f.label }}</button>
          <button class="fav-remove" title="取消收藏" @click="removeFavorite(f)">×</button>
        </span>
        <button
          v-for="h in history"
          :key="`h-${h.query}`"
          class="preset-chip preset-chip--hist"
          :disabled="loading"
          :title="`${h.label}\n${h.query}`"
          @click="runSaved(h)"
        >{{ h.label }}</button>
      </div>
    </div>

    <el-form label-width="140px" label-position="left" :disabled="loading" class="query-form">
      <el-form-item label="PromQL（可改）">
        <el-input
          v-model="promql"
          placeholder="由智能体生成，也可直接输入完整 PromQL"
          clearable
          @keyup.enter="run"
        />
      </el-form-item>
      <el-form-item label="时间范围">
        <el-radio-group v-model="range">
          <el-radio-button :value="0">即时</el-radio-button>
          <el-radio-button :value="5">近 5 分钟</el-radio-button>
          <el-radio-button :value="60">近 1 小时</el-radio-button>
          <el-radio-button :value="360">近 6 小时</el-radio-button>
        </el-radio-group>
        <el-button type="primary" :loading="loading" class="run-btn" @click="run">执行查询</el-button>
        <button
          class="ops-btn-ghost run-btn fav-btn"
          :title="isFavorite() ? '取消收藏' : '收藏当前查询到我的常用'"
          :disabled="loading || !promql.trim()"
          @click="toggleFavorite"
        >{{ isFavorite() ? '★ 已收藏' : '☆ 收藏' }}</button>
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
    <div v-else class="empty-tip">描述你想看的指标，智能体生成查询；也可直接输入 PromQL</div>
  </div>
</template>

<style scoped>
.metric-query-panel { padding: 8px 0; }

.nl-bar { display: flex; gap: 8px; margin-bottom: 6px; }
.nl-explain {
  font-size: 12px;
  color: var(--app-info, var(--el-color-primary));
  margin-bottom: 6px;
  line-height: 1.7;
}

.preset-group { display: flex; align-items: flex-start; gap: 10px; margin-bottom: 8px; }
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
  max-width: 320px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.preset-chip:hover { border-color: var(--app-accent); color: var(--app-accent); }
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

.name-search-group { margin-top: 10px; margin-bottom: 8px; }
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

.query-form { margin-top: 4px; }
.run-btn { margin-left: 12px; }
.fav-btn { margin-left: 8px; }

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
