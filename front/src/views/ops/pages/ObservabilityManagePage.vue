<script setup lang="ts">
import { ref } from 'vue'
import PageHeader from '../components/PageHeader.vue'
import MetricSourceSettingsPanel from '../setting/MetricSourceSettingsPanel.vue'
import TraceSourceSettingsPanel from '../setting/TraceSourceSettingsPanel.vue'
import MetricQueryPanel from '../setting/MetricQueryPanel.vue'
import TraceQueryPanel from '../setting/TraceQueryPanel.vue'

const activeTab = ref('config')
</script>

<template>
  <div>
    <PageHeader
      eyebrow="// observability"
      title="可观测管理"
      subtitle="指标与链路查询接入——来源配置、PromQL 控制台与链路原始查询"
    />

    <div class="ops-card obs-card">
      <el-tabs v-model="activeTab" class="obs-tabs">
        <el-tab-pane label="配置" name="config">
          <div class="obs-section-title">指标查询</div>
          <MetricSourceSettingsPanel />
          <div class="obs-section-title obs-section-gap">链路查询</div>
          <TraceSourceSettingsPanel />
        </el-tab-pane>
        <el-tab-pane label="指标查询" name="metrics">
          <MetricQueryPanel />
        </el-tab-pane>
        <el-tab-pane label="链路查询" name="tracing">
          <TraceQueryPanel />
        </el-tab-pane>
      </el-tabs>
    </div>
  </div>
</template>

<style scoped>
.obs-card { margin-top: 16px; padding: 16px 24px 24px; }
.obs-section-title { margin: 8px 0 4px; font-size: 14px; font-weight: 600; }
.obs-section-gap { margin-top: 24px; padding-top: 16px; border-top: 1px solid var(--el-border-color-lighter); }
</style>
