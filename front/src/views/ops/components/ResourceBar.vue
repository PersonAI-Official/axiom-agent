<script setup lang="ts">
import { computed } from 'vue'

type Tone = 'auto' | 'warn' | 'danger' | 'ok' | 'info'

const props = withDefaults(
    defineProps<{
    value: number // 0-100
    label?: string
    /** 容量备注（如 "2c" / "8G"），显示在百分比后的淡色文本 */
    meta?: string
    tone?: Tone
    compact?: boolean
  }>(),
    { tone: 'auto', compact: false }
)

const autoTone = computed<Tone>(() => {
    if (props.value >= 85) return 'danger'
    if (props.value >= 70) return 'warn'
    return 'auto'
})

const tone = computed(() => (props.tone === 'auto' ? autoTone.value : props.tone))

const toneVar: Record<Tone, string> = {
    auto: 'var(--app-accent-rgb)',
    warn: 'var(--app-warning-rgb)',
    danger: 'var(--app-danger-rgb)',
    ok: 'var(--app-success-rgb)',
    info: 'var(--app-info-rgb)',
}

const barStyle = computed(() => ({
    width: props.value + '%',
    background: `linear-gradient(to right, rgba(${toneVar[tone.value]}, 0.8), rgba(${toneVar[tone.value]}, 0.3))`,
}))
</script>

<template>
  <div class="ops-resource-bar" :class="{ compact }">
    <div class="track">
      <div class="fill" :style="barStyle" />
    </div>
    <span v-if="label" class="ops-mono-tag label">{{ label }}</span>
    <span class="ops-mono value" :class="`ops-tone-${tone === 'auto' ? 'accent' : tone}`">{{ value }}%</span>
    <span v-if="meta" class="ops-mono-tag meta">{{ meta }}</span>
  </div>
</template>

<style scoped lang="scss">
.ops-resource-bar {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;

  &.compact {
    gap: 6px;
  }
}

.track {
  position: relative;
  height: 6px;
  flex: 1;
  overflow: hidden;
  border-radius: 999px;
  background: var(--app-bg-fill);
}

.fill {
  height: 100%;
  border-radius: 999px;
  transition: width 0.5s;
}

.label {
  flex-shrink: 0;
  color: var(--app-text-secondary);
}

.value {
  flex-shrink: 0;
  font-size: 12px;
  font-variant-numeric: tabular-nums;
}

.meta {
  flex-shrink: 0;
  color: var(--app-text-tertiary);
  font-variant-numeric: tabular-nums;
}
</style>
