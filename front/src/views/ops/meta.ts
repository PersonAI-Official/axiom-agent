import type { RiskLevel, ExecStatus, ExecStrategy, ServerStatus, BackupChangeType, AlertAnalyzeStatus } from './types'

// 语义色标识，组件内直接引用 --app-* 皮肤变量（随皮肤切换）
export type OpsTone = 'accent' | 'info' | 'warn' | 'danger' | 'ok' | 'faint'

export interface OpsMeta {
  label: string
  tone: OpsTone
  desc?: string
}

// 风险分级元数据（五级：无风险/低/中/高/非常危险）
export const riskMeta: Record<RiskLevel, OpsMeta> = {
    safe: { label: '无风险', tone: 'ok', desc: '纯只读：查询、诊断、状态采集，不修改任何内容' },
    low: { label: '低', tone: 'info', desc: '可回滚的轻微变更：创建普通文件、启动服务等' },
    medium: { label: '中', tone: 'warn', desc: '有限变更：写应用层文件、重载配置、安装更新包等' },
    high: { label: '高', tone: 'danger', desc: '重要变更：删除数据、重启服务、修改系统配置等' },
    critical: { label: '非常危险', tone: 'danger', desc: '不可逆破坏性操作，已被直接拦截' },
}

export const execMeta: Record<ExecStatus, OpsMeta> = {
    success: { label: '成功', tone: 'ok' },
    failed: { label: '失败', tone: 'danger' },
    blocked: { label: '已拦截', tone: 'warn' },
    cancelled: { label: '已取消', tone: 'faint' },
    pending: { label: '执行中', tone: 'info' },
}

// 执行方式元数据（自动执行 / 用户确认执行 / 用户取消执行）
export const execStrategyMeta: Record<ExecStrategy, OpsMeta> = {
    auto: { label: '自动执行', tone: 'info' },
    confirm: { label: '用户确认执行', tone: 'accent' },
    cancel: { label: '用户取消执行', tone: 'faint' },
}

// 告警排查状态元数据（ops_alert.analyze_status）
export const alertStatusMeta: Record<AlertAnalyzeStatus, OpsMeta> = {
    pending: { label: '待排查', tone: 'warn' },
    analyzing: { label: '排查中', tone: 'info' },
    done: { label: '已排查', tone: 'ok' },
    failed: { label: '排查失败', tone: 'danger' },
    skipped: { label: '已跳过', tone: 'faint' },
}

export const serverStatusMeta: Record<ServerStatus, OpsMeta> = {
    online: { label: '在线', tone: 'ok' },
    warning: { label: '告警', tone: 'warn' },
    offline: { label: '离线', tone: 'faint' },
}

// 备份变更类型元数据
export const backupChangeMeta: Record<BackupChangeType, OpsMeta> = {
    added: { label: '新增', tone: 'ok', desc: '远程新建文件，备份保存变更后内容' },
    modified: { label: '修改', tone: 'warn', desc: '覆盖写入，备份保存变更前后内容' },
    deleted: { label: '删除', tone: 'danger', desc: '远程删除文件，备份保存删除前内容' },
}

export function formatTime(ts: number): string {
    const diff = Date.now() - ts
    const min = Math.floor(diff / 60000)
    if (min < 1) return '刚刚'
    if (min < 60) return `${min} 分钟前`
    const h = Math.floor(min / 60)
    if (h < 24) return `${h} 小时前`
    const d = Math.floor(h / 24)
    return `${d} 天前`
}

export function formatFullTime(ts: number): string {
    const d = new Date(ts)
    const p = (n: number) => String(n).padStart(2, '0')
    return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(
        d.getMinutes()
    )}:${p(d.getSeconds())}`
}

/** 容量 MB → 紧凑文本（≥1G 显示 G 保留一位小数去尾零，否则取整显示 M） */
export function formatMbTotal(mb: number): string {
    if (!mb || mb <= 0) return '-'
    if (mb < 1024) return `${Math.round(mb)}M`
    const gb = mb / 1024
    return `${Number.isInteger(gb) ? gb : gb.toFixed(1).replace(/\.0$/, '')}G`
}

/** 优先显示安装的物理内存，未知时使用系统探测总量；两者均无数据为 "-"。 */
export function formatPhysicalMemory(mb?: number, detectedMb?: number): string {
    return formatMbTotal(mb && mb > 0 ? mb : detectedMb ?? 0)
}

/** CPU 核心数 → "2c"；无数据为 "-" */
export function formatCores(cores: number): string {
    return cores > 0 ? `${cores}c` : '-'
}
