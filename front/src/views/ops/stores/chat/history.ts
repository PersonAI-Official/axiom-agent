import type { ChatMessage, ChatSession, RiskLevel } from '../../types'
import type { AguiPayload } from './types'
import { applySubAgentEvent } from './sub_agent'
import { formatToolArgs, formatBytes, mapExecStatus, uid } from './types'

/**
 * 回放一页子智能体历史事件：聚合执行卡片并入消息流（按 ts 归位），
 * 并做跨页父子关系校正（父卡片晚于子卡片加载时挂到父卡片 children 下）。
 */
export function replaySubAgentPage(session: ChatSession, events: AguiPayload[]) {
    const byInvocation = new Map<string, import('../../types').SubAgentExecution>()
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
export function replayHistory(session: ChatSession, events: AguiPayload[]) {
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
            if (last && last.role === 'agent' && (last.toolCalls?.length || !last.content || last.command)) {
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