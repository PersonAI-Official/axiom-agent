import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import type { ChatMessage, ChatSession, ToolCallInfo } from '../../types'
import type { OpsChatSession } from '@/api/moudels/ops'
import type { OpsCommandPendingPayload, OpsCommandConfirmedPayload, OpsCommandCancelledPayload, OpsCommandBlockedPayload, OpsCommandFinishedPayload, OpsCommandRiskPayload, OpsCommandProgressPayload, AguiPayload, MsgRef } from './types'
import { mapExecStatus, formatToolArgs, formatBytes, uid } from './types'
import type { SubAgentDeps } from './sub_agent'
import { handleSubAgentEvent } from './sub_agent'

/** 事件处理所需依赖（由 store 提供） */
export interface EventHandlerDeps {
    sessions: ChatSession[]
    current: ChatSession | undefined
    activeSessionId: string
    expectingSessionId: string
    lastRunSessionId: string
    listenersStarted: boolean
    isMock: boolean
    // Maps
    byConfirmId: Map<string, MsgRef>
    byExecutorId: Map<string, MsgRef>
    byToolCallId: Map<string, MsgRef>
    byReasoningId: Map<string, MsgRef>
    bySubAgentInvocation: Map<string, { sessionId: string; node: import('../../types').SubAgentExecution }>
    convToSession: Map<string, string>
    lastTextMsgId: Map<string, string>
    runStartedAt: Map<string, number>
    unlisteners: UnlistenFn[]
    // Methods
    findSession: (id: string) => ChatSession | undefined
    findMessage: (ref: MsgRef) => ChatMessage | undefined
    ensureTextMessage: (session: ChatSession, messageId: string) => ChatMessage
    ensureReasoningMessage: (session: ChatSession, messageId: string) => ChatMessage
    ensureToolHostMessage: (session: ChatSession) => ChatMessage
    settlePending: (session: ChatSession) => void
    resolveSession: (payload: AguiPayload) => ChatSession | undefined
    resolveSubAgentSession: (payload: AguiPayload) => ChatSession | undefined
    subAgentDeps: SubAgentDeps
    chunkThrottle: { schedule: (fn: () => void) => void; flush: () => void }
    $api: { ops: {
        getExecOutput: (executorId: string) => Promise<{ output: string; exitCode?: number }>
        // 其他方法
    } }
    /** 更新 activeSessionId */
    setActiveSessionId: (id: string) => void
    setExpectingSessionId: (id: string) => void
    setLastRunSessionId: (id: string) => void
    setListenersStarted: (v: boolean) => void
}

// ---- ops_command_*：命令审查卡状态机 ----

export function onCommandPending(p: OpsCommandPendingPayload, deps: EventHandlerDeps) {
    const session = deps.findSession(deps.activeSessionId) ?? deps.current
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
    deps.byConfirmId.set(p.messageId, { sessionId: session.id, messageId: msg.id })
    if (p.executorId) {
        deps.byExecutorId.set(p.executorId, { sessionId: session.id, messageId: msg.id })
    }
    session.updatedAt = Date.now()
}

export function onCommandConfirmed(p: OpsCommandConfirmedPayload, deps: EventHandlerDeps) {
    const ref_ = deps.byConfirmId.get(p.messageId)
    const msg = ref_ ? deps.findMessage(ref_) : undefined
    if (msg) msg.confirmed = true
}

export function onCommandCancelled(p: OpsCommandCancelledPayload, deps: EventHandlerDeps) {
    const ref_ = deps.byConfirmId.get(p.messageId)
    const msg = ref_ ? deps.findMessage(ref_) : undefined
    if (!msg) return
    msg.pending = false
    msg.result = {
        output: p.reason || '已取消，命令未执行',
        status: 'cancelled',
    }
}

