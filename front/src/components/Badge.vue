<script setup lang="ts">
import { cn } from "@/lib/utils"
import { serverStatusMeta, execMeta, riskMeta } from "@/composables/useMeta"
import type { ServerStatus, ExecStatus, RiskLevel } from "@/types"

const props = defineProps<{
  kind: "status" | "exec" | "risk"
  value: ServerStatus | ExecStatus | RiskLevel
  size?: "sm" | "md"
}>()

const meta = () => {
  if (props.kind === "status") return serverStatusMeta[props.value as ServerStatus]
  if (props.kind === "exec") return execMeta[props.value as ExecStatus]
  return riskMeta[props.value as RiskLevel]
}
</script>

<template>
  <span :class="cn('inline-flex items-center gap-1.5 rounded-md border px-1.5 py-0.5 font-mono text-[11px] tracking-wide', meta().text, meta().bg, meta().border)">
    <span :class="cn('h-1.5 w-1.5 rounded-full', meta().dot, kind === 'status' && value === 'online' && 'animate-breathe')" />
    {{ meta().label }}
  </span>
</template>
