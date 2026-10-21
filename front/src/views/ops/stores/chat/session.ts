import type { ChatSession, ChatMessage } from '../../types'
import type { OpsChatSession } from '@/api/moudels/ops'
import type { AguiPayload, SubAgentPageState } from './types'
import { parseSessionTime, SUB_AGENT_PAGE_SIZE } from './types'
import { replayHistory, replaySubAgentPage } from './history'

/** 会话 CRUD 所需依赖（由 store 提供） */
export interface SessionDeps {
    sessions: ChatSession[]
    currentId: string
    showArchived: boolean
    agentId: string
    ready: boolean
    loadedSessions: Set<string>
    /** 事件幂等去重集合（回放时回填，key = `${sessionId}:${type}:${id}`） */
    seenEvents: Set<string>
    /** 已封存流式消息（回放时回填，key = `${sessionId}:R|T:${messageId}`），迟到的重复 CHUNK 据此丢弃 */
    sealedChunks: Set<string>
    subAgentHistory: Map<string, SubAgentPageState>
    byConfirmId: Map<string, { sessionId: string; messageId: string }>
    /** 数据源 SQL 确认流的 messageId 集合（回放时回填，confirm/cancel 据此路由到 datasource_sql_confirm/cancel） */
    dbConfirmIds: Set<string>
    byExecutorId: Map<string, { sessionId: string; messageId: string }>
    byToolCallId: Map<string, { sessionId: string; messageId: string }>
    byReasoningId: Map<string, { sessionId: string; messageId: string }>
    bySubAgentInvocation: Map<string, { sessionId: string; node: import('../../types').SubAgentExecution }>
    convToSession: Map<string, string>
    lastTextMsgId: Map<string, string>
    runStartedAt: Map<string, number>
    lastRunSessionId: string
    expectingSessionId: string
    initPromise: Promise<void> | null
    listenersStarted: boolean
    isMock: boolean
    // Refs
    sessionsRef: { value: ChatSession[] }
    currentIdRef: { value: string }
    agentIdRef: { value: string }
    readyRef: { value: boolean }
    // Methods
    findSession: (id: string) => ChatSession | undefined
    /**
     * 按 id 取会话类别（store 的 `sessionKindOfId`，依据 `sessionMeta`：后端 `sessionKind` 优先、
     * 缺字段按 id 前缀降级）。用于「默认选中 / 删除后兜底选中」时排除渠道会话（task-83），
     * 与 `init()` 同一口径，不另立标准、不按标题猜。
     */
    sessionKindOfId: (id: string) => SessionKind
    setCurrentId: (id: string) => void
    setAgentId: (id: string) => void
    setReady: (v: boolean) => void
    setActiveSessionId: (id: string) => void
    setExpectingSessionId: (id: string) => void
    setLastRunSessionId: (id: string) => void
    setListenersStarted: (v: boolean) => void
    setInitPromise: (p: Promise<void> | null) => void
    addLoadedSession: (id: string) => void
    removeLoadedSession: (id: string) => void
    ensureListeners: () => Promise<void>
    /**
     * 记录会话元信息（`sessionKind` / `active`）：后端返回的 VO 列表在此登记，
     * store 据此计算标签页归属与「激活中」标识（`ChatSession` 本体不带这两字段，
     * 避免改动共享类型 `views/ops/types.ts`）。
     *
     * 入参只取 `id`/`sessionKind`/`active`，因此事件侧（如 `ops_quest_created`）可用最小对象登记。
     */
    recordSessionMeta: (list: SessionMetaInput[]) => void
    $api: { ops: {
        agentEnsure: () => Promise<{ id: string }>
        chatSessionList: () => Promise<OpsChatSession[]>
        chatSessionCreate: (serverIds: string[], title: string, datasourceIds?: string[]) => Promise<OpsChatSession>
        chatSessionDelete: (id: string) => Promise<void>
        chatMessagesDelete: (conversationId: string, questId: string) => Promise<boolean>
        chatSessionArchive: (id: string, archived: boolean) => Promise<OpsChatSession>
        chatSessionRename: (id: string, title: string) => Promise<OpsChatSession>
        chatSessionBindServers: (id: string, serverIds: string[], datasourceIds?: string[]) => Promise<OpsChatSession>
        chatSessionSearch: (kw: string) => Promise<OpsChatSession[]>
        chatSessionExport: (id: string, savePath?: string) => Promise<string>
        chatHistory: (sessionId: string) => Promise<unknown[]>
        subAgentHistory: (sessionId: string, nextSeq?: number, pageSize?: number) => Promise<{ events?: unknown[]; hasMore?: boolean; nextSeq?: number } | undefined>
    } }
}

