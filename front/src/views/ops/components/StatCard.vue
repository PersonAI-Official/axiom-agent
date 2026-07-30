<script setup lang="ts">
import { computed } from 'vue'
import type { Component } from 'vue'
import Sparkline from './Sparkline.vue'

type Tone = 'accent' | 'warn' | 'danger' | 'ok' | 'info'

const props = withDefaults(
    defineProps<{
    label: string
    value: string | number
    unit?: string
    icon?: Component
    trend?: number[]
    tone?: Tone
    foot?: string
  }>(),
    { tone: 'accent' }
)

const sparkColor: Record<Tone, string> = {
    accent: 'var(--app-accent)',
    warn: 'var(--app-warning)',
    danger: 'var(--app-danger)',
    ok: 'var(--app-success)',
    info: 'var(--app-info)',
}

const toneClass = computed(() => `ops-tone-${props.tone}`)
</script>

<template>
  <div class="ops-card ops-scanline stat-card">
    <div class="stat-top">
      <span class="ops-mono-tag stat-label">{{ label }}</span>
      <span v-if="icon" class="icon-box" :class="toneClass">
        <component :is="icon" :size="15" :stroke-width="1.75" />
      </span>
    </div>
    <div class="stat-value-row">
      <span class="ops-mono stat-value">{{ value }}</span>
      <span v-if="unit" class="ops-mono stat-unit">{{ unit }}</span>
    </div>
    <div v-if="trend" class="stat-trend">
      <Sparkline :data="trend" :color="sparkColor[tone]" :height="36" />
    </div>
    <div v-if="foot" class="stat-foot">
      <slot name="foot" />
      <span>{{ foot }}</span>
    </div>
  </div>
</template>

<style scoped lang="scss">
.stat-card {
  position: relative;
  overflow: hidden;
  padding: 16px;
}

.stat-top {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
}

.stat-label {
  color: var(--app-text-secondary);
}

.icon-box {
  display: grid;
  place-items: center;
  width: 28px;
  height: 28px;
  border-radius: var(--app-radius-xs);
  border: 1px solid var(--app-line-dark);
  background: var(--app-bg-muted);
}

.stat-value-row {
  margin-top: 12px;
  display: flex;
  align-items: flex-end;
  gap: 4px;
}

.stat-value {
  font-size: 30px;
  font-weight: 600;
  font-variant-numeric: tabular-nums;
  color: var(--app-text);
  line-height: 1.1;
}

.stat-unit {
  margin-bottom: 4px;
  font-size: 14px;
  color: var(--app-text-secondary);
}

.stat-trend {
  margin-top: 8px;
  height: 36px;
}

.stat-foot {
  margin-top: 8px;
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 12px;
  color: var(--app-text-secondary);
}
</style>
