<script setup lang="ts">
import { ref } from 'vue'
import { ElMessage } from 'element-plus'
import { ArrowDown } from '@element-plus/icons-vue'
import apiList from '@/api/apiList'
import type opsApi from '@/api/moudels/ops'
import type { OpsMetricSeries } from '@/api/moudels/ops'

const $api = apiList as { ops: typeof opsApi }
const loading = ref(false)
const promql = ref('')
const range = ref(0)
const series = ref<OpsMetricSeries[]>([])
const queried = ref(false)

const ranges = [
    { label: '即时', minutes: 0 },
    { label: '近 5 分钟', minutes: 5 },
    { label: '近 1 小时', minutes: 60 },
    { label: '近 6 小时', minutes: 360 },
]

const presets = [
    { label: 'up（目标存活）', query: 'up' },
    { label: '节点 CPU 使用率 %', query: '100 - avg(rate(node_cpu_seconds_total{mode="idle"}[5m])) * 100' },
    { label: '节点 内存使用率 %', query: '100 * (1 - node_memory_MemAvailable_bytes / node_memory_MemTotal_bytes)' },
    { label: '容器 CPU 使用率 %', query: 'sum(rate(container_cpu_usage_seconds_total{name!=""}[5m])) by (name) * 100' },
    { label: '容器 内存使用 MB', query: 'sum(container_memory_usage_bytes{name!=""}) by (name) / 1024 / 1024' },
]

function seriesText(s: OpsMetricSeries): string {
    if (!s.labels.length) return '（无标签）'
    return s.labels.map(([k, v]) => `${k}=${v}`).join(', ')
}

function latestValue(s: OpsMetricSeries): string {
    const last = s.points[s.points.length - 1]
    if (!last) return '—'
    return Number.isFinite(last[1]) ? String(Math.round(last[1] * 10000) / 10000) : String(last[1])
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
        queried.value = true
        if (!series.value.length) ElMessage.info('查询成功：无匹配序列')
    } catch {
        /* invokeCommand 已统一弹错（解析失败会带响应体片段） */
    } finally {
        loading.value = false
    }
}
</script>

<template>
  <div class="metric-query-panel">
    <el-form label-width="140px" label-position="left" :disabled="loading">
      <el-form-item label="PromQL">
        <el-input
          v-model="promql"
          placeholder='如：100 * (1 - node_memory_MemAvailable_bytes / node_memory_MemTotal_bytes)'
          clearable
          @keyup.enter="run"
        />
      </el-form-item>
      <el-form-item label="时间范围">
        <el-radio-group v-model="range">
          <el-radio-button v-for="r in ranges" :key="r.minutes" :value="r.minutes">{{ r.label }}</el-radio-button>
        </el-radio-group>
      </el-form-item>
      <el-form-item label="快捷查询">
        <el-dropdown trigger="click" @command="(q: string) => (promql = q)">
          <el-button>选择预设 <el-icon class="el-icon--right"><ArrowDown /></el-icon></el-button>
          <template #dropdown>
            <el-dropdown-menu>
              <el-dropdown-item v-for="p in presets" :key="p.query" :command="p.query">{{ p.label }}</el-dropdown-item>
            </el-dropdown-menu>
          </template>
        </el-dropdown>
        <el-button type="primary" :loading="loading" class="run-btn" @click="run">执行查询</el-button>
      </el-form-item>
    </el-form>

    <div v-if="queried" class="result-block">
      <div class="result-meta">{{ series.length }} 条序列</div>
      <el-table :data="series" size="small" class="result-table">
        <el-table-column label="序列" min-width="320">
          <template #default="{ row }">
            <span class="ops-mono series-text">{{ seriesText(row) }}</span>
          </template>
        </el-table-column>
        <el-table-column label="最新值" width="140" align="right">
          <template #default="{ row }">
            <span class="ops-mono">{{ latestValue(row) }}</span>
          </template>
        </el-table-column>
        <el-table-column label="采样点" width="90" align="right">
          <template #default="{ row }">{{ row.points.length }}</template>
        </el-table-column>
      </el-table>
    </div>
    <div v-else class="empty-tip">输入 PromQL 执行查询；结果按已保存的全局指标源（原生 / 业务封装自适应）返回</div>
  </div>
</template>

<style scoped>
.metric-query-panel { padding: 8px 0; }
.run-btn { margin-left: 12px; }
.result-block { margin-top: 16px; }
.result-meta { font-size: 12px; color: var(--el-text-color-secondary); margin-bottom: 8px; }
.result-table { width: 100%; }
.series-text { font-size: 12px; word-break: break-all; }
.empty-tip { margin-top: 16px; font-size: 13px; color: var(--el-text-color-placeholder); }
</style>