function toSession(vo: OpsChatSession): ChatSession {
    return {
        id: vo.id,
        title: vo.title,
        serverIds: vo.serverIds ?? [],
        datasourceIds: vo.datasourceIds ?? [],
        questType: vo.questType || undefined,
        archived: vo.archived ?? false,
        messages: [],
        updatedAt: parseSessionTime(vo.updateTime ?? vo.createTime),
    }
}

/** 会话类型（左侧会话历史标签页：会话 / 排查 / 渠道） */
export type SessionKind = 'channel' | 'inspection' | 'normal'

/** 会话元信息登记入参：只用到 `id` / `sessionKind` / `active`（VO 与事件最小对象均可满足） */
export type SessionMetaInput = Pick<OpsChatSession, 'id' | 'sessionKind' | 'active'>

/** 渠道会话 id 前缀（后端 task-68 约定 `channel-<contact>`，用于旧后端缺字段时降级推断） */
const CHANNEL_SESSION_ID_PREFIX = 'channel-'

/**
 * VO → 会话类型：**后端字段优先**；缺字段时仅能由 id 前缀推断 `channel`，
 * `inspection` 推断不出（避免把普通会话误判成巡检）→ 一律按 `normal` 归入「会话」。
 */
export function sessionKindOf(vo: Pick<OpsChatSession, 'id' | 'sessionKind'>): SessionKind {
    const kind = vo.sessionKind
    if (kind === 'channel' || kind === 'inspection' || kind === 'normal') return kind
    return vo.id.startsWith(CHANNEL_SESSION_ID_PREFIX) ? 'channel' : 'normal'
}

