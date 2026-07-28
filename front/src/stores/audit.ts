import { defineStore } from "pinia"
import { ref, computed } from "vue"
import type { AuditLog, ExecStatus, RiskLevel } from "@/types"
import { mockAuditLogs } from "@/mock"

export const useAuditStore = defineStore("audit", () => {
  const logs = ref<AuditLog[]>([...mockAuditLogs])
  const kw = ref("")
  const risk = ref<RiskLevel | null>(null)
  const status = ref<ExecStatus | null>(null)

  const filtered = computed(() => {
    const k = kw.value.trim().toLowerCase()
    return logs.value
      .filter((l) => !k || l.command.toLowerCase().includes(k) || l.server.toLowerCase().includes(k) || l.user.toLowerCase().includes(k))
      .filter((l) => !risk.value || l.risk === risk.value)
      .filter((l) => !status.value || l.status === status.value)
      .sort((a, b) => b.ts - a.ts)
  })

  return { logs, kw, risk, status, filtered }
})
