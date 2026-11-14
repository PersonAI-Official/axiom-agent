<script setup lang="ts">
import { computed } from 'vue'
import {
    Clock,
    Database,
    Plug,
    Terminal,
    SquareTerminal,
    Activity,
} from 'lucide-vue-next'
import Badge from '../components/Badge.vue'
import ResourceBar from '../components/ResourceBar.vue'
import Drawer from '../components/Drawer.vue'
import DbMetricTrends from '../components/DbMetricTrends.vue'
import { formatTime, riskMeta, execMeta, type OpsTone } from '../meta'
import { useOpsConfigStore, metricAllowed } from '../stores/config'
import { hasDbMetric, type Datasource, type DatasourceDetail } from '../stores/datasources'
import { dbActivityLabel, dbTypeLabel, parseDriverParams } from '../datasourceTypes'
import type { RiskLevel, ExecStatus } from '../types'

const opsConfig = useOpsConfigStore()
// 指标趋势依赖周期采集产生的时序数据，仅高级开放（与手动采集入口同规则）
const metricEnabled = computed(() => metricAllowed(opsConfig.usageLevel))

const props = defineProps<{
    datasource: Datasource | undefined
    detail: DatasourceDetail | undefined
}>()

const emit = defineEmits<{
    'close': []
    'reconnect': [datasource: Datasource]
    'openConsole': [datasource: Datasource]
    'openChat': []
}>()

const params = computed(() => parseDriverParams(props.datasource?.driverParams ?? ''))
const queryLabel = computed(() => dbActivityLabel(props.datasource?.dbType ?? ''))

function riskTone(risk: string): OpsTone {
    return riskMeta[risk as RiskLevel]?.tone ?? 'faint'
}

function statusLabel(status: string): string {
    return execMeta[status as ExecStatus]?.label ?? status
}
</script>

