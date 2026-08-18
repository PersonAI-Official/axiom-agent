import type { AskUserInfo, ChatMessage, ExecStatus, RiskLevel, SubAgentRef, SubAgentExecution } from '../../types'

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

/** ops_command_finished（仅 execCommand 推送；文件类工具结果由后续 TEXT_MESSAGE 总结承担） */
export interface OpsCommandFinishedPayload {
    executorId: string
    /** completed / failed / cancelled */
    status: string
    output?: string
}

/** agui-event 扁平 payload（AguiEvent #[serde(tag = "type")] camelCase） */
export type AguiPayload = Record<string, unknown>

/** 事件路由索引项 */
export interface MsgRef {
    sessionId: string
    messageId: string
    /** 确认流挂载的工具调用 ID（execCommand/runCommand 合并确认卡时按工具条目路由） */
    toolCallId?: string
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

/**
 * 解析 askUser 工具的 TOOL_CALL_END.result（JSON 字符串）为提问卡片数据。
 * 非 askUser 结果或解析失败返回 undefined；兼容 questions 数组的批量形式（取第一项）。
 * conversationId 取自事件 payload，供 answer_ask_user 恢复上下文（历史回放同样携带）。
 */
export function parseAskUserResult(result: string, conversationId?: string): AskUserInfo | undefined {
    if (!result) return undefined
    try {
        // 后端统一给工具结果加 "[工具名] " 前缀（tool_exec.rs build_tool_execution_request），先剥离再解析
        const parsed = JSON.parse(result.replace(/^\[[^\]]*\]\s*/, '')) as Record<string, unknown>
        if (!parsed || parsed.type !== 'askUser') return undefined
        const first =
            Array.isArray(parsed.questions) && parsed.questions.length
                ? (parsed.questions[0] as Record<string, unknown>)
                : parsed
        const question = typeof first?.question === 'string' ? first.question : ''
        if (!question) return undefined
        const options = Array.isArray(first.options)
            ? (first.options as unknown[]).filter((o): o is string => typeof o === 'string')
            : []
        return {
            question,
            reason: typeof first.reason === 'string' && first.reason ? first.reason : undefined,
            options,
            selectMode: first.selectMode === 'multi' ? 'multi' : 'single',
            conversationId: conversationId || undefined,
            answered: false,
        }
    } catch {
        return undefined
    }
}

/** 子智能体历史分页大小（事件条数，约合 10~20 次子智能体执行） */
export const SUB_AGENT_PAGE_SIZE = 200

/**
 * 从 runCommand 的 result 文本解析后台执行 ID。
 * 兼容中文“执行ID: xxx”与英文 executorId="xxx" 两种格式，
 * 执行 ID 为 UUID（十六进制+连字符），避免把引号、右括号等尾部字符吃进结果。
 */
export function parseExecutorId(text: string): string | undefined {
    const matched = text.match(/执行ID[:：]\s*([0-9a-fA-F-]{8,})/i)
        || text.match(/executorId[:：=]\s*"?\s*([0-9a-fA-F-]{8,})/i)
    return matched?.[1]
}

/** 判断 runCommand 结果是否为“转后台仍在运行”（超时或 asyncRun，result 内含拉取/停止提示语） */
export function detectDetachedRunning(toolName: string, text: string): boolean {
    if (toolName !== 'runCommand') return false
    return /(仍在运行|getCurrentConsoleOutput|stopCurrentCommand|继续拉取|停止执行)/.test(text)
}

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