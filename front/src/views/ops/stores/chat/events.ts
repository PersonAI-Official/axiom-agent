import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import type { ChatMessage, ChatSession, ExecStatus, RiskLevel, ToolCallInfo } from '../../types'
import type { OpsChatSession } from '@/api/moudels/ops'
import type { OpsDbCommandPendingPayload, OpsDbCommandResolvedPayload, OpsDbCommandFinishedPayload } from '@/api/moudels/datasource'
import type { OpsCommandFinishedPayload, AguiPayload, MsgRef } from './types'
import { mapExecStatus, formatToolArgs, parseAskUserResult, parseFileDownloadResult, parseExecutorId, parseExecVoExecutorId, parseExecVoStatus, detectDetachedRunning, parseSessionTime, uid } from './types'
import type { SubAgentDeps } from './sub_agent'
import { handleSubAgentEvent } from './sub_agent'
import type { SessionMetaInput } from './session'
import { canonicalToolName } from './toolAlias'

/** `ops_quest_created` 事件载荷（后端后台/渠道新建会话时推送；`sessionKind`/`active` 为 task-72 新增可选字段） */
export interface QuestCreatedPayload {
    questId?: unknown
    title?: unknown
    questType?: unknown
    serverIds?: unknown
    datasourceIds?: unknown
    createTime?: unknown
    sessionKind?: unknown
    active?: unknown
}

/** `ops_session_title_updated` 事件载荷（标题变更：自动生成标题 / 渠道 `/新会话` 把旧代际改历史名） */
export interface SessionTitleUpdatedPayload {
    sessionId?: unknown
    title?: unknown
}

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
    /** 数据源 SQL 确认流的 messageId 集合：confirm/cancel 据此路由到 datasource_sql_confirm/cancel */
    dbConfirmIds: Set<string>
    byExecutorId: Map<string, MsgRef>
    byToolCallId: Map<string, MsgRef>
    byReasoningId: Map<string, MsgRef>
    bySubAgentInvocation: Map<string, { sessionId: string; node: import('../../types').SubAgentExecution }>
    convToSession: Map<string, string>
    lastTextMsgId: Map<string, string>
    runStartedAt: Map<string, number>
    unlisteners: UnlistenFn[]
    /** 事件幂等去重：key = `${sessionId}:${type}:${id}`，避免同一事件重复推送导致消息重复 */
    seenEvents: Set<string>
    /**
     * 已封存的流式消息：key = `${sessionId}:R|T:${messageId}`。
     * 历史回放已重建完整思考/正文（或 live 已收到对应 END）后，迟到的重复
     * CHUNK 直接丢弃，避免在回放文本后重复追加（回放与实时流重叠场景）。
     */
    sealedChunks: Set<string>
    /**
     * 登记会话元信息（`sessionKind`/`active`）：`ops_quest_created` 新建行时透传后端字段，
     * 让「渠道」页签归属与「激活中」标识**无需刷新**即正确（字段缺失时 store 侧按 id 前缀降级）。
     */
    recordSessionMeta: (list: SessionMetaInput[]) => void
    /**
     * 请求一次**去抖合并**的会话列表增量刷新（外部改了会话表却无本地动作时对账：
     * 渠道 `/新会话`、渠道首条入站、后端异步建会话、标题事件指向未知会话等）。
     */
    scheduleSessionRefresh: (reason: string) => void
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

// ---- ops_command_finished：remoteRunCommand 终态结果（按 executorId 路由） ----

/** 从工具调用参数中提取 SQL 文本（execSql 用 sql；args 可能是对象或 JSON 字符串） */
export function toolSqlText(tool: ToolCallInfo): string {
    const a = tool.args
    if (!a) return ''
    let obj: unknown = a
    if (typeof a === 'string') {
        try {
            obj = JSON.parse(a)
        } catch {
            return ''
        }
    }
    if (!obj || typeof obj !== 'object') return ''
    const sql = (obj as Record<string, unknown>).sql
    return typeof sql === 'string' ? sql.trim() : ''
}

/**
 * 在消息列表中查找承载 execSql 工具卡片且 SQL 文本匹配的工具条目：
 * 供 ops_db_command_pending 将确认卡合并到具体工具条目（与执行卡片合并展示，
 * 避免同一条 SQL 同时出现确认卡与工具卡两张卡片）。找不到时（SQL 控制台手动执行等
 * 无 execSql 工具卡片的确认流）返回 undefined，由调用方沿用消息级旧逻辑。
 */
export function findExecSqlHost(
    messages: ChatMessage[],
    sql: string
): { msg: ChatMessage; tool: ToolCallInfo } | undefined {
    const pendingSql = (sql ?? '').trim()
    if (!pendingSql) return undefined
    for (let i = messages.length - 1; i >= 0; i--) {
        const m = messages[i]
        const tool = m.toolCalls?.find(
            (t) => t.name === 'execSql' && !t.confirmResult && toolSqlText(t) === pendingSql
        )
        if (tool) return { msg: m, tool }
    }
    return undefined
}

/** 按路由索引定位确认流挂载的工具条目（ref.toolCallId 缺失时返回 undefined） */
function toolByRef(msg: ChatMessage | undefined, ref: MsgRef | undefined): ToolCallInfo | undefined {
    if (!msg || !ref?.toolCallId) return undefined
    return msg.toolCalls?.find((t) => t.id === ref.toolCallId)
}

