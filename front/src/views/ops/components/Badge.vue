<script setup lang="ts">
import { computed } from 'vue'
import { serverStatusMeta, execMeta, execStrategyMeta, riskMeta, alertStatusMeta, type OpsTone } from '../meta'
import type { ServerStatus, ExecStatus, ExecStrategy, RiskLevel, AlertAnalyzeStatus } from '../types'

const props = defineProps<{
  kind: 'status' | 'exec' | 'strategy' | 'risk' | 'alert'
  value: ServerStatus | ExecStatus | ExecStrategy | RiskLevel | AlertAnalyzeStatus
}>()

const tone = computed<OpsTone>(() => {
    if (props.kind === 'status') return serverStatusMeta[props.value as ServerStatus].tone
    if (props.kind === 'exec') return execMeta[props.value as ExecStatus].tone
    if (props.kind === 'strategy') return execStrategyMeta[props.value as ExecStrategy].tone
    if (props.kind === 'alert') return alertStatusMeta[props.value as AlertAnalyzeStatus].tone
    return riskMeta[props.value as RiskLevel].tone
})

const label = computed(() => {
    if (props.kind === 'status') return serverStatusMeta[props.value as ServerStatus].label
    if (props.kind === 'exec') return execMeta[props.value as ExecStatus].label
    if (props.kind === 'strategy') return execStrategyMeta[props.value as ExecStrategy].label
    if (props.kind === 'alert') return alertStatusMeta[props.value as AlertAnalyzeStatus].label
    return riskMeta[props.value as RiskLevel].label
})

const breathe = computed(() => props.kind === 'status' && props.value === 'online')
</script>

<template>
  <span class="ops-badge" :class="`ops-badge--${tone}`">
    <span class="ops-badge-dot" :class="{ 'ops-animate-breathe': breathe }" />
    {{ label }}
  </span>
</template>

<style scoped lang="scss">
.ops-badge {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  border-radius: var(--app-radius-xs);
  border: 1px solid;
  padding: 2px 6px;
  font-family: var(--app-code-font-family);
  font-size: 11px;
  letter-spacing: 0.05em;
  white-space: nowrap;

  &--accent {
    color: var(--app-accent);
    background: rgba(var(--app-accent-rgb), 0.1);
    border-color: rgba(var(--app-accent-rgb), 0.3);
    .ops-badge-dot { background: var(--app-accent); }
  }
  &--info {
    color: var(--app-info);
    background: rgba(var(--app-info-rgb), 0.1);
    border-color: rgba(var(--app-info-rgb), 0.3);
    .ops-badge-dot { background: var(--app-info); }
  }
  &--warn {
    color: var(--app-warning);
    background: rgba(var(--app-warning-rgb), 0.1);
    border-color: rgba(var(--app-warning-rgb), 0.4);
    .ops-badge-dot { background: var(--app-warning); }
  }
  &--danger {
    color: var(--app-danger);
    background: rgba(var(--app-danger-rgb), 0.1);
    border-color: rgba(var(--app-danger-rgb), 0.4);
    .ops-badge-dot { background: var(--app-danger); }
  }
  &--ok {
    color: var(--app-success);
    background: rgba(var(--app-success-rgb), 0.1);
    border-color: rgba(var(--app-success-rgb), 0.3);
    .ops-badge-dot { background: var(--app-success); }
  }
  &--faint {
    color: var(--app-text-tertiary);
    background: var(--app-bg-muted);
    border-color: var(--app-line-dark);
    .ops-badge-dot { background: var(--app-gray-3); }
  }
}

.ops-badge-dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  flex-shrink: 0;
}
</style>
