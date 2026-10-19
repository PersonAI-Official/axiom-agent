<script setup lang="ts">
import { ref, onMounted } from 'vue'
import { ElMessage } from 'element-plus'
import { Activity } from 'lucide-vue-next'
import PageHeader from '../components/PageHeader.vue'
import MetricQueryPanel from '../setting/MetricQueryPanel.vue'
import TraceQueryPanel from '../setting/TraceQueryPanel.vue'
import ObsSourceDialog from '../components/ObsSourceDialog.vue'
import type { ObsSourceKind } from '../components/ObsSourceDialog.vue'
import apiList from '@/api/apiList'
import type opsApi from '@/api/moudels/ops'
import type { OpsMetricSourceGlobal, OpsTraceSourceGlobal } from '@/api/moudels/ops'

const $api = apiList as { ops: typeof opsApi }
const activeTab = ref('metrics')
const metricCfg = ref<OpsMetricSourceGlobal | null>(null)
const traceCfg = ref<OpsTraceSourceGlobal | null>(null)
const dialogOpen = ref(false)
const dialogKind = ref<ObsSourceKind>('metrics')
const testingAll = ref(false)

async function loadConfigs() {
    try {
        // 并行拉两类来源配置；单类失败由 invokeCommand 统一弹错后置空
        const [metric, trace] = await Promise.all([
            $api.ops.metricSourceGlobalGet().catch(() => null),
            $api.ops.traceSourceGlobalGet().catch(() => null),
        ])
        metricCfg.value = metric
        traceCfg.value = trace
    } catch {
        /* invokeCommand 已统一弹错 */
    }
}

function openDialog(kind: ObsSourceKind) {
    dialogKind.value = kind
    dialogOpen.value = true
}

async function testAll() {
    try {
        testingAll.value = true
        // 批量测试工具：已配置的来源一次全部测试，逐项独立返回
        const items = []
        if (metricCfg.value?.url) {
            items.push({
                kind: 'metrics' as const,
                url: metricCfg.value.url,
                allowlist: metricCfg.value.allowlist,
                allowIntranet: metricCfg.value.allowIntranet,
                apiType: metricCfg.value.apiType,
            })
        }
        if (traceCfg.value?.url) {
            items.push({
                kind: 'tracing' as const,
                url: traceCfg.value.url,
                allowlist: traceCfg.value.allowlist,
                allowIntranet: traceCfg.value.allowIntranet,
            })
        }
        if (!items.length) {
            ElMessage.warning('请先在「配置」弹窗中填写来源地址')
            return
        }
        const res = await $api.ops.obsSourceTestBatch(items)
        for (const r of res ?? []) {
            const name = r.kind === 'metrics' ? '指标源' : '链路源'
            const scheme = r.kind === 'tracing' && r.authScheme ? `（${r.authScheme}）` : ''
            if (r.ok) {
                ElMessage.success(`${name}：${r.message}${scheme}`)
            } else {
                ElMessage.error(`${name}：${r.message}`)
            }
        }
    } catch {
        /* invokeCommand 已统一弹错 */
    } finally {
        testingAll.value = false
    }
}

onMounted(loadConfigs)
</script>

<template>
  <div>
    <PageHeader
      eyebrow="// observability"
      title="可观测管理"
      subtitle="指标与链路查询接入——来源配置、PromQL 控制台与链路原始查询"
    >
      <template #actions>
        <button class="ops-btn-ghost header-btn" :disabled="testingAll" @click="testAll">
          <Activity :size="14" />
          {{ testingAll ? '测试中…' : '测试全部' }}
        </button>
      </template>
    </PageHeader>

    <!-- 状态条：两类来源的简介状态，配置详情在「配置」弹窗 -->
    <div class="ops-card status-bar">
      <div class="source-status">
        <span class="ops-dot" :class="metricCfg?.url ? 'ops-dot--ok' : 'ops-dot--faint'"></span>
        <span class="status-name">指标源</span>
        <span class="status-value">{{ metricCfg?.url ? `${metricCfg.apiType === 'poseidon' ? '业务封装' : '原生'} · 已配置` : '未配置' }}</span>
        <button class="ops-btn-ghost header-btn" @click="openDialog('metrics')">配置</button>
      </div>
      <div class="status-divider"></div>
      <div class="source-status">
        <span class="ops-dot" :class="traceCfg?.url ? 'ops-dot--ok' : 'ops-dot--faint'"></span>
        <span class="status-name">链路源</span>
        <span class="status-value">{{ traceCfg?.url ? '已配置' : '未配置' }}</span>
        <button class="ops-btn-ghost header-btn" @click="openDialog('tracing')">配置</button>
      </div>
    </div>

    <!-- 查询控制台：指标 / 链路 两个标签页 -->
    <div class="ops-card query-card">
      <el-tabs v-model="activeTab" class="obs-tabs">
        <el-tab-pane label="指标查询" name="metrics">
          <MetricQueryPanel />
        </el-tab-pane>
        <el-tab-pane label="链路查询" name="tracing">
          <TraceQueryPanel />
        </el-tab-pane>
      </el-tabs>
    </div>

    <ObsSourceDialog v-model="dialogOpen" :kind="dialogKind" @saved="loadConfigs" />
  </div>
</template>

<style scoped>
.header-btn {
  height: 32px;
  padding: 0 12px;
  font-size: 12px;
}

.status-bar {
  margin-top: 16px;
  padding: 14px 20px;
  display: flex;
  align-items: center;
  gap: 20px;
}

.source-status {
  display: flex;
  align-items: center;
  gap: 10px;
}

.status-name {
  font-size: 13px;
  font-weight: 600;
}

.status-value {
  font-size: 12px;
  color: var(--app-text-secondary);
}

.status-divider {
  width: 1px;
  height: 18px;
  background: var(--app-line-dark);
}

.query-card {
  margin-top: 16px;
  padding: 8px 20px 20px;
}
</style>