export async function onCommandFinished(p: OpsCommandFinishedPayload, deps: EventHandlerDeps) {
    const ref_ = deps.byExecutorId.get(p.executorId)
    const msg = ref_ ? deps.findMessage(ref_) : undefined
    const tool = toolByRef(msg, ref_)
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
    if (tool) {
        tool.confirmPending = false
        tool.confirmResult = {
            output,
            exitCode,
            duration: Date.now() - tool.ts,
            status: mapExecStatus(p.status),
        }
        return
    }
    if (!msg) return
    msg.pending = false
    msg.result = {
        output,
        exitCode,
        duration: Date.now() - msg.ts,
        status: mapExecStatus(p.status),
    }
}

// ---- ops_db_command_*：数据源 SQL 确认卡（§10.5，复用消息级命令卡，按 messageId 路由） ----

export function onDbCommandPending(p: OpsDbCommandPendingPayload, deps: EventHandlerDeps) {
    const session = deps.findSession(deps.activeSessionId) ?? deps.current
    if (!session || !p.messageId) return
    // execSql：确认卡合并到具体工具条目（与执行卡片合并展示，避免同一 SQL 两张卡片），
    // 同批多个 SQL 工具并行确认时各自独立，互不影响
    const found = findExecSqlHost(session.messages, p.sql)
    if (found) {
        found.tool.command = {
            text: p.sql,
            risk: (p.risk || 'medium') as RiskLevel,
            intent: p.intent || '执行 SQL',
            explanation: p.explanation || '',
            serverNames: p.datasourceName ? [p.datasourceName] : undefined,
            messageId: p.messageId,
        }
        found.tool.confirmPending = true
        deps.byConfirmId.set(p.messageId, {
            sessionId: session.id,
            messageId: found.msg.id,
            toolCallId: found.tool.id,
        })
        deps.dbConfirmIds.add(p.messageId)
        session.updatedAt = Date.now()
        return
    }
    // 无 execSql 工具卡片（SQL 控制台手动执行等）：消息级确认卡（原逻辑）
    let msg = session.messages.find((m) => m.id === p.messageId)
    if (!msg) {
        msg = {
            id: p.messageId,
            role: 'agent',
            content: `已识别意图：${p.intent || '执行 SQL'}，请确认是否执行。`,
            pending: true,
            confirmed: false,
            ts: Date.now(),
        }
        session.messages.push(msg)
    }
    msg.command = {
        text: p.sql,
        risk: (p.risk || 'medium') as RiskLevel,
        intent: p.intent || '执行 SQL',
        explanation: p.explanation || '',
        serverNames: p.datasourceName ? [p.datasourceName] : undefined,
        messageId: p.messageId,
    }
    msg.commandStartedAt ??= Date.now()
    msg.pending = true
    deps.byConfirmId.set(p.messageId, { sessionId: session.id, messageId: msg.id })
    deps.dbConfirmIds.add(p.messageId)
    session.updatedAt = Date.now()
}

export function onDbCommandConfirmed(p: OpsDbCommandResolvedPayload, deps: EventHandlerDeps) {
    const ref_ = deps.byConfirmId.get(p.messageId)
    const msg = ref_ ? deps.findMessage(ref_) : undefined
    const tool = toolByRef(msg, ref_)
    if (tool) {
        tool.confirmPending = false
        return
    }
    if (msg) msg.confirmed = true
}

export function onDbCommandCancelled(p: OpsDbCommandResolvedPayload, deps: EventHandlerDeps) {
    const ref_ = deps.byConfirmId.get(p.messageId)
    const msg = ref_ ? deps.findMessage(ref_) : undefined
    const tool = toolByRef(msg, ref_)
    if (tool) {
        tool.confirmPending = false
        tool.confirmResult = {
            output: p.reason || '已取消，SQL 未执行',
            status: 'cancelled',
        }
        return
    }
    if (!msg) return
    msg.pending = false
    msg.result = {
        output: p.reason || '已取消，SQL 未执行',
        status: 'cancelled',
    }
}

/** db 终态状态映射：success 直传，其余沿用 mapExecStatus */
function mapDbExecStatus(status: string): ExecStatus {
    return status === 'success' ? 'success' : mapExecStatus(status)
}

export function onDbCommandFinished(p: OpsDbCommandFinishedPayload, deps: EventHandlerDeps) {
    const ref_ = deps.byConfirmId.get(p.messageId)
    const msg = ref_ ? deps.findMessage(ref_) : undefined
    const tool = toolByRef(msg, ref_)
    if (tool) {
        tool.confirmPending = false
        tool.confirmResult = {
            output: p.output || '',
            duration: p.duration,
            status: mapDbExecStatus(p.status),
        }
        return
    }
    if (!msg) return
    msg.pending = false
    msg.result = {
        output: p.output || '',
        duration: p.duration,
        status: mapDbExecStatus(p.status),
    }
}

// ---- agui-event 主处理 ----

/**
 * 后端**新建**会话时实时插入会话列表，并补一次增量刷新。
 *
 * 触发方有两类：
 * - 桌面侧后台自动 quest（告警分析处理/定时巡检等，`drive_ops_chat` 推送）；
 * - 渠道侧新建代际（`/新会话` 或首条入站，task-72 起 `ensure_channel_session` 也会推本事件）。
 *
 * `sessionKind`/`active` 为可选字段：有则透传（渠道会话**不刷新就带「激活中」**），
 * 缺失时由 store 侧按 id 前缀 `channel-` 降级推断（向后兼容旧后端），随后的一致性刷新再补齐。
 * 新会话不标记 loadedSessions，用户点击进入时由 loadHistory 重放历史事件。
 */