<template>
  <Drawer :open="!!datasource" :title="datasource?.name ?? '详情'" width="480px" @close="emit('close')">
    <div v-if="datasource" class="detail-stack">
      <!-- 概览 -->
      <div class="ops-card detail-card">
        <div class="detail-card-head">
          <Badge kind="status" :value="datasource.status" />
          <span class="ops-mono-tag ops-text-faint">{{ datasource.id }}</span>
        </div>
        <div class="ops-mono detail-grid">
          <div>
            <div class="detail-label">类型</div>
            <div class="detail-value">{{ dbTypeLabel(datasource.dbType) }}</div>
          </div>
          <div>
            <div class="detail-label">{{ datasource.dbType === 'sqlite' ? '文件路径' : datasource.dbType === 'doris' ? 'FE 地址／查询端口' : '地址／端口' }}</div>
            <div class="detail-value">
              {{ datasource.dbType === 'sqlite' ? datasource.host : `${datasource.host}:${datasource.port}` }}
            </div>
          </div>
          <div>
            <div class="detail-label">{{ datasource.dbType === 'oracle' ? (params.oracleIdentifier === 'sid' ? 'SID' : 'Service Name') : datasource.dbType === 'dameng8' || (datasource.dbType === 'oceanbase' && params.oceanbaseMode === 'oracle') ? '模式' : '库名' }}</div>
            <div class="detail-value">{{ datasource.database || '-' }}</div>
          </div>
          <div>
            <div class="detail-label">账号</div>
            <div class="detail-value">{{ datasource.username || '-' }}</div>
          </div>
          <div v-if="datasource.dbType === 'oceanbase'"><div class="detail-label">兼容模式</div><div class="detail-value">{{ params.oceanbaseMode === 'oracle' ? 'Oracle' : 'MySQL' }}</div></div>
          <div v-if="datasource.dbType === 'oceanbase'"><div class="detail-label">连接方式</div><div class="detail-value">{{ params.oceanbaseRoute === 'direct' ? '直连' : 'ODP' }}</div></div>
          <div v-if="datasource.dbType === 'kingbase'"><div class="detail-label">默认模式</div><div class="detail-value">{{ params.kingbaseSchema || '按服务端 search_path' }}</div></div>
          <div>
            <div class="detail-label">SSL 模式</div>
            <div class="detail-value">{{ datasource.sslMode }}</div>
          </div>
          <div>
            <div class="detail-label">位置</div>
            <div class="detail-value">{{ datasource.location || '-' }}</div>
          </div>
        </div>
      </div>

      <!-- 水位 -->
      <div class="ops-card detail-card">
        <div class="ops-mono-tag detail-section-label">连接水位</div>
        <div class="resource-stack">
          <div>
            <div class="resource-label"><Database :size="13" /> 连接使用率（{{ hasDbMetric(datasource, 'active_conns') ? datasource.activeConns : '—' }}/{{ hasDbMetric(datasource, 'max_conns') ? datasource.maxConns : '—' }}）</div>
            <ResourceBar v-if="hasDbMetric(datasource, 'conn_used_pct')" :value="datasource.connUsedPct" />
            <span v-else>—</span>
          </div>
          <div class="ops-mono metric-row-list">
            <div class="metric-row">
              <span class="metric-label">{{ queryLabel }}</span>
              <span class="metric-value">{{ hasDbMetric(datasource, 'threads_running') ? datasource.threadsRunning : '—' }}</span>
            </div>
            <div class="metric-row">
              <span class="metric-label">QPS</span>
              <span class="metric-value">{{ hasDbMetric(datasource, 'qps') ? datasource.qps : '—' }}</span>
            </div>
            <div class="metric-row">
              <span class="metric-label">慢查询（窗口）</span>
              <span class="metric-value">{{ hasDbMetric(datasource, 'slow_queries') ? datasource.slowQueries : '—' }}</span>
            </div>
            <div class="metric-row">
              <span class="metric-label">延迟</span>
              <span class="metric-value">{{ hasDbMetric(datasource, 'latency_ms') ? `${datasource.latencyMs}ms` : '—' }}</span>
            </div>
          </div>
        </div>
      </div>

      <!-- 趋势（依赖指标采集，仅高级开放） -->
      <div v-if="metricEnabled" class="ops-card detail-card">
        <div class="ops-mono-tag detail-section-label">
          <Activity :size="13" /> 近 60 分钟趋势
        </div>
        <DbMetricTrends :trends="detail?.trends ?? []" :loading="!!datasource && !detail" :db-type="datasource.dbType" />
      </div>

      <!-- 最近执行记录 -->
      <div v-if="detail" class="ops-card detail-card">
        <div class="ops-mono-tag detail-section-label">最近执行记录</div>
        <div class="ops-stack">
          <div v-for="r in detail.recentSql" :key="r.id" class="op-row">
            <Clock :size="12" class="op-icon" />
            <div class="op-body">
              <div class="ops-mono op-action">{{ r.sqlText }}</div>
              <div class="ops-mono-tag op-meta">
                <span :class="`ops-tone-${riskTone(r.risk)}`">{{ r.risk }}</span>
                · {{ statusLabel(r.status) }}
                <template v-if="r.rowsAffected !== undefined && r.rowsAffected !== null">
                  · 影响 {{ r.rowsAffected }} 行
                </template>
                · {{ r.operator }} · {{ formatTime(r.ts) }}
              </div>
            </div>
          </div>
          <div v-if="!detail.recentSql.length" class="ops-mono-tag ops-text-faint">暂无执行记录</div>
        </div>
      </div>

      <!-- 操作 -->
      <div class="detail-actions">
        <button class="ops-btn-primary detail-primary-btn" @click="emit('openConsole', datasource)">
          <SquareTerminal :size="13" /> SQL 控制台
        </button>
        <button class="ops-btn-ghost header-btn" @click="emit('reconnect', datasource)">
          <Plug :size="13" /> 连接测试
        </button>
        <button class="ops-btn-ghost header-btn" @click="emit('openChat')">
          <Terminal :size="13" /> 对话运维
        </button>
      </div>
    </div>
  </Drawer>
</template>

<style scoped lang="scss">

.detail-stack {
  display: flex;
  flex-direction: column;
  gap: 20px;
}

.detail-card {
  padding: 16px;
}

.detail-card-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
}

.detail-grid {
  margin-top: 12px;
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
  word-break: break-all;
}

.detail-section-label {
  margin-bottom: 12px;
  display: flex;
  align-items: center;
  gap: 6px;
  color: var(--app-text-secondary);
}

.resource-stack {
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.resource-label {
  margin-bottom: 4px;
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 12px;
  color: var(--app-text-soft);
}

.metric-row-list {
  display: flex;
  flex-direction: column;
  gap: 6px;
  font-size: 12px;
}

.metric-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  border-radius: var(--app-radius-xs);
  background: var(--app-bg-muted);
  padding: 6px 10px;
}

.metric-label {
  color: var(--app-text-tertiary);
}

.metric-value {
  color: var(--app-text);
  font-variant-numeric: tabular-nums;
}

.ops-stack {
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.op-row {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  font-size: 12px;
}

.op-icon {
  margin-top: 2px;
  color: var(--app-text-tertiary);
}

.op-body {
  min-width: 0;
  flex: 1;
}

.op-action {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--app-text-soft);
}

.op-meta {
  color: var(--app-text-tertiary);
}

.detail-actions {
  display: flex;
  gap: 8px;
}

.detail-primary-btn {
  height: 36px;
  flex: 1;
  font-size: 12px;
}
</style>
