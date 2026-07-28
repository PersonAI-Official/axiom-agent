<script setup lang="ts">
import { computed } from "vue"
import { cn } from "@/lib/utils"

const props = withDefaults(
  defineProps<{
    value: number // 0-100
    label?: string
    tone?: "auto" | "amber" | "danger" | "ok" | "info"
    compact?: boolean
  }>(),
  { tone: "auto", compact: false }
)

const toneClass = computed(() => {
  const map = {
    auto: "from-teal/80 to-teal/30 text-teal",
    amber: "from-amber/80 to-amber/30 text-amber",
    danger: "from-danger/80 to-danger/30 text-danger",
    ok: "from-ok/80 to-ok/30 text-ok",
    info: "from-info/80 to-info/30 text-info",
  }
  return map[props.tone]
})

const autoTone = computed<"auto" | "amber" | "danger">(() => {
  if (props.value >= 85) return "danger"
  if (props.value >= 70) return "amber"
  return "auto"
})

const tone = computed(() => (props.tone === "auto" ? autoTone.value : props.tone))

const toneText = computed(() => {
  const map = {
    auto: "text-teal",
    amber: "text-amber",
    danger: "text-danger",
    ok: "text-ok",
    info: "text-info",
  }
  return map[tone.value]
})

const toneBar = computed(() => {
  const map = {
    auto: "from-teal/80 to-teal/30",
    amber: "from-amber/80 to-amber/30",
    danger: "from-danger/80 to-danger/30",
    ok: "from-ok/80 to-ok/30",
    info: "from-info/80 to-info/30",
  }
  return map[tone.value]
})
</script>

<template>
  <div :class="cn('flex items-center gap-2', compact && 'gap-1.5')">
    <div :class="cn('relative h-1.5 flex-1 overflow-hidden rounded-full bg-base-500')">
      <div
        :class="cn('h-full rounded-full bg-gradient-to-r transition-all duration-500', toneBar)"
        :style="{ width: value + '%' }"
      />
    </div>
    <span v-if="label" class="mono-tag text-ink-muted">{{ label }}</span>
    <span :class="cn('font-mono text-xs tabular-nums', toneText)">{{ value }}%</span>
  </div>
</template>