export function onQuestCreated(p: QuestCreatedPayload, deps: EventHandlerDeps) {
    const id = typeof p.questId === 'string' && p.questId ? p.questId : ''
    if (!id || deps.findSession(id)) return
    deps.sessions.push({
        id,
        title: typeof p.title === 'string' && p.title ? p.title : '自动任务',
        questType: typeof p.questType === 'string' && p.questType ? p.questType : undefined,
        serverIds: Array.isArray(p.serverIds)
            ? p.serverIds.filter((s): s is string => typeof s === 'string')
            : [],
        datasourceIds: Array.isArray(p.datasourceIds)
            ? p.datasourceIds.filter((s): s is string => typeof s === 'string')
            : [],
        archived: false,
        messages: [],
        updatedAt: parseSessionTime(
            typeof p.createTime === 'string' ? p.createTime : undefined
        ),
    })
    // 后端口径优先：透传新字段。`sessionKind` 缺失则留 undefined（由 store 按 id 前缀降级推断）；
    // `active` 缺失则视为 false —— 本函数只对新插入的行调用（已有会话在上面就 return 了），
    // 因此不存在"覆盖掉已知 active=true"的情况，随后的一致性刷新会用后端字段补齐。
    const kind = p.sessionKind
    deps.recordSessionMeta([{
        id,
        sessionKind: kind === 'channel' || kind === 'inspection' || kind === 'normal' ? kind : undefined,
        active: p.active === true,
    }])
    // 再对账一次完整列表：补齐事件没带的字段（如渠道新代际的 active 计算、旧代际的历史名）
    deps.scheduleSessionRefresh('quest-created:' + id)
}

/**
 * 会话标题变更（后端自动生成标题 / 渠道 `/新会话` 把旧代际改名为「（历史 …）」）：
 * 已知会话就地改标题；**本地还没有这条会话**时（渠道外部新建先于列表刷新）触发增量刷新补齐。
 */
export function onSessionTitleUpdated(p: SessionTitleUpdatedPayload, deps: EventHandlerDeps) {
    const id = typeof p.sessionId === 'string' ? p.sessionId : ''
    const title = typeof p.title === 'string' ? p.title : ''
    if (!id || !title) return
    const session = deps.findSession(id)
    if (session) {
        session.title = title
        return
    }
    deps.scheduleSessionRefresh('title-updated:' + id)
}

/** 事件携带的时间戳（ISO 字符串）转毫秒，缺失/非法时回退为当前时间 */
function eventTs(payload: AguiPayload): number {
    const t = typeof payload.timestamp === 'string' ? payload.timestamp : ''
    if (t) {
        const ms = Date.parse(t)
        if (!Number.isNaN(ms)) return ms
    }
    return Date.now()
}

/** 从事件 payload 提取 token 消耗并记录到会话（REASONING_END 顶层字段 / MODEL_RUN_FINISHED result 内）
 *
 * `ts` 必须传**事件时间戳**（与服务端 MODEL_RUN_STARTED 同一时钟口径，见 eventTs）。混用本地接收时间
 * 会把客户端时钟偏差与 IPC 送达延迟算进分母，导致输出速度偏大/偏小甚至丢失，故不提供默认值。
 */
export function captureTokenUsage(payload: AguiPayload, session: ChatSession, ts: number) {
    const result = payload.result as Record<string, unknown> | undefined
    const inputToken = payload.inputToken ?? result?.inputToken
    if (typeof inputToken !== 'number' || inputToken <= 0) return
    const outputToken = payload.outputToken ?? result?.outputToken
    const cachedInputToken = payload.cachedInputToken ?? result?.cachedInputToken
    const model = payload.model ?? result?.model
    // 输出速度 = 输出 token 数 / 本次模型运行耗时（MODEL_RUN_STARTED -> 当前事件）
    const startedAt = session.modelRunStartedAt
    const durationMs =
        typeof startedAt === 'number' && ts > startedAt ? ts - startedAt : undefined
    const outputSpeed =
        typeof outputToken === 'number' && outputToken > 0 && durationMs !== undefined
            ? outputToken / (durationMs / 1000)
            : undefined
    session.tokenUsage = {
        inputToken,
        outputToken: typeof outputToken === 'number' ? outputToken : undefined,
        cachedInputToken: typeof cachedInputToken === 'number' ? cachedInputToken : undefined,
        model: typeof model === 'string' && model ? model : undefined,
        outputSpeed,
        durationMs,
        ts,
    }
    // 累计口径：一次模型调用可能同时产生 REASONING_END（顶层 token 字段）与
    // MODEL_RUN_FINISHED（result 内 token 字段），二者是同一调用的重复上报；
    // 只按 MODEL_RUN_FINISHED 累加，避免思考模型把同一次调用计两次。
    if (payload.type === 'MODEL_RUN_FINISHED') {
        const totals = session.tokenTotals ?? { inputToken: 0 }
        session.tokenTotals = {
            inputToken: totals.inputToken + inputToken,
            cachedInputToken:
                typeof cachedInputToken === 'number'
                    ? (totals.cachedInputToken ?? 0) + cachedInputToken
                    : totals.cachedInputToken,
        }
    }
}

/** 从事件 payload 提取幂等去重 key，返回空字符串表示不做去重（如 CHUNK 类增量事件）。
 *  历史回放（replayHistory）同样用此函数回填 seenEvents，使回放后迟到的实时重复事件被去重 */
