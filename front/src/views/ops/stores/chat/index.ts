import { defineStore } from 'pinia'
import { ref, computed, watch } from 'vue'
import type { UnlistenFn } from '@tauri-apps/api/event'
import apiList from '@/api/apiList'
import type opsApi from '@/api/moudels/ops'
import type datasourceApi from '@/api/moudels/datasource'
import type { OpsChatSession } from '@/api/moudels/ops'
import { isMock } from '@/mock'
import type { ChatMessage, ChatSession, SubAgentExecution, SubAgentRef } from '../../types'
import type { ChatUploadFile } from '@/api/moudels/ops'
import type { ChatAttachment } from '../../types'
import { composeAnnotatedContent, type ChatAnnotation } from '@/utils/chatAnnotations'
import type { AguiPayload, MsgRef, SubAgentPageState } from './types'
import { uid, formatToolArgs } from './types'
import type { EventHandlerDeps } from './events'
import { ensureListeners } from './events'
import { sessionActiveOf, sessionKindOf, type SessionDeps, type SessionKind, type SessionMetaInput } from './session'
import {
    loadHistory as sessionLoadHistory,
    init as sessionInit,
    newSession as sessionNewSession,
    select as sessionSelect,
    removeSession as sessionRemoveSession,
    removeMessagesFrom as sessionRemoveMessagesFrom,
    toggleArchive as sessionToggleArchive,
    renameSession as sessionRenameSession,
    bindTargets as sessionBindTargets,
    searchSessions as sessionSearchSessions,
    refreshSessions as sessionRefreshSessions,
    exportSession as sessionExportSession,
    loadMoreSubAgents as sessionLoadMoreSubAgents,
} from './session'
import type { SubAgentDeps } from './sub_agent'

const $api = apiList as { ops: typeof opsApi; datasource: typeof datasourceApi }

/** 显式选择的模型（vendor 仅前端分组展示；providerCode 仅远程模型携带，用于网关厂商限定编码） */
export interface ModelSelection {
    code: string
    type: 'remote' | 'local'
    vendor?: string
    providerCode?: string
}

/**
 * 网关识别的模型编码：远程模型携带厂商限定（`provider_code/model_code`），
 * 使跨厂商同编码模型按所选厂商精确路由；本地模型与无厂商编码的旧偏好原样使用。
 */
function gatewayModelCode(model: ModelSelection | null | undefined): string | null {
    if (!model?.code) return null
    return model.type === 'remote' && model.providerCode ? `${model.providerCode}/${model.code}` : model.code
}

