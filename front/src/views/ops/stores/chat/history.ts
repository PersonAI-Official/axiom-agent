import type { ChatMessage, ChatSession, RiskLevel } from '../../types'
import type { AguiPayload, MsgRef } from './types'
import { applySubAgentEvent } from './sub_agent'
import { buildDedupId, captureTokenUsage, findExecSqlHost } from './events'
import { formatToolArgs, mapExecStatus, parseAskUserResult, parseFileDownloadResult, parseExecutorId, parseExecVoExecutorId, parseExecVoStatus, detectDetachedRunning, uid } from './types'
import { stripAnnotatedContent } from '@/utils/chatAnnotations'
import { canonicalToolName } from './toolAlias'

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
 * 回放时回填的 live 状态：让"回放重建的消息"与"迟到的实时重复事件"衔接。
 * 回放本身不设置 streaming/pending/isResponding 等运行态标志，所有消息均为终态，
 * 仅同步幂等与路由信息，避免回放与实时流重叠时产生重复卡片/重复文本。
 */
export interface LiveReplaySync {
    /** 事件幂等去重集合（与 onAguiEvent 共用）：回填后同一事件的实时重复推送被丢弃 */
    seenEvents: Set<string>
    /** toolCallId → 消息路由：回填后迟到的 TOOL_CALL_* 事件可路由到回放重建的条目 */
    byToolCallId: Map<string, MsgRef>
    /** reasoning messageId → 消息路由 */
    byReasoningId: Map<string, MsgRef>
    /** 已封存流式消息（key = `${sessionId}:R|T:${messageId}`）：回放已含完整内容，后续重复 CHUNK 丢弃 */
    sealedChunks: Set<string>
}

/**
 * 重放持久化的 AGUI 事件 + ops_db_command_* 事件，重建会话消息流。
 *
 * 事件来源：event_record 表（CHUNK 类事件落库时已过滤），按 sequence_no 正序处理。
 * - 用户消息：从 RUN_STARTED.input.question 提取；运行中追加发送的用户消息
 *   由 CUSTOM(USER_MESSAGE) 事件落库，回放时同样重建为用户消息
 * - 助手文本：TEXT_MESSAGE_START/CONTENT/END 合并为单条消息
 * - 思考：REASONING_START/END，纯思考占位在后续文本消息到来时合并（同 live 路径）
 * - 工具调用：TOOL_CALL_START/END 聚合到宿主消息
 * - 数据源 SQL 确认卡：ops_db_command_pending/confirmed/cancelled/finished 按 messageId 重建（§10.5）
 * - token 消耗：REASONING_END / MODEL_RUN_FINISHED 恢复 session.tokenUsage，
 *   供对话页显示上下文占用与缓存命中率（同 live 路径 captureTokenUsage）
 *
 * 与 onAguiEvent 的区别：不设置 streaming/pending/isResponding 等运行态标志，
 * 所有消息均为终态；通过 liveSync 回填幂等去重集合与路由表（seenEvents /
 * byToolCallId / byReasoningId / sealedChunks），使回放后迟到的实时重复事件被丢弃。
 */
