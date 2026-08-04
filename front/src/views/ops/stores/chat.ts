import { defineStore } from 'pinia'
import { ref, reactive, computed, watch } from 'vue'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import apiList from '@/api/apiList'
import type opsApi from '@/api/moudels/ops'
import type { OpsChatSession } from '@/api/moudels/ops'
import { isMock } from '@/mock'
import type { ChatMessage, ChatSession, ExecStatus, RiskLevel, ToolCallInfo, ChatAttachment, SubAgentRef, SubAgentExecution } from '../types'
import type { ChatUploadFile } from '@/api/moudels/ops'

const $api = apiList as { ops: typeof opsApi }

// ---- 事件 payload 类型（与 src-tauri ops_handlers.rs 推送点一致） ----

/** ops_command_pending（execCommand 携带 executorId，文件类工具不携带） */
interface OpsCommandPendingPayload {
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
interface OpsCommandConfirmedPayload {
    messageId: string
}

/** ops_command_cancelled（含 5 分钟确认超时自动取消） */
interface OpsCommandCancelledPayload {
    messageId: string
    reason?: string
}

/** ops_command_blocked（critical 直接拦截，不经过 pending） */
interface OpsCommandBlockedPayload {
    executorId: string
    command: string
    intent: string
    risk: RiskLevel
    explanation: string
    impact?: string
    message?: string
}

/** ops_command_finished（仅 execCommand 推送；文件类工具结果由后续 TEXT_MESSAGE 总结承担） */
interface OpsCommandFinishedPayload {
    executorId: string
    /** completed / failed / cancelled */
    status: string
    output?: string
}

/** ops_command_risk（风险判定结果，无论是否需要确认都推送） */
interface OpsCommandRiskPayload {
    executorId: string
    command: string
    intent: string
    risk: RiskLevel
    explanation: string
    impact?: string
}

/** ops_command_progress（执行中每 3s 推送的进度输出 / 上传进度） */
interface OpsCommandProgressPayload {
    executorId: string
    output?: string
    bytesUploaded?: number
    totalBytes?: number
    percent?: number
}

/** agui-event 扁平 payload（AguiEvent #[serde(tag = "type")] camelCase） */
type AguiPayload = Record<string, unknown>

/** 事件路由索引项 */
interface MsgRef {
    sessionId: string
    messageId: string
}

function mapExecStatus(status: string): ExecStatus {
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
function formatBytes(bytes: number): string {
    if (bytes < 1024) return `${bytes} B`
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`
    if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`
    return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`
}

/** 后端会话时间（UTC "YYYY-MM-DD HH:MM:SS"）→ 前端 ms */
function parseSessionTime(t?: string): number {
    if (!t) return Date.now()
    const ms = Date.parse(t.replace(' ', 'T') + 'Z')
    return Number.isNaN(ms) ? Date.now() : ms
}

/** 工具调用参数 → 可读 JSON 字符串（渲染用，失败兜底为 String） */
function formatToolArgs(args: unknown): string | undefined {
    if (args === undefined || args === null) return undefined
    if (typeof args === 'string') return args || undefined
    try {
        return JSON.stringify(args, null, 2)
    } catch {
        return String(args)
    }
}

/** 子智能体历史分页大小（事件条数，约合 10~20 次子智能体执行） */
const SUB_AGENT_PAGE_SIZE = 200

/** 子智能体历史事件时间戳 → ms（无有效时间戳时回退 Date.now） */
function subEventTs(p: AguiPayload): number {
    const t = typeof p.timestamp === 'string' ? p.timestamp : ''
    if (t) {
        const ms = Date.parse(t)
        if (!Number.isNaN(ms)) return ms
    }
    return Date.now()
}

function subEventStr(v: unknown): string {
    return typeof v === 'string' ? v : ''
}

/** 按时间戳把子智能体卡片消息插入消息流（保持与主消息的时序交错） */
function insertCardByTs(messages: ChatMessage[], msg: ChatMessage) {
    const idx = messages.findIndex((m) => m.ts > msg.ts)
    if (idx < 0) messages.push(msg)
    else messages.splice(idx, 0, msg)
}

/**
 * 聚合一条子智能体事件到执行卡片（历史回放路径，与 live 路径 handleSubAgentEvent 语义一致）。
 *
 * @param messages     目标消息流（session.messages）
 * @param byInvocation invocationId -> 执行卡片（本页本地聚合，children 按 parentInvocationId 挂载）
 * @param p            AGUI 事件 payload（携带 subAgent）
 */
function applySubAgentEvent(
    messages: ChatMessage[],
    byInvocation: Map<string, SubAgentExecution>,
    p: AguiPayload
) {
    const sub = p.subAgent as SubAgentRef | undefined
    const invocationId = typeof sub?.invocationId === 'string' ? sub.invocationId : ''
    if (!invocationId || !sub) return
    let node = byInvocation.get(invocationId)
    if (!node) {
        // 跨页/重试防御：消息流已有同 invocationId 卡片则复用，避免重复创建
        node = messages.find((m) => m.subAgent?.invocationId === invocationId)?.subAgent
        if (node) {
            byInvocation.set(invocationId, node)
        }
    }
    if (!node) {
        node = {
            subAgentId: subEventStr(sub.subAgentId),
            subAgentName: subEventStr(sub.subAgentName) || invocationId,
            invocationId,
            parentInvocationId:
                typeof sub.parentInvocationId === 'string'
                    ? sub.parentInvocationId
                    : undefined,
            question: '',
            reasoning: '',
            toolCalls: [],
            content: '',
            running: true,
            children: [],
            ts: subEventTs(p),
        }
        byInvocation.set(invocationId, node)
        const parent = node.parentInvocationId
            ? byInvocation.get(node.parentInvocationId)
            : undefined
        if (parent) {
            parent.children.push(node)
        } else {
            insertCardByTs(messages, {
                id: `sub-${invocationId}`,
                role: 'agent',
                content: '',
                subAgent: node,
                ts: node.ts,
            })
        }
    }
    const subType = typeof p.type === 'string' ? p.type : ''
    switch (subType) {
    case 'RUN_STARTED': {
        const input = p.input as { question?: unknown } | undefined
        const q = typeof input?.question === 'string' ? input.question : ''
        if (q) node.question = q
        node.running = true
        break
    }
    case 'REASONING_START':
        node.reasoningStreaming = true
        break
    case 'REASONING_MESSAGE_CHUNK': {
        const delta = subEventStr(p.delta)
        if (delta) {
            node.reasoning = delta.startsWith(node.reasoning)
                ? delta
                : node.reasoning + delta
        }
        node.reasoningStreaming = true
        break
    }
    case 'REASONING_END': {
        node.reasoningStreaming = false
        const c = subEventStr(p.content)
        if (c && !node.reasoning) node.reasoning = c
        break
    }
    case 'TOOL_CALL_START': {
        const toolCallId = subEventStr(p.toolCallId)
        if (!toolCallId || node.toolCalls.some((t) => t.id === toolCallId)) break
        const args = p.toolArgs
        node.toolCalls.push({
            id: toolCallId,
            name: subEventStr(p.toolCallName),
            args,
            argsText: formatToolArgs(args),
            status: 'running',
            ts: subEventTs(p),
        })
        break
    }
    case 'TOOL_CALL_CHUNK': {
        const toolCallId = subEventStr(p.toolCallId)
        const tool = node.toolCalls.find((t) => t.id === toolCallId)
        if (tool) {
            const delta = subEventStr(p.delta)
            if (delta) tool.stream = (tool.stream ?? '') + delta
        }
        break
    }
    case 'TOOL_CALL_END': {
        const toolCallId = subEventStr(p.toolCallId)
        const tool = node.toolCalls.find((t) => t.id === toolCallId)
        if (tool) {
            tool.result = subEventStr(p.result)
            tool.status = p.success === false ? 'failed' : 'success'
        }
        break
    }
    case 'TEXT_MESSAGE_START':
        node.streaming = true
        break
    case 'TEXT_MESSAGE_CHUNK': {
        const delta = subEventStr(p.delta)
        if (delta) {
            node.content = delta.startsWith(node.content) ? delta : node.content + delta
        }
        node.streaming = true
        break
    }
    case 'TEXT_MESSAGE_CONTENT': {
        const c = subEventStr(p.content)
        if (c && !node.content) node.content = c
        node.streaming = true
        break
    }
    case 'TEXT_MESSAGE_END':
        node.streaming = false
        break
    case 'RUN_FINISHED':
        node.running = false
        break
    case 'RUN_ERROR': {
        node.running = false
        const data = p.data as { message?: unknown } | undefined
        node.error = subEventStr(p.message) || subEventStr(data?.message) || '执行失败'
        break
    }
    }
}

/**
 * 回放一页子智能体历史事件：聚合执行卡片并入消息流（按 ts 归位），
 * 并做跨页父子关系校正（父卡片晚于子卡片加载时挂到父卡片 children 下）。
 */
function replaySubAgentPage(session: ChatSession, events: AguiPayload[]) {
    const byInvocation = new Map<string, SubAgentExecution>()
    for (const p of events) {
        if (!p.subAgent) continue
        applySubAgentEvent(session.messages, byInvocation, p)
    }
    // 跨页父子校正：父卡片已就位时，把作为独立消息出现的子卡片挂到其 children 下
    let changed = false
    for (const m of session.messages) {
        const node = m.subAgent
        if (!node?.parentInvocationId) continue
        const parent = session.messages.find(
            (x) => x.subAgent?.invocationId === node.parentInvocationId
        )?.subAgent
        if (parent && !parent.children.includes(node)) {
            parent.children.push(node)
            changed = true
        }
    }
    if (changed) {
        session.messages = session.messages.filter((m) => {
            const node = m.subAgent
            if (!node?.parentInvocationId) return true
            // 父卡片已存在则移除（已挂到 children）；父卡片未加载则保持独立消息
            return !session.messages.some(
                (x) => x.subAgent?.invocationId === node.parentInvocationId
            )
        })
    }
    session.updatedAt = Date.now()
}

function toSession(vo: OpsChatSession): ChatSession {
    return {
        id: vo.id,
        title: vo.title,
        serverIds: vo.serverIds ?? [],
        archived: vo.archived ?? false,
        isFavorite: vo.isFavorite ?? false,
        messages: [],
        updatedAt: parseSessionTime(vo.updateTime ?? vo.createTime),
    }
}

// 对话运维：ops_chat_send 驱动真实后端，AGUI + ops_command_* 事件流渲染
export const useOpsChatStore = defineStore('opsChat', () => {
    const sessions = ref<ChatSession[]>([])
    const currentId = ref('')
    const agentId = ref('')
    const ready = ref(false)
    /** 会话标题检索关键词 */
    const keyword = ref('')
    /** 是否展示已归档会话 */
    const showArchived = ref(false)

    const current = computed(() => {
        // 仅考虑未归档的会话；全部归档时 current 为空，页面展示欢迎页
        const activeSessions = sessions.value.filter((s) => !s.archived)
        return (
            activeSessions.find((s) => s.id === currentId.value) ?? activeSessions[0]
        )
    })

    /** 会话历史列表：归档默认隐藏，关键词按标题过滤，收藏置顶 */
    const visibleSessions = computed(() => {
        const kw = keyword.value.trim().toLowerCase()
        return sessions.value
            .filter((s) => {
                if (!showArchived.value && s.archived) return false
                if (kw && !s.title.toLowerCase().includes(kw)) return false
                return true
            })
            .sort((a, b) => {
                // 收藏置顶
                const fa = a.isFavorite ? 1 : 0
                const fb = b.isFavorite ? 1 : 0
                if (fa !== fb) return fb - fa
                // 其次按更新时间倒序
                return b.updatedAt - a.updatedAt
            })
    })

    let initPromise: Promise<void> | null = null
    let listenersStarted = false
    const unlisteners: UnlistenFn[] = []

    /** 已加载历史消息的会话 ID（避免重复回放覆盖进行中的实时消息） */
    const loadedSessions = new Set<string>()

    /** 最近一次 send 的会话：ops_command_* 事件不带 sessionId，新卡片路由到它 */
    let activeSessionId = ''

    /**
     * 正在等待运行开始的会话：AGUI 事件的 conversationId 是后端每次运行
     * 随机生成的 UUID（非会话 ID），在首个事件到达时绑定到该会话。
     * 告警联动 / 定时巡检的自动运行（agent-auto / agent-cron）不经过 send，
     * 因此不会被误绑到聊天页。
     */
    let expectingSessionId = ''
    /** AGUI conversationId → 会话 ID（RUN 结束时解除绑定） */
    const convToSession = new Map<string, string>()

    /** messageId（确认流）→ 消息 */
    const byConfirmId = new Map<string, MsgRef>()
    /** executorId（后台执行）→ 消息 */
    const byExecutorId = new Map<string, MsgRef>()
    /** toolCallId（AGUI TOOL_CALL_*）-> 消息 */
    const byToolCallId = new Map<string, MsgRef>()
    /** reasoning messageId（AGUI REASONING_*）-> 消息 */
    const byReasoningId = new Map<string, MsgRef>()
    /** 子智能体 invocationId -> 执行节点（子智能体卡片，含嵌套 children） */
    const bySubAgentInvocation = new Map<string, { sessionId: string; node: SubAgentExecution }>()
    /** 最近一次主智能体事件命中的会话：子智能体事件无独立会话绑定，按此路由 */
    let lastRunSessionId = ''
    /** 每个会话最近一条文本消息 id（CHUNK/END 缺 messageId 时兜底） */
    const lastTextMsgId = new Map<string, string>()
    /** 每个会话当前 RUN 的开始时间戳（用于纯思考合并防跨 RUN） */
    const runStartedAt = new Map<string, number>()

    // ---- 高频事件节流 ----

    /** 节流：将高频 chunk 事件合并为单次响应式更新，每帧至多一次 */
    function createThrottledUpdater() {
        let rafId: number | undefined
        let pending: (() => void)[] = []
        return {
            schedule(fn: () => void) {
                pending.push(fn)
                if (rafId === undefined) {
                    rafId = requestAnimationFrame(() => {
                        rafId = undefined
                        const batch = pending
                        pending = []
                        for (const f of batch) f()
                    })
                }
            },
            flush() {
                if (rafId !== undefined) {
                    cancelAnimationFrame(rafId)
                    rafId = undefined
                }
                const batch = pending
                pending = []
                for (const f of batch) f()
            },
        }
    }

    const chunkThrottle = createThrottledUpdater()

    /** 子智能体历史分页状态：sessionId -> 游标（nextSeq 为空=最新一页的起点） */
    interface SubAgentPageState {
        /** 下一页游标（本页最早事件的 sequence_no） */
        nextSeq?: number
        /** 是否还有更早的子智能体事件 */
        hasMore: boolean
        loading: boolean
    }
    const subAgentHistory = new Map<string, SubAgentPageState>()

    let seq = 0
    function uid() {
        return `m-${Date.now()}-${++seq}`
    }

    function findSession(sessionId: string) {
        return sessions.value.find((s) => s.id === sessionId)
    }

    function findMessage(ref_: MsgRef): ChatMessage | undefined {
        return findSession(ref_.sessionId)?.messages.find((m) => m.id === ref_.messageId)
    }

    // ---- agui-event：TEXT_MESSAGE_* upsert + RUN 收尾 ----

    function ensureTextMessage(session: ChatSession, messageId: string): ChatMessage {
        let msg = session.messages.find((m) => m.id === messageId)
        if (!msg) {
            msg = { id: messageId, role: 'agent', content: '', ts: Date.now() }
            session.messages.push(msg)
        }
        lastTextMsgId.set(session.id, messageId)
        session.updatedAt = Date.now()
        return msg
    }

    /**
     * 思考消息：REASONING_* 事件用独立的 messageId 创建 agent 占位，
     * content 留空，思考内容写入 reasoning 字段。TEXT_MESSAGE_START
     * 到来时会尝试把纯思考占位合并到后续文本消息上（见 onAguiEvent）。
     */
    function ensureReasoningMessage(session: ChatSession, messageId: string): ChatMessage {
        let msg = session.messages.find((m) => m.id === messageId)
        if (!msg) {
            msg = {
                id: messageId,
                role: 'agent',
                content: '',
                reasoning: '',
                ts: Date.now(),
            }
            session.messages.push(msg)
        }
        byReasoningId.set(messageId, { sessionId: session.id, messageId })
        session.updatedAt = Date.now()
        return msg
    }

    /**
     * 工具调用宿主消息：复用最近一条 agent 消息（当它已承载工具调用，
     * 或是尚未收到文本的空占位），否则新建。避免把工具卡片塞到已有
     * 文本总结下面，同时让连续多次工具调用聚合到同一条消息。
     */
    function ensureToolHostMessage(session: ChatSession): ChatMessage {
        const last = session.messages[session.messages.length - 1]
        if (last && last.role === 'agent' && (last.toolCalls?.length || !last.content)) {
            session.updatedAt = Date.now()
            return last
        }
        const msg: ChatMessage = { id: uid(), role: 'agent', content: '', ts: Date.now() }
        session.messages.push(msg)
        session.updatedAt = Date.now()
        return msg
    }

    /** RUN 结束兜底：仍未 resolve 的卡片清掉 pending（结果由各自 ops_command_* 事件填充） */
    function settlePending(session: ChatSession) {
        session.messages.forEach((m) => {
            if (m.pending) m.pending = false
            if (m.streaming) m.streaming = false
            if (m.reasoningStreaming) m.reasoningStreaming = false
        })
    }

    /**
     * 事件 → 会话路由：conversationId 是每次运行随机生成的 UUID，
     * 命中已知绑定直接用；未命中且正处于 send 后的等待窗口则绑定到该会话；
     * 无 conversationId（如 stream_chat 兜底的 RUN_ERROR）路由到等待中的会话。
     * 命中后记录 lastRunSessionId，供子智能体事件（独立 conversationId）路由。
     */
    function resolveSession(payload: AguiPayload): ChatSession | undefined {
        const convId = typeof payload.conversationId === 'string' ? payload.conversationId : ''
        let session: ChatSession | undefined
        if (convId) {
            const bound = convToSession.get(convId)
            if (bound) {
                session = findSession(bound)
            } else if (expectingSessionId) {
                const s = findSession(expectingSessionId)
                if (s) {
                    convToSession.set(convId, s.id)
                    session = s
                }
            }
        } else {
            session = expectingSessionId ? findSession(expectingSessionId) : undefined
        }
        if (session) lastRunSessionId = session.id
        return session
    }

    /**
     * 子智能体事件 → 会话路由：子智能体运行携带独立的 conversationId（随机 UUID）
     * 且无独立会话，命中已知绑定直接用；否则路由到最近一次主智能体事件命中的会话。
     */
    function resolveSubAgentSession(payload: AguiPayload): ChatSession | undefined {
        const convId = typeof payload.conversationId === 'string' ? payload.conversationId : ''
        if (convId) {
            const bound = convToSession.get(convId)
            if (bound) return findSession(bound)
        }
        const session = lastRunSessionId ? findSession(lastRunSessionId) : undefined
        if (session && convId) convToSession.set(convId, session.id)
        return session
    }

    // ---- 子智能体执行卡片（AGUI 事件 subAgent 字段路由聚合） ----

    function findSubAgentNode(sessionId: string, invocationId: string): SubAgentExecution | undefined {
        const entry = bySubAgentInvocation.get(invocationId)
        if (entry && entry.sessionId === sessionId) return entry.node
        return undefined
    }

    /**
     * 创建子智能体执行节点：有父级（parentInvocationId）挂到父卡片 children，
     * 否则作为独立消息推入消息流（父级卡片按事件顺序已先出现）。
     */
    function ensureSubAgentNode(session: ChatSession, sub: SubAgentRef): SubAgentExecution {
        const existing = findSubAgentNode(session.id, sub.invocationId)
        if (existing) return existing
        const node: SubAgentExecution = reactive({
            subAgentId: sub.subAgentId,
            subAgentName: sub.subAgentName,
            invocationId: sub.invocationId,
            parentInvocationId: sub.parentInvocationId,
            question: '',
            reasoning: '',
            toolCalls: [],
            content: '',
            running: true,
            children: [],
            ts: Date.now(),
        })
        const parent = sub.parentInvocationId
            ? findSubAgentNode(session.id, sub.parentInvocationId)
            : undefined
        if (parent) {
            parent.children.push(node)
        } else {
            session.messages.push({
                id: `sub-${sub.invocationId}`,
                role: 'agent',
                content: '',
                subAgent: node,
                ts: Date.now(),
            })
        }
        bySubAgentInvocation.set(sub.invocationId, { sessionId: session.id, node })
        session.updatedAt = Date.now()
        return node
    }

    /** 子智能体事件聚合：按 invocationId 更新执行卡片（思考/执行/执行结果/最终回答） */
    function handleSubAgentEvent(session: ChatSession, payload: AguiPayload) {
        const sub = payload.subAgent as SubAgentRef | undefined
        const invocationId = typeof sub?.invocationId === 'string' ? sub.invocationId : ''
        if (!invocationId || !sub) return
        const node = ensureSubAgentNode(session, sub)
        const type = typeof payload.type === 'string' ? payload.type : ''
        switch (type) {
        case 'RUN_STARTED': {
            const input = payload.input as { question?: unknown } | undefined
            const q = typeof input?.question === 'string' ? input.question : ''
            if (q) node.question = q
            node.running = true
            break
        }
        case 'REASONING_START':
            node.reasoningStreaming = true
            break
        case 'REASONING_MESSAGE_CHUNK': {
            const delta = typeof payload.delta === 'string' ? payload.delta : ''
            // 防御：delta 为累计快照时直接替换，避免重复追加
            if (delta) {
                node.reasoning = delta.startsWith(node.reasoning)
                    ? delta
                    : node.reasoning + delta
            }
            node.reasoningStreaming = true
            break
        }
        case 'REASONING_END': {
            node.reasoningStreaming = false
            // END 携带完整 content，CHUNK 缺失时兜底填充
            if (!node.reasoning && typeof payload.content === 'string') {
                node.reasoning = payload.content
            }
            break
        }
        case 'TOOL_CALL_START': {
            const toolCallId = typeof payload.toolCallId === 'string' ? payload.toolCallId : ''
            if (!toolCallId || node.toolCalls.some((t) => t.id === toolCallId)) break
            node.toolCalls.push({
                id: toolCallId,
                name: typeof payload.toolCallName === 'string' ? payload.toolCallName : '',
                args: payload.toolArgs,
                argsText: formatToolArgs(payload.toolArgs),
                status: 'running',
                ts: Date.now(),
            })
            break
        }
        case 'TOOL_CALL_CHUNK': {
            const toolCallId = typeof payload.toolCallId === 'string' ? payload.toolCallId : ''
            const tool = node.toolCalls.find((t) => t.id === toolCallId)
            if (tool) {
                const delta = typeof payload.delta === 'string' ? payload.delta : ''
                if (delta) tool.stream = (tool.stream ?? '') + delta
            }
            break
        }
        case 'TOOL_CALL_END': {
            const toolCallId = typeof payload.toolCallId === 'string' ? payload.toolCallId : ''
            const tool = node.toolCalls.find((t) => t.id === toolCallId)
            if (tool) {
                tool.result = typeof payload.result === 'string' ? payload.result : ''
                tool.status = payload.success === false ? 'failed' : 'success'
            }
            break
        }
        case 'TEXT_MESSAGE_START':
            node.streaming = true
            break
        case 'TEXT_MESSAGE_CHUNK': {
            const delta = typeof payload.delta === 'string' ? payload.delta : ''
            // 防御：delta 为累计快照时直接替换，避免重复追加
            if (delta) {
                node.content = delta.startsWith(node.content) ? delta : node.content + delta
            }
            node.streaming = true
            break
        }
        case 'TEXT_MESSAGE_CONTENT': {
            // 完整内容事件：流式 CHUNK 已累积，仅在内容为空时兜底填充
            if (!node.content && typeof payload.content === 'string') {
                node.content = payload.content
            }
            node.streaming = true
            break
        }
        case 'TEXT_MESSAGE_END':
            node.streaming = false
            break
        case 'RUN_FINISHED': {
            node.running = false
            // 子智能体运行结束，解绑其 conversationId，避免绑定泄漏
            const convId = typeof payload.conversationId === 'string' ? payload.conversationId : ''
            if (convId) convToSession.delete(convId)
            break
        }
        case 'RUN_ERROR': {
            node.running = false
            // 兼容 stream_chat 兜底形状 { type: 'RUN_ERROR', data: { message } }
            const data = payload.data as { message?: unknown } | undefined
            node.error =
                (typeof payload.message === 'string' && payload.message
                    ? payload.message
                    : typeof data?.message === 'string'
                        ? data.message
                        : '') || '执行失败'
            const convId = typeof payload.conversationId === 'string' ? payload.conversationId : ''
            if (convId) convToSession.delete(convId)
            break
        }
        }
    }

    /** RUN 收尾：解绑 conversationId + 清除等待窗口 + 清除子智能体路由 */
    function settleRun(payload: AguiPayload, session: ChatSession) {
        settlePending(session)
        session.isResponding = false
        const convId = typeof payload.conversationId === 'string' ? payload.conversationId : ''
        if (convId) convToSession.delete(convId)
        if (expectingSessionId === session.id) expectingSessionId = ''
        if (lastRunSessionId === session.id) lastRunSessionId = ''
    }

    /**
     * 重放持久化的 AGUI 事件 + ops_command_* 事件，重建会话消息流。
     *
     * 事件来源：event_record 表（CHUNK 类事件落库时已过滤），按 sequence_no 正序处理。
     * - 用户消息：从 RUN_STARTED.input.question 提取（USER_MESSAGE 不作为独立
     *   AGUI 事件持久化，引擎仅把用户问题放入 RUN_STARTED.input）
     * - 助手文本：TEXT_MESSAGE_START/CONTENT/END 合并为单条消息
     * - 思考：REASONING_START/END，纯思考占位在后续文本消息到来时合并（同 live 路径）
     * - 工具调用：TOOL_CALL_START/END 聚合到宿主消息
     * - 命令审查卡：ops_command_risk/progress/pending/confirmed/cancelled/blocked/finished 重建卡片状态
     *
     * 与 onAguiEvent 的区别：不设置 streaming/pending/isResponding 等运行态标志，
     * 所有消息均为终态；不触碰 live 路由表（byToolCallId 等），避免影响进行中的运行。
     */
    function replayHistory(session: ChatSession, events: AguiPayload[]) {
        const messages: ChatMessage[] = []
        const textById = new Map<string, ChatMessage>()
        const reasoningById = new Map<string, ChatMessage>()
        const toolHostById = new Map<string, ChatMessage>()
        const commandByMsgId = new Map<string, ChatMessage>()
        const commandByExecId = new Map<string, ChatMessage>()
        const tsOf = (p: AguiPayload): number => {
            const t = typeof p.timestamp === 'string' ? p.timestamp : ''
            if (t) {
                const ms = Date.parse(t)
                if (!Number.isNaN(ms)) return ms
            }
            return Date.now()
        }
        const strVal = (v: unknown): string => (typeof v === 'string' ? v : '')

        for (const p of events) {
            const vis = typeof p.visibility === 'string' ? p.visibility.toUpperCase() : ''
            if (vis === 'HIDDEN') continue
            const type = typeof p.type === 'string' ? p.type : ''
            // 子智能体事件不随主记录返回（ops_chat_history 已排除），
            // 由 ops_sub_agent_history 分页加载后经 replaySubAgentPage 聚合到执行卡片
            if (p.subAgent) continue
            switch (type) {
            case 'RUN_STARTED': {
                const input = p.input as { question?: unknown } | undefined
                const q = typeof input?.question === 'string' ? input.question : ''
                if (q) {
                    messages.push({ id: uid(), role: 'user', content: q, ts: tsOf(p) })
                }
                break
            }
            case 'REASONING_START': {
                const messageId = strVal(p.messageId) || uid()
                const msg: ChatMessage = {
                    id: messageId,
                    role: 'agent',
                    content: '',
                    reasoning: '',
                    ts: tsOf(p),
                }
                messages.push(msg)
                reasoningById.set(messageId, msg)
                break
            }
            case 'REASONING_END': {
                const messageId = strVal(p.messageId)
                const msg = messageId ? reasoningById.get(messageId) : undefined
                if (msg) {
                    const c = strVal(p.content)
                    if (c) msg.reasoning = c
                }
                break
            }
            case 'TEXT_MESSAGE_START': {
                const messageId = strVal(p.messageId) || uid()
                // 合并纯思考占位：与 live 路径 onAguiEvent 语义一致
                const last = messages[messages.length - 1]
                if (
                    last &&
                    last.role === 'agent' &&
                    last.reasoning &&
                    !last.content &&
                    !last.toolCalls?.length
                ) {
                    textById.set(messageId, last)
                } else {
                    const msg: ChatMessage = { id: messageId, role: 'agent', content: '', ts: tsOf(p) }
                    messages.push(msg)
                    textById.set(messageId, msg)
                }
                break
            }
            case 'TEXT_MESSAGE_CONTENT': {
                const messageId = strVal(p.messageId)
                const msg = messageId ? textById.get(messageId) : undefined
                if (msg) {
                    const c = strVal(p.content)
                    if (c && !msg.content) msg.content = c
                }
                break
            }
            case 'TEXT_MESSAGE_END': {
                const messageId = strVal(p.messageId)
                const msg = messageId ? textById.get(messageId) : undefined
                if (msg) {
                    const c = strVal(p.content)
                    if (c && !msg.content) msg.content = c
                }
                break
            }
            case 'TOOL_CALL_START': {
                const toolCallId = strVal(p.toolCallId)
                if (!toolCallId) break
                // 复用最近一条 agent 消息作为宿主（同 ensureToolHostMessage 语义）
                const last = messages[messages.length - 1]
                let host: ChatMessage
                if (last && last.role === 'agent' && (last.toolCalls?.length || !last.content)) {
                    host = last
                } else {
                    host = { id: uid(), role: 'agent', content: '', ts: tsOf(p) }
                    messages.push(host)
                }
                if (!host.toolCalls) host.toolCalls = []
                const args = p.toolArgs
                host.toolCalls.push({
                    id: toolCallId,
                    name: strVal(p.toolCallName),
                    args,
                    argsText: formatToolArgs(args),
                    status: 'success',
                    ts: tsOf(p),
                })
                toolHostById.set(toolCallId, host)
                break
            }
            case 'TOOL_CALL_END': {
                const toolCallId = strVal(p.toolCallId)
                const host = toolHostById.get(toolCallId)
                const tool = host?.toolCalls?.find((t) => t.id === toolCallId)
                if (tool) {
                    tool.result = strVal(p.result)
                    tool.status = p.success === false ? 'failed' : 'success'
                }
                break
            }
            case 'RUN_ERROR': {
                const data = p.data as { message?: unknown } | undefined
                const errMsg = strVal(p.message) || strVal(data?.message)
                messages.push({
                    id: uid(),
                    role: 'agent',
                    content: errMsg ? `执行失败：${errMsg}` : '执行失败，请稍后重试',
                    ts: tsOf(p),
                })
                break
            }
            case 'ops_command_pending': {
                const messageId = strVal(p.messageId)
                if (!messageId) break
                let msg = commandByMsgId.get(messageId)
                if (!msg) {
                    msg = {
                        id: messageId,
                        role: 'agent',
                        content: `已识别意图：${strVal(p.intent)}，请确认是否执行。`,
                        pending: true,
                        confirmed: false,
                        ts: tsOf(p),
                    }
                    messages.push(msg)
                    commandByMsgId.set(messageId, msg)
                }
                msg.command = {
                    text: strVal(p.command),
                    risk: strVal(p.risk) as RiskLevel,
                    intent: strVal(p.intent),
                    explanation: strVal(p.explanation),
                    impact: strVal(p.impact) || undefined,
                    serverNames: Array.isArray(p.serverNames)
                        ? (p.serverNames as string[])
                        : undefined,
                    messageId,
                    executorId: strVal(p.executorId) || undefined,
                }
                msg.pending = true
                if (msg.command.executorId) {
                    commandByExecId.set(msg.command.executorId, msg)
                }
                break
            }
            case 'ops_command_confirmed': {
                const msg = commandByMsgId.get(strVal(p.messageId))
                if (msg) msg.confirmed = true
                break
            }
            case 'ops_command_cancelled': {
                const msg = commandByMsgId.get(strVal(p.messageId))
                if (msg) {
                    msg.pending = false
                    msg.result = {
                        output: strVal(p.reason) || '已取消，命令未执行',
                        status: 'cancelled',
                    }
                }
                break
            }
            case 'ops_command_blocked': {
                const executorId = strVal(p.executorId)
                if (!executorId) break
                let msg = commandByExecId.get(executorId)
                if (!msg) {
                    msg = {
                        id: `blocked-${executorId}`,
                        role: 'agent',
                        content:
                            strVal(p.message) ||
                            `命令被判定为非常危险，已直接拦截：${strVal(p.explanation)}`,
                        ts: tsOf(p),
                    }
                    messages.push(msg)
                    commandByExecId.set(executorId, msg)
                }
                msg.command = {
                    text: strVal(p.command),
                    risk: strVal(p.risk) as RiskLevel,
                    intent: strVal(p.intent),
                    explanation: strVal(p.explanation),
                    impact: strVal(p.impact) || undefined,
                    executorId,
                }
                msg.pending = false
                msg.result = {
                    output: strVal(p.message) || strVal(p.explanation),
                    status: 'blocked',
                }
                break
            }
            case 'ops_command_finished': {
                const executorId = strVal(p.executorId)
                const msg = commandByExecId.get(executorId)
                if (msg) {
                    msg.pending = false
                    msg.result = {
                        output: strVal(p.output),
                        status: mapExecStatus(strVal(p.status)),
                    }
                }
                break
            }
            case 'ops_command_risk': {
                const executorId = strVal(p.executorId)
                if (!executorId) break
                let msg = commandByExecId.get(executorId)
                if (!msg) {
                    msg = {
                        id: `risk-${executorId}`,
                        role: 'agent',
                        content: `风险判定：${strVal(p.explanation)}`,
                        pending: true,
                        ts: tsOf(p),
                    }
                    messages.push(msg)
                    commandByExecId.set(executorId, msg)
                }
                msg.command = {
                    text: strVal(p.command),
                    risk: strVal(p.risk) as RiskLevel,
                    intent: strVal(p.intent),
                    explanation: strVal(p.explanation),
                    impact: strVal(p.impact) || undefined,
                    executorId,
                }
                break
            }
            case 'ops_command_progress': {
                const executorId = strVal(p.executorId)
                const msg = commandByExecId.get(executorId)
                if (msg) {
                    const output = strVal(p.output)
                    const bytesUploaded = typeof p.bytesUploaded === 'number' ? p.bytesUploaded : undefined
                    const totalBytes = typeof p.totalBytes === 'number' ? p.totalBytes : undefined
                    if (output) {
                        msg.result = { output, status: 'pending' }
                    } else if (bytesUploaded !== undefined && totalBytes !== undefined) {
                        const pct = typeof p.percent === 'number' ? p.percent : (totalBytes > 0 ? Math.round((bytesUploaded / totalBytes) * 100) : 0)
                        msg.result = {
                            output: `上传中 ${pct}% (${formatBytes(bytesUploaded)} / ${formatBytes(totalBytes)})`,
                            status: 'pending',
                        }
                    }
                }
                break
            }
            default:
                // MODEL_RUN_* / RAW / CUSTOM / RUN_FINISHED 等不在运维对话页渲染
                break
            }
        }
        session.messages = messages
    }

    function onAguiEvent(payload: AguiPayload) {
        // 调试：控制台打印收到的 AGUI 事件原始内容
        console.log('[agui-event]', payload)
        const type = typeof payload.type === 'string' ? payload.type : ''
        if (!type) return
        const visibility =
      typeof payload.visibility === 'string' ? payload.visibility.toUpperCase() : ''
        if (visibility === 'HIDDEN') return
        // 子智能体事件：路由到最近主会话并聚合到嵌套执行卡片
        if (payload.subAgent) {
            const subSession = resolveSubAgentSession(payload)
            if (!subSession) return
            handleSubAgentEvent(subSession, payload)
            return
        }
        // 自动排查/定时巡检的运行共用 agui-event 频道：未经过 send 的运行无法路由，忽略
        const session = resolveSession(payload)
        if (!session) return

        switch (type) {
        case 'RUN_STARTED': {
            session.isResponding = true
            runStartedAt.set(session.id, Date.now())
            break
        }
        case 'TEXT_MESSAGE_START': {
            const messageId = typeof payload.messageId === 'string' ? payload.messageId : uid()
            // 若前一条是纯思考占位（有 reasoning、无正文、无工具调用），
            // 且属于当前 RUN（ts 不早于 RUN_STARTED 时间），
            // 将思考内容迁移到即将出现的文本消息上，合并为同一条消息展示。
            const last = session.messages[session.messages.length - 1]
            const runStart = runStartedAt.get(session.id) ?? 0
            if (
                last &&
                last.role === 'agent' &&
                last.reasoning &&
                !last.content &&
                !last.toolCalls?.length &&
                last.ts >= runStart
            ) {
                const reasoning = last.reasoning
                const reasoningStreaming = last.reasoningStreaming
                session.messages.pop()
                byReasoningId.delete(last.id)
                const msg = ensureTextMessage(session, messageId)
                msg.reasoning = reasoning
                msg.reasoningStreaming = reasoningStreaming
                msg.streaming = true
                break
            }
            const msg = ensureTextMessage(session, messageId)
            msg.streaming = true
            break
        }
        case 'TEXT_MESSAGE_CHUNK': {
            const messageId =
          typeof payload.messageId === 'string' && payload.messageId
              ? payload.messageId
              : lastTextMsgId.get(session.id) ?? uid()
            const msg = ensureTextMessage(session, messageId)
            const delta = typeof (payload.delta ?? payload.content) === 'string'
                ? (payload.delta ?? payload.content) as string
                : ''
            if (delta) {
                // 节流合并高频 chunk，避免过度触发 Vue 响应式更新
                chunkThrottle.schedule(() => {
                    // 防御：delta 为累计快照时直接替换，避免重复追加
                    msg.content = delta.startsWith(msg.content) ? delta : msg.content + delta
                })
            }
            msg.streaming = true
            break
        }
        case 'TEXT_MESSAGE_CONTENT': {
            // 完整内容事件：流式 CHUNK 已累积，仅在内容为空时兜底填充
            const messageId =
          typeof payload.messageId === 'string' && payload.messageId
              ? payload.messageId
              : lastTextMsgId.get(session.id) ?? uid()
            const msg = ensureTextMessage(session, messageId)
            if (!msg.content && typeof payload.content === 'string') {
                msg.content = payload.content
            }
            msg.streaming = true
            break
        }
        case 'TEXT_MESSAGE_END': {
            const messageId =
          typeof payload.messageId === 'string' && payload.messageId
              ? payload.messageId
              : lastTextMsgId.get(session.id)
            let msg = messageId
                ? session.messages.find((m) => m.id === messageId)
                : undefined
            // 兜底：找不到消息时回退到最后一条 agent 消息，确保 streaming 标志被清除
            if (!msg) {
                msg = session.messages
                    .slice()
                    .reverse()
                    .find((m) => m.role === 'agent' && m.streaming)
            }
            if (msg) {
                msg.streaming = false
                msg.ts = Date.now()
            }
            break
        }
        case 'RUN_FINISHED':
            settleRun(payload, session)
            break
        case 'RUN_ERROR': {
            settleRun(payload, session)
            // 兼容 stream_chat 兜底形状 { type: 'RUN_ERROR', data: { message } }
            const data = payload.data as { message?: unknown } | undefined
            const errMsg =
          typeof payload.message === 'string' && payload.message
              ? payload.message
              : typeof data?.message === 'string'
                  ? data.message
                  : ''
            session.messages.push({
                id: uid(),
                role: 'agent',
                content: errMsg ? `执行失败：${errMsg}` : '执行失败，请稍后重试',
                ts: Date.now(),
            })
            session.updatedAt = Date.now()
            break
        }
        case 'TOOL_CALL_START': {
            const toolCallId = typeof payload.toolCallId === 'string' ? payload.toolCallId : ''
            if (!toolCallId) break
            // 防御：同一 toolCallId 重复 START 不重复 push
            const existing = byToolCallId.get(toolCallId)
            if (existing) {
                const existMsg = findMessage(existing)
                if (existMsg?.toolCalls?.some((t) => t.id === toolCallId)) break
            }
            const name = typeof payload.toolCallName === 'string' ? payload.toolCallName : ''
            const args = payload.toolArgs
            const msg = ensureToolHostMessage(session)
            if (!msg.toolCalls) msg.toolCalls = []
            const tool: ToolCallInfo = {
                id: toolCallId,
                name,
                args,
                argsText: formatToolArgs(args),
                status: 'running',
                ts: Date.now(),
            }
            msg.toolCalls.push(tool)
            byToolCallId.set(toolCallId, { sessionId: session.id, messageId: msg.id })
            break
        }
        case 'TOOL_CALL_CHUNK': {
            const toolCallId = typeof payload.toolCallId === 'string' ? payload.toolCallId : ''
            const ref_ = byToolCallId.get(toolCallId)
            const msg = ref_ ? findMessage(ref_) : undefined
            const tool = msg?.toolCalls?.find((t) => t.id === toolCallId)
            if (tool) {
                const delta = typeof payload.delta === 'string' ? payload.delta : ''
                if (delta) tool.stream = (tool.stream ?? '') + delta
            }
            break
        }
        case 'TOOL_CALL_END': {
            const toolCallId = typeof payload.toolCallId === 'string' ? payload.toolCallId : ''
            const ref_ = byToolCallId.get(toolCallId)
            const msg = ref_ ? findMessage(ref_) : undefined
            const tool = msg?.toolCalls?.find((t) => t.id === toolCallId)
            if (tool) {
                tool.result = typeof payload.result === 'string' ? payload.result : ''
                tool.status = payload.success === false ? 'failed' : 'success'
            }
            break
        }
        case 'REASONING_START': {
            const messageId = typeof payload.messageId === 'string' ? payload.messageId : uid()
            const msg = ensureReasoningMessage(session, messageId)
            msg.reasoningStreaming = true
            break
        }
        case 'REASONING_MESSAGE_CHUNK': {
            const messageId = typeof payload.messageId === 'string' ? payload.messageId : ''
            const ref_ = byReasoningId.get(messageId)
            const msg = ref_ ? findMessage(ref_) : undefined
            if (msg) {
                const delta = typeof payload.delta === 'string' ? payload.delta : ''
                if (delta) {
                    // 节流合并高频 chunk，避免过度触发 Vue 响应式更新
                    chunkThrottle.schedule(() => {
                        // 防御：delta 为累计快照时直接替换，避免重复追加
                        msg.reasoning = delta.startsWith(msg.reasoning ?? '')
                            ? delta
                            : (msg.reasoning ?? '') + delta
                    })
                }
                msg.reasoningStreaming = true
            }
            break
        }
        case 'REASONING_END': {
            const messageId = typeof payload.messageId === 'string' ? payload.messageId : ''
            const ref_ = byReasoningId.get(messageId)
            const msg = ref_ ? findMessage(ref_) : undefined
            if (msg) {
                msg.reasoningStreaming = false
                // END 携带完整 content，CHUNK 缺失时兜底填充
                if (!msg.reasoning && typeof payload.content === 'string') {
                    msg.reasoning = payload.content
                }
            }
            break
        }
        default:
            // MODEL_RUN_* / RAW / CUSTOM 等不在运维对话页渲染
            break
        }
    }

    // ---- ops_command_*：命令审查卡状态机 ----

    function onCommandPending(p: OpsCommandPendingPayload) {
        const session = findSession(activeSessionId) ?? current.value
        if (!session || !p.messageId) return
        let msg = session.messages.find((m) => m.id === p.messageId)
        if (!msg) {
            msg = {
                id: p.messageId,
                role: 'agent',
                content: `已识别意图：${p.intent}，请确认是否执行。`,
                pending: true,
                confirmed: false,
                ts: Date.now(),
            }
            session.messages.push(msg)
        }
        msg.command = {
            text: p.command,
            risk: p.risk,
            intent: p.intent,
            explanation: p.explanation,
            impact: p.impact,
            serverNames: p.serverNames,
            messageId: p.messageId,
            executorId: p.executorId,
        }
        msg.pending = true
        byConfirmId.set(p.messageId, { sessionId: session.id, messageId: msg.id })
        if (p.executorId) {
            byExecutorId.set(p.executorId, { sessionId: session.id, messageId: msg.id })
        }
        session.updatedAt = Date.now()
    }

    function onCommandConfirmed(p: OpsCommandConfirmedPayload) {
        const ref_ = byConfirmId.get(p.messageId)
        const msg = ref_ ? findMessage(ref_) : undefined
        if (msg) msg.confirmed = true
    }

    function onCommandCancelled(p: OpsCommandCancelledPayload) {
        const ref_ = byConfirmId.get(p.messageId)
        const msg = ref_ ? findMessage(ref_) : undefined
        if (!msg) return
        msg.pending = false
        msg.result = {
            output: p.reason || '已取消，命令未执行',
            status: 'cancelled',
        }
    }

    function onCommandBlocked(p: OpsCommandBlockedPayload) {
        const ref_ = byExecutorId.get(p.executorId)
        const session = ref_ ? findSession(ref_.sessionId) : findSession(activeSessionId) ?? current.value
        if (!session) return
        let msg = ref_ ? findMessage(ref_) : undefined
        if (!msg) {
            msg = {
                id: `blocked-${p.executorId}`,
                role: 'agent',
                content: p.message || `命令被判定为非常危险，已直接拦截：${p.explanation}`,
                ts: Date.now(),
            }
            session.messages.push(msg)
            byExecutorId.set(p.executorId, { sessionId: session.id, messageId: msg.id })
        }
        msg.command = {
            text: p.command,
            risk: p.risk,
            intent: p.intent,
            explanation: p.explanation,
            impact: p.impact,
            executorId: p.executorId,
        }
        msg.pending = false
        msg.result = { output: p.message || p.explanation, status: 'blocked' }
        session.updatedAt = Date.now()
    }

    /** 风险判定结果（无论是否需要确认，都推送此事件以展示风险等级） */
    function onCommandRisk(p: OpsCommandRiskPayload) {
        const ref_ = byExecutorId.get(p.executorId)
        const session = ref_ ? findSession(ref_.sessionId) : findSession(activeSessionId) ?? current.value
        if (!session) return
        let msg = ref_ ? findMessage(ref_) : undefined
        if (!msg) {
            msg = {
                id: `risk-${p.executorId}`,
                role: 'agent',
                content: `风险判定：${p.explanation}`,
                pending: true,
                ts: Date.now(),
            }
            session.messages.push(msg)
            byExecutorId.set(p.executorId, { sessionId: session.id, messageId: msg.id })
        }
        // 写入/更新命令卡片的风险信息（不改变 pending 状态）
        msg.command = {
            text: p.command,
            risk: p.risk,
            intent: p.intent,
            explanation: p.explanation,
            impact: p.impact,
            executorId: p.executorId,
        }
        session.updatedAt = Date.now()
    }

    /** 执行中进度推送（每 3s 刷新输出 / 上传进度） */
    function onCommandProgress(p: OpsCommandProgressPayload) {
        const ref_ = byExecutorId.get(p.executorId)
        const msg = ref_ ? findMessage(ref_) : undefined
        if (!msg) return
        // 防御：结果已是终态时不再被 progress 覆盖
        if (msg.result && msg.result.status !== 'pending') return
        // 保持 pending=true，仅更新输出/进度
        if (typeof p.output === 'string' && p.output) {
            // 脚本执行进度：直接替换为最新快照输出
            msg.result = { output: p.output, status: 'pending' }
        } else if (typeof p.bytesUploaded === 'number' && typeof p.totalBytes === 'number') {
            // 文件上传进度
            const pct = typeof p.percent === 'number' ? p.percent : (p.totalBytes > 0 ? Math.round((p.bytesUploaded / p.totalBytes) * 100) : 0)
            msg.result = {
                output: `上传中 ${pct}% (${formatBytes(p.bytesUploaded)} / ${formatBytes(p.totalBytes)})`,
                status: 'pending',
            }
        }
    }

    async function onCommandFinished(p: OpsCommandFinishedPayload) {
        const ref_ = byExecutorId.get(p.executorId)
        const msg = ref_ ? findMessage(ref_) : undefined
        if (!msg) return
        let output = typeof p.output === 'string' ? p.output : ''
        let exitCode: number | undefined
        if (!output) {
            // finished 事件不带退出码，output 缺失时补拉（同时拿 exitCode）
            try {
                const vo = await $api.ops.getExecOutput(p.executorId)
                output = vo.output
                exitCode = vo.exitCode
            } catch {
            /* 执行记录可能已清理，忽略 */
            }
        }
        if (exitCode === undefined && p.status === 'completed') exitCode = 0
        msg.pending = false
        msg.result = {
            output,
            exitCode,
            duration: Date.now() - msg.ts,
            status: mapExecStatus(p.status),
        }
    }

    // ---- 事件订阅（全局仅一次，按 messageId/executorId/conversationId 路由） ----

    async function ensureListeners() {
        if (listenersStarted || isMock) return
        listenersStarted = true
        unlisteners.push(
            await listen<AguiPayload>('agui-event', (e) => onAguiEvent(e.payload)),
            await listen<OpsCommandPendingPayload>('ops_command_pending', (e) =>
                onCommandPending(e.payload)
            ),
            await listen<OpsCommandConfirmedPayload>('ops_command_confirmed', (e) =>
                onCommandConfirmed(e.payload)
            ),
            await listen<OpsCommandCancelledPayload>('ops_command_cancelled', (e) =>
                onCommandCancelled(e.payload)
            ),
            await listen<OpsCommandBlockedPayload>('ops_command_blocked', (e) =>
                onCommandBlocked(e.payload)
            ),
            await listen<OpsCommandRiskPayload>('ops_command_risk', (e) =>
                onCommandRisk(e.payload)
            ),
            await listen<OpsCommandProgressPayload>('ops_command_progress', (e) =>
                onCommandProgress(e.payload)
            ),
            await listen<OpsCommandFinishedPayload>('ops_command_finished', (e) => {
                void onCommandFinished(e.payload)
            }),
            await listen<{ sessionId: string; title: string }>('ops_session_title_updated', (e) => {
                const { sessionId, title } = e.payload
                const session = findSession(sessionId)
                if (session) session.title = title
            })
        )
    }

    // ---- 会话管理 ----

    /**
     * 加载子智能体历史下一页（游标分页，nextSeq 为上一页最早事件的 sequence_no）。
     * 独立于主记录加载，避免一次性加载过多事件；失败可重试。
     */
    async function loadSubAgentHistoryPage(session: ChatSession) {
        const st = subAgentHistory.get(session.id) ?? { hasMore: true, loading: false }
        if (st.loading || !st.hasMore) return
        st.loading = true
        subAgentHistory.set(session.id, st)
        try {
            const page = await $api.ops.subAgentHistory(session.id, st.nextSeq, SUB_AGENT_PAGE_SIZE)
            const events = (page?.events ?? []) as AguiPayload[]
            if (events.length) replaySubAgentPage(session, events)
            st.hasMore = page?.hasMore ?? false
            st.nextSeq = page?.nextSeq ?? undefined
        } catch (e) {
            // 加载失败保留 hasMore=true，下次触发时重试
            console.warn('[ops-chat] 加载子智能体执行记录失败', session.id, e)
        } finally {
            st.loading = false
            subAgentHistory.set(session.id, st)
        }
    }

    /** 当前会话子智能体历史分页状态（未加载/无更多时返回 null，UI 据此展示加载按钮） */
    const subAgentMore = computed(() => {
        const s = current.value
        if (!s) return null
        return subAgentHistory.get(s.id) ?? null
    })

    /** 加载更早的子智能体执行记录（分页） */
    async function loadMoreSubAgents() {
        const session = current.value
        if (!session) return
        await loadSubAgentHistoryPage(session)
    }

    /**
     * 加载会话历史消息（从 event_record 重放 AGUI 事件）。
     *
     * 仅在首次进入该会话时拉取一次并标记 `loadedSessions`，避免重复回放覆盖
     * 进行中的实时消息；切换会话再切回时保留内存中已有的消息（含刚发送的）。
     * 主记录（ops_chat_history）与子智能体执行记录（ops_sub_agent_history 分页）
     * 分开加载，首屏仅加载子智能体最新一页。
     * mock 模式下无后端事件，跳过。
     */
    async function loadHistory(sessionId: string) {
        if (!sessionId || loadedSessions.has(sessionId) || isMock) return
        loadedSessions.add(sessionId)
        const session = findSession(sessionId)
        if (!session) return
        try {
            const events = await $api.ops.chatHistory(sessionId)
            replayHistory(session, (events ?? []) as AguiPayload[])
        } catch (e) {
            // 拉取失败允许重试：移除标记，下次进入再加载
            loadedSessions.delete(sessionId)
            console.warn('[ops-chat] 加载会话历史失败', sessionId, e)
        }
        // 子智能体执行记录独立分页加载（失败不阻塞主记录，内部已捕获）
        await loadSubAgentHistoryPage(session)
    }

    async function init() {
        if (initPromise) return initPromise
        initPromise = (async () => {
            await ensureListeners()
            const agent = await $api.ops.agentEnsure()
            agentId.value = agent.id
            const list = await $api.ops.chatSessionList()
            sessions.value = list.map(toSession)
            // 默认选中第一个未归档的会话；无未归档会话时留空，由页面展示功能说明
            currentId.value = sessions.value.find((s) => !s.archived)?.id ?? ''
            ready.value = true
            // 回放当前会话历史，避免新进入页面时空白
            const id = currentId.value
            if (id) await loadHistory(id)
        })()
        return initPromise
    }

    async function newSession(serverIds: string[], title: string) {
        await init()
        const vo = await $api.ops.chatSessionCreate(serverIds, title || '新会话')
        const s = toSession(vo)
        sessions.value.unshift(s)
        currentId.value = s.id
        activeSessionId = s.id
        // 新会话无历史，标记已加载避免后续重复拉取
        loadedSessions.add(s.id)
        return s
    }

    async function select(id: string) {
        currentId.value = id
        await loadHistory(id)
    }

    async function removeSession(id: string) {
        await $api.ops.chatSessionDelete(id)
        sessions.value = sessions.value.filter((s) => s.id !== id)
        loadedSessions.delete(id)
        for (const [k, v] of byConfirmId) if (v.sessionId === id) byConfirmId.delete(k)
        for (const [k, v] of byExecutorId) if (v.sessionId === id) byExecutorId.delete(k)
        for (const [k, v] of byToolCallId) if (v.sessionId === id) byToolCallId.delete(k)
        for (const [k, v] of byReasoningId) if (v.sessionId === id) byReasoningId.delete(k)
        for (const [k, v] of bySubAgentInvocation) if (v.sessionId === id) bySubAgentInvocation.delete(k)
        for (const [k, v] of convToSession) if (v === id) convToSession.delete(k)
        lastTextMsgId.delete(id)
        runStartedAt.delete(id)
        subAgentHistory.delete(id)
        if (lastRunSessionId === id) lastRunSessionId = ''
        if (expectingSessionId === id) expectingSessionId = ''
        if (currentId.value === id) {
            currentId.value = sessions.value.find((s) => !s.archived)?.id ?? ''
        }
    }

    /** 双击归档/恢复：归档后若当前会话被隐藏，切到第一个未归档会话 */
    async function toggleArchive(id: string) {
        const session = findSession(id)
        if (!session) return
        const archived = !session.archived
        const vo = await $api.ops.chatSessionArchive(id, archived)
        session.archived = vo.archived ?? archived
        session.updatedAt = parseSessionTime(vo.updateTime ?? vo.createTime)
        if (session.archived && !showArchived.value && currentId.value === id) {
            currentId.value =
                sessions.value.find((s) => !s.archived)?.id ?? ''
        }
    }

    async function bindServers(serverIds: string[]) {
        const session = current.value
        if (!session) return
        const vo = await $api.ops.chatSessionBindServers(session.id, serverIds)
        session.serverIds = vo.serverIds ?? []
    }

    // ---- 搜索 / 收藏 / 导出 ----

    /** 按关键词搜索会话（后端标题模糊匹配 + 收藏置顶），合并结果保留内存消息 */
    async function searchSessions(kw: string) {
        const trimmed = kw.trim()
        let list: OpsChatSession[]
        if (trimmed) {
            list = await $api.ops.chatSessionSearch(trimmed)
        } else {
            list = await $api.ops.chatSessionList()
        }
        // 合并：已存在的会话仅刷新元数据（保留消息），新会话加入列表
        const existingMap = new Map(sessions.value.map((s) => [s.id, s]))
        for (const vo of list) {
            const existing = existingMap.get(vo.id)
            if (existing) {
                existing.title = vo.title
                existing.serverIds = vo.serverIds ?? []
                existing.archived = vo.archived ?? false
                existing.isFavorite = vo.isFavorite ?? false
                existing.updatedAt = parseSessionTime(vo.updateTime ?? vo.createTime)
                existingMap.delete(vo.id)
            } else {
                sessions.value.push(toSession(vo))
            }
        }
        // 关键词为空时（完整列表），移除后端已不存在的会话
        if (!trimmed) {
            const backendIds = new Set(list.map((vo) => vo.id))
            sessions.value = sessions.value.filter((s) => backendIds.has(s.id))
        }
    }

    /** 收藏/取消收藏会话 */
    async function setFavorite(id: string, isFavorite: boolean) {
        await $api.ops.sessionSetFavorite(id, isFavorite)
        const session = findSession(id)
        if (session) session.isFavorite = isFavorite
    }

    /** 导出会话为 Markdown */
    async function exportSession(id: string) {
        return await $api.ops.chatSessionExport(id)
    }

    // 关键词变更时防抖调用后端搜索（空输入恢复完整列表）
    let searchTimer: ReturnType<typeof setTimeout> | null = null
    watch(keyword, (kw) => {
        if (searchTimer) clearTimeout(searchTimer)
        searchTimer = setTimeout(() => {
            void searchSessions(kw)
        }, 300)
    })

    // ---- 对话 ----

    async function send(text: string, files?: ChatUploadFile[], attachments?: ChatAttachment[]) {
        await init()
        const session = current.value
        if (!session) return
        session.messages.push({
            id: uid(),
            role: 'user',
            content: text,
            attachments,
            ts: Date.now(),
        })
        session.updatedAt = Date.now()
        activeSessionId = session.id
        session.isResponding = true
        // 标记等待运行：首个携带随机 conversationId 的 AGUI 事件将绑定到本会话
        expectingSessionId = session.id
        try {
            await $api.ops.chatSend(session.id, text, files)
        } catch (e) {
            if (expectingSessionId === session.id) expectingSessionId = ''
            throw e
        }
    }

    async function confirm(messageId: string) {
        await $api.ops.chatConfirm(messageId)
        const ref_ = byConfirmId.get(messageId)
        const msg = ref_ ? findMessage(ref_) : undefined
        if (msg) msg.confirmed = true
    }

    async function cancel(messageId: string, reason?: string) {
        await $api.ops.chatCancel(messageId, reason)
    }

    /** 停止当前对话运行（双层兜底：后端 emit RUN_FINISHED + 前端主动复位） */
    async function stop() {
        const session = current.value
        if (!session) return
        try {
            await $api.ops.chatStop(session.id)
        } catch {
            /* 停止失败不阻塞前端复位 */
        }
        // 前端主动复位（后端兜底 emit 可能因路由未命中而丢失）
        session.isResponding = false
        session.messages.forEach((m) => {
            if (m.pending && !m.result) {
                m.pending = false
                m.result = { output: '已停止运行', status: 'cancelled' }
            }
            if (m.streaming) m.streaming = false
            if (m.reasoningStreaming) m.reasoningStreaming = false
        })
        if (expectingSessionId === session.id) expectingSessionId = ''
        session.messages.push({
            id: uid(),
            role: 'agent',
            content: '已停止运行',
            ts: Date.now(),
        })
        session.updatedAt = Date.now()
    }

    // 会话历史回放：ops_chat_history 从 event_record 拉取持久化的 AGUI 事件 + ops_command_* 事件，
    // 前端 replayHistory 重放为消息流（用户输入取自 RUN_STARTED.input.question）。
    // ops_command_* 事件在 OpsSharedDeps::emit 中持久化到 event_record，
    // 历史回放可恢复命令审查卡片（pending / confirmed / cancelled / blocked / finished）。

    return {
        sessions,
        currentId,
        current,
        ready,
        keyword,
        showArchived,
        visibleSessions,
        init,
        newSession,
        select,
        send,
        stop,
        confirm,
        cancel,
        removeSession,
        toggleArchive,
        bindServers,
        setFavorite,
        exportSession,
        loadHistory,
        subAgentMore,
        loadMoreSubAgents,
    }
})
