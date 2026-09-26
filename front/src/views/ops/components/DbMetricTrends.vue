<script setup lang="ts">
import { computed } from 'vue'
import Sparkline from './Sparkline.vue'
import { hasDbMetric, type DbMetricTrendPoint } from '../stores/datasources'
import { dbActivityLabel } from '../datasourceTypes'

/**
 * 数据源指标趋势折线组（连接数 / SQL 执行线程 / QPS / 慢查询），
 * 复用服务器指标折线组件 Sparkline；详情抽屉与仪表盘趋势弹窗共用。
 */
const props = defineProps<{
    trends: DbMetricTrendPoint[]
    loading?: boolean
    dbType?: string
}>()

interface TrendSeries {
    key: keyof DbMetricTrendPoint
    label: string
    unit: string
    color: string
}

const SERIES: TrendSeries[] = [
    { key: 'activeConns', label: '连接数', unit: '', color: 'var(--app-accent)' },
    { key: 'threadsRunning', label: 'SQL 执行线程', unit: '', color: 'var(--app-warning)' },
    { key: 'qps', label: 'QPS', unit: '', color: 'var(--app-info)' },
    { key: 'slowQueries', label: '慢查询', unit: '次', color: 'var(--app-danger)' },
]

const seriesList = computed(() =>
    SERIES.map((s) => {
        const metricKey = s.key === 'activeConns' ? 'active_conns' : s.key === 'threadsRunning' ? 'threads_running' : s.key === 'slowQueries' ? 'slow_queries' : 'qps'
        const available = props.trends.every((p) => hasDbMetric(p, metricKey))
        const data = available ? props.trends.map((p) => Number(p[s.key])) : []
        return {
            ...s,
            label: s.key === 'threadsRunning' ? dbActivityLabel(props.dbType ?? '') : s.label,
            data,
            latest: data.length ? `${data[data.length - 1]}${s.unit}` : '—',
        }
    }),
)
</script>

<template>
  <div class="db-trends">
    <div v-if="loading" class="ops-mono-tag db-trends-empty">加载中…</div>
    <div v-else-if="!trends.length" class="ops-mono-tag db-trends-empty">暂无监控数据（等待下一轮采集）</div>
    <div v-else class="db-trends-grid">
      <div v-for="s in seriesList" :key="s.key" class="db-trend-item">
        <div class="db-trend-head">
          <span class="ops-mono-tag db-trend-label">{{ s.label }}</span>
          <span class="ops-mono db-trend-latest">{{ s.latest }}</span>
        </div>
        <Sparkline v-if="s.data.length" :data="s.data" :color="s.color" :height="44" />
        <div v-else class="ops-mono-tag db-trends-empty">—</div>
        <div class="ops-mono-tag db-trend-range">
          <span>{{ trends[0].t }}</span>
          <span>{{ trends[trends.length - 1].t }}</span>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped lang="scss">
.db-trends-empty {
  display: grid;
  min-height: 80px;
  place-items: center;
  color: var(--app-text-tertiary);
}

.db-trends-grid {
  display: grid;
  grid-template-columns: repeat(2, 1fr);
  gap: 12px;
}

.db-trend-item {
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-xs);
  background: var(--app-bg-muted);
  padding: 8px 10px;
}

.db-trend-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  margin-bottom: 4px;
}

.db-trend-label {
  color: var(--app-text-secondary);
}

.db-trend-latest {
  font-size: 12px;
  font-weight: 600;
  color: var(--app-text);
  font-variant-numeric: tabular-nums;
}

.db-trend-range {
  display: flex;
  justify-content: space-between;
  margin-top: 2px;
  color: var(--app-text-tertiary);
}
</style>