export function replayHistory(session: ChatSession, events: AguiPayload[], dbConfirmIds?: Set<string>, liveSync?: LiveReplaySync) {
    const messages: ChatMessage[] = []
    const textById = new Map<string, ChatMessage>()
    const reasoningById = new Map<string, ChatMessage>()
    const toolHostById = new Map<string, ChatMessage>()
    const commandByMsgId = new Map<string, { msg: ChatMessage; toolCallId?: string }>()
    const tsOf = (p: AguiPayload): number => {
        const t = typeof p.timestamp === 'string' ? p.timestamp : ''
        if (t) {
            const ms = Date.parse(t)
            if (!Number.isNaN(ms)) return ms
        }
        return Date.now()
    }
    const strVal = (v: unknown): string => (typeof v === 'string' ? v : '')

    // 累计 token 从事件流全量重建：清空后按正序累加，避免与 live 已累计的部分重复计数
    session.tokenTotals = undefined

    for (const p of events) {
        const vis = typeof p.visibility === 'string' ? p.visibility.toUpperCase() : ''
        if (vis === 'HIDDEN') continue
        const type = typeof p.type === 'string' ? p.type : ''
        // 子智能体事件不随主记录返回（ops_chat_history 已排除），
        // 由 ops_sub_agent_history 分页加载后经 replaySubAgentPage 聚合到执行卡片
        if (p.subAgent) continue
        // 回填幂等去重集合：回放后同一事件的实时重复推送（回放与实时流重叠）将被 onAguiEvent 丢弃
        if (liveSync) {
            const dedupId = buildDedupId(type, p)
            if (dedupId) liveSync.seenEvents.add(`${session.id}:${dedupId}`)
        }
        switch (type) {
        case 'RUN_STARTED': {
            const input = p.input as { question?: unknown } | undefined
            const q = typeof input?.question === 'string' ? input.question : ''
            if (q) {
                // 评论随 content 自包含拼接落库，回放时拆解恢复原文与评论元数据
                const { content, annotations } = stripAnnotatedContent(q)
                messages.push({
                    id: uid(),
                    role: 'user',
                    content,
                    annotations: annotations.length ? annotations : undefined,
                    conversationId: strVal(p.conversationId) || undefined,
                    ts: tsOf(p),
                })
            }
            break
        }
        case 'REASONING_START': {
            const messageId = strVal(p.messageId) || uid()
            // 与 live 路径 ensureReasoningMessage 语义一致：优先复用已有同 id 消息，
            // 避免重复 REASONING_START 或与文本消息同 id 时产生重复消息（v-for key 冲突）
            const existing = messages.find((m) => m.id === messageId)
            if (existing) {
                existing.reasoningStartedAt ??= tsOf(p)
                reasoningById.set(messageId, existing)
                liveSync?.byReasoningId.set(messageId, { sessionId: session.id, messageId: existing.id })
                break
            }
            const msg: ChatMessage = {
                id: messageId,
                role: 'agent',
                content: '',
                reasoning: '',
                ts: tsOf(p),
                // 思考开始时间：过程项按时间排序渲染用（同 live 路径 events.ts REASONING_START）
                reasoningStartedAt: tsOf(p),
            }
            messages.push(msg)
            reasoningById.set(messageId, msg)
            liveSync?.byReasoningId.set(messageId, { sessionId: session.id, messageId: msg.id })
            break
        }
        case 'REASONING_END': {
            // 回放 token 消耗（事件按正序处理，最后一次调用覆盖，与 live 路径"最近一次"语义一致）
            captureTokenUsage(p, session, tsOf(p))
            const messageId = strVal(p.messageId)
            const msg = messageId ? reasoningById.get(messageId) : undefined
            if (msg) {
                const c = strVal(p.content)
                if (c) {
                    msg.reasoning = c
                    // 思考已含完整内容，封存：迟到的实时 REASONING_MESSAGE_CHUNK 丢弃，避免重复追加
                    liveSync?.sealedChunks.add(`${session.id}:R:${messageId}`)
                }
            }
            break
        }
        case 'MODEL_RUN_STARTED': {
            // 模型已正常响应：把此前的重试等待提示收尾（与 live 路径口径一致）
            const convId = strVal(p.conversationId) || session.id
            const retryMsg = messages.find((m) => m.id === `${convId}:model-retry`)
            if (retryMsg && !retryMsg.content.includes('已恢复')) {
                retryMsg.content = `${retryMsg.content.replace(/，\d+ 秒后重试…$/, '')}（已恢复，模型已正常响应）`
            }
            // 记录本次模型运行开始时间，供 REASONING_END / MODEL_RUN_FINISHED 计算输出速度（同 live 路径）。
            // 必须写在 break 之前：否则回放时输出速度恒为 undefined（历史会话里看不到 tok/s）
            session.modelRunStartedAt = tsOf(p)
            break
        }
        case 'MODEL_RUN_FINISHED':
            // 不在运维对话页渲染，仅提取 token 消耗（无推理输出的模型不发 REASONING_END，在此兜底）
            captureTokenUsage(p, session, tsOf(p))
            delete session.modelRunStartedAt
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
            // 正文开始时间：过程项按时间排序渲染用（msg.ts 会在 TEXT_MESSAGE_END 被刷新为完成时间）
            msg.contentStartedAt ??= tsOf(p)
            textById.set(messageId, msg)
            break
        }
        case 'TEXT_MESSAGE_CONTENT': {
            const messageId = strVal(p.messageId)
            const msg = messageId ? textById.get(messageId) : undefined
            if (msg) {
                const c = strVal(p.content)
                if (c && !msg.content) msg.content = c
                // 正文已含完整内容，封存：迟到的实时 TEXT_MESSAGE_CHUNK 丢弃，避免重复追加
                if (c) liveSync?.sealedChunks.add(`${session.id}:T:${messageId}`)
            }
            break
        }
        case 'TEXT_MESSAGE_END': {
            const messageId = strVal(p.messageId)
            const msg = messageId ? textById.get(messageId) : undefined
            if (msg) {
                const c = strVal(p.content)
                if (c && !msg.content) msg.content = c
                if (c) liveSync?.sealedChunks.add(`${session.id}:T:${messageId}`)
                // ts 刷新为完成时间（与 live 路径 events.ts TEXT_MESSAGE_END 一致），供回合耗时计算
                msg.ts = tsOf(p)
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
                const existHost = toolHostById.get(toolCallId)
                if (existHost) {
                    liveSync?.byToolCallId.set(toolCallId, { sessionId: session.id, messageId: existHost.id })
                }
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
                name: canonicalToolName(strVal(p.toolCallName)),
                args,
                argsText: formatToolArgs(args),
                status: 'success',
                ts: tsOf(p),
            })
            toolHostById.set(toolCallId, host)
            liveSync?.byToolCallId.set(toolCallId, { sessionId: session.id, messageId: host.id })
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
                // offerFileDownload 工具：result 是文件信息 JSON，解析为下载卡片数据（最终回答下方展示）
                if (tool.name === 'offerFileDownload') {
                    const fileDownload = parseFileDownloadResult(tool.result)
                    if (fileDownload) tool.fileDownload = fileDownload
                }
                // localRunCommand 转后台（超时/asyncRun）：恢复 executorId 与 detached_running，卡片可继续轮询
                if (tool.name === 'localRunCommand') {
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
                // remoteRunCommand：END result 是受理 VO JSON（{executorId,...}），恢复 executorId（与 live 路径一致）
                if (tool.name === 'remoteRunCommand') {
                    const executorId = parseExecVoExecutorId(tool.result)
                    if (executorId) {
                        tool.executorId = executorId
                        // 受理即回执（background=true 或前台超时转后台）：恢复 detached_running，卡片可继续轮询输出
                        if (tool.status !== 'failed' && parseExecVoStatus(tool.result) === 'running') {
                            tool.status = 'detached_running'
                        }
                    }
                }
            }
            break
        }
        case 'CUSTOM': {
            const customName = strVal(p.name)
            const value = p.value as Record<string, unknown> | undefined
            // 运行中追加发送的用户消息落库回放：重建该条用户消息
            // （与 RUN_STARTED.input.question 的用户消息同源，只是发生在同一运行中途）
            if (customName === 'USER_MESSAGE') {
                const q = strVal(value?.question)
                if (q) {
                    // 与 RUN_STARTED 同源：评论自包含块拆解恢复
                    const { content, annotations } = stripAnnotatedContent(q)
                    messages.push({
                        id: uid(),
                        role: 'user',
                        content,
                        annotations: annotations.length ? annotations : undefined,
                        conversationId: strVal(p.conversationId) || undefined,
                        ts: tsOf(p),
                    })
                }
                break
            }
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
                const toolName = canonicalToolName(strVal(value?.toolName))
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
                    liveSync?.byToolCallId.set(toolCallId, { sessionId: session.id, messageId: host.id })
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
            // 模型请求重试等待回放：同一会话复用同一条消息，与 live 路径的稳定 id 一致
            if (customName === 'MODEL_RETRY_WAIT') {
                const attempt = typeof value?.attempt === 'number' ? value.attempt : 0
                const maxAttempts = typeof value?.maxAttempts === 'number' ? value.maxAttempts : 0
                const delaySecs = typeof value?.delaySecs === 'number' ? value.delaySecs : 0
                const reason = strVal(value?.reason)
                const convId = strVal(value?.conversationId) || strVal(p.conversationId) || session.id
                const retryId = `${convId}:model-retry`
                const short = reason.length > 200 ? `${reason.slice(0, 200)}…` : reason
                const text = `模型请求失败（${short}），第 ${attempt}/${maxAttempts} 次自动重试，${delaySecs} 秒后重试…`
                const existing = messages.find((m) => m.id === retryId)
                if (existing) {
                    existing.content = text
                    existing.ts = tsOf(p)
                } else {
                    messages.push({ id: retryId, role: 'agent', content: text, ts: tsOf(p) })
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
            msg.commandStartedAt ??= tsOf(p)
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