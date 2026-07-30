import { defineStore } from 'pinia'
import { ref, computed } from 'vue'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import apiList from '@/api/apiList'
import type opsApi from '@/api/moudels/ops'
import type { OpsChatSession } from '@/api/moudels/ops'
import { isMock } from '@/mock'
import type { ChatMessage, ChatSession, ExecStatus, RiskLevel } from '../types'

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

/** 后端会话时间（"YYYY-MM-DD HH:MM:SS"）→ 前端 ms */
function parseSessionTime(t?: string): number {
    if (!t) return Date.now()
    const ms = Date.parse(t.replace(' ', 'T'))
    return Number.isNaN(ms) ? Date.now() : ms
}

function toSession(vo: OpsChatSession): ChatSession {
    return {
        id: vo.id,
        title: vo.title,
        serverIds: vo.serverIds ?? [],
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

    const current = computed(
        () => sessions.value.find((s) => s.id === currentId.value) ?? sessions.value[0]
    )

    let initPromise: Promise<void> | null = null
    let listenersStarted = false
    const unlisteners: UnlistenFn[] = []

    /** 最近一次 send 的会话：ops_command_* 事件不带 sessionId，新卡片路由到它 */
    let activeSessionId = ''

    /** messageId（确认流）→ 消息 */
    const byConfirmId = new Map<string, MsgRef>()
    /** executorId（后台执行）→ 消息 */
    const byExecutorId = new Map<string, MsgRef>()
    /** 每个会话最近一条文本消息 id（CHUNK/END 缺 messageId 时兜底） */
    const lastTextMsgId = new Map<string, string>()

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

    /** RUN 结束兜底：仍未 resolve 的卡片清掉 pending（结果由各自 ops_command_* 事件填充） */
    function settlePending(session: ChatSession) {
        session.messages.forEach((m) => {
            if (m.pending) m.pending = false
        })
    }

    function onAguiEvent(payload: AguiPayload) {
        const type = typeof payload.type === 'string' ? payload.type : ''
        if (!type) return
        // 子智能体事件不在运维对话页展示
        if (payload.subAgent) return
        const visibility =
      typeof payload.visibility === 'string' ? payload.visibility.toUpperCase() : ''
        if (visibility === 'HIDDEN') return
        // 自由模式对话共用 agui-event 频道：conversationId 匹配不到运维会话则忽略
        const sessionId = typeof payload.conversationId === 'string' ? payload.conversationId : ''
        const session = findSession(sessionId)
        if (!session) return

        switch (type) {
            case 'TEXT_MESSAGE_START': {
                const messageId = typeof payload.messageId === 'string' ? payload.messageId : uid()
                ensureTextMessage(session, messageId)
                break
            }
            case 'TEXT_MESSAGE_CHUNK': {
                const messageId =
          typeof payload.messageId === 'string' && payload.messageId
              ? payload.messageId
              : lastTextMsgId.get(session.id) ?? uid()
                const msg = ensureTextMessage(session, messageId)
                const delta = payload.delta ?? payload.content
                if (typeof delta === 'string') msg.content += delta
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
                break
            }
            case 'TEXT_MESSAGE_END': {
                const messageId =
          typeof payload.messageId === 'string' && payload.messageId
              ? payload.messageId
              : lastTextMsgId.get(session.id)
                const msg = messageId
                    ? session.messages.find((m) => m.id === messageId)
                    : undefined
                if (msg) msg.ts = Date.now()
                break
            }
            case 'RUN_FINISHED':
                settlePending(session)
                break
            case 'RUN_ERROR': {
                settlePending(session)
                session.messages.push({
                    id: uid(),
                    role: 'agent',
                    content:
              typeof payload.message === 'string' && payload.message
                  ? `执行失败：${payload.message}`
                  : '执行失败，请稍后重试',
                    ts: Date.now(),
                })
                session.updatedAt = Date.now()
                break
            }
            default:
                // TOOL_CALL_* / REASONING_* 等不在运维对话页渲染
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
            await listen<OpsCommandFinishedPayload>('ops_command_finished', (e) => {
                void onCommandFinished(e.payload)
            })
        )
    }

    // ---- 会话管理 ----

    async function init() {
        if (initPromise) return initPromise
        initPromise = (async () => {
            await ensureListeners()
            const agent = await $api.ops.agentEnsure()
            agentId.value = agent.id
            let list = await $api.ops.chatSessionList()
            if (list.length === 0) {
                const created = await $api.ops.chatSessionCreate([], '默认会话')
                list = [created]
            }
            sessions.value = list.map(toSession)
            currentId.value = sessions.value[0]?.id ?? ''
            ready.value = true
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
        return s
    }

    function select(id: string) {
        currentId.value = id
    }

    async function removeSession(id: string) {
        await $api.ops.chatSessionDelete(id)
        sessions.value = sessions.value.filter((s) => s.id !== id)
        for (const [k, v] of byConfirmId) if (v.sessionId === id) byConfirmId.delete(k)
        for (const [k, v] of byExecutorId) if (v.sessionId === id) byExecutorId.delete(k)
        lastTextMsgId.delete(id)
        if (currentId.value === id) {
            currentId.value = sessions.value[0]?.id ?? ''
        }
    }

    async function bindServers(serverIds: string[]) {
        const session = current.value
        if (!session) return
        const vo = await $api.ops.chatSessionBindServers(session.id, serverIds)
        session.serverIds = vo.serverIds ?? []
    }

    // ---- 对话 ----

    async function send(text: string) {
        await init()
        const session = current.value
        if (!session) return
        session.messages.push({
            id: uid(),
            role: 'user',
            content: text,
            ts: Date.now(),
        })
        session.updatedAt = Date.now()
        activeSessionId = session.id
        await $api.ops.chatSend(session.id, text)
    }

    async function confirm(messageId: string) {
        await $api.ops.chatConfirm(messageId)
        const ref_ = byConfirmId.get(messageId)
        const msg = ref_ ? findMessage(ref_) : undefined
        if (msg) msg.confirmed = true
    }

    async function cancel(messageId: string) {
        await $api.ops.chatCancel(messageId)
    }

    // TODO: 会话历史回放——quest 的 event_record 仅持久化 AGUI 文本事件，
    // ops_command_* 确认卡事件不落库，回放会丢失命令卡片；且会话 VO 未暴露
    // workspaceId（get_chat_history_event 必需）。本阶段切换会话仅保留内存消息。

    return {
        sessions,
        currentId,
        current,
        ready,
        init,
        newSession,
        select,
        send,
        confirm,
        cancel,
        removeSession,
        bindServers,
    }
})
