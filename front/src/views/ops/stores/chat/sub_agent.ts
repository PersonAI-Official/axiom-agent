import type { ChatMessage, ChatSession, SubAgentRef, SubAgentExecution, ToolCallInfo } from '../../types'
import type { AguiPayload } from './types'
import { formatToolArgs, subEventTs, subEventStr, insertCardByTs, uid } from './types'

/**
 * 聚合一条子智能体事件到执行卡片（历史回放路径，与 live 路径 handleSubAgentEvent 语义一致）。
 *
 * @param messages     目标消息流（session.messages）
 * @param byInvocation invocationId -> 执行卡片（本页本地聚合，children 按 parentInvocationId 挂载）
 * @param p            AGUI 事件 payload（携带 subAgent）
 */
export function applySubAgentEvent(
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
    // 恢复活动：任何非 CUSTOM 事件到达说明挂起已结束（含 RUN_FINISHED/RUN_ERROR 终态）
    if (subType !== 'CUSTOM') node.suspended = false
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
    case 'CUSTOM': {
        // 子智能体挂起（如内部 askUser 等待回答）：标记挂起态，不置完成/异常，恢复事件到来时清除
        if (subEventStr(p.name) === 'RUN_SUSPENDED') node.suspended = true
        break
    }
    }
}

// ---- 子智能体 live 路径（store 内部调用） ----

export interface SubAgentDeps {
    bySubAgentInvocation: Map<string, { sessionId: string; node: SubAgentExecution }>
    byToolCallId: Map<string, { sessionId: string; messageId: string }>
    convToSession: Map<string, string>
    findSession: (id: string) => ChatSession | undefined
    findMessage: (ref: { sessionId: string; messageId: string }) => ChatMessage | undefined
    ensureToolHostMessage: (session: ChatSession) => ChatMessage
    formatToolArgs: (args: unknown) => string | undefined
}

export function findSubAgentNode(
    sessionId: string,
    invocationId: string,
    bySubAgentInvocation: Map<string, { sessionId: string; node: SubAgentExecution }>
): SubAgentExecution | undefined {
    const entry = bySubAgentInvocation.get(invocationId)
    if (entry && entry.sessionId === sessionId) return entry.node
    return undefined
}

/**
 * 创建子智能体执行节点：有父级（parentInvocationId）挂到父卡片 children，
 * 否则作为独立消息推入消息流（父级卡片按事件顺序已先出现）。
 */
export function ensureSubAgentNode(
    session: ChatSession,
    sub: SubAgentRef,
    bySubAgentInvocation: Map<string, { sessionId: string; node: SubAgentExecution }>
): SubAgentExecution {
    const existing = findSubAgentNode(session.id, sub.invocationId, bySubAgentInvocation)
    if (existing) return existing
    const node: SubAgentExecution = {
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
    }
    const parent = sub.parentInvocationId
        ? findSubAgentNode(session.id, sub.parentInvocationId, bySubAgentInvocation)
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
export function handleSubAgentEvent(
    session: ChatSession,
    payload: AguiPayload,
    deps: SubAgentDeps
) {
    const sub = payload.subAgent as SubAgentRef | undefined
    const invocationId = typeof sub?.invocationId === 'string' ? sub.invocationId : ''
    if (!invocationId || !sub) return
    const node = ensureSubAgentNode(session, sub, deps.bySubAgentInvocation)
    // 标记会话已更新，触发视图重渲染（子代理节点深层属性修改依赖会话级更新提示）
    session.updatedAt = Date.now()
    const type = typeof payload.type === 'string' ? payload.type : ''
    // 恢复活动：任何非 CUSTOM 事件到达说明挂起已结束（含 RUN_FINISHED/RUN_ERROR 终态）
    if (type !== 'CUSTOM') node.suspended = false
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
            argsText: deps.formatToolArgs(payload.toolArgs),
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
        if (convId) deps.convToSession.delete(convId)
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
        if (convId) deps.convToSession.delete(convId)
        break
    }
    case 'CUSTOM': {
        // 子智能体挂起（如内部 askUser 等待回答）：标记挂起态，不置完成/异常，恢复事件到来时清除
        const name = typeof payload.name === 'string' ? payload.name : ''
        if (name === 'RUN_SUSPENDED') node.suspended = true
        break
    }
    }
}