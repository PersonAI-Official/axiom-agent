<script setup lang="ts">
import PageHeader from '../components/PageHeader.vue'
import MetricSourceSettingsPanel from '../setting/MetricSourceSettingsPanel.vue'
</script>

<template>
  <div>
    <PageHeader
      eyebrow="// middleware"
      title="中间件管理"
      subtitle="外部指标源接入——Prometheus / VictoriaMetrics 地址、域名白名单与令牌"
    >
      <template #actions>
        <span class="ops-mono-tag ops-text-faint">外部指标源</span>
      </template>
    </PageHeader>

    <div class="ops-card middleware-card">
      <MetricSourceSettingsPanel />
    </div>
  </div>
</template>

<style scoped>
.middleware-card { margin-top: 16px; padding: 20px 24px; }
</style>