export function buildDedupId(type: string, payload: AguiPayload): string {
    const strVal = (v: unknown): string => (typeof v === 'string' ? v : '')
    switch (type) {
    case 'RUN_STARTED':
    case 'RUN_FINISHED':
    case 'RUN_ERROR': {
        const convId = strVal(payload.conversationId)
        if (!convId) return ''
        // 同一会话在 askUser/权限确认暂停-恢复周期内会产生多个同名生命周期事件
        // （暂停段 RUN_FINISHED 携带 awaitingUserInput=true，恢复段才是真正结束），
        // 按事件时间戳区分；同一事件的重复推送（回放/重发）时间戳相同，仍会被去重
        const ts = strVal(payload.timestamp)
        return ts ? `${type}:${convId}:${ts}` : `${type}:${convId}`
    }
    // 模型运行结束事件用于累计 token：按 conversationId + 时间戳去重，
    // 防止重复推送被重复累加（回放会回填 seenEvents，迟到的实时重复事件被丢弃）
    case 'MODEL_RUN_FINISHED': {
        const convId = strVal(payload.conversationId)
        const ts = strVal(payload.timestamp)
        return convId && ts ? `${type}:${convId}:${ts}` : ''
    }
    case 'TEXT_MESSAGE_START':
    case 'TEXT_MESSAGE_END': {
        const messageId = strVal(payload.messageId)
        return messageId ? `${type}:${messageId}` : ''
    }
    case 'REASONING_START':
    case 'REASONING_END': {
        const messageId = strVal(payload.messageId)
        return messageId ? `${type}:${messageId}` : ''
    }
    case 'TOOL_CALL_START':
    case 'TOOL_CALL_END': {
        const toolCallId = strVal(payload.toolCallId)
        return toolCallId ? `${type}:${toolCallId}` : ''
    }
    case 'CUSTOM': {
        const name = strVal(payload.name)
        const value = payload.value as Record<string, unknown> | undefined
        // TOOL_PERMISSION_REQUEST / TOOL_PERMISSION_RESOLVED 按 toolCallId 去重
        if (name === 'TOOL_PERMISSION_REQUEST' || name === 'TOOL_PERMISSION_RESOLVED') {
            const toolCallId = strVal(value?.toolCallId)
            return toolCallId ? `CUSTOM:${name}:${toolCallId}` : ''
        }
        // ASK_USER_ANSWERED 按 toolCallId 去重
        if (name === 'ASK_USER_ANSWERED') {
            const toolCallId = strVal(value?.toolCallId)
            return toolCallId ? `CUSTOM:${name}:${toolCallId}` : ''
        }
        // RUN_SUSPENDED 按 conversationId + 时间戳去重：同一会话多次暂停-恢复
        // （如多轮 askUser）会产生多个挂起事件，时间戳相同才是重复推送
        if (name === 'RUN_SUSPENDED') {
            const convId = strVal(payload.conversationId)
            if (!convId) return ''
            const ts = strVal(payload.timestamp)
            return ts ? `CUSTOM:${name}:${convId}:${ts}` : `CUSTOM:${name}:${convId}`
        }
        return ''
    }
    default:
        return ''
    }
}

