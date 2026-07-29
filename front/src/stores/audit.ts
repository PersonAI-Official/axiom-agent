import { defineStore } from "pinia"
import { ref, computed, watch } from "vue"
import type { AuditLog, ExecStatus, RiskLevel } from "@/types"
import { mockAuditLogs } from "@/mock"
import { isDesktop } from "@/api/env"
import { listAuditLogs } from "@/api"

// Tauri 桌面环境走后端过滤，纯浏览器（yarn dev）用 mock + 本地过滤
const desktop = isDesktop()

export const useAuditStore = defineStore("audit", () => {
  const logs = ref<AuditLog[]>(desktop ? [] : [...mockAuditLogs])
  const kw = ref("")
  const risk = ref<RiskLevel | null>(null)
  const status = ref<ExecStatus | null>(null)

  async function load() {
    if (!desktop) return
    logs.value = await listAuditLogs({
      keyword: kw.value.trim() || undefined,
      risk: risk.value ?? undefined,
      status: status.value ?? undefined,
    })
  }
  load().catch(() => {})

  // 桌面模式：过滤条件变化时重新查询（输入防抖 200ms）
  let timer: ReturnType<typeof setTimeout> | undefined
  watch([kw, risk, status], () => {
    if (!desktop) return
    if (timer) clearTimeout(timer)
    timer = setTimeout(() => load().catch(() => {}), 200)
  })

  const filtered = computed(() => {
    if (desktop) return [...logs.value].sort((a, b) => b.ts - a.ts)
    // mock 模式：原本地过滤逻辑
    const k = kw.value.trim().toLowerCase()
    return logs.value
      .filter((l) => !k || l.command.toLowerCase().includes(k) || l.server.toLowerCase().includes(k) || l.user.toLowerCase().includes(k))
      .filter((l) => !risk.value || l.risk === risk.value)
      .filter((l) => !status.value || l.status === status.value)
      .sort((a, b) => b.ts - a.ts)
  })

  return { logs, kw, risk, status, filtered }
})