export function onCommandBlocked(p: OpsCommandBlockedPayload, deps: EventHandlerDeps) {
    const ref_ = deps.byExecutorId.get(p.executorId)
    const session = ref_ ? deps.findSession(ref_.sessionId) : deps.findSession(deps.activeSessionId) ?? deps.current
    if (!session) return
    let msg = ref_ ? deps.findMessage(ref_) : undefined
    if (!msg) {
        msg = {
            id: `blocked-${p.executorId}`,
            role: 'agent',
            content: p.message || `命令被判定为非常危险，已直接拦截：${p.explanation}`,
            ts: Date.now(),
        }
        session.messages.push(msg)
        deps.byExecutorId.set(p.executorId, { sessionId: session.id, messageId: msg.id })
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
export function onCommandRisk(p: OpsCommandRiskPayload, deps: EventHandlerDeps) {
    const ref_ = deps.byExecutorId.get(p.executorId)
    const session = ref_ ? deps.findSession(ref_.sessionId) : deps.findSession(deps.activeSessionId) ?? deps.current
    if (!session) return
    let msg = ref_ ? deps.findMessage(ref_) : undefined
    if (!msg) {
        msg = {
            id: `risk-${p.executorId}`,
            role: 'agent',
            content: `风险判定：${p.explanation}`,
            pending: true,
            ts: Date.now(),
        }
        session.messages.push(msg)
        deps.byExecutorId.set(p.executorId, { sessionId: session.id, messageId: msg.id })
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
export function onCommandProgress(p: OpsCommandProgressPayload, deps: EventHandlerDeps) {
    const ref_ = deps.byExecutorId.get(p.executorId)
    const msg = ref_ ? deps.findMessage(ref_) : undefined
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

export async function onCommandFinished(p: OpsCommandFinishedPayload, deps: EventHandlerDeps) {
    const ref_ = deps.byExecutorId.get(p.executorId)
    const msg = ref_ ? deps.findMessage(ref_) : undefined
    if (!msg) return
    let output = typeof p.output === 'string' ? p.output : ''
    let exitCode: number | undefined
    if (!output) {
        // finished 事件不带退出码，output 缺失时补拉（同时拿 exitCode）
        try {
            const vo = await deps.$api.ops.getExecOutput(p.executorId)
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

// ---- agui-event 主处理 ----

export function onAguiEvent(payload: AguiPayload, deps: EventHandlerDeps) {
    // 调试：控制台打印收到的 AGUI 事件原始内容
    console.log('[agui-event]', payload)
    const type = typeof payload.type === 'string' ? payload.type : ''
    if (!type) return
    const visibility =
      typeof payload.visibility === 'string' ? payload.visibility.toUpperCase() : ''
    if (visibility === 'HIDDEN') return
    // 子智能体事件：路由到最近主会话并聚合到嵌套执行卡片
    if (payload.subAgent) {
        const subSession = deps.resolveSubAgentSession(payload)
        if (!subSession) return
        handleSubAgentEvent(subSession, payload, deps.subAgentDeps)
        return
    }
    // 自动排查/定时巡检的运行共用 agui-event 频道：未经过 send 的运行无法路由，忽略
    const session = deps.resolveSession(payload)
    if (!session) return

    switch (type) {
    case 'RUN_STARTED': {
        session.isResponding = true
        deps.runStartedAt.set(session.id, Date.now())
        break
    }
    case 'TEXT_MESSAGE_START': {
        const messageId = typeof payload.messageId === 'string' ? payload.messageId : uid()
        // 先刷新节流队列，确保 REASONING_MESSAGE_CHUNK 的延迟更新已写入
        deps.chunkThrottle.flush()
        // 若前一条是纯思考占位（有 reasoning、无正文、无工具调用），
        // 且属于当前 RUN（ts 不早于 RUN_STARTED 时间），
        // 将思考内容迁移到即将出现的文本消息上，合并为同一条消息展示。
        const last = session.messages[session.messages.length - 1]
        const runStart = deps.runStartedAt.get(session.id) ?? 0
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
            const oldId = last.id
            session.messages.pop()
            deps.byReasoningId.delete(oldId)
            const msg = deps.ensureTextMessage(session, messageId)
            msg.reasoning = reasoning
            msg.reasoningStreaming = reasoningStreaming
            msg.streaming = true
            // 将新消息注册到 byReasoningId，使后续 REASONING_END 能清除 reasoningStreaming
            if (messageId) {
                deps.byReasoningId.set(messageId, { sessionId: session.id, messageId })
            }
            break
        }
        const msg = deps.ensureTextMessage(session, messageId)
        msg.streaming = true
        break
    }
    case 'TEXT_MESSAGE_CHUNK': {
        const messageId =
          typeof payload.messageId === 'string' && payload.messageId
              ? payload.messageId
              : deps.lastTextMsgId.get(session.id) ?? uid()
        const msg = deps.ensureTextMessage(session, messageId)
        const delta = typeof (payload.delta ?? payload.content) === 'string'
            ? (payload.delta ?? payload.content) as string
            : ''
        if (delta) {
            // 节流合并高频 chunk，避免过度触发 Vue 响应式更新
            deps.chunkThrottle.schedule(() => {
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
              : deps.lastTextMsgId.get(session.id) ?? uid()
        const msg = deps.ensureTextMessage(session, messageId)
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
              : deps.lastTextMsgId.get(session.id)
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
        settleRun(payload, session, deps)
        break
    case 'RUN_ERROR': {
        settleRun(payload, session, deps)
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
        const existing = deps.byToolCallId.get(toolCallId)
        if (existing) {
            const existMsg = deps.findMessage(existing)
            if (existMsg?.toolCalls?.some((t) => t.id === toolCallId)) break
        }
        const name = typeof payload.toolCallName === 'string' ? payload.toolCallName : ''
        const args = payload.toolArgs
        const msg = deps.ensureToolHostMessage(session)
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
        deps.byToolCallId.set(toolCallId, { sessionId: session.id, messageId: msg.id })
        break
    }
    case 'TOOL_CALL_CHUNK': {
        const toolCallId = typeof payload.toolCallId === 'string' ? payload.toolCallId : ''
        const ref_ = deps.byToolCallId.get(toolCallId)
        const msg = ref_ ? deps.findMessage(ref_) : undefined
        const tool = msg?.toolCalls?.find((t) => t.id === toolCallId)
        if (tool) {
            const delta = typeof payload.delta === 'string' ? payload.delta : ''
            if (delta) tool.stream = (tool.stream ?? '') + delta
        }
        break
    }
    case 'TOOL_CALL_END': {
        const toolCallId = typeof payload.toolCallId === 'string' ? payload.toolCallId : ''
        const ref_ = deps.byToolCallId.get(toolCallId)
        const msg = ref_ ? deps.findMessage(ref_) : undefined
        const tool = msg?.toolCalls?.find((t) => t.id === toolCallId)
        if (tool) {
            tool.result = typeof payload.result === 'string' ? payload.result : ''
            tool.status = payload.success === false ? 'failed' : 'success'
        }
        break
    }
    case 'REASONING_START': {
        const messageId = typeof payload.messageId === 'string' ? payload.messageId : uid()
        const msg = deps.ensureReasoningMessage(session, messageId)
        msg.reasoningStreaming = true
        break
    }
    case 'REASONING_MESSAGE_CHUNK': {
        const messageId = typeof payload.messageId === 'string' ? payload.messageId : ''
        const ref_ = deps.byReasoningId.get(messageId)
        const msg = ref_ ? deps.findMessage(ref_) : undefined
        if (msg) {
            const delta = typeof payload.delta === 'string' ? payload.delta : ''
            if (delta) {
                // 节流合并高频 chunk，避免过度触发 Vue 响应式更新
                deps.chunkThrottle.schedule(() => {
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
        const ref_ = deps.byReasoningId.get(messageId)
        const msg = ref_ ? deps.findMessage(ref_) : undefined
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

/** RUN 收尾：解绑 conversationId + 清除等待窗口 + 保留 lastRunSessionId 给子代理事件路由 */
function settleRun(payload: AguiPayload, session: ChatSession, deps: EventHandlerDeps) {
    deps.settlePending(session)
    session.isResponding = false
    const convId = typeof payload.conversationId === 'string' ? payload.conversationId : ''
    if (convId) deps.convToSession.delete(convId)
    if (deps.expectingSessionId === session.id) deps.setExpectingSessionId('')
    // 注意：lastRunSessionId 不在此清空——子代理事件可能因 IPC 队列延迟后到达，
    // 它需要 lastRunSessionId 作为首条事件的路由兜底；
    // 子代理自己的 RUN_FINISHED 会清除其 conversationId 绑定；
    // 新一次主 RUN_STARTED 到来时会自然覆盖 lastRunSessionId。
}

// ---- 事件订阅（全局仅一次，按 messageId/executorId/conversationId 路由） ----

export async function ensureListeners(deps: EventHandlerDeps) {
    if (deps.listenersStarted || deps.isMock) return
    deps.setListenersStarted(true)
    deps.unlisteners.push(
        await listen<AguiPayload>('agui-event', (e) => onAguiEvent(e.payload, deps)),
        await listen<OpsCommandPendingPayload>('ops_command_pending', (e) =>
            onCommandPending(e.payload, deps)
        ),
        await listen<OpsCommandConfirmedPayload>('ops_command_confirmed', (e) =>
            onCommandConfirmed(e.payload, deps)
        ),
        await listen<OpsCommandCancelledPayload>('ops_command_cancelled', (e) =>
            onCommandCancelled(e.payload, deps)
        ),
        await listen<OpsCommandBlockedPayload>('ops_command_blocked', (e) =>
            onCommandBlocked(e.payload, deps)
        ),
        await listen<OpsCommandRiskPayload>('ops_command_risk', (e) =>
            onCommandRisk(e.payload, deps)
        ),
        await listen<OpsCommandProgressPayload>('ops_command_progress', (e) =>
            onCommandProgress(e.payload, deps)
        ),
        await listen<OpsCommandFinishedPayload>('ops_command_finished', (e) => {
            void onCommandFinished(e.payload, deps)
        }),
        await listen<{ sessionId: string; title: string }>('ops_session_title_updated', (e) => {
            const { sessionId, title } = e.payload
            const session = deps.findSession(sessionId)
            if (session) session.title = title
        })
    )
}