export function onAguiEvent(payload: AguiPayload, deps: EventHandlerDeps) {
    const type = typeof payload.type === 'string' ? payload.type : ''
    if (!type) return
    const visibility =
      typeof payload.visibility === 'string' ? payload.visibility.toUpperCase() : ''
    if (visibility === 'HIDDEN') return
    // 子智能体事件：路由到最近主会话并聚合到嵌套执行卡片
    // CUSTOM 事件的 subAgent 由后端注入 value 内（protocol.rs RunSuspended），其余事件在 payload 顶层
    const subRef =
        payload.subAgent ??
        (type === 'CUSTOM'
            ? (payload.value as Record<string, unknown> | undefined)?.subAgent
            : undefined)
    if (subRef) {
        // 归一化到 payload.subAgent，供 resolveSubAgentSession 兜底路由与 handleSubAgentEvent 取引用
        if (!payload.subAgent) payload.subAgent = subRef
        const subSession = deps.resolveSubAgentSession(payload)
        if (!subSession) return
        handleSubAgentEvent(subSession, payload, deps.subAgentDeps)
        return
    }
    // 自动排查/定时巡检等后台自动运行的会话由后端异步创建，其事件经
    // payload.questId（=会话 ID）路由到对应会话（见 resolveSession）；交互式会话
    // 仍按 conversationId 绑定路由
    const session = deps.resolveSession(payload)
    if (!session) return

    // ---- 事件幂等去重 ----
    // 对有明确唯一标识的事件做幂等判断，避免同一事件被重复推送（如多条 emit 路径、
    // 事件重发、持久化回放与实时重叠等）导致前端出现重复消息。
    // CHUNK 类增量事件（TEXT_MESSAGE_CHUNK / REASONING_MESSAGE_CHUNK / TOOL_CALL_CHUNK）
    // 天然是追加语义，不做去重；START/END/CONTENT/TOOL_* 等有稳定 ID 的事件做去重。
    const dedupId = buildDedupId(type, payload)
    if (dedupId) {
        const key = `${session.id}:${dedupId}`
        if (deps.seenEvents.has(key)) return
        deps.seenEvents.add(key)
        // 控制去重集合大小，避免无限增长（超过阈值时清理一半旧条目）
        if (deps.seenEvents.size > 2000) {
            let i = 0
            const half = deps.seenEvents.size >> 1
            for (const k of deps.seenEvents) {
                if (i++ < half) deps.seenEvents.delete(k)
                else break
            }
        }
    }

    // 后台异步 quest 会话（告警分析/定时巡检等）不经过 send()，无法像交互式会话那样
    // 在发送时乐观置位 isResponding；而 RUN_STARTED 可能因路由时序（会话尚未插入列表，
    // resolveSession 丢弃）而丢失。此处对"运行中"事件做兜底：只要会话正在接收
    // 输出类事件就标记正在回复，确保"AI 正在回复中"指示在会话运行期间持续展示。
    // RUN_FINISHED / RUN_ERROR / RUN_SUSPENDED / stop() 仍会按原逻辑清除该标志。
    const runActiveEventTypes = new Set([
        'RUN_STARTED',
        'TEXT_MESSAGE_START',
        'TEXT_MESSAGE_CHUNK',
        'TEXT_MESSAGE_CONTENT',
        'REASONING_START',
        'REASONING_MESSAGE_CHUNK',
        'TOOL_CALL_START',
    ])
    if (runActiveEventTypes.has(type)) {
        session.isResponding = true
    }

    switch (type) {
    case 'RUN_STARTED': {
        deps.runStartedAt.set(session.id, Date.now())
        // 把本次运行的 conversationId 回填到最后一条用户消息上（send() 发送时
        // conversationId 尚未生成），供"删除该条及之后所有对话"定位边界
        const convId = typeof payload.conversationId === 'string' ? payload.conversationId : ''
        if (convId) {
            for (let i = session.messages.length - 1; i >= 0; i--) {
                const m = session.messages[i]
                if (m.role === 'user' && !m.conversationId && !m.queued) {
                    if (!m.conversationId) m.conversationId = convId
                    m.queued = false
                    break
                }
            }
        }
        break
    }
    case 'TEXT_MESSAGE_START': {
        const messageId = typeof payload.messageId === 'string' ? payload.messageId : uid()
        // 先刷新节流队列，确保 REASONING_MESSAGE_CHUNK 的延迟更新已写入
        deps.chunkThrottle.flush()
        // 若前一条是纯思考占位（有 reasoning 属性、无正文、无工具调用），
        // 且属于当前 RUN（ts 不早于 RUN_STARTED 时间），
        // 将思考内容迁移到即将出现的文本消息上，合并为同一条消息展示。
        // 注意用 reasoning 属性是否存在判断：思考无内容时占位 reasoning 为 ''，
        // 真值判断会漏合并，导致同一 messageId 拆成两条消息（重复 id）
        const last = session.messages[session.messages.length - 1]
        const runStart = deps.runStartedAt.get(session.id) ?? 0
        if (
            last &&
            last.role === 'agent' &&
            last.reasoning !== undefined &&
            !last.content &&
            !last.toolCalls?.length &&
            last.ts >= runStart
        ) {
            const reasoning = last.reasoning
            const reasoningStreaming = last.reasoningStreaming
            const reasoningStartedAt = last.reasoningStartedAt
            const oldId = last.id
            session.messages.pop()
            deps.byReasoningId.delete(oldId)
            const msg = deps.ensureTextMessage(session, messageId)
            msg.reasoning = reasoning
            msg.reasoningStreaming = reasoningStreaming
            msg.reasoningStartedAt = reasoningStartedAt ?? msg.reasoningStartedAt
            msg.contentStartedAt ??= eventTs(payload)
            msg.streaming = true
            // 将新消息注册到 byReasoningId，使后续 REASONING_END 能清除 reasoningStreaming
            if (messageId) {
                deps.byReasoningId.set(messageId, { sessionId: session.id, messageId })
            }
            break
        }
        const msg = deps.ensureTextMessage(session, messageId)
        msg.contentStartedAt ??= eventTs(payload)
        msg.streaming = true
        break
    }
    case 'TEXT_MESSAGE_CHUNK': {
        const messageId =
          typeof payload.messageId === 'string' && payload.messageId
              ? payload.messageId
              : deps.lastTextMsgId.get(session.id) ?? uid()
        // 正文已封存（回放已重建完整内容或 END 已处理）：迟到的重复 chunk 直接丢弃，
        // 避免追加到完整文本后造成内容重复
        if (deps.sealedChunks.has(`${session.id}:T:${messageId}`)) break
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
        // 完整内容事件：流式 CHUNK 已累积，仅在内容为空时兜底填充。
        // 先刷新节流队列：快消息（整段一次推完）的 CHUNK 与 CONTENT 同帧到达，
        // 不 flush 的话队列里的 CHUNK 会在 CONTENT 填充后才追加，造成正文重复
        deps.chunkThrottle.flush()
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
        // 先刷新节流队列，确保封存前流式增量已全部写入（同 CONTENT 的防重复理由）
        deps.chunkThrottle.flush()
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
        // 正文已完整，封存该 messageId：后续迟到的重复 TEXT_MESSAGE_CHUNK 一律丢弃
        if (messageId) deps.sealedChunks.add(`${session.id}:T:${messageId}`)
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
        // 防御：同一 toolCallId 重复 START 不重复 push；
        // 例外：权限确认卡片已按 toolCallId 建好条目（TOOL_PERMISSION_REQUEST），
        // 确认后的真正执行复用该条目，仅更新状态/参数
        let existing = deps.byToolCallId.get(toolCallId)
        if (!existing) {
            // 兜底：历史回放重建的消息不注册 live 路由表，迟到的重复 START 在消息流中
            // 按 toolCallId 查找（同 TOOL_CALL_END 的兜底），命中则补注册路由并复用该条目，
            // 避免向新宿主重复 push 同 id 工具卡片
            const host = session.messages.find((m) => m.toolCalls?.some((t) => t.id === toolCallId))
            if (host) {
                existing = { sessionId: session.id, messageId: host.id }
                deps.byToolCallId.set(toolCallId, existing)
            }
        }
        if (existing) {
            const existMsg = deps.findMessage(existing)
            const existTool = existMsg?.toolCalls?.find((t) => t.id === toolCallId)
            if (existTool) {
                if (existTool.permission?.decision === 'confirmed') {
                    existTool.status = 'running'
                    const name = canonicalToolName(
                        typeof payload.toolCallName === 'string' ? payload.toolCallName : ''
                    )
                    if (name) existTool.name = name
                    if (payload.toolArgs !== undefined) {
                        existTool.args = payload.toolArgs
                        existTool.argsText = formatToolArgs(payload.toolArgs)
                    }
                }
            }
            // byToolCallId 命中即说明该 START 已处理过（即便宿主消息已找不到对应条目），
            // 直接丢弃，避免向新宿主重复 push 同 id 工具卡片
            break
        }
        // 旧名归一（历史/复核事件可能仍带加前缀前的工具名）
        const name = canonicalToolName(
            typeof payload.toolCallName === 'string' ? payload.toolCallName : ''
        )
        const args = payload.toolArgs
        const msg = deps.ensureToolHostMessage(session)
        if (!msg.toolCalls) msg.toolCalls = []
        const tool: ToolCallInfo = {
            id: toolCallId,
            name,
            args,
            argsText: formatToolArgs(args),
            status: 'running',
            // 用事件时间戳而非到达时间：与回放路径（history.ts tsOf）一致，过程项排序更准确
            ts: eventTs(payload),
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
        let msg = ref_ ? deps.findMessage(ref_) : undefined
        // 兜底：应用重启后 byToolCallId 为空（历史回放不注册路由），直接在消息流中查找
        // （如无状态确认恢复路径推送的 TOOL_CALL_END）
        if (!msg && toolCallId) {
            msg = session.messages.find((m) => m.toolCalls?.some((t) => t.id === toolCallId))
            if (msg) deps.byToolCallId.set(toolCallId, { sessionId: session.id, messageId: msg.id })
        }
        const tool = msg?.toolCalls?.find((t) => t.id === toolCallId)
        if (tool) {
            tool.result = typeof payload.result === 'string' ? payload.result : ''
            tool.status = payload.success === false ? 'failed' : 'success'
            tool.finishedAt = Date.now()
            // askUser 工具：result 是提问 JSON，解析为问答卡片数据（问题/选项/选择模式）
            if (tool.name === 'askUser') {
                const convId = typeof payload.conversationId === 'string' ? payload.conversationId : ''
                const askUser = parseAskUserResult(tool.result, convId)
                if (askUser) tool.askUser = askUser
            }
            // offerFileDownload 工具：result 是文件信息 JSON，解析为下载卡片数据（最终回答下方展示）
            if (tool.name === 'offerFileDownload') {
                const fileDownload = parseFileDownloadResult(tool.result)
                if (fileDownload) tool.fileDownload = fileDownload
            }
            // localRunCommand 超时/asyncRun 转后台：解析执行 ID 并标记 detached_running（卡片据此轮询输出）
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
            // remoteRunCommand：END result 是受理 VO JSON（{executorId,status,message,output}），
            // 解析执行 ID 并注册 byExecutorId 路由（ops_command_finished 按 executorId 路由；
            // ops 确认流删除前由 ops_command_pending 注册，现改在 END 时注册）
            if (tool.name === 'remoteRunCommand') {
                const executorId = parseExecVoExecutorId(tool.result)
                if (executorId) {
                    tool.executorId = executorId
                    // tool 由 msg.toolCalls 命中，msg 必存在
                    deps.byExecutorId.set(executorId, {
                        sessionId: session.id,
                        messageId: msg!.id,
                        toolCallId,
                    })
                    // 受理即回执（background=true 或前台超时转后台）：标记后台运行，
                    // 卡片轮询 remoteGetExecOutput 展示实时输出，终态由 ops_command_finished 覆盖
                    if (tool.status !== 'failed' && parseExecVoStatus(tool.result) === 'running') {
                        tool.status = 'detached_running'
                    }
                }
            }
        }
        break
    }
    case 'REASONING_START': {
        const messageId = typeof payload.messageId === 'string' ? payload.messageId : uid()
        const msg = deps.ensureReasoningMessage(session, messageId)
        // 记录思考开始时间：过程项（思考/文本/工具卡片）按真实时间排序渲染
        msg.reasoningStartedAt ??= eventTs(payload)
        msg.reasoningStreaming = true
        break
    }
    case 'REASONING_MESSAGE_CHUNK': {
        const messageId = typeof payload.messageId === 'string' ? payload.messageId : ''
        // 思考已封存（回放已重建完整内容或 END 已处理）：迟到的重复 chunk 直接丢弃，
        // 避免追加到完整思考文本后造成内容重复
        if (messageId && deps.sealedChunks.has(`${session.id}:R:${messageId}`)) break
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
        // 与 MODEL_RUN_STARTED 同用事件时间戳（服务端时钟口径）：混用本地 Date.now() 会让系统时钟偏差
        // 直接污染分母（偏差为负时速度全丢），也把 IPC 送达延迟计入耗时
        captureTokenUsage(payload, session, eventTs(payload))
        // 先刷新节流队列：快消息的 REASONING_MESSAGE_CHUNK 与 END 同帧到达，
        // 不 flush 的话队列里的思考增量会在 END 兜底填充后才追加，造成思考内容重复
        deps.chunkThrottle.flush()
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
        // 思考已完整，封存该 messageId：后续迟到的重复 REASONING_MESSAGE_CHUNK 一律丢弃
        if (messageId) deps.sealedChunks.add(`${session.id}:R:${messageId}`)
        break
    }
    case 'CUSTOM': {
        // CUSTOM 事件：RUN_SUSPENDED（挂起等待用户回答）/ ASK_USER_ANSWERED（已答回执）
        // TOOL_PERMISSION_REQUEST（工具权限确认请求）/ TOOL_PERMISSION_RESOLVED（确认回执）
        const name = typeof payload.name === 'string' ? payload.name : ''
        const value = payload.value as Record<string, unknown> | undefined
        if (name === 'RUN_SUSPENDED') {
            // 挂起期间不收 RUN_FINISHED：停下"正在回复"指示，等待用户回答；
            // 恢复的流沿用同一 conversationId 绑定，无需重新订阅
            session.isResponding = false
            session.waitingAskUser = true
        } else if (name === 'USER_MESSAGE') {
            // 运行中追加发送的用户消息：send() 已乐观渲染。收到此事件表示消息已被
            // ReAct 循环插入上下文，清除排队标记；兼容未找到乐观消息的事件回放路径。
            const question =
                typeof value?.question === 'string' ? value.question : ''
            const queuedMessage = [...session.messages]
                .reverse()
                .find((message) => message.role === 'user' && message.queued && message.content === question)
            if (queuedMessage) {
                queuedMessage.queued = false
            }
            session.isResponding = true
        } else if (name === 'ASK_USER_ANSWERED') {
            const toolCallId = typeof value?.toolCallId === 'string' ? value.toolCallId : ''
            const answer = typeof value?.answer === 'string' ? value.answer : ''
            const ref_ = deps.byToolCallId.get(toolCallId)
            const msg = ref_ ? deps.findMessage(ref_) : undefined
            const tool = msg?.toolCalls?.find((t) => t.id === toolCallId)
            if (tool?.askUser) {
                tool.askUser.answered = true
                tool.askUser.submitted = true
                tool.askUser.answerText = answer
            }
            session.waitingAskUser = false
        } else if (name === 'TOOL_PERMISSION_REQUEST') {
            const toolCallId = typeof value?.toolCallId === 'string' ? value.toolCallId : ''
            if (!toolCallId) break
            const toolName = canonicalToolName(
                typeof value?.toolName === 'string' ? value.toolName : ''
            )
            const args = value?.arguments
            // 幂等：重复事件不重复建卡；权限请求先于 TOOL_CALL_START 到达，此处即创建工具条目
            const existing = deps.byToolCallId.get(toolCallId)
            const existMsg = existing ? deps.findMessage(existing) : undefined
            let tool = existMsg?.toolCalls?.find((t) => t.id === toolCallId)
            if (!tool) {
                const msg = deps.ensureToolHostMessage(session)
                if (!msg.toolCalls) msg.toolCalls = []
                tool = {
                    id: toolCallId,
                    name: toolName,
                    args,
                    argsText: formatToolArgs(args),
                    status: 'running',
                    ts: eventTs(payload),
                }
                msg.toolCalls.push(tool)
                deps.byToolCallId.set(toolCallId, { sessionId: session.id, messageId: msg.id })
            }
            tool.permission = {
                conversationId:
                    typeof value?.conversationId === 'string' && value.conversationId
                        ? value.conversationId
                        : typeof payload.conversationId === 'string'
                            ? payload.conversationId
                            : '',
                toolName,
                args,
                argsText: formatToolArgs(args),
                decision: 'pending',
                submitted: false,
            }
        } else if (name === 'MODEL_RETRY_WAIT') {
            // 模型请求重试等待（429 限流 / 5xx / 网络错误自动重试）：
            // 同一会话复用同一条消息，随重试进度原地更新，避免刷屏
            const attempt = typeof value?.attempt === 'number' ? value.attempt : 0
            const maxAttempts = typeof value?.maxAttempts === 'number' ? value.maxAttempts : 0
            const delaySecs = typeof value?.delaySecs === 'number' ? value.delaySecs : 0
            const reason = typeof value?.reason === 'string' ? value.reason : ''
            const convId = typeof value?.conversationId === 'string' && value.conversationId
                ? value.conversationId
                : typeof payload.conversationId === 'string'
                    ? payload.conversationId
                    : session.id
            const retryId = `${convId}:model-retry`
            const short = reason.length > 200 ? `${reason.slice(0, 200)}…` : reason
            const text = `模型请求失败（${short}），第 ${attempt}/${maxAttempts} 次自动重试，${delaySecs} 秒后重试…`
            const existing = session.messages.find((m) => m.id === retryId)
            if (existing) {
                existing.content = text
                existing.ts = Date.now()
            } else {
                session.messages.push({ id: retryId, role: 'agent', content: text, ts: Date.now() })
            }
            session.updatedAt = Date.now()
        } else if (name === 'TOOL_PERMISSION_RESOLVED') {
            const toolCallId = typeof value?.toolCallId === 'string' ? value.toolCallId : ''
            const confirmed = value?.confirmed === true
            const ref_ = deps.byToolCallId.get(toolCallId)
            const msg = ref_ ? deps.findMessage(ref_) : undefined
            const tool = msg?.toolCalls?.find((t) => t.id === toolCallId)
            if (tool?.permission) {
                tool.permission.decision = confirmed ? 'confirmed' : 'cancelled'
                tool.permission.submitted = true
                tool.permission.cancelReason = confirmed
                    ? undefined
                    : typeof value?.cancelReason === 'string' && value.cancelReason
                        ? value.cancelReason
                        : undefined
                if (confirmed) {
                    // 确认后工具才真正执行，TOOL_CALL_START/END 随后到达
                    tool.status = 'running'
                    session.isResponding = true
                }
            }
        }
        break
    }
    case 'MODEL_RUN_STARTED':
        // 记录本次模型运行开始时间，供 REASONING_END / MODEL_RUN_FINISHED 计算输出速度
        session.modelRunStartedAt = eventTs(payload)
        // 模型已正常响应：把此前的重试等待提示收尾（保留失败与重试次数供回溯）
        {
            const convId = typeof payload.conversationId === 'string' ? payload.conversationId : session.id
            const retryMsg = session.messages.find((m) => m.id === `${convId}:model-retry`)
            if (retryMsg && !retryMsg.content.includes('已恢复')) {
                retryMsg.content = `${retryMsg.content.replace(/，\d+ 秒后重试…$/, '')}（已恢复，模型已正常响应）`
            }
        }
        break
    case 'MODEL_RUN_FINISHED':
        // 不在运维对话页渲染，仅提取 token 消耗（无推理输出的模型不会发 REASONING_END，在此兜底）
        // 结束时间同样用事件时间戳，与 MODEL_RUN_STARTED 保持同一时钟口径
        captureTokenUsage(payload, session, eventTs(payload))
        delete session.modelRunStartedAt
        break
    default:
        // RAW 等不在运维对话页渲染
        break
    }
}

/** RUN 收尾：解绑 conversationId + 清除等待窗口 + 保留 lastRunSessionId 给子代理事件路由 */
function settleRun(payload: AguiPayload, session: ChatSession, deps: EventHandlerDeps) {
    // 权限确认等待（result.awaitingUserInput=true，如 ASK 工具的 TOOL_PERMISSION_REQUEST）：
    // 运行未真正结束，保留 conversationId 绑定与等待窗口，
    // 用户确认后恢复的流沿用同一 conversationId（仿 RUN_SUSPENDED 语义）
    const result = payload.result as Record<string, unknown> | undefined
    if (result?.awaitingUserInput === true) {
        session.isResponding = false
        return
    }
    deps.settlePending(session)
    session.isResponding = false
    session.waitingAskUser = false
    session.messages.forEach((message) => {
        if (message.queued) message.queued = false
    })
    const convId = typeof payload.conversationId === 'string' ? payload.conversationId : ''
    if (convId) deps.convToSession.delete(convId)
    if (deps.expectingSessionId === session.id) deps.setExpectingSessionId('')
    // 注意：lastRunSessionId 不在此清空——子代理事件可能因 IPC 队列延迟后到达，
    // 它需要 lastRunSessionId 作为首条事件的路由兜底；
    // 子代理自己的 RUN_FINISHED 会清除其 conversationId 绑定；
    // 新一次主 RUN_STARTED 到来时会自然覆盖 lastRunSessionId。
}

// ---- 事件订阅（全局仅一次，按 messageId/executorId/conversationId 路由） ----

/**
 * mock/dev 模式下的事件总线：挂在 `globalThis` 上，**只做投递**。
 *
 * 为什么需要：`ensureListeners` 原先遇到 `deps.isMock` 直接 return，导致整条事件链在
 * mock 下完全不可回归（渠道新会话/改名这类"无本地动作"的场景尤其无法验证）。
 * 总线让 mock 复用**同一张 name→handler 表**（不写第二套假逻辑），由 `emitMockEvent`
 * 或后端联调时的 dev 工具投递同名事件。
 *
 * 用 `globalThis` 而非模块级变量：dev 下同一模块可能被不同模块图各实例化一次
 * （harness 直接 import 与 app 图），挂全局才能共享同一条总线。
 */
type MockEventHandler = (payload: unknown) => void
const MOCK_EVENT_BUS_KEY = '__axiomMockEventBus'

function mockEventBus(): Map<string, Set<MockEventHandler>> {
    const g = globalThis as unknown as Record<string, Map<string, Set<MockEventHandler>> | undefined>
    let bus = g[MOCK_EVENT_BUS_KEY]
    if (!bus) {
        bus = new Map<string, Set<MockEventHandler>>()
        g[MOCK_EVENT_BUS_KEY] = bus
    }
    return bus
}

function mockBusListen(name: string, handler: MockEventHandler) {
    const bus = mockEventBus()
    const set = bus.get(name) ?? new Set<MockEventHandler>()
    set.add(handler)
    bus.set(name, set)
}

/**
 * 投递一个 mock 事件（事件名与载荷同真实 Tauri 事件一致）。
 * 返回是否有监听者消费（无监听者说明监听尚未注册，可据此判断时机）。
 */
export function emitMockEvent(name: string, payload: unknown): boolean {
    const set = mockEventBus().get(name)
    if (!set || !set.size) return false
    set.forEach((handler) => handler(payload))
    return true
}

/** 事件名 → 处理器：真实模式与 mock 模式**共用同一份函数引用**（不存在两套逻辑） */
function eventHandlers(deps: EventHandlerDeps): Array<[string, MockEventHandler]> {
    return [
        ['agui-event', (p) => onAguiEvent(p as AguiPayload, deps)],
        // 后台自动 quest（告警分析处理/定时巡检等）与渠道新代际的会话创建：实时插入 + 对账刷新
        ['ops_quest_created', (p) => onQuestCreated(p as QuestCreatedPayload, deps)],
        ['ops_command_finished', (p) => { void onCommandFinished(p as OpsCommandFinishedPayload, deps) }],
        ['ops_db_command_pending', (p) => onDbCommandPending(p as OpsDbCommandPendingPayload, deps)],
        ['ops_db_command_confirmed', (p) => onDbCommandConfirmed(p as OpsDbCommandResolvedPayload, deps)],
        ['ops_db_command_cancelled', (p) => onDbCommandCancelled(p as OpsDbCommandResolvedPayload, deps)],
        ['ops_db_command_finished', (p) => onDbCommandFinished(p as OpsDbCommandFinishedPayload, deps)],
        // 标题变更：已知会话就地改名，未知会话触发增量刷新
        ['ops_session_title_updated', (p) => onSessionTitleUpdated(p as SessionTitleUpdatedPayload, deps)],
    ]
}

export async function ensureListeners(deps: EventHandlerDeps) {
    if (deps.listenersStarted) return
    deps.setListenersStarted(true)
    const handlers = eventHandlers(deps)
    if (deps.isMock) {
        handlers.forEach(([name, handler]) => mockBusListen(name, handler))
        return
    }
    for (const [name, handler] of handlers) {
        deps.unlisteners.push(await listen(name, (e) => handler((e as { payload: unknown }).payload)))
    }
}