/** VO → 是否「激活中」的渠道会话：缺字段一律按 false（不猜） */
export function sessionActiveOf(vo: Pick<OpsChatSession, 'active'>): boolean {
    return vo.active === true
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
export async function loadHistory(sessionId: string, deps: SessionDeps) {
    if (!sessionId || deps.loadedSessions.has(sessionId) || deps.isMock) return
    deps.addLoadedSession(sessionId)
    const session = deps.findSession(sessionId)
    if (!session) return
    try {
        const events = await deps.$api.ops.chatHistory(sessionId)
        replayHistory(session, (events ?? []) as AguiPayload[], deps.dbConfirmIds, {
            seenEvents: deps.seenEvents,
            byToolCallId: deps.byToolCallId,
            byReasoningId: deps.byReasoningId,
            sealedChunks: deps.sealedChunks,
        })
    } catch (e) {
        // 拉取失败允许重试：移除标记，下次进入再加载
        deps.removeLoadedSession(sessionId)
        console.warn('[ops-chat] 加载会话历史失败', sessionId, e)
    }
    // 子智能体执行记录独立分页加载（失败不阻塞主记录，内部已捕获）
    await loadSubAgentHistoryPage(session, deps)
}

/**
 * 加载子智能体历史下一页（游标分页，nextSeq 为上一页最早事件的 sequence_no）。
 * 独立于主记录加载，避免一次性加载过多事件；失败可重试。
 */
async function loadSubAgentHistoryPage(session: ChatSession, deps: SessionDeps) {
    const st = deps.subAgentHistory.get(session.id) ?? { hasMore: true, loading: false }
    if (st.loading || !st.hasMore) return
    st.loading = true
    deps.subAgentHistory.set(session.id, st)
    try {
        const page = await deps.$api.ops.subAgentHistory(session.id, st.nextSeq, SUB_AGENT_PAGE_SIZE)
        const events = (page?.events ?? []) as AguiPayload[]
        if (events.length) replaySubAgentPage(session, events)
        st.hasMore = page?.hasMore ?? false
        st.nextSeq = page?.nextSeq ?? undefined
    } catch (e) {
        // 加载失败保留 hasMore=true，下次触发时重试
        console.warn('[ops-chat] 加载子智能体执行记录失败', session.id, e)
    } finally {
        st.loading = false
        deps.subAgentHistory.set(session.id, st)
    }
}

export async function init(deps: SessionDeps) {
    if (deps.initPromise) return deps.initPromise
    const p = (async () => {
        await deps.ensureListeners()
        const agent = await deps.$api.ops.agentEnsure()
        deps.setAgentId(agent.id)
        const list = await deps.$api.ops.chatSessionList()
        deps.recordSessionMeta(list)
        deps.sessionsRef.value = list.map(toSession)
        // 默认选中「**最新的普通（非渠道）未归档会话**」；没有就留空，由页面展示功能说明。
        // 取舍（task-83）：渠道会话（「我的微信」）只由用户显式点开、或由渠道侧（微信入站 / `/新会话`）
        // 驱动，**不做默认选中** —— 否则从看板/详情等入口进来会莫名打开微信会话。
        // 「最新」＝沿用列表顺序（后端 `ORDER BY create_time DESC`，见
        // crates/crab-storage/src/mapper/ops_chat_session.rs:44）。
        // 类别判定沿用既有 `sessionKindOf`（后端 `sessionKind` 优先、缺字段按 id 前缀降级），
        // 不按标题猜、不另立标准。
        const channelIds = new Set(
            list.filter((vo) => sessionKindOf(vo) === 'channel').map((vo) => vo.id)
        )
        deps.setCurrentId(
            deps.sessionsRef.value.find((s) => !s.archived && !channelIds.has(s.id))?.id ?? ''
        )
        deps.setReady(true)
        // 回放当前会话历史，避免新进入页面时空白
        const id = deps.currentIdRef.value
        if (id) await loadHistory(id, deps)
    })()
    deps.setInitPromise(p)
    return p
}

export async function newSession(serverIds: string[], title: string, deps: SessionDeps, datasourceIds?: string[]) {
    await init(deps)
    const vo = await deps.$api.ops.chatSessionCreate(serverIds, title || '新会话', datasourceIds)
    const s = toSession(vo)
    deps.recordSessionMeta([vo])
    deps.sessionsRef.value.unshift(s)
    deps.setCurrentId(s.id)
    deps.setActiveSessionId(s.id)
    // 新会话无历史，标记已加载避免后续重复拉取
    deps.addLoadedSession(s.id)
    return s
}

export async function select(id: string, deps: SessionDeps) {
    deps.setCurrentId(id)
    await loadHistory(id, deps)
}

export async function removeSession(id: string, deps: SessionDeps) {
    await deps.$api.ops.chatSessionDelete(id)
    deps.sessionsRef.value = deps.sessionsRef.value.filter((s) => s.id !== id)
    deps.removeLoadedSession(id)
    for (const [k, v] of deps.byConfirmId) if (v.sessionId === id) deps.byConfirmId.delete(k)
    for (const [k, v] of deps.byExecutorId) if (v.sessionId === id) deps.byExecutorId.delete(k)
    for (const [k, v] of deps.byToolCallId) if (v.sessionId === id) deps.byToolCallId.delete(k)
    for (const [k, v] of deps.byReasoningId) if (v.sessionId === id) deps.byReasoningId.delete(k)
    for (const [k, v] of deps.bySubAgentInvocation) if (v.sessionId === id) deps.bySubAgentInvocation.delete(k)
    for (const [k, v] of deps.convToSession) if (v === id) deps.convToSession.delete(k)
    for (const k of deps.sealedChunks) if (k.startsWith(`${id}:`)) deps.sealedChunks.delete(k)
    for (const k of deps.seenEvents) if (k.startsWith(`${id}:`)) deps.seenEvents.delete(k)
    deps.lastTextMsgId.delete(id)
    deps.runStartedAt.delete(id)
    deps.subAgentHistory.delete(id)
    if (deps.lastRunSessionId === id) deps.setLastRunSessionId('')
    if (deps.expectingSessionId === id) deps.setExpectingSessionId('')
    if (deps.currentIdRef.value === id) {
        // 删除的是**当前**会话：兜底改选「**最新的普通（非渠道）未归档会话**」；没有就留空。
        // 与 `init()` 默认选中同一口径（task-83）：删掉当前会话后不得切进渠道会话
        //（渠道会话只由用户显式点开或渠道侧驱动）；类别判定复用 store 的 `sessionKindOfId`。
        // 被删的那条已在上面从 `sessionsRef` 移除，故此处无需再排除它。
        deps.setCurrentId(
            deps.sessionsRef.value.find((s) => !s.archived && deps.sessionKindOfId(s.id) !== 'channel')
                ?.id ?? ''
        )
    }
}

/**
 * 删除某条用户消息（含其回答）及其后续所有对话。
 * 后端 delete_chat_messages 以该消息所在 conversation 为边界，删除
 * event_record / raw_memory / short_term_memory 并级联清理长期记忆与事件日志文件；
 * 前端清空本地路由/索引缓存后全量重新回放剩余历史（含子智能体执行记录）。
 */
export async function removeMessagesFrom(id: string, messageId: string, deps: SessionDeps) {
    const session = deps.findSession(id)
    const msg = session?.messages.find((m) => m.id === messageId)
    if (!session || !msg) return
    if (!msg.conversationId) throw new Error('该消息缺少定位信息，无法删除')
    await deps.$api.ops.chatMessagesDelete(msg.conversationId, id)
    session.messages = []
    deps.removeLoadedSession(id)
    for (const [k, v] of deps.byConfirmId) if (v.sessionId === id) deps.byConfirmId.delete(k)
    for (const [k, v] of deps.byExecutorId) if (v.sessionId === id) deps.byExecutorId.delete(k)
    for (const [k, v] of deps.byToolCallId) if (v.sessionId === id) deps.byToolCallId.delete(k)
    for (const [k, v] of deps.byReasoningId) if (v.sessionId === id) deps.byReasoningId.delete(k)
    for (const [k, v] of deps.bySubAgentInvocation) if (v.sessionId === id) deps.bySubAgentInvocation.delete(k)
    for (const [k, v] of deps.convToSession) if (v === id) deps.convToSession.delete(k)
    for (const k of deps.sealedChunks) if (k.startsWith(`${id}:`)) deps.sealedChunks.delete(k)
    for (const k of deps.seenEvents) if (k.startsWith(`${id}:`)) deps.seenEvents.delete(k)
    deps.lastTextMsgId.delete(id)
    deps.runStartedAt.delete(id)
    deps.subAgentHistory.delete(id)
    await loadHistory(id, deps)
}

/** 双击归档/恢复：归档后若当前会话被隐藏，切到第一个未归档会话 */
export async function toggleArchive(id: string, deps: SessionDeps) {
    const session = deps.findSession(id)
    if (!session) return
    const archived = !session.archived
    const vo = await deps.$api.ops.chatSessionArchive(id, archived)
    deps.recordSessionMeta([vo])
    session.archived = vo.archived ?? archived
    session.updatedAt = parseSessionTime(vo.updateTime ?? vo.createTime)
    if (session.archived && !deps.showArchived && deps.currentIdRef.value === id) {
        deps.setCurrentId(
            deps.sessionsRef.value.find((s) => !s.archived)?.id ?? ''
        )
    }
}

/**
 * 重命名会话（用户备注名）。
 *
 * 成功后**就地**更新标题与更新时间（`ops_chat_session_rename` 返回更新后的 VO），
 * 不整页重载、不重拉列表；`title` 以 VO 为准（后端会 trim）。失败原样抛出，由调用方/`invoke` 层提示。
 */
export async function renameSession(id: string, title: string, deps: SessionDeps) {
    const vo = await deps.$api.ops.chatSessionRename(id, title)
    const session = deps.findSession(id)
    if (session) {
        session.title = vo.title ?? title
        session.updatedAt = parseSessionTime(vo.updateTime ?? vo.createTime)
    }
    return vo
}

/** 重新绑定当前会话的目标资源（服务器 + 数据源），持久化到后端 */
export async function bindTargets(serverIds: string[], datasourceIds: string[], deps: SessionDeps) {
    const current = deps.findSession(deps.currentIdRef.value)
    if (!current) return
    const vo = await deps.$api.ops.chatSessionBindServers(current.id, serverIds, datasourceIds)
    current.serverIds = vo.serverIds ?? []
    current.datasourceIds = vo.datasourceIds ?? []
}

// ---- 搜索 / 导出 ----

/**
 * 把后端会话列表**就地合并**进本地列表（搜索与增量刷新共用）：
 * - 已存在的会话只刷新元数据（`title/serverIds/datasourceIds/archived/updatedAt`），**保留消息**；
 * - 后端新增的会话追加进列表，并登记 `sessionKind`/`active` 元信息；
 * - `prune=true` 时**就地**剔除后端已不存在的会话（完整列表场景）；
 * - **不改 `currentId`、不动 `loadedSessions`、不整体替换数组** ⇒ 刷新不打断当前会话、不重置列表滚动。
 */
function mergeSessionList(list: OpsChatSession[], deps: SessionDeps, prune: boolean) {
    deps.recordSessionMeta(list)
    const existingMap = new Map(deps.sessionsRef.value.map((s) => [s.id, s]))
    for (const vo of list) {
        const existing = existingMap.get(vo.id)
        if (existing) {
            existing.title = vo.title
            existing.serverIds = vo.serverIds ?? []
            existing.datasourceIds = vo.datasourceIds ?? []
            existing.archived = vo.archived ?? false
            existing.updatedAt = parseSessionTime(vo.updateTime ?? vo.createTime)
            existingMap.delete(vo.id)
        } else {
            deps.sessionsRef.value.push(toSession(vo))
        }
    }
    if (prune) {
        const backendIds = new Set(list.map((vo) => vo.id))
        for (let i = deps.sessionsRef.value.length - 1; i >= 0; i--) {
            if (!backendIds.has(deps.sessionsRef.value[i].id)) deps.sessionsRef.value.splice(i, 1)
        }
    }
}

/** 按关键词搜索会话（后端标题模糊匹配），合并结果保留内存消息 */
export async function searchSessions(kw: string, deps: SessionDeps) {
    const trimmed = kw.trim()
    const list = trimmed
        ? await deps.$api.ops.chatSessionSearch(trimmed)
        : await deps.$api.ops.chatSessionList()
    // 关键词为空时拿到的是完整列表，可剔除后端已不存在的会话
    mergeSessionList(list, deps, !trimmed)
}

/**
 * 会话列表**增量刷新**：重取一次完整列表并按 id 就地合并。
 *
 * 用于「外部改了会话表、而前端没有本地动作」的场景：渠道 `/新会话` 新建代际、
 * 渠道首条入站建行、旧代际被改历史名、后端异步建会话等 —— 这些改动不经过前端 API，
 * 只能在事件或对账时机主动重取。只改数据、不换数组：当前选中会话、已加载消息与
 * 列表滚动位置均不受影响。
 */
export async function refreshSessions(deps: SessionDeps) {
    const list = await deps.$api.ops.chatSessionList()
    mergeSessionList(list, deps, true)
}

/** 导出会话为 Markdown；传入 savePath 时由后端直接写入该路径并返回文件路径 */
export async function exportSession(id: string, deps: SessionDeps, savePath?: string) {
    return await deps.$api.ops.chatSessionExport(id, savePath)
}

/** 当前会话子智能体历史分页状态（未加载/无更多时返回 null，UI 据此展示加载按钮） */
export function getSubAgentMore(currentId: string, subAgentHistory: Map<string, SubAgentPageState>): SubAgentPageState | null {
    if (!currentId) return null
    return subAgentHistory.get(currentId) ?? null
}

/** 加载更早的子智能体执行记录（分页） */
export async function loadMoreSubAgents(currentId: string, deps: SessionDeps) {
    const session = deps.findSession(currentId)
    if (!session) return
    await loadSubAgentHistoryPage(session, deps)
}
