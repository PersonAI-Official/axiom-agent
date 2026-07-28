<script setup lang="ts">
import type { Component } from "vue"
import { cn } from "@/lib/utils"
import Sparkline from "@/components/Sparkline.vue"

withDefaults(
  defineProps<{
    label: string
    value: string | number
    unit?: string
    icon?: Component
    trend?: number[]
    tone?: "teal" | "amber" | "danger" | "ok" | "info"
    foot?: string
  }>(),
  { tone: "teal" }
)

const sparkColor: Record<string, string> = {
  teal: "#3DD9C9",
  amber: "#F2B544",
  danger: "#F25C5C",
  ok: "#4ADE80",
  info: "#60A5FA",
}
</script>

<template>
  <div class="card scanline relative overflow-hidden p-4">
    <div class="flex items-start justify-between">
      <span class="mono-tag text-ink-muted">{{ label }}</span>
      <span v-if="icon" :class="cn('grid h-7 w-7 place-items-center rounded-md border border-base-400 bg-base-600', `text-${tone ?? 'teal'}`)">
        <component :is="icon" :size="15" :stroke-width="1.75" />
      </span>
    </div>
    <div class="mt-3 flex items-end gap-1">
      <span class="font-mono text-3xl font-semibold tabular-nums text-ink">{{ value }}</span>
      <span v-if="unit" class="mb-1 font-mono text-sm text-ink-muted">{{ unit }}</span>
    </div>
    <div v-if="trend" class="mt-2 h-9">
      <Sparkline :data="trend" :color="sparkColor[tone ?? 'teal']" :height="36" />
    </div>
    <div v-if="foot" class="mt-2 flex items-center gap-1.5 text-xs text-ink-muted">
      <slot name="foot" />
      <span>{{ foot }}</span>
    </div>
  </div>
</template>
