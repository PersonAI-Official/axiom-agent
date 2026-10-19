<script setup lang="ts">
import PageHeader from '../components/PageHeader.vue'
import MetricSourceSettingsPanel from '../setting/MetricSourceSettingsPanel.vue'
import TraceSourceSettingsPanel from '../setting/TraceSourceSettingsPanel.vue'
</script>

<template>
  <div>
    <PageHeader
      eyebrow="// observability"
      title="可观测管理"
      subtitle="指标查询与链路查询接入——外部数据源地址、白名单与令牌"
    />

    <div class="obs-section-title">指标查询</div>
    <div class="obs-card">
      <MetricSourceSettingsPanel />
    </div>

    <div class="obs-section-title">链路查询</div>
    <div class="obs-card">
      <TraceSourceSettingsPanel />
    </div>
  </div>
</template>

<style scoped>
.obs-section-title { margin: 20px 0 8px; font-size: 14px; font-weight: 600; }
.obs-card { padding: 20px 24px; }
</style>