// 对话运维：ops_chat_send 驱动真实后端，AGUI + ops_db_command_* 事件流渲染
export const useOpsChatStore = defineStore('opsChat', () => {
    const sessions = ref<ChatSession[]>([])
    const currentId = ref('')
    const agentId = ref('')
    const ready = ref(false)
    /** 会话标题检索关键词 */
    const keyword = ref('')
    /** 是否展示已归档会话 */
    const showArchived = ref(false)
    /**
     * 会话类别筛选（task-82 最终版：**已勾类别的并集**）：
     * - 默认 **只勾「会话」** ⇒ 列表只显示普通会话（与 task-80/81 的默认表现一致）；
     * - 勾 `channel` ⇒ 加上渠道会话；勾 `automation` ⇒ 加上自动化类；
     * - **全不勾 ⇒ 列表为空**（允许，用户可随时再勾回来）。
     */
    const viewKinds = ref<{ normal: boolean; channel: boolean; automation: boolean }>({
        normal: true,
        channel: false,
        automation: false
    })
    /**
     * 会话元信息（`sessionKind` / `active`）：由后端 VO 登记，供标签页归属与「激活中」标识使用。
     * 不放进 `ChatSession` 是为了不动共享类型 `views/ops/types.ts`；缺字段时按
     * `sessionKindOf` 降级（id 前缀 `channel-` → channel，其余 → normal）、`active` 按 false。
     */
    const sessionMeta = ref<Record<string, { kind: SessionKind; active: boolean }>>({})

    /** 登记后端返回的会话元信息（整体替换以触发响应式更新；只增改、不删） */
    function recordSessionMeta(list: SessionMetaInput[]) {
        if (!list.length) return
        const next = { ...sessionMeta.value }
        for (const vo of list) {
            next[vo.id] = { kind: sessionKindOf(vo), active: sessionActiveOf(vo) }
        }
        sessionMeta.value = next
    }

    // ---- 会话列表增量刷新（外部改了会话表、前端没有本地动作时对账） ----
    //
    // 典型来源：渠道 `/新会话` 新建代际、渠道首条入站建行、旧代际被改历史名、
    // 后端异步建会话。这些改动**不经过前端 API**，只能靠事件或对账时机重取列表。
    // 取舍：不做定时轮询（无谓的后台开销；wechat-obs 已在渠道侧补 emit，
    // `ops_quest_created` / `ops_session_title_updated` 两个事件足以覆盖），
    // 只在「有信号」或「用户明确要看的时机」（切页签 / 从手机回到应用）各对账一次。

    /** 增量刷新去抖窗口：事件密集（一次渠道消息带多条 AGUI 事件）时合并为一次列表请求 */
    const SESSION_REFRESH_DEBOUNCE_MS = 300
    let refreshTimer: ReturnType<typeof setTimeout> | null = null
    let refreshRunning = false
    let refreshAgain = false
    /** 未知 questId 对账冷却窗口：同一 id 冷却期内只触发一次（见 `refreshUnknownQuestSession`） */
    const UNKNOWN_QUEST_REFRESH_COOLDOWN_MS = 5000
    /** 已对账过的未知 questId → 上次对账时间 */
    const lastUnknownQuestRefresh = new Map<string, number>()

    /**
     * 排队一次增量刷新（去抖合并）。刷新是**后台对账**：失败只告警，绝不影响当前会话。
     */
    function scheduleSessionRefresh(reason: string) {
        if (refreshTimer) clearTimeout(refreshTimer)
        refreshTimer = setTimeout(() => {
            refreshTimer = null
            void runSessionRefresh(reason)
        }, SESSION_REFRESH_DEBOUNCE_MS)
    }

    /** 立即增量刷新；单飞 + 尾部补跑（刷新期间到来的新请求会在本轮结束后再跑一次） */
    async function runSessionRefresh(reason: string) {
        if (refreshRunning) {
            refreshAgain = true
            return
        }
        refreshRunning = true
        try {
            do {
                refreshAgain = false
                await sessionRefreshSessions(sessionDeps)
            } while (refreshAgain)
        } catch (e) {
            console.warn('[ops-chat] 会话列表增量刷新失败（不影响当前会话）', reason, e)
        } finally {
            refreshRunning = false
        }
    }

    /** 立即刷新一次会话列表（供「切页签 / 回到应用」等需要确定性的时机直接调用） */
    async function refreshSessions(reason = 'manual') {
        await runSessionRefresh(reason)
    }

    /**
     * 事件里的 `questId` 本地不存在时的对账（`resolveSession` 调用）。
     *
     * 加**冷却**：一次渠道/后台会话运行会推送成百上千条 AGUI 事件，若不限流就会把
     * 「未知会话」放大成刷新风暴（虽然去抖 + 单飞已能吸收大部分，但长跑会话仍会持续发请求）。
     * 同一 id 冷却期内只对账一次；该会话一旦落进列表（`findSession` 命中）就不再触发。
     */
    function refreshUnknownQuestSession(questId: string) {
        const now = Date.now()
        const last = lastUnknownQuestRefresh.get(questId)
        if (last !== undefined && now - last < UNKNOWN_QUEST_REFRESH_COOLDOWN_MS) return
        lastUnknownQuestRefresh.set(questId, now)
        // 控制集合大小，避免无限增长（超过阈值时清理最早的一半）
        if (lastUnknownQuestRefresh.size > 200) {
            let i = 0
            const half = lastUnknownQuestRefresh.size >> 1
            for (const k of lastUnknownQuestRefresh.keys()) {
                if (i++ < half) lastUnknownQuestRefresh.delete(k)
                else break
            }
        }
        scheduleSessionRefresh('unknown-quest:' + questId)
    }

    /**
     * 切换某个类别的勾选（task-82：显示＝已勾类别之并集）。勾选变化是「用户明确要看列表」的
     * 时机，顺带对账一次：渠道/后端可能在别处新建或改过会话，切换筛选即应看到最新结果。
     */
    function setViewKind(kind: 'normal' | 'channel' | 'automation', checked: boolean) {
        viewKinds.value = { ...viewKinds.value, [kind]: checked }
        void runSessionRefresh('view:' + kind + '=' + checked)
    }

    function sessionKindOfId(id: string): SessionKind {
        return sessionMeta.value[id]?.kind ?? 'normal'
    }

    /** 该会话是否为「激活中」的渠道会话（激活中的渠道会话不可归档） */
    function isActiveSession(id: string): boolean {
        return sessionMeta.value[id]?.active === true
    }

    const current = computed(() => {
        // 仅考虑未归档的会话；全部归档时 current 为空，页面展示欢迎页
        const activeSessions = sessions.value.filter((s) => !s.archived)
        return (
            activeSessions.find((s) => s.id === currentId.value) ?? activeSessions[0]
        )
    })

    /** 正在进行的同批工具权限决策提交数（提交期间同样阻塞继续问答，防止竞态） */
    const submittingBatch = ref(0)

    /**
     * 当前会话是否存在未全部提交的工具权限确认：
     * 只要还有工具待决策、或同批决策正在提交中，就禁止继续问答，
     * 必须等本批全部工具都决策并提交成功后才恢复发送。
     */
    const hasPendingToolConfirm = computed(() => {
        const s = current.value
        if (!s) return false
        return (
            submittingBatch.value > 0 ||
            s.messages.some((m) =>
                m.toolCalls?.some((t) => t.permission?.decision === 'pending')
            )
        )
    })

    /** 正在进行的同批 askUser 提问回答提交数（提交期间同样阻塞继续问答，防止竞态） */
    const submittingAskBatch = ref(0)

    /**
     * 当前会话是否存在未全部回答的 askUser 提问：
     * 只要还有提问卡片未回答、或同批回答正在提交中，就禁止继续问答，
     * 必须等本批全部提问都回答并提交成功后才恢复发送。
     */
    const hasPendingAskUser = computed(() => {
        const s = current.value
        if (!s) return false
        return (
            submittingAskBatch.value > 0 ||
            s.messages.some((m) =>
                m.toolCalls?.some((t) => t.askUser && !t.askUser.answered)
            )
        )
    })

    /**
     * 自动排查会话判定：告警联动排查/修复自动创建的 quest。
     * 后端以 quest_type「告警分析处理」持久化标记（ops_alert_report.rs QUEST_TYPE_ALERT_ANALYSIS），
     * 历史数据可能缺该标记，兜底匹配标题前缀「[自动排查]」。
     */
    function isAutoQuestSession(s: ChatSession): boolean {
        return s.questType === '告警分析处理' || s.title.startsWith('[自动排查]')
    }

    /**
     * 会话是否属于当前筛选（task-82 最终版：**显示＝已勾类别的并集**）：
     * - 默认只勾 `normal` ⇒ 只显示普通会话（与 task-80/81 默认表现一致）；
     * - 勾 `channel` ⇒ 普通 + 渠道；勾 `automation` ⇒ 普通 + 自动化；三勾 ⇒ 三类都显示；
     * - **全不勾 ⇒ 全部返回 false ⇒ 列表为空**（用户明确允许）。
     * 归类沿用既有判定（`sessionKindOfId` / `isAutoQuestSession`），不另立第二套；
     * `automation` = 后端 `sessionKind === 'inspection'` **∪** 既有 `isAutoQuestSession`。
     */
    function matchesSessionView(s: ChatSession): boolean {
        const kind = sessionKindOfId(s.id)
        if (kind === 'channel') return viewKinds.value.channel
        if (kind === 'inspection' || isAutoQuestSession(s)) return viewKinds.value.automation
        return viewKinds.value.normal
    }

    /**
     * 会话历史列表：按**当前勾选的类别并集**（task-82：默认只勾「会话」；全不勾＝空列表）
     * + 归档开关 + 关键词过滤，再排序输出。
     *
     * 排序键 = **激活中（active）恒在顶部 → 其余按 `updatedAt` 倒序**。
     * 「active 优先」是用户明确要求（「激活的永远显示在顶部」）：渠道里当前代际是用户的
     * 主入口，而 `/新会话` 会把旧代际改名并刷新其 `update_time`，只按时间倒序时刚被顶替的
     * 历史行会压到激活行之上（真机截图的顺序问题）。`active` 判定沿用既有
     * `isActiveSession()`（内部即 `sessionActiveOf` / 后端 `active` 字段 + id 前缀降级），
     * 不另立第二套判定。
     *
     * 置顶说明：会话列表**没有**置顶（钉子）语义 —— `ChatSession` / `OpsChatSession` 均无
     * pinned 字段，行渲染也不引用；`stores/pinnedMenu.ts` 的钉子只固定「更多菜单」里的菜单项，
     * 与会话排序无关。故本排序不存在「钉子 > 激活」的优先级冲突。
     *
     * 该排序对三种筛选统一生效；非渠道筛选没有 active 行，行为与改动前一致（纯时间倒序）。
     */
    const visibleSessions = computed(() => {
        const kw = keyword.value.trim().toLowerCase()
        return sessions.value
            .filter((s) => {
                if (!matchesSessionView(s)) return false
                if (!showArchived.value && s.archived) return false
                if (kw && !s.title.toLowerCase().includes(kw)) return false
                return true
            })
            .sort((a, b) => {
                const aActive = isActiveSession(a.id)
                const bActive = isActiveSession(b.id)
                if (aActive !== bActive) return aActive ? -1 : 1
                return b.updatedAt - a.updatedAt
            })
    })

    let initPromise: Promise<void> | null = null
    let listenersStarted = false
    const unlisteners: UnlistenFn[] = []

    /** 已加载历史消息的会话 ID（避免重复回放覆盖进行中的实时消息） */
    const loadedSessions = new Set<string>()

    /** AGUI 事件幂等去重集合：key = `${sessionId}:${type}:${id}` */
    const seenEvents = new Set<string>()

    /**
     * 已封存的流式消息：key = `${sessionId}:R|T:${messageId}`。
     * 历史回放已重建完整思考/正文（或 live 收到对应 END）后封存，
     * 迟到的重复 CHUNK 据此丢弃，避免回放与实时流重叠时内容重复追加。
     */
    const sealedChunks = new Set<string>()

    /** 最近一次 send 的会话：ops_db_command_* 事件不带 sessionId，新卡片路由到它 */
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
    /** 数据源 SQL 确认流的 messageId 集合（ops_db_command_* 事件注册，confirm/cancel 路由用） */
    const dbConfirmIds = new Set<string>()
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
    const subAgentHistory = new Map<string, SubAgentPageState>()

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
            // 复用最后一条空内容的 agent 消息（由 TOOL_CALL_START / REASONING_START 等提前创建的占位），
            // 避免工具卡片和文本内容被拆成两条独立消息导致重复显示。
            const last = session.messages[session.messages.length - 1]
            if (last && last.role === 'agent' && !last.content) {
                last.id = messageId
                msg = last
            } else {
                msg = { id: messageId, role: 'agent', content: '', ts: Date.now() }
                session.messages.push(msg)
            }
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
     * 工具调用宿主消息：始终复用最近一条 agent 消息，确保思考、
     * 工具调用、中间文本汇聚为同一条消息，避免拆分为多条消息
     * 导致一个回答出现多个"执行过程"区域。
     */
    function ensureToolHostMessage(session: ChatSession): ChatMessage {
        const last = session.messages[session.messages.length - 1]
        if (last && last.role === 'agent') {
            session.updatedAt = Date.now()
            return last
        }
        const msg: ChatMessage = { id: uid(), role: 'agent', content: '', ts: Date.now() }
        session.messages.push(msg)
        session.updatedAt = Date.now()
        return msg
    }

    /** 递归清除子智能体执行卡片的 running 标志 */
    function clearSubAgentRunning(node: SubAgentExecution) {
        node.running = false
        node.children.forEach(clearSubAgentRunning)
    }

    /** RUN 结束兜底：仍未 resolve 的卡片清掉 pending（结果由各自 ops_command_* 事件填充） */
    function settlePending(session: ChatSession) {
        session.messages.forEach((m) => {
            if (m.pending) m.pending = false
            if (m.streaming) m.streaming = false
            if (m.reasoningStreaming) m.reasoningStreaming = false
            // 运行真正结束时仍待确认的权限卡片按已拒绝收尾，避免永远悬在待确认态
            m.toolCalls?.forEach((t) => {
                if (t.permission?.decision === 'pending') {
                    t.permission.decision = 'cancelled'
                    t.permission.cancelReason = '运行已结束，未确认'
                    t.permission.submitted = true
                }
                // 脚本工具确认流：运行结束时仍未确认的按已取消收尾
                if (t.confirmPending) {
                    t.confirmPending = false
                    t.confirmResult = { output: '运行已结束，未确认', status: 'cancelled' }
                }
            })
            // 兜底清除子智能体 running 标志，防止 RUN_FINISHED 路由丢失导致状态残留
            if (m.subAgent) clearSubAgentRunning(m.subAgent)
        })
    }

    /**
     * 事件 → 会话路由：conversationId 是每次运行随机生成的 UUID，
     * 命中已知绑定直接用；未命中且正处于 send 后的等待窗口则绑定到该会话；
     * 无 conversationId（如 stream_chat 兜底的 RUN_ERROR）路由到等待中的会话。
     * 命中后记录 lastRunSessionId，供子智能体事件（独立 conversationId）路由。
     */
    function resolveSession(payload: AguiPayload): ChatSession | undefined {
        // 后台自动 quest（告警分析处理/定时巡检等）的会话由后端异步创建，
        // 其 AGUI 事件携带 questId（=会话 ID），直接按会话 ID 路由；
        // conversationId 为随机 UUID，命中后补绑，供后续事件与 RUN 收尾解绑
        const questId = typeof payload.questId === 'string' ? payload.questId : ''
        if (questId) {
            const s = findSession(questId)
            if (s) {
                const convId = typeof payload.conversationId === 'string' ? payload.conversationId : ''
                if (convId) convToSession.set(convId, s.id)
                lastRunSessionId = s.id
                return s
            }
            // questId 在本地不存在：该会话由**外部**建行（渠道 `/新会话` 的新代际、渠道首条入站、
            // 后端异步建会话，或 `ops_quest_created` 尚未到达的竞态）。事件本身仍按原逻辑丢弃路由，
            // 但这里触发一次增量刷新：新会话无需手动刷新即出现在对应页签（渠道会话带「激活中」）。
            // 带冷却，避免长跑会话的流式事件把它放大成刷新风暴。
            refreshUnknownQuestSession(questId)
        }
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
     * 且无独立会话，命中已知绑定直接用；否则路由到最近一次主智能体事件命名的会话。
     *
     * 路由兜底（优先级从高到低）：
     *   1. convToSession 已有该 conversationId 的绑定 → 直接用
     *   2. bySubAgentInvocation 已有该 invocationId 的节点 → 用其 sessionId（事件乱序兜底）
     *   3. lastRunSessionId（最近一次主智能体事件命中的会话）→ 新建绑定
     */
    function resolveSubAgentSession(payload: AguiPayload): ChatSession | undefined {
        const convId = typeof payload.conversationId === 'string' ? payload.conversationId : ''
        // 1) 已有会话绑定直接命中
        if (convId) {
            const bound = convToSession.get(convId)
            if (bound) {
                const s = findSession(bound)
                if (s) return s
            }
        }
        // 2) 子代理节点已存在（事件乱序 / RUN_FINISHED 后到达），按节点归属路由
        const sub = payload.subAgent as SubAgentRef | undefined
        const invocationId = typeof sub?.invocationId === 'string' ? sub.invocationId : ''
        if (invocationId) {
            const entry = bySubAgentInvocation.get(invocationId)
            if (entry) {
                const s = findSession(entry.sessionId)
                if (s) {
                    // 顺带补绑 conversationId，避免后续事件再走兜底
                    if (convId) convToSession.set(convId, s.id)
                    return s
                }
            }
        }
        // 3) 回退到最近主会话
        const session = lastRunSessionId ? findSession(lastRunSessionId) : undefined
        if (session && convId) convToSession.set(convId, session.id)
        return session
    }

    // ---- 构建子依赖对象 ----

    const subAgentDeps: SubAgentDeps = {
        bySubAgentInvocation,
        byToolCallId,
        convToSession,
        findSession,
        findMessage,
        ensureToolHostMessage,
        formatToolArgs,
    }

    // ---- 构建 deps 对象，供子模块函数调用 ----

    const eventDeps: EventHandlerDeps = {
        get sessions() { return sessions.value },
        get current() { return current.value },
        get activeSessionId() { return activeSessionId },
        get expectingSessionId() { return expectingSessionId },
        get lastRunSessionId() { return lastRunSessionId },
        get listenersStarted() { return listenersStarted },
        isMock,
        byConfirmId,
        dbConfirmIds,
        byExecutorId,
        byToolCallId,
        byReasoningId,
        bySubAgentInvocation,
        convToSession,
        lastTextMsgId,
        runStartedAt,
        unlisteners,
        seenEvents,
        sealedChunks,
        recordSessionMeta,
        scheduleSessionRefresh,
        findSession,
        findMessage,
        ensureTextMessage,
        ensureReasoningMessage,
        ensureToolHostMessage,
        settlePending,
        resolveSession,
        resolveSubAgentSession,
        chunkThrottle,
        $api: $api as unknown as EventHandlerDeps['$api'],
        setActiveSessionId: (id: string) => { activeSessionId = id },
        setExpectingSessionId: (id: string) => { expectingSessionId = id },
        setLastRunSessionId: (id: string) => { lastRunSessionId = id },
        setListenersStarted: (v: boolean) => { listenersStarted = v },
        subAgentDeps,
    }

    const sessionDeps: SessionDeps = {
        get sessions() { return sessions.value },
        get currentId() { return currentId.value },
        get showArchived() { return showArchived.value },
        get agentId() { return agentId.value },
        get ready() { return ready.value },
        loadedSessions,
        seenEvents,
        sealedChunks,
        subAgentHistory,
        byConfirmId,
        dbConfirmIds,
        byExecutorId,
        byToolCallId,
        byReasoningId,
        bySubAgentInvocation,
        convToSession,
        lastTextMsgId,
        runStartedAt,
        get lastRunSessionId() { return lastRunSessionId },
        get expectingSessionId() { return expectingSessionId },
        get initPromise() { return initPromise },
        get listenersStarted() { return listenersStarted },
        isMock,
        sessionsRef: sessions,
        currentIdRef: currentId,
        agentIdRef: agentId,
        readyRef: ready,
        findSession,
        sessionKindOfId,
        setCurrentId: (id: string) => { currentId.value = id },
        setAgentId: (id: string) => { agentId.value = id },
        setReady: (v: boolean) => { ready.value = v },
        setActiveSessionId: (id: string) => { activeSessionId = id },
        setExpectingSessionId: (id: string) => { expectingSessionId = id },
        setLastRunSessionId: (id: string) => { lastRunSessionId = id },
        setListenersStarted: (v: boolean) => { listenersStarted = v },
        setInitPromise: (p: Promise<void> | null) => { initPromise = p },
        addLoadedSession: (id: string) => { loadedSessions.add(id) },
        removeLoadedSession: (id: string) => { loadedSessions.delete(id) },
        ensureListeners: () => ensureListeners(eventDeps),
        recordSessionMeta,
        $api: $api as unknown as SessionDeps['$api'],
    }

    // ---- 当前会话子智能体历史分页状态 ----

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
        await sessionLoadMoreSubAgents(session.id, sessionDeps)
    }

    // ---- 会话管理 ----

    async function loadHistory(sessionId: string) {
        return sessionLoadHistory(sessionId, sessionDeps)
    }

    async function init() {
        return sessionInit(sessionDeps)
    }

    async function newSession(serverIds: string[], title: string, datasourceIds?: string[]) {
        return sessionNewSession(serverIds, title, sessionDeps, datasourceIds)
    }

    async function select(id: string) {
        return sessionSelect(id, sessionDeps)
    }

    async function removeSession(id: string) {
        return sessionRemoveSession(id, sessionDeps)
    }

    /** 删除某条用户问题（含其回答）及其后续所有对话 */
    async function removeMessagesFrom(messageId: string) {
        const session = current.value
        if (!session) return
        return sessionRemoveMessagesFrom(session.id, messageId, sessionDeps)
    }

    async function toggleArchive(id: string) {
        return sessionToggleArchive(id, sessionDeps)
    }

    /** 重命名会话（用户备注名；成功后就地更新标题，不整页重载） */
    async function renameSession(id: string, title: string) {
        return sessionRenameSession(id, title, sessionDeps)
    }

    async function bindTargets(serverIds: string[], datasourceIds: string[]) {
        return sessionBindTargets(serverIds, datasourceIds, sessionDeps)
    }

    /**
     * 会话模型偏好落库（写入 quest_info，供消息队列/无状态恢复路径回退读取；
     * 自动选择传 null 置回默认）。落库失败不影响本次发送。
     */
    async function updateModelPreference(model: ModelSelection | null) {
        const session = current.value
        if (!session) return
        try {
            await $api.ops.questModelUpdate(session.id, gatewayModelCode(model), model?.type ?? null)
        } catch {
            // 偏好落库失败静默，下次选择时重试
        }
    }

    async function searchSessions(kw: string) {
        return sessionSearchSessions(kw, sessionDeps)
    }

    async function exportSession(id: string, savePath?: string) {
        return sessionExportSession(id, sessionDeps, savePath)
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

    async function send(
        text: string,
        files?: ChatUploadFile[],
        attachments?: ChatAttachment[],
        model?: ModelSelection | null,
        annotations?: ChatAnnotation[]
    ) {
        await init()
        const session = current.value
        if (!session) return
        const wasResponding = session.isResponding
        const messageId = uid()
        session.messages.push({
            id: messageId,
            role: 'user',
            content: text,
            attachments,
            // 评论元数据仅前端展示用；发送文本由 composeAnnotatedContent 自包含拼接
            annotations: annotations?.length ? annotations : undefined,
            // 运行中追加的消息需要等待 ReAct 循环消费，明确显示其排队状态。
            queued: wasResponding,
            ts: Date.now(),
        })
        session.updatedAt = Date.now()
        activeSessionId = session.id
        session.isResponding = true
        // 标记等待运行：首个携带随机 conversationId 的 AGUI 事件将绑定到本会话
        expectingSessionId = session.id
        try {
            await $api.ops.chatSend(
                session.id,
                // 评论随 content 拼接发送（落库/回放/模型上下文自包含，回放时拆解恢复）
                composeAnnotatedContent(text, annotations ?? []),
                files,
                gatewayModelCode(model),
                model?.type ?? null
            )
        } catch (e) {
            if (expectingSessionId === session.id) expectingSessionId = ''
            // 发送被拒绝（智能体运行/暂停恢复窗口等）：回滚乐观添加的用户消息，
            // 避免界面留下一条后端从未受理的消息；错误提示由 invoke 层统一弹出
            const idx = session.messages.findIndex((m) => m.id === messageId)
            if (idx >= 0) session.messages.splice(idx, 1)
            session.isResponding = wasResponding
            throw e
        }
    }

    async function confirm(messageId: string) {
        // 仅数据源 SQL 确认流（§10.5）保留消息级确认；13 个 gate 工具已统一走
        // 引擎权限卡（TOOL_PERMISSION_REQUEST → confirmTool），ops_chat_confirm 已删除
        if (!dbConfirmIds.has(messageId)) return
        await $api.datasource.sqlConfirm(messageId)
        const ref_ = byConfirmId.get(messageId)
        const msg = ref_ ? findMessage(ref_) : undefined
        if (msg) msg.confirmed = true
    }

    async function cancel(messageId: string, reason?: string) {
        if (!dbConfirmIds.has(messageId)) return
        await $api.datasource.sqlCancel(messageId, reason)
    }

    /**
     * 回答 askUser 提问：乐观标记已答，失败回滚。
     * 同批（同一 conversationId）多个提问须全部回答后才统一提交后端：
     * 本地先记录回答，同批仍有未回答提问时暂不提交；全部回答完毕后一次性提交本批
     * （后端对同批权限工具做混合批次门控——未全部决策时只落库不续跑；但同批多个
     * 提问仍须前端全部回答后一次性提交，否则后端会带着未回答的悬空 askUser 续跑）。
     * conversationId 取自事件（TOOL_CALL_END 携带，历史回放同样保留），questId 即会话 ID。
     */
    async function answerAskUser(messageId: string, toolCallId: string, answer: string) {
        const session = current.value
        if (!session) return
        const msg = session.messages.find((m) => m.id === messageId)
        const tool = msg?.toolCalls?.find((t) => t.id === toolCallId)
        if (!tool?.askUser || tool.askUser.answered) return
        tool.askUser.answered = true
        tool.askUser.answerText = answer
        // 同批仍有未回答提问：等待用户全部回答后再统一提交
        const convId = tool.askUser.conversationId ?? ''
        if (askBatchHasPending(session, convId)) return
        await submitAskBatch(session, convId)
    }

    /** 同批（同一 conversationId）是否仍有未回答的 askUser 提问（conversationId 为空时视为单批立即提交） */
    function askBatchHasPending(session: ChatSession, conversationId: string): boolean {
        if (!conversationId) return false
        return session.messages.some((m) =>
            m.toolCalls?.some(
                (t) =>
                    t.askUser &&
                    (t.askUser.conversationId ?? '') === conversationId &&
                    !t.askUser.answered
            )
        )
    }

    /** 提交同批所有已回答且未提交过的 askUser 提问；提交失败时整批回滚为未回答，供用户重新回答 */
    async function submitAskBatch(session: ChatSession, conversationId: string) {
        submittingAskBatch.value++
        try {
            // 仅收集已回答但尚未提交成功的提问：历史上已提交的答案（submitted=true）不再重复提交，
            // 否则后端会因"该问题已提交过回答"拒绝整批
            const batch = session.messages
                .flatMap((m) => (m.toolCalls ?? []).map((t) => t))
                .filter(
                    (t) =>
                        !!t.askUser &&
                        (t.askUser.conversationId ?? '') === conversationId &&
                        t.askUser.answered &&
                        !t.askUser.submitted
                )
            if (!batch.length) {
                session.waitingAskUser = false
                return
            }
            const answers = batch.map((t) => ({
                toolCallId: t.id,
                answer: t.askUser!.answerText ?? '',
            }))
            try {
                await $api.ops.answerAskUser(conversationId, answers, session.id)
            } catch (e) {
                // 整批回滚为未回答，供用户重新回答
                batch.forEach((t) => {
                    t.askUser!.answered = false
                    t.askUser!.answerText = undefined
                })
                session.waitingAskUser = true
                throw e
            }
            // 提交成功：标记已提交，后续同 conversationId 的新批次不再重复带上这些答案
            batch.forEach((t) => {
                t.askUser!.submitted = true
            })
            session.waitingAskUser = false
            // 本批全部提交成功：后端即将恢复对话，标记正在回复；
            // 同批仍有待确认工具时后端延迟续跑（等全部确认后再恢复），不标记
            if (
                !session.messages.some((m) =>
                    m.toolCalls?.some((t) => t.permission?.decision === 'pending')
                )
            ) {
                session.isResponding = true
            }
        } finally {
            submittingAskBatch.value--
        }
    }

    /**
     * 确认/拒绝工具执行权限（TOOL_PERMISSION_REQUEST 卡片）：乐观更新，失败回滚。
     * 同批（同一 conversationId）多个待确认工具由前端整合：全部决策后才一次性批量提交后端
     * （confirm_tool_executions；后端仅记录决策并立即返回，确认后的统一执行在后台 resume
     * 路径完成）；同批仍有待决策工具时暂不提交（卡片显示"已确认（等待同批）"）。
     * 恢复的对话流沿用同一 conversationId 绑定（应用重启后由 submitPermissionBatch 提前补绑）。
     */
    async function confirmTool(messageId: string, toolCallId: string, confirmed: boolean, cancelReason?: string) {
        const session = current.value
        if (!session) return
        const msg = session.messages.find((m) => m.id === messageId)
        const tool = msg?.toolCalls?.find((t) => t.id === toolCallId)
        const permission = tool?.permission
        if (!permission || permission.decision !== 'pending') return
        permission.decision = confirmed ? 'confirmed' : 'cancelled'
        permission.cancelReason = confirmed ? undefined : cancelReason
        permission.submitted = false
        // 同批仍有待决策工具：等待用户全部决策后再统一提交
        if (batchHasPendingDecision(session, permission.conversationId)) return
        await submitPermissionBatch(session, permission.conversationId)
    }

    /** 同批（同一 conversationId）是否仍有待决策的工具权限（conversationId 为空时视为单批立即提交） */
    function batchHasPendingDecision(session: ChatSession, conversationId: string): boolean {
        if (!conversationId) return false
        return session.messages.some((m) =>
            m.toolCalls?.some(
                (t) =>
                    t.permission?.conversationId === conversationId &&
                    t.permission.decision === 'pending'
            )
        )
    }

    /**
     * 提交同批所有已决策且尚未提交的工具权限决策。
     * 整批一次提交（后端仅记录决策并立即返回，确认后的工具统一执行在后台 resume
     * 路径完成，确认接口不再阻塞在工具执行/二次确认等待上）；
     * 提交失败时整批回滚为待确认，供用户重新决策。
     */
    async function submitPermissionBatch(session: ChatSession, conversationId: string) {
        submittingBatch.value++
        try {
            const batch = session.messages
                .flatMap((m) =>
                    (m.toolCalls ?? []).map((t) => ({ messageId: m.id, tool: t }))
                )
                .filter(
                    ({ tool }) =>
                        tool.permission?.conversationId === conversationId &&
                        tool.permission.decision !== 'pending' &&
                        !tool.permission.submitted
                )
            if (batch.length) {
                // 恢复的对话流沿用同一 conversationId：应用重启后无绑定，提前补绑
                // 使提交后恢复的事件（TOOL_CALL_END / TEXT_MESSAGE_* / RUN_FINISHED）可路由到本会话
                const hadBinding = convToSession.has(conversationId)
                if (!hadBinding && conversationId) {
                    convToSession.set(conversationId, session.id)
                }
                try {
                    await $api.ops.confirmToolExecutions({
                        conversationId,
                        questId: session.id,
                        decisions: batch.map(({ tool }) => ({
                            toolCallId: tool.id,
                            confirmed: tool.permission!.decision === 'confirmed',
                            toolName: tool.permission!.toolName,
                            cancelReason: tool.permission!.cancelReason,
                        })),
                    })
                } catch (e) {
                    // 整批回滚为待确认，供用户重新决策
                    batch.forEach(({ tool }) => {
                        tool.permission!.decision = 'pending'
                        tool.permission!.cancelReason = undefined
                        tool.permission!.submitted = false
                    })
                    if (!hadBinding) convToSession.delete(conversationId)
                    throw e
                }
                batch.forEach(({ tool }) => {
                    tool.permission!.submitted = true
                })
            }
            // 本批全部提交成功：后端即将恢复对话，标记正在回复；
            // 同批仍有待回答提问时后端延迟续跑（等全部回答后再恢复），不标记
            if (
                !session.messages.some((m) =>
                    m.toolCalls?.some((t) => t.askUser && !t.askUser.answered)
                )
            ) {
                session.isResponding = true
            }
        } finally {
            submittingBatch.value--
        }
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
        session.waitingAskUser = false
        session.messages.forEach((m) => {
            if (m.queued) m.queued = false
            if (m.pending && !m.result) {
                m.pending = false
                m.result = { output: '已停止运行', status: 'cancelled' }
            }
            m.toolCalls?.forEach((t) => {
                if (t.permission?.decision === 'pending') {
                    t.permission.decision = 'cancelled'
                    t.permission.cancelReason = '已停止运行'
                    t.permission.submitted = true
                }
                // 脚本工具确认流：停止时仍未确认的按已取消收尾
                if (t.confirmPending) {
                    t.confirmPending = false
                    t.confirmResult = { output: '已停止运行', status: 'cancelled' }
                }
            })
            if (m.streaming) m.streaming = false
            if (m.reasoningStreaming) m.reasoningStreaming = false
            // 停止时一并清除子智能体 running 标志
            if (m.subAgent) clearSubAgentRunning(m.subAgent)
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

    // 会话历史回放：ops_chat_history 从 event_record 拉取持久化的 AGUI 事件 + ops_db_command_* 事件，
    // 前端 replayHistory 重放为消息流（用户输入取自 RUN_STARTED.input.question）。
    // ops_db_command_* 事件在 OpsSharedDeps::emit 中持久化到 event_record，
    // 历史回放可恢复数据源 SQL 确认卡片（pending / confirmed / cancelled / finished）。

    return {
        sessions,
        currentId,
        current,
        hasPendingToolConfirm,
        hasPendingAskUser,
        ready,
        keyword,
        showArchived,
        viewKinds,
        setViewKind,
        matchesSessionView,
        sessionKindOfId,
        isActiveSession,
        visibleSessions,
        refreshSessions,
        scheduleSessionRefresh,
        init,
        newSession,
        select,
        send,
        stop,
        confirm,
        cancel,
        answerAskUser,
        confirmTool,
        removeSession,
        removeMessagesFrom,
        toggleArchive,
        renameSession,
        bindTargets,
        updateModelPreference,
        exportSession,
        loadHistory,
        subAgentMore,
        loadMoreSubAgents,
    }
})
