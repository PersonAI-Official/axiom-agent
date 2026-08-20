import type { ChatMessage, ChatSession, RiskLevel } from '../../types'
import type { AguiPayload } from './types'
import { applySubAgentEvent } from './sub_agent'
import { captureTokenUsage, findScriptCommandHost, findExecSqlHost } from './events'
import { formatToolArgs, mapExecStatus, parseAskUserResult, parseExecutorId, detectDetachedRunning, uid } from './types'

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
 * - 命令审查卡：ops_command_pending/confirmed/cancelled/finished 重建卡片状态
 * - 数据源 SQL 确认卡：ops_db_command_pending/confirmed/cancelled/finished 按 messageId 重建（§10.5）
 * - token 消耗：REASONING_END / MODEL_RUN_FINISHED 恢复 session.tokenUsage，
 *   供对话页显示上下文占用与缓存命中率（同 live 路径 captureTokenUsage）
 *
 * 与 onAguiEvent 的区别：不设置 streaming/pending/isResponding 等运行态标志，
 * 所有消息均为终态；不触碰 live 路由表（byToolCallId 等），避免影响进行中的运行。
 */
export function replayHistory(session: ChatSession, events: AguiPayload[], dbConfirmIds?: Set<string>) {
    const messages: ChatMessage[] = []
    const textById = new Map<string, ChatMessage>()
    const reasoningById = new Map<string, ChatMessage>()
    const toolHostById = new Map<string, ChatMessage>()
    const commandByMsgId = new Map<string, { msg: ChatMessage; toolCallId?: string }>()
    const commandByExecId = new Map<string, { msg: ChatMessage; toolCallId?: string }>()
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
            // 与 live 路径 ensureReasoningMessage 语义一致：优先复用已有同 id 消息，
            // 避免重复 REASONING_START 或与文本消息同 id 时产生重复消息（v-for key 冲突）
            const existing = messages.find((m) => m.id === messageId)
            if (existing) {
                reasoningById.set(messageId, existing)
                break
            }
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
            // 回放 token 消耗（事件按正序处理，最后一次调用覆盖，与 live 路径"最近一次"语义一致）
            captureTokenUsage(p, session, tsOf(p))
            const messageId = strVal(p.messageId)
            const msg = messageId ? reasoningById.get(messageId) : undefined
            if (msg) {
                const c = strVal(p.content)
                if (c) msg.reasoning = c
            }
            break
        }
        case 'MODEL_RUN_FINISHED':
            // 不在运维对话页渲染，仅提取 token 消耗（无推理输出的模型不发 REASONING_END，在此兜底）
            captureTokenUsage(p, session, tsOf(p))
            break
        case 'TEXT_MESSAGE_START': {
            const messageId = strVal(p.messageId) || uid()
            // 与 live 路径 ensureTextMessage 语义一致：优先按 messageId 命中已有消息。
            // 思考占位可能已被工具调用占用（TOOL_CALL_START 复用最近 agent 消息作宿主），
            // 若此时 TEXT_MESSAGE_START 携带同一 messageId 仍走"新建消息"分支，
            // 会产生两条同 id 消息（重复 id → v-for key 冲突 → Vue 卸载崩溃），因此先按 id 查找。
            let msg = messages.find((m) => m.id === messageId)
            if (!msg) {
                // 合并纯思考占位：与 live 路径 onAguiEvent 语义一致。
                // 注意用 reasoning 属性是否存在判断（占位创建时为 ''）：持久化事件序中
                // REASONING_END 晚于 TEXT_MESSAGE_END，此时思考内容尚未填入，真值判断会漏合并，
                // 导致同一 messageId 拆成两条消息（重复 id，且一个回答出现多个"执行过程"区域）
                const last = messages[messages.length - 1]
                if (
                    last &&
                    last.role === 'agent' &&
                    last.reasoning !== undefined &&
                    !last.content &&
                    !last.toolCalls?.length
                ) {
                    msg = last
                } else {
                    msg = { id: messageId, role: 'agent', content: '', ts: tsOf(p) }
                    messages.push(msg)
                }
            }
            textById.set(messageId, msg)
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
            // 权限确认卡片已按 toolCallId 建好条目（CUSTOM TOOL_PERMISSION_REQUEST 先于执行落库），
            // 确认后的执行事件复用该条目，避免重复卡片
            const existTool = toolHostById.get(toolCallId)?.toolCalls?.find((t) => t.id === toolCallId)
            if (existTool) {
                existTool.status = 'success'
                break
            }
            // 始终复用最近一条 agent 消息作为宿主（同 ensureToolHostMessage 语义），
            // 确保思考、工具调用、中间文本汇聚为同一条消息，避免一个回答出现多个"执行过程"区域
            const last = messages[messages.length - 1]
            let host: ChatMessage
            if (last && last.role === 'agent') {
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
                tool.finishedAt = tsOf(p)
                // askUser 工具：解析提问 JSON 为问答卡片数据（conversationId 供重启后恢复回答）
                if (tool.name === 'askUser') {
                    const askUser = parseAskUserResult(tool.result, strVal(p.conversationId))
                    if (askUser) tool.askUser = askUser
                }
                // runCommand 转后台（超时/asyncRun）：恢复 executorId 与 detached_running，卡片可继续轮询
                if (tool.name === 'runCommand') {
                    const executorId = parseExecutorId(tool.result)
                    if (executorId) tool.executorId = executorId
                    if (
                        tool.status !== 'failed' &&
                        tool.executorId &&
                        detectDetachedRunning(tool.name, tool.result)
                    ) {
                        tool.status = 'detached_running'
                    }
                }
            }
            break
        }
        case 'CUSTOM': {
            const customName = strVal(p.name)
            const value = p.value as Record<string, unknown> | undefined
            // 已答回执落库回放：恢复问答卡片已回答状态（RUN_SUSPENDED 为运行态，回放无意义）
            if (customName === 'ASK_USER_ANSWERED') {
                const toolCallId = strVal(value?.toolCallId)
                const host = toolHostById.get(toolCallId)
                const tool = host?.toolCalls?.find((t) => t.id === toolCallId)
                if (tool?.askUser) {
                    tool.askUser.answered = true
                    tool.askUser.submitted = true
                    tool.askUser.answerText = strVal(value?.answer)
                }
                break
            }
            // 权限确认请求落库回放：重建权限卡片（TOOL_CALL_START 之前的待确认工具仅由此体现）
            if (customName === 'TOOL_PERMISSION_REQUEST') {
                const toolCallId = strVal(value?.toolCallId)
                if (!toolCallId) break
                const toolName = strVal(value?.toolName)
                const args = value?.arguments
                let host = toolHostById.get(toolCallId)
                let tool = host?.toolCalls?.find((t) => t.id === toolCallId)
                if (!tool) {
                    // 始终复用最近一条 agent 消息作为宿主（同 ensureToolHostMessage 语义）
                    const last = messages[messages.length - 1]
                    if (last && last.role === 'agent') {
                        host = last
                    } else {
                        host = { id: uid(), role: 'agent', content: '', ts: tsOf(p) }
                        messages.push(host)
                    }
                    if (!host.toolCalls) host.toolCalls = []
                    tool = {
                        id: toolCallId,
                        name: toolName,
                        args,
                        argsText: formatToolArgs(args),
                        status: 'success',
                        ts: tsOf(p),
                    }
                    host.toolCalls.push(tool)
                    toolHostById.set(toolCallId, host)
                }
                tool.permission = {
                    conversationId: strVal(value?.conversationId) || strVal(p.conversationId),
                    toolName,
                    args,
                    argsText: formatToolArgs(args),
                    decision: 'pending',
                    submitted: false,
                }
                break
            }
            // 确认回执落库回放：恢复权限卡片已确认/已拒绝状态
            if (customName === 'TOOL_PERMISSION_RESOLVED') {
                const toolCallId = strVal(value?.toolCallId)
                const host = toolHostById.get(toolCallId)
                const tool = host?.toolCalls?.find((t) => t.id === toolCallId)
                if (tool?.permission) {
                    const confirmed = value?.confirmed === true
                    tool.permission.decision = confirmed ? 'confirmed' : 'cancelled'
                    tool.permission.submitted = true
                    tool.permission.cancelReason = confirmed
                        ? undefined
                        : strVal(value?.cancelReason) || undefined
                }
                break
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
            // execCommand/runCommand：确认卡合并到具体工具条目（与 live 路径一致），
            // 同批多个脚本工具并行确认时各自独立，避免回放时确认卡与执行卡重复
            const found = findScriptCommandHost(messages, strVal(p.command))
            if (found) {
                found.tool.command = {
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
                found.tool.confirmPending = true
                const entry = { msg: found.msg, toolCallId: found.tool.id }
                commandByMsgId.set(messageId, entry)
                if (found.tool.command.executorId) {
                    commandByExecId.set(found.tool.command.executorId, entry)
                }
                break
            }
            // 非脚本工具（文件变更等）：消息级确认卡（原逻辑）
            let msg = commandByMsgId.get(messageId)?.msg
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
            }
            commandByMsgId.set(messageId, { msg })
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
                commandByExecId.set(msg.command.executorId, { msg })
            }
            break
        }
        case 'ops_command_confirmed': {
            const entry = commandByMsgId.get(strVal(p.messageId))
            if (entry?.toolCallId) {
                const tool = entry.msg.toolCalls?.find((t) => t.id === entry.toolCallId)
                if (tool) tool.confirmPending = false
            } else if (entry?.msg) {
                entry.msg.confirmed = true
            }
            break
        }
        case 'ops_command_cancelled': {
            const entry = commandByMsgId.get(strVal(p.messageId))
            if (entry?.toolCallId) {
                const tool = entry.msg.toolCalls?.find((t) => t.id === entry.toolCallId)
                if (tool) {
                    tool.confirmPending = false
                    tool.confirmResult = {
                        output: strVal(p.reason) || '已取消，命令未执行',
                        status: 'cancelled',
                    }
                }
            } else if (entry?.msg) {
                entry.msg.pending = false
                entry.msg.result = {
                    output: strVal(p.reason) || '已取消，命令未执行',
                    status: 'cancelled',
                }
            }
            break
        }
        case 'ops_command_finished': {
            const entry = commandByExecId.get(strVal(p.executorId))
            if (!entry) break
            const status = mapExecStatus(strVal(p.status))
            if (entry.toolCallId) {
                const tool = entry.msg.toolCalls?.find((t) => t.id === entry.toolCallId)
                if (tool) {
                    tool.confirmPending = false
                    tool.confirmResult = {
                        output: strVal(p.output),
                        status,
                    }
                }
            } else {
                entry.msg.pending = false
                entry.msg.result = {
                    output: strVal(p.output),
                    status,
                }
            }
            break
        }
        // ─── ops_db_command_*：数据源 SQL 确认卡回放（§10.5，按 messageId 路由，无 executorId）───
        case 'ops_db_command_pending': {
            const messageId = strVal(p.messageId)
            if (!messageId) break
            dbConfirmIds?.add(messageId)
            // execSql：确认卡合并到具体工具条目（与 live 路径一致），避免回放时确认卡与执行卡重复
            const foundSql = findExecSqlHost(messages, strVal(p.sql))
            if (foundSql) {
                const dsName = strVal(p.datasourceName)
                foundSql.tool.command = {
                    text: strVal(p.sql),
                    risk: (strVal(p.risk) || 'medium') as RiskLevel,
                    intent: strVal(p.intent) || '执行 SQL',
                    explanation: strVal(p.explanation),
                    serverNames: dsName ? [dsName] : undefined,
                    messageId,
                }
                foundSql.tool.confirmPending = true
                commandByMsgId.set(messageId, { msg: foundSql.msg, toolCallId: foundSql.tool.id })
                break
            }
            // 无 execSql 工具卡片（SQL 控制台手动执行等）：消息级确认卡（原逻辑）
            let msg = commandByMsgId.get(messageId)?.msg
            if (!msg) {
                msg = {
                    id: messageId,
                    role: 'agent',
                    content: `已识别意图：${strVal(p.intent) || '执行 SQL'}，请确认是否执行。`,
                    pending: true,
                    confirmed: false,
                    ts: tsOf(p),
                }
                messages.push(msg)
            }
            commandByMsgId.set(messageId, { msg })
            const dsName = strVal(p.datasourceName)
            msg.command = {
                text: strVal(p.sql),
                risk: (strVal(p.risk) || 'medium') as RiskLevel,
                intent: strVal(p.intent) || '执行 SQL',
                explanation: strVal(p.explanation),
                serverNames: dsName ? [dsName] : undefined,
                messageId,
            }
            msg.pending = true
            break
        }
        case 'ops_db_command_confirmed': {
            const entry = commandByMsgId.get(strVal(p.messageId))
            if (entry?.toolCallId) {
                const tool = entry.msg.toolCalls?.find((t) => t.id === entry.toolCallId)
                if (tool) tool.confirmPending = false
            } else if (entry?.msg) {
                entry.msg.confirmed = true
            }
            break
        }
        case 'ops_db_command_cancelled': {
            const entry = commandByMsgId.get(strVal(p.messageId))
            if (entry?.toolCallId) {
                const tool = entry.msg.toolCalls?.find((t) => t.id === entry.toolCallId)
                if (tool) {
                    tool.confirmPending = false
                    tool.confirmResult = {
                        output: strVal(p.reason) || '已取消，SQL 未执行',
                        status: 'cancelled',
                    }
                }
            } else if (entry?.msg) {
                entry.msg.pending = false
                entry.msg.result = {
                    output: strVal(p.reason) || '已取消，SQL 未执行',
                    status: 'cancelled',
                }
            }
            break
        }
        case 'ops_db_command_finished': {
            const entry = commandByMsgId.get(strVal(p.messageId))
            if (!entry) break
            const rawStatus = strVal(p.status)
            const status = rawStatus === 'success' ? ('success' as const) : mapExecStatus(rawStatus)
            if (entry.toolCallId) {
                const tool = entry.msg.toolCalls?.find((t) => t.id === entry.toolCallId)
                if (tool) {
                    tool.confirmPending = false
                    tool.confirmResult = {
                        output: strVal(p.output),
                        status,
                    }
                }
            } else {
                entry.msg.pending = false
                entry.msg.result = {
                    output: strVal(p.output),
                    status,
                }
            }
            break
        }
        default:
            // MODEL_RUN_STARTED / RAW / RUN_FINISHED 等不在运维对话页渲染
            break
        }
    }
    session.messages = messages
}