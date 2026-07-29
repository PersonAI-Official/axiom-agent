import type { RiskLevel, ExecStatus, ServerStatus } from "@/types"

interface RiskMeta {
  label: string
  text: string // 文字色
  bg: string // 背景色 class
  border: string
  dot: string
  desc: string
}

// 风险分级元数据
export const riskMeta: Record<RiskLevel, RiskMeta> = {
  readonly: {
    label: "只读",
    text: "text-info",
    bg: "bg-info/10",
    border: "border-info/30",
    dot: "bg-info",
    desc: "仅查询，不改变系统状态",
  },
  low: {
    label: "低风险",
    text: "text-teal",
    bg: "bg-teal/10",
    border: "border-teal/30",
    dot: "bg-teal",
    desc: "可变更操作，影响有限且可回滚",
  },
  high: {
    label: "高风险",
    text: "text-amber",
    bg: "bg-amber/10",
    border: "border-amber/40",
    dot: "bg-amber",
    desc: "破坏性或不可逆操作，需二次确认",
  },
  forbidden: {
    label: "禁止",
    text: "text-danger",
    bg: "bg-danger/10",
    border: "border-danger/40",
    dot: "bg-danger",
    desc: "命中安全黑名单，已被拦截",
  },
}

interface ExecMeta {
  label: string
  text: string
  dot: string
  bg?: string
  border?: string
}

export const execMeta: Record<ExecStatus, ExecMeta> = {
  success: { label: "成功", text: "text-ok", dot: "bg-ok" },
  failed: { label: "失败", text: "text-danger", dot: "bg-danger" },
  blocked: { label: "已拦截", text: "text-amber", dot: "bg-amber" },
  pending: { label: "执行中", text: "text-info", dot: "bg-info" },
}

interface ServerStatusMeta {
  label: string
  text: string
  dot: string
  bg?: string
  border?: string
}

export const serverStatusMeta: Record<ServerStatus, ServerStatusMeta> = {
  online: { label: "在线", text: "text-ok", dot: "bg-ok" },
  warning: { label: "告警", text: "text-amber", dot: "bg-amber" },
  offline: { label: "离线", text: "text-ink-faint", dot: "bg-ink-faint" },
}

export function formatTime(ts: number): string {
  const diff = Date.now() - ts
  const min = Math.floor(diff / 60000)
  if (min < 1) return "刚刚"
  if (min < 60) return `${min} 分钟前`
  const h = Math.floor(min / 60)
  if (h < 24) return `${h} 小时前`
  const d = Math.floor(h / 24)
  return `${d} 天前`
}

export function formatFullTime(ts: number): string {
  const d = new Date(ts)
  const p = (n: number) => String(n).padStart(2, "0")
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(
    d.getMinutes()
  )}:${p(d.getSeconds())}`
}
