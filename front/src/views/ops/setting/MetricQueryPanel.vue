<script setup lang="ts">
import { ref, computed } from 'vue'
import { ElMessage } from 'element-plus'
import apiList from '@/api/apiList'
import type opsApi from '@/api/moudels/ops'
import type { OpsMetricSeries } from '@/api/moudels/ops'
import Sparkline from '../components/Sparkline.vue'

/**
 * 指标查询面板：预设指标面板库（中间件 / 业务应用点选即查）+ 自定义 PromQL 控制台。
 * 结果按序列卡片化展示（最新值 + 趋势折线）。
 * 定位：基于指标数据源的中间件与应用可观测，区别于服务器 SSH 采集与数据库 SQL 指标。
 */
const $api = apiList as { ops: typeof opsApi }
const loading = ref(false)
const promql = ref('')
const range = ref(0)
const series = ref<OpsMetricSeries[]>([])
const queried = ref(false)
const activePreset = ref('')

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

const MAX_CARDS = 12

const cards = computed(() =>
    series.value.slice(0, MAX_CARDS).map((s, i) => {
        const last = s.points[s.points.length - 1]
        const label = s.labels.length
            ? s.labels.map(([k, v]) => `${k}=${v}`).join(', ')
            : '（无标签）'
        return {
            key: `${label}#${i}`,
            label,
            latest: last ? (Number.isFinite(last[1]) ? String(Math.round(last[1] * 10000) / 10000) : String(last[1])) : '—',
            points: s.points.length > 1 ? s.points.map((p) => p[1]) : [],
            sampleCount: s.points.length,
        }
    }),
)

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
        queried.value = true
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
      </el-form-item>
    </el-form>

    <div v-if="queried" class="result-block">
      <div class="result-meta">
        {{ series.length }} 条序列
        <span v-if="series.length > MAX_CARDS">（仅展示前 {{ MAX_CARDS }} 条）</span>
      </div>
      <div v-if="cards.length" class="cards-grid">
        <div v-for="c in cards" :key="c.key" class="series-card">
          <div class="series-card-head">
            <span class="ops-mono series-label" :title="c.label">{{ c.label }}</span>
            <span class="ops-mono series-latest">{{ c.latest }}</span>
          </div>
          <Sparkline v-if="c.points.length > 1" :data="c.points" :height="40" />
          <div v-else class="ops-mono-tag series-samples">{{ c.sampleCount }} 个采样点</div>
        </div>
      </div>
      <div v-else class="empty-tip">无匹配序列</div>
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

.query-form { margin-top: 4px; }
.run-btn { margin-left: 12px; }

.result-block { margin-top: 16px; }
.result-meta { font-size: 12px; color: var(--el-text-color-secondary); margin-bottom: 8px; }

.cards-grid {
  display: grid;
  grid-template-columns: repeat(2, 1fr);
  gap: 10px;
}
.series-card {
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-xs, 4px);
  background: var(--app-bg-muted, transparent);
  padding: 8px 10px;
}
.series-card-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  margin-bottom: 4px;
}
.series-label {
  font-size: 12px;
  color: var(--app-text-secondary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.series-latest {
  flex: 0 0 auto;
  font-size: 13px;
  font-weight: 600;
  font-variant-numeric: tabular-nums;
}
.series-samples {
  display: grid;
  min-height: 40px;
  place-items: center;
  color: var(--app-text-tertiary);
}

.empty-tip { margin-top: 16px; font-size: 13px; color: var(--el-text-color-placeholder); }
</style>
