import type { ChatMessage, ExecStatus, RiskLevel, SubAgentRef, SubAgentExecution } from '../../types'

// ---- 事件 payload 类型（与 src-tauri ops_handlers.rs 推送点一致） ----

/** ops_command_pending（execCommand 携带 executorId，文件类工具不携带） */
export interface OpsCommandPendingPayload {
    messageId: string
    executorId?: string
    serverIds?: string[]
    serverNames?: string[]
    command: string
    intent: string
    risk: RiskLevel
    explanation: string
    impact?: string
}

/** ops_command_confirmed */
export interface OpsCommandConfirmedPayload {
    messageId: string
}

/** ops_command_cancelled（含 5 分钟确认超时自动取消） */
export interface OpsCommandCancelledPayload {
    messageId: string
    reason?: string
}

/** ops_command_blocked（critical 直接拦截，不经过 pending） */
export interface OpsCommandBlockedPayload {
    executorId: string
    command: string
    intent: string
    risk: RiskLevel
    explanation: string
    impact?: string
    message?: string
}

/** ops_command_finished（仅 execCommand 推送；文件类工具结果由后续 TEXT_MESSAGE 总结承担） */
export interface OpsCommandFinishedPayload {
    executorId: string
    /** completed / failed / cancelled */
    status: string
    output?: string
}

/** ops_command_risk（风险判定结果，无论是否需要确认都推送） */
export interface OpsCommandRiskPayload {
    executorId: string
    command: string
    intent: string
    risk: RiskLevel
    explanation: string
    impact?: string
}

/** ops_command_progress（执行中每 3s 推送的进度输出 / 上传进度） */
export interface OpsCommandProgressPayload {
    executorId: string
    output?: string
    bytesUploaded?: number
    totalBytes?: number
    percent?: number
}

/** agui-event 扁平 payload（AguiEvent #[serde(tag = "type")] camelCase） */
export type AguiPayload = Record<string, unknown>

/** 事件路由索引项 */
export interface MsgRef {
    sessionId: string
    messageId: string
}

export function mapExecStatus(status: string): ExecStatus {
    switch (status) {
    case 'completed':
        return 'success'
    case 'failed':
        return 'failed'
    case 'blocked':
        return 'blocked'
    case 'cancelled':
        return 'cancelled'
    default:
        return 'pending'
    }
}

/** 字节数格式化（KB/MB/GB） */
export function formatBytes(bytes: number): string {
    if (bytes < 1024) return `${bytes} B`
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`
    if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`
    return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`
}

/** 后端会话时间（UTC "YYYY-MM-DD HH:MM:SS"）→ 前端 ms */
export function parseSessionTime(t?: string): number {
    if (!t) return Date.now()
    const ms = Date.parse(t.replace(' ', 'T') + 'Z')
    return Number.isNaN(ms) ? Date.now() : ms
}

/** 工具调用参数 → 可读 JSON 字符串（渲染用，失败兜底为 String） */
export function formatToolArgs(args: unknown): string | undefined {
    if (args === undefined || args === null) return undefined
    if (typeof args === 'string') return args || undefined
    try {
        return JSON.stringify(args, null, 2)
    } catch {
        return String(args)
    }
}

/** 子智能体历史分页大小（事件条数，约合 10~20 次子智能体执行） */
export const SUB_AGENT_PAGE_SIZE = 200

/** 子智能体历史事件时间戳 → ms（无有效时间戳时回退 Date.now） */
export function subEventTs(p: AguiPayload): number {
    const t = typeof p.timestamp === 'string' ? p.timestamp : ''
    if (t) {
        const ms = Date.parse(t)
        if (!Number.isNaN(ms)) return ms
    }
    return Date.now()
}

export function subEventStr(v: unknown): string {
    return typeof v === 'string' ? v : ''
}

/** 按时间戳把子智能体卡片消息插入消息流（保持与主消息的时序交错） */
export function insertCardByTs(messages: ChatMessage[], msg: ChatMessage) {
    const idx = messages.findIndex((m) => m.ts > msg.ts)
    if (idx < 0) messages.push(msg)
    else messages.splice(idx, 0, msg)
}

/** 子智能体历史分页状态：sessionId -> 游标（nextSeq 为空=最新一页的起点） */
export interface SubAgentPageState {
    /** 下一页游标（本页最早事件的 sequence_no） */
    nextSeq?: number
    /** 是否还有更早的子智能体事件 */
    hasMore: boolean
    loading: boolean
}

let seq = 0
export function uid() {
    return `m-${Date.now()}-${++seq}`
}