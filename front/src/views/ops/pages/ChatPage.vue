<script setup lang="ts">
import { ref, computed, nextTick, watch, reactive, onMounted, onActivated, onBeforeUnmount } from 'vue'
import { ElMessage, ElMessageBox } from 'element-plus'
import { useResizeObserver, useScroll } from '@vueuse/core'
import XSender from 'x-sender'
import type { Options as XSenderOptions, MentionItem, TriggerItem, TriggerConfig } from 'x-sender'
import 'x-sender/lib/XSender.css'
import {
    Send,
    MessageSquare,
    Square,
    Download,
    Plus,
    ShieldCheck,
    Server,
    LayoutDashboard,
    Network,
    CalendarClock,
    ScrollText,
    Search,
    Bot,
    X,
    ImageIcon,
    FileText,
    History,
    Loader2,
    MoreHorizontal,
    ArrowDown,
    ChevronDown,
    ChevronLeft,
    ChevronRight,
    Sparkles,
    ChevronsDownUp,
    Lock,
    Quote,
    MessageSquareText,
    Gauge,
    Database,
    PieChart,
} from 'lucide-vue-next'
import ChatMessage from '../components/ChatMessage.vue'
import ServerMultiSelect from '../components/ServerMultiSelect.vue'
import { useOpsChatStore } from '../stores/chat'
import { useOpsServersStore } from '../stores/servers'
import { useOpsDatasourcesStore } from '../stores/datasources'
import { usePersonAiStore } from '../stores/personAi'
import { riskMeta, serverStatusMeta } from '../meta'
import type { QuickTemplate, Server as OpsServer } from '../types'
import type { ChatMessage as ChatMessageType } from '../types'
import { hasProcessContent, isMessageAnswering, hasPinnedCards } from '../stores/chat/types'
import {
    mountChatAnnotationSelection,
    mountChatAnnotationPreviews,
    openChatAnnotationEditor,
    annotationTooltip,
    type ChatAnnotation,
} from '@/utils/chatAnnotations'
import '@/utils/chatAnnotations.css'
import opsApi from '@/api/moudels/ops'
import type { ChatUploadFile, QuickAction } from '@/api/moudels/ops'
import type { ChatAttachment } from '../types'
import skillApi from '@/api/moudels/skill'
import mcpApi from '@/api/moudels/mcp'
import type { McpServerItem } from '@/api/moudels/mcp'
import configApi from '@/api/moudels/config'
import type { ChatModelOption } from '@/api/moudels/config'
import { isTauri } from '@/utils/tauri'
import { useFeedbackAvoidanceTarget } from '@/utils/feedbackAvoidance'
import { save as saveDialog } from '@tauri-apps/plugin-dialog'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'

// keep-alive 按组件名缓存：切换路由时对话页不卸载，AG-UI 事件流保持接收
defineOptions({ name: 'OpsChatPage' })

const quickTemplates: QuickTemplate[] = [
    { id: 'q1', label: '磁盘占用', prompt: '查看磁盘占用情况', risk: 'safe' },
    { id: 'q2', label: '内存状态', prompt: '看一下内存使用情况', risk: 'safe' },
    { id: 'q3', label: 'CPU 占用', prompt: '查看 CPU 占用情况', risk: 'safe' },
    { id: 'q4', label: '查慢日志', prompt: '检查最近的慢查询日志', risk: 'safe' },
    { id: 'q5', label: '清理日志', prompt: '清理 7 天前的日志文件', risk: 'high' },
    { id: 'q6', label: '进程 TOP', prompt: '查看 CPU 占用最高的进程', risk: 'safe' },
]

const chat = useOpsChatStore()
const servers = useOpsServersStore()
const datasources = useOpsDatasourcesStore()

// ---- 回合分组与共享折叠：一次问答（一个用户问题及其 agent 回答）只允许一个"执行过程"折叠 ----

/** 回合内消息条目：key 为 v-for 唯一标识，防重复 messageId 导致 key 冲突 */
interface ChatTurnMsg {
    key: string
    msg: ChatMessageType
}

/** 回合：用户消息开启新回合，其后 agent 消息归入同一回合（含子智能体卡片等独立消息） */
interface ChatTurn {
    id: string
    messages: ChatTurnMsg[]
}

const turns = computed<ChatTurn[]>(() => {
    const msgs = chat.current?.messages ?? []
    const result: ChatTurn[] = []
    // 历史异常数据/回放可能出现重复 messageId：同一 id 再次出现时 key 追加出现序号
    // 保证唯一，避免 v-for 重复 key 触发 Vue 卸载崩溃（Cannot read properties of null (reading 'type')）
    const idCount = new Map<string, number>()
    for (const m of msgs) {
        const n = idCount.get(m.id) ?? 0
        idCount.set(m.id, n + 1)
        const key = n > 0 ? `${m.id}#${n}` : m.id
        if (m.role === 'user') {
            result.push({ id: `turn-${key}`, messages: [{ key, msg: m }] })
        } else if (result.length) {
            result[result.length - 1].messages.push({ key, msg: m })
        } else {
            result.push({ id: `turn-${key}`, messages: [{ key, msg: m }] })
        }
    }
    return result
})

/** 回合级"执行过程"折叠状态（一个回答共享同一个折叠） */
const turnOpen = reactive<Record<string, boolean>>({})

/** 回合是否正在回答中（任一条消息仍在输出/执行） */
const turnAnswering = computed<Record<string, boolean>>(() => {
    const map: Record<string, boolean> = {}
    for (const t of turns.value) {
        map[t.id] = t.messages.some(({ msg }) => isMessageAnswering(msg))
    }
    return map
})

/** 回合内是否存在固定卡（任一消息有待确认/待回答卡片）：折叠时折叠框保持显示以露出固定卡 */
const turnPinned = computed<Record<string, boolean>>(() => {
    const map: Record<string, boolean> = {}
    for (const t of turns.value) {
        map[t.id] = t.messages.some(({ msg }) => hasPinnedCards(msg))
    }
    return map
})

/**
 * 回合是否已收到最终回答（驱动执行过程的默认展开/收起：回答中默认展开，收到后自动收起）。
 * 非末尾回合：后续已有新问答，必然已收到最终回答；
 * 末尾回合：需同时满足"不再回答 + 运行已结束（非挂起等待用户）+ 无待确认/待回答操作（含提交中）"。
 * 执行中与暂停等待（脚本确认 / askUser 提问 / 工具权限确认）期间均判定未收到，保持展开。
 */
const turnReceived = computed<Record<string, boolean>>(() => {
    const map: Record<string, boolean> = {}
    const session = chat.current
    const lastId = turns.value.length ? turns.value[turns.value.length - 1].id : ''
    for (const t of turns.value) {
        if (t.id !== lastId) {
            map[t.id] = true
            continue
        }
        map[t.id] =
            !(turnAnswering.value[t.id] ?? false) &&
            !session?.isResponding &&
            !session?.waitingAskUser &&
            !chat.hasPendingAskUser &&
            !chat.hasPendingToolConfirm &&
            !(turnPinned.value[t.id] ?? false)
    }
    return map
})

/** 回合内的 agent 消息列表（供折叠头做回合级摘要统计：工具数/思考段数等） */
const turnAgentMsgs = computed<Record<string, ChatMessageType[]>>(() => {
    const map: Record<string, ChatMessageType[]> = {}
    for (const t of turns.value) {
        map[t.id] = t.messages.filter(({ msg }) => msg.role === 'agent').map(({ msg }) => msg)
    }
    return map
})

/** 回答进行中的秒级时钟：驱动回合耗时的实时刷新（回合结束后停止计时） */
const nowTick = ref(Date.now())
let tickTimer: number | undefined
const anyTurnAnswering = computed(() => turns.value.some((t) => turnAnswering.value[t.id]))
watch(
    anyTurnAnswering,
    (answering) => {
        if (answering && tickTimer === undefined) {
            nowTick.value = Date.now()
            tickTimer = window.setInterval(() => {
                nowTick.value = Date.now()
            }, 1000)
        } else if (!answering && tickTimer !== undefined) {
            window.clearInterval(tickTimer)
            tickTimer = undefined
        }
    },
    { immediate: true }
)
onBeforeUnmount(() => {
    if (tickTimer !== undefined) window.clearInterval(tickTimer)
})

/**
 * 回合耗时（ms）：用户提问时间（RUN_STARTED）到回合内最后一个过程事件结束时间。
 * 文本消息 ts 在 TEXT_MESSAGE_END 时刷新为完成时间（实时/回放一致），工具条目用 finishedAt；
 * 回答进行中以当前时间为终点实时累计，等待用户确认（暂停）时停在最后事件时间。
 */
const turnDuration = computed<Record<string, number>>(() => {
    const map: Record<string, number> = {}
    for (const t of turns.value) {
        const start = t.messages[0]?.msg.ts
        if (!start) continue
        let end = 0
        for (const { msg } of t.messages) {
            if (msg.role !== 'agent') continue
            end = Math.max(end, msg.ts)
            for (const tool of msg.toolCalls ?? []) {
                end = Math.max(end, tool.finishedAt ?? tool.ts)
            }
        }
        if (turnAnswering.value[t.id]) end = Math.max(end, nowTick.value)
        if (end > start) map[t.id] = end - start
    }
    return map
})

/** 每回合渲染"执行过程"折叠头的消息：该回合第一条含过程内容或过程文本的 agent 消息。
 *  返回消息对象本身而非 id：历史异常数据可能出现重复 messageId，按 id 比较会让多条消息同时渲染折叠头 */
function turnHeaderMsg(turn: ChatTurn): ChatMessageType | undefined {
    return turn.messages.find(
        ({ msg }) => msg.role === 'agent' && (hasProcessContent(msg) || isProcessOnly(turn, msg))
    )?.msg
}

/**
 * 是否为仅过程消息（非最终回答的 agent 文本消息）。
 * 除回合内最后一条有实际内容的 agent 消息（最终回答）外，其余文本一律收纳进执行过程折叠区；
 * 即使该消息同时挂有工具调用/思考（工具复用最近一条 agent 消息作为宿主），其文本也属于过程。
 *
 * 回合尚未结束（仍在回答/等待确认）时，最后一条文本不提升为最终回答：它之后仍可能产生
 * 新的过程项（工具/命令），若提前提升为气泡回答，这些过程项会渲染在折叠区（气泡上方），
 * 造成"后发生的事显示在上面"的乱序。回合内已有其他过程内容时，该文本一律收进折叠区
 * 按时间序展示；纯文本流式回答（无任何过程内容）保持气泡直出，不受影响。
 */
function isProcessOnly(turn: ChatTurn, msg: ChatMessageType): boolean {
    if (msg.role !== 'agent') return false
    if (!msg.content) return false
    // 找到回合内所有有实际文本内容的 agent 消息的索引
    const contentAgentIdx: number[] = []
    turn.messages.forEach((entry, i) => {
        if (entry.msg.role === 'agent' && entry.msg.content) contentAgentIdx.push(i)
    })
    // 最后一条有内容的 agent 消息是最终回答，不是过程消息
    const myIdx = turn.messages.findIndex((entry) => entry.msg === msg)
    const lastContentIdx = contentAgentIdx[contentAgentIdx.length - 1]
    if (myIdx < lastContentIdx) return true
    // 回合已结束：最后一条文本提升为最终回答（折叠区外展示）
    if (turnReceived.value[turn.id] ?? true) return false
    // 回合未结束：仅当回合内已存在过程内容（思考/工具/命令/子智能体）时才收进折叠区；
    // 纯文本流式回答没有过程项，不存在乱序问题，保持气泡直出
    return turn.messages.some((entry) => entry.msg.role === 'agent' && hasProcessContent(entry.msg))
}

/**
 * 是否显示消息头（sender/服务器/时间）：用户消息与其后第一条 agent 消息显示，
 * 回合内其余消息作为同一次回答的连续内容，不重复显示头部。
 */
function shouldShowMeta(turn: ChatTurn, msg: ChatMessageType): boolean {
    if (msg.role === 'user') return true
    const firstAgentIdx = turn.messages.findIndex((entry) => entry.msg.role === 'agent')
    return turn.messages.findIndex((entry) => entry.msg === msg) === firstAgentIdx
}

function toggleTurn(turnId: string) {
    const opening = !(turnOpen[turnId] ?? false)
    if (opening) followLatestMessages.value = false
    turnOpen[turnId] = opening
}

// ---- 回合导航与回到底部：对话变长后快速跳转 ----

/** 右侧"···"导航项：每个含用户问题的回合一条，锚点为回合首条消息 */
const turnNavItems = computed(() =>
    turns.value
        .map((t) => {
            const userMsg = t.messages.find((entry) => entry.msg.role === 'user')?.msg
            if (!userMsg) return null
            const question = userMsg.content
            return {
                turnId: t.id,
                anchorId: `msg-anchor-${t.messages[0].msg.id}`,
                question,
                // 导航列表内每个问题最多显示 10 字，超出以省略号截断（完整问题仍在 title 悬浮提示中）
                short: question.length > 10 ? `${question.slice(0, 10)}…` : question,
            }
        })
        .filter((x): x is { turnId: string; anchorId: string; question: string; short: string } => x !== null)
)

/** 点击问题导航项：平滑滚动锚定到对应回合 */
function scrollToTurn(anchorId: string) {
    document
        .getElementById(anchorId)
        ?.scrollIntoView({ behavior: 'smooth', block: 'start' })
}

/** 距底部超过阈值时显示"回到底部"悬浮按钮 */
const showBackToBottom = ref(false)
/** 用户主动离开底部后暂停自动跟随，避免流式内容或展开过程抢回滚动位置 */
const followLatestMessages = ref(true)
const AUTO_FOLLOW_THRESHOLD = 64

function updateBackToBottom() {
    const el = scrollRef.value
    const distanceToBottom = el ? el.scrollHeight - el.scrollTop - el.clientHeight : 0
    showBackToBottom.value = !!el && distanceToBottom > 240
    followLatestMessages.value = distanceToBottom <= AUTO_FOLLOW_THRESHOLD
}

function backToBottom() {
    followLatestMessages.value = true
    scrollRef.value?.scrollTo({ top: scrollRef.value.scrollHeight, behavior: 'smooth' })
}

/** 是否存在展开的"执行过程"折叠（一键收起按钮的显示条件；未手动操作过的回合按默认状态：回答中展开、已结束收起） */
const anyProcessOpen = computed(() =>
    turns.value.some((t) => turnOpen[t.id] ?? !turnReceived.value[t.id])
)

/** 一键收起全部展开的"执行过程"折叠（固定卡如待确认/待提问仍按原逻辑留在折叠区外） */
function collapseAllProcesses() {
    for (const t of turns.value) turnOpen[t.id] = false
}

// ---- x-sender 输入框（/ 检索命令和技能，$ 仅检索技能，@ 检索 MCP 服务器）----
const senderMountRef = ref<HTMLElement | null>(null)
const xsenderWrapperRef = ref<HTMLElement | null>(null)
useFeedbackAvoidanceTarget(xsenderWrapperRef)
/** 输入框当前文本（由 EVENT_COMMON_CHANGE 维护），用于 canSend 判断 */
const senderText = ref('')
type SkillTriggerOption = TriggerItem & { description: string }
const skillOptions = ref<SkillTriggerOption[]>([])
const quickActions = ref<QuickAction[]>([])
const mcpServers = ref<McpServerItem[]>([])
const skillShortNames: Record<string, string> = {
    'skin-designer': '皮肤设计器',
    'widget-designer': '看板设计器',
    'writing-skills': '编写技能',
}
let senderInstance: XSender | null = null
let triggerDialogObserver: MutationObserver | null = null
/** skills-changed 事件反注册函数（后端技能增删后刷新 / 候选） */
let unlistenSkillsChanged: UnlistenFn | undefined
const SENDER_BUS_KEY = 'OpsChatPage'
const SENDER_PLACEHOLDER = '描述你要执行的操作，输入 / 唤起命令与技能'

/** 外框、编辑区留白和工具栏空隙都可点击输入；具体控件与文字区保留各自的点击行为。 */
function focusComposerFromBlank(event: MouseEvent) {
    const editor = senderInstance?.chatElement.richText
    const target = event.target
    if (!editor || !(target instanceof Element) || isAutoAnalysisSession.value) return
    if (editor.getAttribute('contenteditable') === 'false' || editor.contains(target)) return
    if (target.closest('button, a, input, select, textarea, [role="button"], [role="combobox"], .el-select, .chat-dialog-wrap, .input-disabled-mask')) return
    const selection = window.getSelection()
    if (selection && !selection.isCollapsed && editor.contains(selection.anchorNode)) return
    senderInstance?.focus()
}

// ---- IME 组合输入（中文输入法）防吞字 ----
// x-sender 的 compositionend 只重置内部标志、不做任何同步；组合提交后若最终 input 事件未触发
// （WebView2/WKWebView 对 contenteditable 的已知问题），内部文本模型与 EVENT_COMMON_CHANGE
// 都停在旧值：发送按钮不可用、发送内容缺字。这里以组合事件为准在组合结束后主动补同步。
// IME 问题定位开关：compositionend 时打印 eventData/domText/senderText/model 四份值，
// 用于区分空格来源（DOM 已带空格=输入法提交问题 / 仅模型带空格=x-sender 转换问题），验证完成后置 false。
const DEBUG_IME_COMPOSITION = false
/** 是否处于 IME 组合输入中（compositionstart 起、compositionend 止） */
let senderComposing = false
/** 最近一次组合更新（compositionupdate）的预编辑文本，用于识别「原样提交」的异常终止 */
let lastCompositionData = ''
/** 最近一次组合结束时刻：其后短窗口内发送需先补同步再读文本 */
let lastCompositionEndAt = 0
/** 分隔空格手术后应恢复的光标全局偏移：WebKit 对编辑系统外的文本变更会异步把选区重置到节点 0，
 *  同步设置的光标会被覆盖，需在下一帧补同步 rAF 内重设 */
let imeFixCaretOffset: number | null = null
/** 组合结束补同步的调度标记（一个组合只补一次） */
let senderForceSyncScheduled = false

/** 组合开始：暂停状态同步，未上屏的拼音不进入业务状态（canSend 判断） */
function handleCompositionStart() {
    senderComposing = true
    lastCompositionData = ''
}

/** 跟踪预编辑文本：语言切换等异常终止时，compositionend 的 data 会与最后一次 update 一致（原样提交） */
function handleCompositionUpdate(e: CompositionEvent) {
    lastCompositionData = e.data ?? ''
    if (DEBUG_IME_COMPOSITION) console.log('[IME] compositionupdate:', JSON.stringify(e.data))
}

/** 诊断：光标位置时间线（selectionchange 去重记录），复现后按日志定位移动光标的环节 */
let imeDebugLastCaretLog = ''
function logEditorCaret(stage: string) {
    if (!DEBUG_IME_COMPOSITION) return
    const editor = senderInstance?.chatElement.richText
    const sel = document.getSelection()
    if (!editor || !sel?.focusNode || !editor.contains(sel.focusNode)) return
    const anchor =
        sel.focusNode === editor
            ? 'editor'
            : sel.focusNode.nodeType === Node.TEXT_NODE
                ? `text(${JSON.stringify((sel.focusNode.nodeValue ?? '').slice(0, 20))})`
                : sel.focusNode.nodeName
    const line = `${stage} 锚=${anchor}@${sel.focusOffset} 全局=${getEditorCaretOffset()} 文本=${JSON.stringify((editor.textContent ?? '').slice(0, 30))}`
    if (line === imeDebugLastCaretLog) return
    imeDebugLastCaretLog = line
    console.log('[IME] caret', line)
}

function handleSelectionChangeDebug() {
    logEditorCaret('selectionchange')
}

/** 诊断：编辑器 DOM 变动观察（节点删除/文本重写），捕获破坏光标的 DOM 操作 */
let imeDebugObserver: MutationObserver | null = null
function attachImeDebugObserver() {
    const editor = senderInstance?.chatElement.richText
    if (!DEBUG_IME_COMPOSITION || !editor || imeDebugObserver) return
    imeDebugObserver = new MutationObserver((records) => {
        for (const r of records) {
            if (r.type === 'characterData') {
                console.log(
                    '[IME] DOM 文本重写:',
                    JSON.stringify(r.oldValue?.slice(0, 30)),
                    '→',
                    JSON.stringify((r.target.nodeValue ?? '').slice(0, 30)),
                    '全局光标=',
                    getEditorCaretOffset()
                )
            } else if (r.type === 'childList' && (r.removedNodes.length || r.addedNodes.length)) {
                const desc = (n: Node) => `${n.nodeName}${n.nodeType === Node.TEXT_NODE ? `(${JSON.stringify((n.nodeValue ?? '').slice(0, 20))})` : ''}`
                console.log(
                    '[IME] DOM 节点变动 @' + r.target.nodeName,
                    r.removedNodes.length ? ` 移除[${Array.from(r.removedNodes).map(desc).join(' | ')}]` : '',
                    r.addedNodes.length ? ` 新增[${Array.from(r.addedNodes).map(desc).join(' | ')}]` : '',
                    '全局光标=',
                    getEditorCaretOffset()
                )
            }
        }
    })
    imeDebugObserver.observe(editor, {
        childList: true,
        subtree: true,
        characterData: true,
        characterDataOldValue: true,
    })
}

function detachImeDebugObserver() {
    imeDebugObserver?.disconnect()
    imeDebugObserver = null
    imeDebugLastCaretLog = ''
}

/** 计算光标锚点的全局字符偏移：文本节点取节点内偏移，元素节点取前 offset 个子节点的文本量，
 *  再沿祖先累加前驱兄弟文本——兼容 IME 提交后光标锚在元素节点上的形态（focusNode 为元素时取不到偏移会漏保护） */
function globalOffsetFromPoint(node: Node, offset: number, root: Node): number | null {
    let pos = 0
    if (node.nodeType === Node.TEXT_NODE) {
        pos += Math.min(offset, node.nodeValue?.length ?? 0)
    } else if (node.nodeType === Node.ELEMENT_NODE) {
        const kids = node.childNodes
        for (let i = 0; i < Math.min(offset, kids.length); i++) {
            pos += kids[i].textContent?.length ?? 0
        }
    } else {
        return null
    }
    let cur: Node | null = node
    while (cur && cur !== root) {
        let sib: Node | null = cur.previousSibling
        while (sib) {
            pos += sib.textContent?.length ?? 0
            sib = sib.previousSibling
        }
        cur = cur.parentNode
    }
    return cur === root ? pos : null
}

/** 计算光标在编辑器内的全局字符偏移；光标不在编辑器内时返回 null */
function getEditorCaretOffset(): number | null {
    const editor = senderInstance?.chatElement.richText
    const sel = document.getSelection()
    if (!editor || !sel?.focusNode) return null
    if (!editor.contains(sel.focusNode) && sel.focusNode !== editor) return null
    return globalOffsetFromPoint(sel.focusNode, sel.focusOffset, editor)
}

/** 按全局字符偏移恢复光标（偏移超出文本总长时落在最后一个文本节点末尾） */
function setEditorCaretOffset(offset: number): void {
    const editor = senderInstance?.chatElement.richText
    const sel = document.getSelection()
    if (!editor || !sel) return
    let pos = 0
    let last: Node | null = null
    const walker = document.createTreeWalker(editor, NodeFilter.SHOW_TEXT)
    let n: Node | null
    while ((n = walker.nextNode())) {
        const len = n.nodeValue?.length ?? 0
        last = n
        if (pos + len >= offset) {
            const range = document.createRange()
            range.setStart(n, Math.max(0, Math.min(offset - pos, len)))
            range.collapse(true)
            sel.removeAllRanges()
            sel.addRange(range)
            return
        }
        pos += len
    }
    if (last) {
        const range = document.createRange()
        range.setStart(last, last.nodeValue?.length ?? 0)
        range.collapse(true)
        sel.removeAllRanges()
        sel.addRange(range)
    }
}

/**
 * 合并编辑器内相邻的碎片文本节点。IME 组合常把预编辑文本拆成多个 text node，而 x-sender 的
 * updateNode 只读 Write 节点第一个 text node、其余节点直接 removeChild：碎片状态下触发同步
 * 会丢尾部文本，且光标所在节点被删后 WebKit 会把选区重置到编辑器开头（光标跳到最前面的根因）。
 * normalize 前后按全局字符偏移保存/恢复光标（WebKit 对 normalize 的选区保持不可靠）。
 */
function normalizeEditorDom(): void {
    const editor = senderInstance?.chatElement.richText
    if (!editor) return
    const caret = getEditorCaretOffset()
    if (DEBUG_IME_COMPOSITION) console.log('[IME] normalize 前 全局光标=', caret)
    editor.normalize()
    if (caret !== null) setEditorCaretOffset(caret)
    if (DEBUG_IME_COMPOSITION) console.log('[IME] normalize 后 全局光标=', getEditorCaretOffset())
}

/** 计算文本节点在编辑器内的起始全局偏移（其前所有文本节点的字符量之和；不在编辑器内返回 -1） */
function textNodeStartOffset(editor: HTMLElement, target: Node): number {
    let pos = 0
    const walker = document.createTreeWalker(editor, NodeFilter.SHOW_TEXT)
    let n: Node | null
    while ((n = walker.nextNode())) {
        if (n === target) return pos
        pos += n.nodeValue?.length ?? 0
    }
    return -1
}

/**
 * 修复「中文输入法组合中切换英文」提交拼音分隔空格：
 * macOS 拼音的预编辑文本以空格分隔音节（p s / ni hao），正常上屏（选词/回车提交）时分隔符由输入法剔除；
 * 组合中途切换输入法等异常终止时，组合文本连同分隔空格被原样提交进 DOM，得到 "p s"。
 * 识别特征：compositionend 的 data 与最后一次预编辑串一致（原样提交，而非转换后的上屏文本），
 * 且内容为「纯 ASCII 字母 + 单空格分隔」（组合内的空格只能是输入法分隔符——真实空格键会终止组合）。
 * 命中时从 DOM 文本节点剔除分隔空格并保持光标，随后的补同步会把修正结果写回 x-sender 模型。
 */
function fixImeSeparatorCommit(e: CompositionEvent) {
    const data = e.data ?? ''
    if (!data || !/^[a-zA-Z]+( [a-zA-Z]+)+$/.test(data)) return
    if (lastCompositionData !== '' && data !== lastCompositionData) return
    const editor = senderInstance?.chatElement.richText
    if (!editor) return
    // 先合并 IME 遗留的碎片文本节点：组合提交串可能被拆在多个 text node 中，合并后才能整体定位
    normalizeEditorDom()
    const cleaned = data.replace(/ /g, '')
    // 优先在焦点文本节点中定位（组合提交后光标紧跟组合文本），再遍历编辑器其余文本节点
    const sel = document.getSelection()
    const candidates: Text[] = []
    if (sel?.focusNode?.nodeType === Node.TEXT_NODE) candidates.push(sel.focusNode as Text)
    const walker = document.createTreeWalker(editor, NodeFilter.SHOW_TEXT)
    let n: Node | null
    while ((n = walker.nextNode())) {
        if (!candidates.includes(n as Text)) candidates.push(n as Text)
    }
    for (const node of candidates) {
        const text = node.nodeValue ?? ''
        const idx = text.indexOf(data)
        if (idx === -1) continue
        // 手术前的全局光标与节点起始偏移（全局与节点内偏移换算，兼容节点前有其他内容）
        const caretGlobal = getEditorCaretOffset()
        const nodeStart = textNodeStartOffset(editor, node)
        node.nodeValue = text.slice(0, idx) + cleaned + text.slice(idx + data.length)
        // 折算术后目标光标：删去的分隔空格在光标之前时前移相应数量（组合提交后光标位于组合文本末尾）
        let caretAfter = caretGlobal
        if (caretGlobal !== null && nodeStart >= 0 && caretGlobal > nodeStart + idx) {
            const inner = Math.min(caretGlobal - nodeStart - idx, data.length)
            let removed = 0
            for (let i = 0; i < inner; i++) if (data[i] === ' ') removed++
            caretAfter = caretGlobal - removed
        }
        // 立即设置一次；实测 WebKit 会异步把选区修正到节点 0 覆盖同步设置，
        // 下一帧补同步 rAF 内按 imeFixCaretOffset 重设（关键路径），期间立即值可减少可见跳动
        imeFixCaretOffset = caretAfter
        if (caretAfter !== null) setEditorCaretOffset(caretAfter)
        if (DEBUG_IME_COMPOSITION) {
            console.log('[IME] 已剔除拼音分隔空格:', JSON.stringify(data), '→', JSON.stringify(cleaned), '目标光标=', caretAfter)
        }
        break
    }
}

/** 补发一次 input 驱动 x-sender 走完整同步（updateNode/长度限制/变更事件），并保护光标：
 *  同步会触发 updateNode 清理碎片文本节点，光标所在节点被删时 WebKit 把选区重置到编辑器开头；
 *  一帧后校验光标，出现丢失或后跳（被破坏的特征）时按同步前偏移恢复 */
async function dispatchSenderInputWithCaretGuard(inst: XSender) {
    const caretBefore = getEditorCaretOffset()
    if (DEBUG_IME_COMPOSITION) console.log('[IME] 补发 input 前 全局光标=', caretBefore)
    inst.chatElement.richText.dispatchEvent(new InputEvent('input', { bubbles: true }))
    await new Promise<void>((resolve) => requestAnimationFrame(() => resolve()))
    // 期间用户已开始新的输入/组合时不干预；仅恢复被破坏的光标
    if (senderComposing) return
    const after = getEditorCaretOffset()
    if (DEBUG_IME_COMPOSITION) console.log('[IME] 补发 input 一帧后 全局光标=', after)
    if (caretBefore === null || caretBefore <= 0) return
    if (after === null || after < caretBefore) {
        if (DEBUG_IME_COMPOSITION) console.log('[IME] 光标被破坏，恢复到', caretBefore)
        setEditorCaretOffset(caretBefore)
    }
}

/** 组合结束：先诊断/修正，再下一帧合并碎片节点、读当前文本恢复按钮状态，最后补发 input 完整同步 */
function handleCompositionEnd(e: CompositionEvent) {
    // 诊断：compositionend 时刻的四份值（修正前），对照判断空格插入点
    if (DEBUG_IME_COMPOSITION) {
        const inst = senderInstance
        console.log('[IME] compositionend', {
            eventData: e.data,
            domText: inst?.chatElement.richText.textContent,
            senderText: inst?.getText(),
            model: inst?.getModel(),
            vueState: senderText.value,
        })
    }
    fixImeSeparatorCommit(e)
    senderComposing = false
    lastCompositionEndAt = Date.now()
    if (senderForceSyncScheduled) return
    senderForceSyncScheduled = true
    requestAnimationFrame(async () => {
        senderForceSyncScheduled = false
        const inst = senderInstance
        if (!inst) return
        // 同步前合并 IME 遗留的碎片文本节点，避免 updateNode 删尾丢字/光标跳开头
        normalizeEditorDom()
        // 手术目标光标重设：此时 WebKit 对文本变更的异步选区修正（重置到节点 0）已落地，重设才能生效
        if (imeFixCaretOffset !== null) {
            const sel = document.getSelection()
            const editor = inst.chatElement.richText
            if (sel?.focusNode && !editor.contains(sel.focusNode)) {
                // 光标已被用户主动移出编辑器，不拉回
                if (DEBUG_IME_COMPOSITION) console.log('[IME] 光标已离开编辑器，跳过重设')
            } else {
                if (DEBUG_IME_COMPOSITION) {
                    console.log('[IME] 重设手术目标光标:', imeFixCaretOffset, '当前=', getEditorCaretOffset())
                }
                setEditorCaretOffset(imeFixCaretOffset)
            }
            imeFixCaretOffset = null
        }
        senderText.value = inst.getText()
        await dispatchSenderInputWithCaretGuard(inst)
    })
}

/** WebKit 时序兼容窗口：compositionend 先于 keydown 触发，组合结束后极短时间内到达的
 *  keydown（如确认候选词的 Enter）仍属于组合的一部分（毫秒级，人为按键远大于此间隔） */
const IME_KEY_GRACE_MS = 60

/** IME 组合键兜底（捕获阶段，先于 x-sender 的编辑器监听）：
 *  - 组合期间（以 compositionstart/end 为准，比 keydown.isComposing 可靠）：一切按键交给 IME
 *    原生处理。x-sender keydown 处理器首行用 t.isComposing 覆盖其组合标记（WebKit 上报为
 *    false），Backspace/Delete 会走手动模型删除分支——preventDefault 吞掉 IME 原生删除、
 *    syncNode 擅自改写预编辑 DOM，IME 会话与 DOM 脱钩后组合结束状态错乱，表现为「按一次
 *    退格多删一个字」；Enter 则直接触发 EVENT_COMMON_SEND，组合文本整段丢失。
 *    此处 stopPropagation 不 preventDefault：浏览器默认动作（IME 预编辑处理）保持原生。
 *  - 组合刚结束的 Enter：WebKit 中 IME 确认候选词的回车在 compositionend 之后才派发 keydown
 *    （isComposing 已为 false），放行仍会被当作发送键；组合已结束，Enter 的默认换行也一并拦截 */
function handleEditorKeyDownCapture(e: KeyboardEvent) {
    if (senderComposing) {
        e.stopPropagation()
        return
    }
    const justComposed = Date.now() - lastCompositionEndAt < IME_KEY_GRACE_MS
    if (justComposed && (e.key === 'Enter' || e.code === 'NumpadEnter')) {
        e.stopPropagation()
        e.preventDefault()
        return
    }

    // x-sender implements Ctrl/Meta+A and left/right movement itself. Its custom
    // selection code drops Shift and does not account for Home/End, so preserve
    // the browser's native contenteditable selection and caret behavior here.
    const selectAll = (e.ctrlKey || e.metaKey) && (e.key === 'a' || e.key === 'A' || e.code === 'KeyA')
    const homeOrEnd = e.key === 'Home' || e.key === 'End'
    const shiftedArrow = e.shiftKey && ['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown'].includes(e.key)
    if (selectAll || homeOrEnd || shiftedArrow) {
        // Stop x-sender's target listener (and global shortcut handlers) while
        // leaving the default action untouched for the browser.
        e.stopPropagation()
        e.stopImmediatePropagation()
    }
}

/** 发送前兜底：组合刚结束（内部模型可能滞后于 DOM）时，先合并碎片节点再补发 input 并等一帧，
 *  待 x-sender 重建模型后再取文本，同时保护光标不被 updateNode 的节点清理破坏 */
async function ensureSenderTextFresh() {
    const inst = senderInstance
    if (!inst) return
    if (!senderComposing && Date.now() - lastCompositionEndAt > 500) return
    normalizeEditorDom()
    await dispatchSenderInputWithCaretGuard(inst)
}

// ---- 模型选择（远程高质量 + 本地配置，默认自动） ----
/**
 * 显式选择的对话模型（空/自动选择时不传递，由服务端自动选型）。
 * - vendor：仅前端分组/回显（服务端厂商展示名），不落库；
 * - providerCode：仅远程模型（服务端 provider_code），发送与落库时拼成
 *   `provider_code/model_code` 厂商限定编码，跨厂商同编码模型按所选厂商精确路由。
 */
interface SelectedModel {
    code: string
    type: 'remote' | 'local'
    vendor?: string
    providerCode?: string
}

const modelOptions = ref<ChatModelOption[]>([])
const modelsLoading = ref(false)
/** 是否已成功拉取过列表：区分「首次加载失败」与「刷新失败」——后者必须保留旧列表 */
let modelOptionsLoaded = false
/** 并发去重：挂载、keep-alive 激活、下拉展开可能在同一时刻各触发一次刷新 */
let modelOptionsRequest: Promise<void> | null = null
/** 最近一次成功加载的「模型 key → 展示名」：选中模型被移除后仍用旧名回显，不显示内部 key */
const modelOptionNames = new Map<string, string>()
/** 会话级选择：按 sessionId 记忆，切换会话互不影响 */
const sessionModels = reactive<Record<string, SelectedModel | null>>({})

const selectedModel = computed({
    get: () => {
        const sid = chat.current?.id
        return sid ? (sessionModels[sid] ?? null) : null
    },
    set: (v: SelectedModel | null) => {
        const sid = chat.current?.id
        if (sid) sessionModels[sid] = v
    },
})

/**
 * 拉取可选模型（远程高质量 + 本地供应商）。
 *
 * - 首次加载显示 loading；之后一律静默刷新，不闪加载态、失败保留旧列表
 * - 失败保留旧列表很重要：远程列表查询失败时后端会降级为空列表，
 *   直接覆盖会把本地模型一起抹掉，用户会误以为模型配置丢失
 */
const loadModelOptions = (silent = false): Promise<void> => {
    if (modelOptionsRequest) return modelOptionsRequest
    if (!silent || !modelOptionsLoaded) modelsLoading.value = true
    const request = (async () => {
        try {
            const res = await configApi.getChatModels()
            const list = Array.isArray(res) ? res : []
            for (const item of list) {
                modelOptionNames.set(`${item.type}::${item.vendor ?? ''}::${item.code}`, item.name || item.code)
            }
            modelOptions.value = list
            modelOptionsLoaded = true
        } catch {
            // 查询失败时静默降级：从未成功加载过则只剩「自动选择」
            if (!modelOptionsLoaded) modelOptions.value = []
        } finally {
            modelsLoading.value = false
            modelOptionsRequest = null
        }
    })()
    modelOptionsRequest = request
    return request
}

// 按「类型 + 厂商」分组：远程在前、本地在后，各类型内按厂商首次出现顺序排列，
// 同一厂商的模型聚合到同一分组，分组标题携带厂商名
interface ModelGroup {
    key: string
    label: string
    models: ChatModelOption[]
}
const modelGroups = computed<ModelGroup[]>(() => {
    const groups: ModelGroup[] = []
    const findOrCreate = (key: string, label: string) => {
        let group = groups.find((g) => g.key === key)
        if (!group) {
            group = { key, label, models: [] }
            groups.push(group)
        }
        return group
    }
    for (const type of ['remote', 'local'] as const) {
        const typeLabel = type === 'remote' ? '远程高质量' : '本地模型'
        for (const m of modelOptions.value.filter((x) => x.type === type)) {
            const vendor = m.vendor || '其他'
            findOrCreate(`${type}::${vendor}`, `${typeLabel} · ${vendor}`).models.push(m)
        }
    }
    return groups
})

// 下拉每次展开都静默刷新：设置页新增/删除本地供应商、Person-AI 登录/退出都不会重建对话页
// （本页被 keep-alive 缓存），只按「列表为空才加载」会一直展示旧模型列表
const handleModelDropdownVisible = (visible: boolean) => {
    if (visible) void loadModelOptions(true)
}

// Person-AI 登录/退出/切换服务地址都会改变远程模型集合：状态一变就静默重拉，
// 避免下拉和当前选中标题继续引用旧账号的远程模型
const personAi = usePersonAiStore()
watch(
    () => [personAi.enabled, personAi.loggedIn, personAi.baseUrl] as const,
    () => { void loadModelOptions(true) },
)

// 计费倍率展示：保留两位小数并去掉多余的 0，如 0.77x / 2.5x
const formatRate = (rate: number) => `${parseFloat(rate.toFixed(2))}x`

// 本地模型档位角标（远程模型不带档位）
const tierShortLabel = (tier: string) => (tier === 'low' ? '低' : tier === 'middle' ? '中' : '高')

// 模型头像：取名称首字符，背景色按厂商（无厂商时按编码）散列取色（同厂商颜色一致）
const MODEL_AVATAR_COLORS = ['#6366f1', '#0ea5e9', '#10b981', '#f59e0b', '#ef4444', '#8b5cf6', '#ec4899', '#14b8a6']
const modelAvatarLetter = (m: ChatModelOption) => (m.name || m.code || '?').trim().charAt(0).toUpperCase()
const modelAvatarColor = (key: string) => {
    let hash = 0
    for (const ch of key) hash = (hash * 31 + ch.charCodeAt(0)) >>> 0
    return MODEL_AVATAR_COLORS[hash % MODEL_AVATAR_COLORS.length]
}

// 不同供应商可能存在同一模型编码，选项身份必须含厂商：`${type}::${vendor}::${code}`，
// 否则同编码模型的 value/key 冲突，选中回显与多模态校验都会解析到第一条同编码模型
const modelOptionKey = (m: ChatModelOption) => `${m.type}::${m.vendor ?? ''}::${m.code}`

// 按已选模型匹配选项；vendor 未知（旧偏好恢复等场景）时回退为首个「类型+编码」命中项
const findModelOption = (model: SelectedModel | null | undefined) => {
    if (!model) return undefined
    return (
        modelOptions.value.find(
            (m) => m.code === model.code && m.type === model.type && (m.vendor ?? '') === (model.vendor ?? ''),
        ) ?? modelOptions.value.find((m) => m.code === model.code && m.type === model.type)
    )
}

// 已选模型在最新列表里已不存在（退出登录后远程模型消失 / 供应商被删）时的只读回显项：
// 用最近一次的名称占位，否则 el-select 找不到匹配项会直接显示 `type::vendor::code` 内部 key
const unavailableSelectedModel = computed<ChatModelOption | null>(() => {
    const model = selectedModel.value
    if (!model || !modelOptionsLoaded || findModelOption(model)) return null
    return {
        code: model.code,
        name: modelOptionNames.get(`${model.type}::${model.vendor ?? ''}::${model.code}`) ?? model.code,
        type: model.type,
        vendor: model.vendor,
        providerCode: model.providerCode,
        contextLength: 0,
        multimodal: true,
    }
})

// 当前选中模型提示（含厂商，便于确认是哪家服务）
const selectedModelTitle = computed(() => {
    const model = selectedModel.value
    if (!model) return '自动选择模型'
    const option = findModelOption(model)
    const vendorPrefix = option?.vendor ? `${option.vendor} · ` : ''
    return `当前模型：${vendorPrefix}${model.code}`
})

// 选择器值：'auto' 或 `${type}::${vendor}::${code}`（code 可能含特殊字符，用 :: 做分隔）
const selectedModelKey = computed({
    get: () => {
        const model = selectedModel.value
        if (!model) return 'auto'
        return `${model.type}::${model.vendor ?? ''}::${model.code}`
    },
    set: (key: string) => {
        const sep = key.indexOf('::')
        if (key === 'auto' || !key || sep < 0) {
            selectedModel.value = null
        } else {
            const type = key.slice(0, sep) as 'remote' | 'local'
            const rest = key.slice(sep + 2)
            const vsep = rest.indexOf('::')
            const vendor = vsep >= 0 ? rest.slice(0, vsep) : ''
            const code = vsep >= 0 ? rest.slice(vsep + 2) : rest
            const option = findModelOption({ type, code, vendor: vendor || undefined })
            selectedModel.value = option
                ? { code: option.code, type: option.type, vendor: option.vendor, providerCode: option.providerCode }
                : null
        }
        // 会话级偏好落库：写入 quest_info，恢复/消息路径回退读取；自动选择传 null 置回默认
        void chat.updateModelPreference(selectedModel.value)
    },
})

async function loadSkillOptions() {
    try {
        const list = await skillApi.list()
        skillOptions.value = list
            .map((s) => ({ id: `skill:${s.id}`, name: s.name, description: s.description ?? '' }))
            .sort((a, b) => a.name.localeCompare(b.name, 'zh-CN'))
    } catch {
        // mock 等环境下无对应命令，联想列表置空即可
        skillOptions.value = []
    }
}

async function loadQuickActions() {
    try {
        quickActions.value = (await opsApi.quickActionList()) ?? []
    } catch {
        quickActions.value = []
    }
}

/** `/` 下内置命令排在自定义命令前，之后是技能；分类前缀直接参与过滤。 */
function buildTriggerConfigs(): TriggerConfig[] {
    const commandOptions = quickActions.value
        .slice()
        .sort((a, b) => Number(b.builtin) - Number(a.builtin) || a.sortOrder - b.sortOrder || a.name.localeCompare(b.name, 'zh-CN'))
        .map((action) => ({ id: `command:${action.id}`, name: action.name }))
    const skillTriggerOptions = skillOptions.value.map((skill) => ({
        ...skill,
    }))
    return [
        { dialogTitle: '检索命令和技能', key: '/', options: [...commandOptions, ...skillTriggerOptions] },
        { dialogTitle: '检索技能', key: '$', options: skillTriggerOptions },
    ]
}

/** x-sender 的 TriggerConfig 只支持平铺选项；用首个可见行的伪元素显示分类标题。 */
function syncTriggerDialogCategories() {
    const main = senderMountRef.value?.querySelector<HTMLElement>('.chat-trigger-dialog-main')
    if (!main) return

    const rows = Array.from(main.querySelectorAll<HTMLElement>(':scope > .chat-trigger-dialog-item'))
    const visibleRows = rows.filter((row) => getComputedStyle(row).display !== 'none')
    let previousKind: 'command' | 'skill' | null = null

    for (const row of rows) row.removeAttribute('data-category-label')
    for (const row of visibleRows) {
        const id = row.dataset.id ?? ''
        const kind = id.startsWith('command:') ? 'command' : id.startsWith('skill:') ? 'skill' : null
        if (!kind) continue
        const name = row.dataset.name ?? ''
        const option = kind === 'command'
            ? quickActions.value.find((action) => `command:${action.id}` === id)
            : skillOptions.value.find((skill) => skill.id === id)
        const skillOption = kind === 'skill' ? option as SkillTriggerOption | undefined : undefined
        const description = skillOption?.description ?? ''
        const shortName = skillOption ? skillShortNames[skillOption.id.replace(/^skill:/, '')] ?? '' : ''
        const displayName = `${kind === 'command' ? '/' : '$'}${name}${shortName ? `  ${shortName}` : ''}`
        const presentationKey = `${kind}\u0000${name}\u0000${shortName}`
        row.title = description ? `${displayName}\n${description}` : displayName
        if (row.dataset.presentationKey !== presentationKey) {
            const nameElement = row.querySelector<HTMLElement>('.chat-trigger-dialog-item-name')
            if (nameElement) {
                nameElement.replaceChildren()
                const label = document.createElement('span')
                label.className = 'ops-trigger-item-label'
                label.textContent = displayName
                nameElement.appendChild(label)
                row.dataset.presentationKey = presentationKey
            }
        }
        if (previousKind !== kind) row.dataset.categoryLabel = kind === 'command' ? '命令' : '技能'
        previousKind = kind
    }
}

async function loadMcpServers() {
    try {
        // 只联想已启用的服务器
        mcpServers.value = (await mcpApi.list()).filter((s) => s.enabled)
    } catch {
        mcpServers.value = []
    }
}

// 技能列表的变更入口不止对话页：技能页安装/导入/删除，以及对话内智能体工具
// （addSkill/installRemoteSkill/deleteSkill 等）。而 x-sender 的 / 候选在创建时拷贝进
// TriggerDialog，不会自动感知外部变更，需重拉后 updateConfig 重建弹层；
// @ 的 MCP 候选走 asyncMatch 闭包读 mcpServers.value，重拉即生效。
async function refreshTriggerOptions() {
    await Promise.all([loadSkillOptions(), loadQuickActions(), loadMcpServers()])
    if (!senderInstance) return
    senderInstance.updateConfig({
        triggerConfig: buildTriggerConfigs(),
    })
}

// @ 候选走本地过滤（进入页面预加载全量，避免每次击键发 IPC）；未连接的服务器在名称后标注
function buildMentionConfig() {
    return {
        dialogTitle: '搜索 MCP 服务器',
        asyncMatch: async (matchStr: string): Promise<MentionItem[]> => {
            const kw = matchStr.trim().toLowerCase()
            return mcpServers.value
                .filter((s) => !kw || s.name.toLowerCase().includes(kw))
                .map((s) => ({ id: s.id, name: s.connected ? s.name : `${s.name}（未连接）` }))
        },
        emptyText: '未找到匹配的 MCP 服务器',
    }
}

const escapeHtml = (value: string) =>
    value.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')

// x-sender 的 d.ts 中 `static Component = Component` 声明不规范，类型位取不到 XSender.Component，这里显式给出基类形状
const ComponentBase = XSender.Component as unknown as new (...args: unknown[]) => {
    data: Record<string, unknown>
}

// /技能 卡片：隐藏 span 携带技能名，使 getText()（取 textContent）把技能名带进发送文本
class SkillTriggerComponent extends ComponentBase {
    render(): string {
        const data = this.data as unknown as { id: string; name: string; key: string }
        const marker = data.key === '$' ? '$技能: ' : '/技能: '
        return `<span style="display:inline-flex;align-items:center;gap:2px;border:1px solid rgba(var(--app-success-rgb),.4);background:rgba(var(--app-success-rgb),.08);border-radius:6px;padding:1px 8px;margin:0 2px;font-size:12px;line-height:1.6"><span style="color:var(--app-success-deep);font-weight:600">${marker}</span><span>${escapeHtml(data.name)}</span><span style="display:none">${escapeHtml(data.name)}</span></span>`
    }
}

// 命令卡的隐藏文本保留实际命令，发送后仍由对话智能体理解并走原有权限审查流程。
class QuickActionTriggerComponent extends ComponentBase {
    render(): string {
        const data = this.data as unknown as { name: string; command: string }
        return `<span style="display:inline-flex;align-items:center;gap:2px;border:1px solid rgba(var(--app-accent-rgb),.4);background:rgba(var(--app-accent-rgb),.08);border-radius:6px;padding:1px 8px;margin:0 2px;font-size:12px;line-height:1.6"><span style="color:var(--app-accent);font-weight:600">/命令: </span><span>${escapeHtml(data.name)}</span><span style="display:none">\n执行快捷命令：${escapeHtml(data.command)}</span></span>`
    }
}

// @MCP 卡片：未连接的服务器用红点提示（不进文本），隐藏 span 携带服务器名
class McpMentionComponent extends ComponentBase {
    render(): string {
        const data = this.data as unknown as { id: string; name: string; connected?: boolean }
        const statusDot = data.connected === false
            ? '<span style="width:6px;height:6px;border-radius:50%;background:var(--app-danger);flex-shrink:0" title="未连接"></span>'
            : ''
        return `<span style="display:inline-flex;align-items:center;gap:4px;border:1px solid rgba(var(--app-accent-rgb),.4);background:rgba(var(--app-accent-rgb),.08);border-radius:6px;padding:1px 8px;margin:0 2px;font-size:12px;line-height:1.6"><span style="color:var(--app-accent);font-weight:600">@MCP: </span><span>${escapeHtml(data.name)}</span>${statusDot}<span style="display:none">${escapeHtml(data.name)}</span></span>`
    }
}

let senderInitPromise: Promise<void> | null = null

// chat-main 区域随会话有无而销毁/重建（v-else-if），x-sender 实例需在挂载点可用时（重新）创建
async function initSender() {
    if (senderInstance) return
    if (senderInitPromise) return senderInitPromise
    senderInitPromise = (async () => {
        await nextTick()
        if (!senderMountRef.value) return
        await Promise.all([loadSkillOptions(), loadQuickActions(), loadMcpServers()])
        if (!senderMountRef.value || senderInstance) return

        const options: XSenderOptions = {
            placeholder: SENDER_PLACEHOLDER,
            autoFocus: true,
            device: 'pc',
            maxLength: 10000,
            mentionConfig: buildMentionConfig(),
            triggerConfig: buildTriggerConfigs(),
            // Enter 发送，Shift/Ctrl+Enter 换行
            keyboardSendFun: (event: KeyboardEvent) =>
                !event.shiftKey && !event.ctrlKey && (event.key === 'Enter' || event.code === 'NumpadEnter'),
            keyboardWrapFun: (event: KeyboardEvent) =>
                (event.shiftKey || event.ctrlKey) && (event.key === 'Enter' || event.code === 'NumpadEnter'),
        }

        senderInstance = new XSender(senderMountRef.value, options)
        senderInstance.useComponent('skill-trigger', SkillTriggerComponent as unknown as typeof XSender.Component)
        senderInstance.useComponent('quick-action-trigger', QuickActionTriggerComponent as unknown as typeof XSender.Component)
        senderInstance.useComponent('mcp-mention', McpMentionComponent as unknown as typeof XSender.Component)

        triggerDialogObserver?.disconnect()
        triggerDialogObserver = new MutationObserver(syncTriggerDialogCategories)
        triggerDialogObserver.observe(senderMountRef.value, {
            attributes: true,
            attributeFilter: ['style'],
            childList: true,
            subtree: true,
        })

        senderInstance.bus.on(SENDER_BUS_KEY, XSender.EventSet.EVENT_COMMON_SEND, () => {
            void send()
        })
        senderInstance.bus.on(SENDER_BUS_KEY, XSender.EventSet.EVENT_COMMON_CHANGE, () => {
            // 组合期间（拼音未上屏）不同步业务状态，避免中间态进入 canSend；结束后由补同步收口
            if (senderComposing) return
            senderText.value = senderInstance?.getText() ?? ''
        })
        // 选中 /命令、/技能 或 $技能：移除默认标签，换成带有安全文本的自定义卡片
        senderInstance.bus.on(SENDER_BUS_KEY, XSender.EventSet.EVENT_EDITOR_INSERT_TRIGGER, async (data: { id: string; name: string; key: string }) => {
            if (!senderInstance) return
            const [kind, id] = data.id.split(/:(.*)/s, 2)
            if (kind === 'command') {
                const action = quickActions.value.find((item) => item.id === id)
                if (!action) return
                await senderInstance.nextTick()
                await senderInstance.removeTrigger(data.key, [data.id])
                senderInstance.focus()
                await senderInstance.setComponent('quick-action-trigger', {
                    name: action.name,
                    command: action.command,
                })
                return
            }
            if (kind !== 'skill') return
            const skill = skillOptions.value.find((item) => item.id === data.id)
            if (!skill) return
            await senderInstance.nextTick()
            await senderInstance.removeTrigger(data.key, [data.id])
            senderInstance.focus()
            await senderInstance.setComponent('skill-trigger', { id: skill.id, name: skill.name, key: data.key })
        })
        // 选中 @MCP：同上，用干净的服务器名（下拉项可能带「（未连接）」后缀）
        senderInstance.bus.on(SENDER_BUS_KEY, XSender.EventSet.EVENT_EDITOR_INSERT_MENTION, async (data: { id: string; name: string }) => {
            if (!senderInstance) return
            const server = mcpServers.value.find((s) => s.id === data.id)
            await senderInstance.nextTick()
            await senderInstance.removeMention([data.id])
            senderInstance.focus()
            await senderInstance.setComponent('mcp-mention', {
                id: data.id,
                name: server?.name ?? data.name,
                connected: server?.connected ?? true,
            })
        })

        // x-sender 内部只处理纯文本粘贴，文件/图片在捕获阶段提前拦截
        xsenderWrapperRef.value?.addEventListener('paste', onPaste, true)

        // IME 防吞字：组合事件监听编辑器元素；Enter 拦截挂在挂载容器的捕获阶段
        const editorEl = senderInstance.chatElement.richText
        editorEl.addEventListener('compositionstart', handleCompositionStart)
        editorEl.addEventListener('compositionupdate', handleCompositionUpdate)
        editorEl.addEventListener('compositionend', handleCompositionEnd)
        senderMountRef.value?.addEventListener('keydown', handleEditorKeyDownCapture, true)
        // 诊断：光标时间线 + DOM 变动观察（定位光标跳开头的执行者）
        if (DEBUG_IME_COMPOSITION) {
            document.addEventListener('selectionchange', handleSelectionChangeDebug)
            attachImeDebugObserver()
        }
    })().finally(() => {
        senderInitPromise = null
    })
    return senderInitPromise
}

function destroySender() {
    triggerDialogObserver?.disconnect()
    triggerDialogObserver = null
    xsenderWrapperRef.value?.removeEventListener('paste', onPaste, true)
    senderMountRef.value?.removeEventListener('keydown', handleEditorKeyDownCapture, true)
    if (!senderInstance) return
    const editorEl = senderInstance.chatElement.richText
    editorEl.removeEventListener('compositionstart', handleCompositionStart)
    editorEl.removeEventListener('compositionupdate', handleCompositionUpdate)
    editorEl.removeEventListener('compositionend', handleCompositionEnd)
    senderInstance.bus.offKeyEvent(SENDER_BUS_KEY)
    senderInstance.destroy()
    senderInstance = null
    senderText.value = ''
    senderComposing = false
    lastCompositionData = ''
    imeFixCaretOffset = null
    document.removeEventListener('selectionchange', handleSelectionChangeDebug)
    detachImeDebugObserver()
}

const sending = ref(false)
const stopping = ref(false)
const exporting = ref(false)
const scrollRef = ref<HTMLElement | null>(null)

// ---- 文件上传 ----
interface PendingFile {
    name: string
    type: string
    size: number
    isImage: boolean
    /** 图片预览 data URL */
    previewUrl?: string
    /** 发送给后端的 base64 内容（图片）或文本内容（文本文件） */
    uploadContent: string
}

const pendingFiles = ref<PendingFile[]>([])
const fileInputRef = ref<HTMLInputElement | null>(null)
const MAX_FILE_SIZE = 10 * 1024 * 1024 // 10MB
const ACCEPTED_TYPES = 'image/*,.txt,.md,.json,.yaml,.yml,.xml,.csv,.log,.conf,.cfg,.ini,.sh,.py,.js,.ts,.rs,.go,.java,.c,.cpp,.h,.docx,.xlsx,.xlsm'

function isImageType(type: string, name: string): boolean {
    if (type.startsWith('image/')) return true
    const ext = name.toLowerCase().split('.').pop() ?? ''
    return ['png', 'jpg', 'jpeg', 'gif', 'webp', 'bmp'].includes(ext)
}

function isOfficeType(name: string): boolean {
    const ext = name.toLowerCase().split('.').pop() ?? ''
    return ['docx', 'xlsx', 'xlsm'].includes(ext)
}

function formatFileSize(bytes: number): string {
    if (bytes < 1024) return `${bytes}B`
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)}KB`
    return `${(bytes / 1024 / 1024).toFixed(1)}MB`
}

async function addFiles(fileList: FileList | File[]) {
    const files = Array.from(fileList)
    for (const file of files) {
        if (file.size > MAX_FILE_SIZE) {
            console.warn(`[chat] 文件 ${file.name} 超过 10MB 限制，已跳过`)
            continue
        }
        const isImage = isImageType(file.type, file.name)
        if (isImage) {
            // 图片：读取为 data URL，提取 base64 部分
            const dataUrl = await readFileAsDataURL(file)
            const base64 = dataUrl.split(',')[1] ?? ''
            pendingFiles.value.push({
                name: file.name,
                type: file.type || 'image/png',
                size: file.size,
                isImage: true,
                previewUrl: dataUrl,
                uploadContent: base64,
            })
        } else {
            // Office Open XML 是 ZIP 二进制，必须以 Base64 传给 Rust 后端解析，不能 readAsText
            const content = isOfficeType(file.name)
                ? (await readFileAsDataURL(file)).split(',')[1] ?? ''
                : await readFileAsText(file)
            pendingFiles.value.push({
                name: file.name,
                type: file.type || 'text/plain',
                size: file.size,
                isImage: false,
                uploadContent: content,
            })
        }
    }
}

function readFileAsDataURL(file: File): Promise<string> {
    return new Promise((resolve, reject) => {
        const reader = new FileReader()
        reader.onload = () => resolve(reader.result as string)
        reader.onerror = () => reject(reader.error)
        reader.readAsDataURL(file)
    })
}

function readFileAsText(file: File): Promise<string> {
    return new Promise((resolve, reject) => {
        const reader = new FileReader()
        reader.onload = () => resolve(reader.result as string)
        reader.onerror = () => reject(reader.error)
        reader.readAsText(file)
    })
}

function removePendingFile(idx: number) {
    pendingFiles.value.splice(idx, 1)
}

function triggerFileInput() {
    fileInputRef.value?.click()
}

async function onFileSelect(e: Event) {
    const target = e.target as HTMLInputElement
    if (target.files?.length) {
        await addFiles(target.files)
    }
    // 清空 input，允许重复选择同一文件
    target.value = ''
}

// x-sender 内部只处理纯文本粘贴：在 wrapper 捕获阶段拦截，文件/图片走 addFiles，纯文本放行
async function onPaste(e: ClipboardEvent) {
    const files = e.clipboardData?.files
    if (!files?.length) return
    e.preventDefault()
    e.stopPropagation()
    await addFiles(Array.from(files))
}

// ---- 引用回答（点击 AI 回答气泡的"引用"按钮，内容以卡片形式挂到输入区，随下一条消息一起发送） ----
/** 引用内容最大长度（字），超出截断 */
const QUOTE_MAX_LEN = 200
/** 待发送的引用回答（截断后的文本）；发送时拼接为「你之前回答 ```引用``` 用户输入」 */
const pendingQuote = ref<string | null>(null)

// ---- 对话评论：消息正文选中文字撰写评论，随下一条消息发送 ----

/** 待发送评论（选中正文 → 气泡撰写）；发送时由 store 拼接为自包含评论块 */
const pendingAnnotations = ref<ChatAnnotation[]>([])
/** 待发送评论编辑器销毁函数（同时只开一个编辑器） */
let annotationEditorDispose: (() => void) | null = null
/** 选中评论气泡/预览挂载的销毁函数（onMounted 挂载、onBeforeUnmount 销毁） */
let destroyAnnotationSelection: (() => void) | null = null
let destroyAnnotationPreviews: (() => void) | null = null

function addPendingAnnotation(annotation: ChatAnnotation) {
    pendingAnnotations.value.push(annotation)
}

function removePendingAnnotation(id: string) {
    pendingAnnotations.value = pendingAnnotations.value.filter((a) => a.id !== id)
}

function editPendingAnnotation(annotation: ChatAnnotation, event: Event) {
    annotationEditorDispose?.()
    const anchor = event.currentTarget as HTMLElement
    annotationEditorDispose = openChatAnnotationEditor(anchor, annotation, (updated) => {
        pendingAnnotations.value = pendingAnnotations.value.map((a) => (a.id === updated.id ? updated : a))
    })
}

function handleQuote(content: string) {
    const text = content.trim()
    if (!text) return
    pendingQuote.value = text.length > QUOTE_MAX_LEN ? `${text.slice(0, QUOTE_MAX_LEN)}…` : text
    senderInstance?.focus()
}

// 切换会话时清空引用与待发送评论，避免把其他会话的内容带进新会话
watch(
    () => chat.current?.id,
    () => {
        pendingQuote.value = null
        pendingAnnotations.value = []
    }
)

// 告警联动排查自动创建的会话（quest_type 持久化标记，见 ops_alert_report.rs QUEST_TYPE_ALERT_ANALYSIS）：
// 无人值守语义，禁止用户继续提问——否则 operator 切换导致系统提示词与高危处置行为和自动排查轮不一致
const QUEST_TYPE_ALERT_ANALYSIS = '告警分析处理'
const isAutoAnalysisSession = computed(() => chat.current?.questType === QUEST_TYPE_ALERT_ANALYSIS)

const canSend = computed(
    () =>
        !isAutoAnalysisSession.value &&
        (!!senderText.value.trim() || pendingFiles.value.length > 0 || !!pendingQuote.value || pendingAnnotations.value.length > 0)
)

const isResponding = computed(() => !!chat.current?.isResponding)

// 存在未全部提交的用户输入（工具权限确认 / askUser 提问）时阻塞继续问答
const hasPendingInput = computed(
    () => chat.hasPendingToolConfirm || chat.hasPendingAskUser
)
const pendingInputHint = computed(() =>
    chat.hasPendingToolConfirm
        ? '有工具待确认，请完成全部确认后继续对话'
        : '有提问待回答，请完成全部回答后继续对话'
)

// ---- 上下文占比、缓存命中率与输出速度（token 消耗来自 AGUI REASONING_END / MODEL_RUN_FINISHED 事件）----

const tokenUsage = computed(() => chat.current?.tokenUsage)
/** 本会话累计 token（跨多次模型调用累加，缓存命中率按累积口径计算） */
const tokenTotals = computed(() => chat.current?.tokenTotals)
/** 缓存命中率 = 本会话累计命中缓存的输入 token / 累计输入 token */
const cacheHitPercent = computed(() => {
    const totals = tokenTotals.value
    if (!totals || totals.cachedInputToken === undefined || totals.inputToken <= 0) return undefined
    return Math.min(100, (totals.cachedInputToken / totals.inputToken) * 100)
})

/** 当前上下文窗口（token）：优先按实际上报模型解析，其次会话选中模型；
 * 自动选型未知时取候选模型的保守最小窗口（与后端压缩器口径一致），无法解析时 undefined */
const contextWindow = computed(() => {
    const byCode = (code?: string) => {
        if (!code) return undefined
        const option = modelOptions.value.find((m) => m.code === code)
        return option && option.contextLength > 0 ? option.contextLength : undefined
    }
    const usage = tokenUsage.value
    const resolved = byCode(usage?.model) ?? byCode(selectedModel.value?.code)
    if (resolved) return resolved
    const lens = modelOptions.value.map((m) => m.contextLength).filter((v) => v > 0)
    return lens.length ? Math.min(...lens) : undefined
})

/** 上下文占比 = 最近一次请求输入 token / 上下文窗口 */
const contextPercent = computed(() => {
    const usage = tokenUsage.value
    const win = contextWindow.value
    if (!usage || !win) return undefined
    return Math.min(100, (usage.inputToken / win) * 100)
})

function formatTokens(n: number): string {
    return n >= 1000 ? `${(n / 1000).toFixed(1)}k` : String(n)
}

/** 输出速度格式化：>=10 取整（如 12 t/s），<10 保留一位小数（如 8.5 t/s） */
function formatSpeed(n: number): string {
    return n >= 10 ? n.toFixed(0) : n.toFixed(1)
}

/**
 * AI 正在回复中指示器：RUN_STARTED 起到 RUN_FINISHED/RUN_ERROR 止。
 * 仅在 AI 尚未开始输出（无流式思考/文本）的空窗期显示，避免与流式气泡重复。
 */
const showResponding = computed(() => {
    const session = chat.current
    if (!session?.isResponding) return false
    const last = session.messages[session.messages.length - 1]
    if (last && last.role === 'agent' && (last.streaming || last.reasoningStreaming)) {
        return false
    }
    return true
})

/** 倒序找指定角色的最后一条消息（阶段判定用，避免每次渲染都复制整个消息数组） */
function findLastByRole(
    messages: ChatMessageType[],
    role: 'user' | 'agent'
): ChatMessageType | undefined {
    for (let i = messages.length - 1; i >= 0; i--) {
        if (messages[i].role === role) return messages[i]
    }
    return undefined
}

/**
 * 等待阶段的文案：把「在等什么」显式化。
 *
 * 指示器出现时本来就什么都没有（思考/正文都还没流起来），只显示「正在回复中」会让
 * 用户无法分辨是在排队、在准备上下文，还是在等模型首个 token——同一段等待的体感被放大。
 * 阶段全部由既有 AGUI 事件推导，不额外增加后端事件：
 * - 上一条用户消息仍在排队（queued）    → 等待上一轮运行结束
 * - 存在 running/detached_running 工具   → 工具执行中（空窗期）
 * - MODEL_RUN_STARTED 已到但无输出       → 请求已发出，等模型首字
 * - 本轮已产出过思考/正文/工具           → 模型已响应，正在整理下一段输出
 * - 其余                                  → 上下文准备（构建智能体 / 记忆检索）
 */
const respondingPhase = computed(() => {
    const session = chat.current
    if (!session?.isResponding) return ''
    if (findLastByRole(session.messages, 'user')?.queued) return '排队中，等待上一轮完成'
    const lastAgent = findLastByRole(session.messages, 'agent')
    const runningTool = lastAgent?.toolCalls?.find(
        (t) => t.status === 'running' || t.status === 'detached_running'
    )
    if (runningTool) return `正在执行 ${runningTool.name}`
    const produced = session.messages.some(
        (m) => m.role === 'agent' && (!!m.reasoning || !!m.content || !!m.toolCalls?.length)
    )
    // modelRunStartedAt：MODEL_RUN_STARTED 置位、MODEL_RUN_FINISHED 清除
    if (session.modelRunStartedAt) {
        return produced ? '正在整理回答' : '模型已响应，等待首个输出'
    }
    return produced ? '正在继续处理' : '正在准备上下文'
})

/** 指示器已等待时长（毫秒）：让用户看到时间在走，而不是只有一个不动的圈 */
const respondingElapsedMs = ref(0)
let respondingTimer: ReturnType<typeof setInterval> | undefined
let respondingSince = 0

function stopRespondingTimer() {
    if (respondingTimer !== undefined) {
        clearInterval(respondingTimer)
        respondingTimer = undefined
    }
    respondingSince = 0
    respondingElapsedMs.value = 0
}

/** 时长文案：10 秒内保留一位小数（0.8s），更长按整秒（12s） */
const respondingElapsedText = computed(() => {
    const ms = respondingElapsedMs.value
    if (!showResponding.value || ms < 200) return ''
    return ms < 10000 ? `${(ms / 1000).toFixed(1)}s` : `${Math.round(ms / 1000)}s`
})

// 指示器每次出现都重新计时：空窗期可能多次出现（思考结束→正文开始、
// 工具执行完→下一段输出），每次展示的都是「本次等待」而非累计时长
watch(
    showResponding,
    (on) => {
        stopRespondingTimer()
        if (!on) return
        respondingSince = Date.now()
        respondingElapsedMs.value = 0
        respondingTimer = setInterval(() => {
            if (!respondingSince) return
            respondingElapsedMs.value = Date.now() - respondingSince
        }, 250)
    },
    { immediate: true }
)

// 系统核心功能说明
const coreFeatures = [
    {
        icon: MessageSquare,
        title: '自然语言运维',
        desc: '用日常语言描述操作意图，AI 自动生成命令、审查风险并执行，无需记忆复杂语法。',
    },
    {
        icon: Server,
        title: '多服务器批量执行',
        desc: '选择目标服务器，一条指令批量下发，实时聚合多机执行结果。',
    },
    {
        icon: ShieldCheck,
        title: '风险审查与二次确认',
        desc: '高风险命令自动拦截并要求人工确认，保障生产环境安全。',
    },
    {
        icon: LayoutDashboard,
        title: '运维仪表盘',
        desc: '服务器在线状态、网关采样指标一目了然，异常实时感知。',
    },
    {
        icon: Network,
        title: '图谱记忆',
        desc: '知识图谱关联分析，沉淀运维经验，辅助智能决策。',
    },
    {
        icon: CalendarClock,
        title: '自动化',
        desc: '周期性巡检、自动巡检按计划执行，无需人工干预。',
    },
    {
        icon: ScrollText,
        title: '审计日志',
        desc: '全量操作留痕，可追溯每一次命令的执行者与结果。',
    },
    {
        icon: Search,
        title: '会话管理',
        desc: '支持会话搜索、导出与归档，快速复用历史运维上下文。',
    },
]

async function createSession() {
    if (!servers.servers.length) {
        await servers.load().catch(() => {})
    }
    if (!datasources.datasources.length) {
        await datasources.load().catch(() => {})
    }
    // 新会话不自动绑定服务器：绑定必须由用户在右上角显式选择。
    // 旧实现默认绑定 `servers.servers[0]`（后端按 create_time DESC，即最新接入的那台），
    // 用户没切换却已绑定到一台完全无关的服务器。
    await chat.newSession([], '新会话')
}

// 目标资源多选（服务器 + 数据源，绑定到当前会话，持久化到后端）
const selectedServerIds = computed(() => chat.current?.serverIds ?? [])
const selectedDatasourceIds = computed(() => chat.current?.datasourceIds ?? [])

// 刷新目标资源列表（服务器 + 数据源）
const resourcesRefreshing = ref(false)
async function refreshResources(notify = false) {
    if (resourcesRefreshing.value) return
    resourcesRefreshing.value = true
    try {
        await Promise.all([servers.load(), datasources.load()])
    } catch {
        // 加载失败静默处理，保持现有列表；用户手动点「刷新」时给出提示，
        // 避免把「刷新失败」误当成「列表已是最新」
        if (notify) ElMessage.warning('目标资源列表刷新失败，请稍后重试')
    } finally {
        resourcesRefreshing.value = false
    }
}

/** 进入对话页兜底加载一次：store 为空时（刚启动且没进过服务器/数据源页面）已绑定会话连名称都解析不出来 */
async function ensureResources() {
    if (servers.servers.length && datasources.datasources.length) return
    await refreshResources()
}

// 展开目标资源下拉即静默刷新：启动后直接新建会话时，列表不能是空的/过期的
function onResourcesOpen() {
    void refreshResources()
}

const selectedServers = computed(() =>
  selectedServerIds.value
      .map((id) => servers.servers.find((s) => s.id === id))
      .filter(Boolean) as OpsServer[]
)

const selectedTargets = computed(() => [
    ...selectedServers.value.map((s) => ({ key: `server:${s.id}`, name: s.name, address: s.ip, status: s.status, kind: '服务器' })),
    ...selectedDatasourceIds.value.flatMap((id) => {
        const d = datasources.datasources.find((item) => item.id === id)
        return d ? [{ key: `datasource:${d.id}`, name: d.name, address: `${d.host}:${d.port}`, status: d.status, kind: '数据源' }] : []
    }),
])
const workingTargetsRef = ref<HTMLElement | null>(null)
const { arrivedState: targetScrollEdges, measure: measureTargetScroll } = useScroll(workingTargetsRef)
useResizeObserver(workingTargetsRef, measureTargetScroll)
watch(selectedTargets, () => { void nextTick(measureTargetScroll) }, { flush: 'post' })

function scrollWorkingTargets(direction: number) {
    const list = workingTargetsRef.value
    if (list) list.scrollBy({ left: direction * list.clientWidth * 0.8, behavior: 'smooth' })
}

// 消息上展示的目标标签
const targetLabel = computed(() => {
    const n = selectedServers.value.length
    if (n === 0) return undefined
    if (n === 1) return selectedServers.value[0].name
    return `${selectedServers.value[0].name} +${n - 1}`
})

async function send(text?: string) {
    // 自动排查会话仅供查看，快捷模板等直接传文本的入口一并拦截
    if (isAutoAnalysisSession.value) return
    // 走输入框的发送：IME 组合刚结束时 x-sender 内部模型可能滞后于 DOM，先补同步再读取，避免发送内容缺字
    if (text === undefined && senderInstance) await ensureSenderTextFresh()
    const input = (text ?? senderInstance?.getText() ?? '').trim()
    // 引用回答：拼接为「你之前回答 ```引用内容``` 用户输入」，引用本身也算可发送内容
    const quote = pendingQuote.value
    const content = quote
        ? `你之前回答\n\n\`\`\`\n${quote}\n\`\`\`${input ? `\n\n${input}` : ''}`
        : input
    const files = pendingFiles.value.slice()
    // 评论与正文/引用/文件一样构成可发送内容
    const annotations = pendingAnnotations.value.slice()
    if ((!content && files.length === 0 && annotations.length === 0) || sending.value) return
    // 回答中也允许发送：新消息由后端入队，ReAct 循环在下一轮请求前插入上下文继续对话
    // 同批用户输入（工具权限 / askUser 提问）未全部提交前不允许继续问答（防止打断待确认批次）；
    // 这里给出明确提示，避免 Enter 发送被静默吞掉（用户误以为"发不了消息"）
    if (hasPendingInput.value) {
        ElMessage.warning(pendingInputHint.value)
        return
    }
    // 显式选择非多模态模型时不允许携带图片（后端口径相同，这里提前拦截给出明确提示）
    const model = selectedModel.value
    if (model && files.some((f) => f.isImage)) {
        const option = findModelOption(model)
        if (option && !option.multimodal) {
            ElMessage.warning('当前模型未开启多模态能力，无法处理图片。请在设置中开启多模态或切换至多模态模型。')
            return
        }
    }
    // 直接传文本的调用（快捷模板）不走输入框，无需清空
    if (text === undefined) {
        senderInstance?.reset({ clearHistory: true })
        senderText.value = ''
    }
    pendingFiles.value = []
    pendingQuote.value = null
    pendingAnnotations.value = []
    sending.value = true
    try {
        // 构建上传文件列表 + 附件展示信息
        const uploadFiles: ChatUploadFile[] | undefined = files.length
            ? files.map((f) => ({
                fileName: f.name,
                fileContent: f.uploadContent,
                fileType: f.type,
            }))
            : undefined
        const attachments: ChatAttachment[] | undefined = files.length
            ? files.map((f) => ({
                name: f.name,
                type: f.type,
                isImage: f.isImage,
                url: f.previewUrl,
                size: f.size,
            }))
            : undefined
        await chat.send(content, uploadFiles, attachments, model, annotations)
    } catch {
        // 发送失败：上方已清空输入框，这里回填内容避免用户输入丢失；
        // 错误提示由 invoke 层统一弹出，不再重复提示
        if (text === undefined && senderInstance) {
            const draft = senderInstance.getText().trim()
            await senderInstance.setText(draft ? `${content}\n${draft}` : content)
        }
        pendingAnnotations.value = annotations
        return
    } finally {
        sending.value = false
    }
    await scrollToBottom()
}

async function stop() {
    if (stopping.value) return
    stopping.value = true
    try {
        await chat.stop()
    } finally {
        stopping.value = false
    }
    await scrollToBottom()
}

/** 工具权限确认/拒绝：提交失败（如后端不可达）时回滚并提示用户重试 */
async function handleConfirmTool(
    messageId: string,
    toolCallId: string,
    confirmed: boolean,
    reason?: string
) {
    try {
        await chat.confirmTool(messageId, toolCallId, confirmed, reason)
    } catch {
        ElMessage.error('提交确认失败，请重试')
    }
}

/** 回答 askUser 提问：提交失败（如后端不可达）时整批回滚并提示用户重试 */
async function handleAnswerAskUser(messageId: string, toolCallId: string, answer: string) {
    try {
        await chat.answerAskUser(messageId, toolCallId, answer)
    } catch {
        ElMessage.error('提交回答失败，请重试')
    }
}

/** 撤回某条用户问题（含其回答及其后续所有对话）：二次确认后删除，并把问题内容回填到输入框供重新编辑 */
async function handleRecallMessage(messageId: string) {
    // 确认前先取出问题内容，删除成功后回填
    const question = chat.current?.messages.find((m) => m.id === messageId)?.content ?? ''
    try {
        await ElMessageBox.confirm(
            '确定撤回该问题吗？该问题及其回答、之后的所有对话将被删除且不可恢复，问题内容将回填到输入框。',
            '撤回确认',
            { confirmButtonText: '撤回', cancelButtonText: '取消', type: 'warning' }
        )
    } catch {
        // 用户取消
        return
    }
    try {
        await chat.removeMessagesFrom(messageId)
        // 问题内容回填输入框：先聚焦（光标落末尾），已有草稿时换行追加，避免覆盖正在编辑的内容
        if (question && senderInstance) {
            senderInstance.focus()
            const draft = senderInstance.getText().trim()
            await senderInstance.setText(draft ? `\n${question}` : question)
        }
        ElMessage.success('已撤回，问题内容已回填输入框')
    } catch (e) {
        ElMessage.error(e instanceof Error ? e.message : '撤回失败，请重试')
    }
}

async function exportCurrentSession() {
    const session = chat.current
    if (!session || exporting.value) return
    exporting.value = true
    try {
        // Windows 文件名不允许 \ / : * ? " < > |，会话标题可能包含这些字符
        const fileName = `${(session.title || '会话').replace(/[\\/:*?"<>|]/g, '_')}.md`
        // Tauri 桌面端：使用原生保存对话框 + 后端写文件，
        // 规避 WebView2 File System Access API 对系统目录的限制（tauri.localhost 无法写入）
        if (isTauri) {
            const savePath = await saveDialog({
                title: '导出会话',
                defaultPath: fileName,
                filters: [{ name: 'Markdown', extensions: ['md'] }],
            })
            if (!savePath) return // 用户取消
            await chat.exportSession(session.id, savePath)
            ElMessage.success('会话已导出')
            return
        }
        const md = await chat.exportSession(session.id)
        // 浏览器环境：优先 File System Access API，不可用则回退 Blob 下载
        if (typeof window.showSaveFilePicker === 'function') {
            try {
                const handle = await window.showSaveFilePicker({
                    suggestedName: fileName,
                    types: [{ description: 'Markdown', accept: { 'text/markdown': ['.md'] } }],
                })
                const writable = await handle.createWritable()
                await writable.write(md)
                await writable.close()
                ElMessage.success('会话已导出')
            } catch (e) {
                // 用户取消保存对话框，不视为错误
                if (!(e instanceof DOMException && e.name === 'AbortError')) throw e
            }
        } else {
            const blob = new Blob([md], { type: 'text/markdown;charset=utf-8' })
            const url = URL.createObjectURL(blob)
            const a = document.createElement('a')
            a.href = url
            a.download = fileName
            document.body.appendChild(a)
            a.click()
            document.body.removeChild(a)
            URL.revokeObjectURL(url)
            ElMessage.success('会话已导出')
        }
    } finally {
        exporting.value = false
    }
}

async function scrollToBottom(force = false) {
    if (!force && !followLatestMessages.value) return
    await nextTick()
    if (scrollRef.value) {
        scrollRef.value.scrollTop = scrollRef.value.scrollHeight
        followLatestMessages.value = true
    }
}

// 切换会话（点击 Quest）时始终滚动到底部：新旧会话消息条数相同时
// messages.length 不会变化，按会话 ID 变化兜底触发
watch(
    () => chat.current?.id,
    () => scrollToBottom(true)
)

watch(
    () => chat.current?.messages.length,
    () => scrollToBottom()
)

// 流式输出中内容变化时滚动到底部（监听最后一条 agent 消息的 content/reasoning）
watch(
    () => {
        const msgs = chat.current?.messages
        if (!msgs?.length) return ''
        const last = msgs[msgs.length - 1]
        return last.role === 'agent' && (last.streaming || last.reasoningStreaming)
            ? last.content + (last.reasoning ?? '')
            : ''
    },
    () => scrollToBottom()
)

// AI 回复指示器出现/消失时滚动到底部，避免遮挡最新消息
watch(showResponding, () => scrollToBottom())

// keep-alive 重新激活（在其他页面点击 Quest 跳回对话页）时滚动到底部；
// 此时 onMounted 不会重新执行，消息也可能已加载完毕、无任何 watcher 触发
onActivated(() => {
    void scrollToBottom(true)
    // 兜底刷新输入框候选：技能页/MCP 页的增删改可能未经过 skills-changed 事件（如 MCP 连接状态）
    void refreshTriggerOptions()
    // 设置页改完模型配置返回对话页时本页不会重新挂载（keep-alive），静默刷新一次模型列表
    void loadModelOptions(true)
})

onMounted(() => {
    void chat.init()
    void initSender()
    void loadModelOptions()
    void ensureResources()
    // 技能变更（技能页安装/导入/删除、对话内智能体工具增删）时刷新输入框 / 候选
    if (isTauri) {
        listen('skills-changed', () => { void refreshTriggerOptions() })
            .then((unlisten) => { unlistenSkillsChanged = unlisten })
            .catch(() => {})
    }
})

// chat-main 随会话有无销毁/重建：会话出现时（重新）挂载 x-sender，消失时销毁
watch(
    () => !!chat.current,
    (hasSession) => {
        if (hasSession) void initSender()
        else destroySender()
    }
)

// 对话评论交互（选中气泡 + chip 预览/跳转）挂载在消息流滚动容器上，
// 该容器同样随会话有无销毁/重建，会话出现后等 DOM 就绪再（重新）挂载
watch(
    () => !!chat.current,
    async (hasSession) => {
        await nextTick()
        destroyAnnotationSelection?.()
        destroyAnnotationPreviews?.()
        destroyAnnotationSelection = null
        destroyAnnotationPreviews = null
        if (hasSession && scrollRef.value) {
            destroyAnnotationSelection = mountChatAnnotationSelection(scrollRef.value, addPendingAnnotation)
            destroyAnnotationPreviews = mountChatAnnotationPreviews(scrollRef.value)
        }
    },
    { immediate: true }
)

onBeforeUnmount(() => {
    stopRespondingTimer()
    unlistenSkillsChanged?.()
    unlistenSkillsChanged = undefined
    destroySender()
    annotationEditorDispose?.()
    annotationEditorDispose = null
    destroyAnnotationSelection?.()
    destroyAnnotationSelection = null
    destroyAnnotationPreviews?.()
    destroyAnnotationPreviews = null
})
</script>

<template>
  <div class="chat-page">
    <!-- 无会话：系统核心功能说明页 -->
    <section v-if="chat.ready && !chat.current" class="ops-card welcome-page">
      <div class="welcome-inner">
        <div class="welcome-hero">
          <div class="welcome-brand">
            <span class="welcome-mark">A</span>
            <span class="ops-mono welcome-brand-text">Axiom Agent</span>
          </div>
          <h2 class="welcome-title">智能运维对话平台</h2>
          <p class="welcome-subtitle">
            用自然语言驱动运维——AI 自动生成命令、审查风险、批量执行，
            让服务器管理像对话一样简单。
          </p>
          <button class="ops-btn-primary welcome-cta" @click="createSession">
            <Plus :size="14" />
            开始新会话
          </button>
        </div>

        <div class="feature-grid">
          <div v-for="f in coreFeatures" :key="f.title" class="feature-card">
            <div class="feature-icon">
              <component :is="f.icon" :size="18" />
            </div>
            <div class="feature-body">
              <div class="ops-mono feature-title">{{ f.title }}</div>
              <p class="feature-desc">{{ f.desc }}</p>
            </div>
          </div>
        </div>
      </div>
    </section>

    <!-- 对话主区 -->
    <section v-else-if="chat.current" class="ops-card chat-main">
      <!-- 对话头 -->
      <div class="chat-head">
        <div class="chat-head-left">
          <span class="ops-mono chat-title" :title="chat.current?.title ?? '新会话'">
            {{ chat.current?.title ?? '新会话' }}
          </span>
          <span class="ops-mono-tag ops-text-faint">{{ chat.current?.messages.length ?? 0 }} 条消息</span>
        </div>
        <div class="chat-head-right">
          <button
            class="head-icon-btn"
            title="导出会话"
            :disabled="exporting"
            @click="exportCurrentSession()"
          >
            <Download :size="13" />
          </button>
          <ServerMultiSelect
            :model-value="selectedServerIds"
            :datasource-ids="selectedDatasourceIds"
            :servers="servers.servers"
            :datasources="datasources.datasources"
            :refreshing="resourcesRefreshing"
            @change="chat.bindTargets"
            @refresh="refreshResources(true)"
            @open="onResourcesOpen"
          />
        </div>
      </div>

      <div v-if="selectedTargets.length > 1" class="working-targets" aria-label="当前工作目标">
        <span class="working-targets-label">工作目标</span>
        <button v-if="!targetScrollEdges.left || !targetScrollEdges.right" class="target-scroll-btn" :disabled="targetScrollEdges.left" aria-label="查看前面的工作目标" @click="scrollWorkingTargets(-1)"><ChevronLeft :size="14" /></button>
        <div ref="workingTargetsRef" class="working-targets-list" role="region" aria-label="已选工作目标，可横向滚动" tabindex="0">
          <span v-for="target in selectedTargets" :key="target.key" class="working-target" :title="`${target.kind}：${target.name}\n${target.address}\n${target.status === 'warning' ? '在线·告警' : serverStatusMeta[target.status].label}`">
            <span class="ops-dot" :class="`ops-dot--${serverStatusMeta[target.status].tone}`" />
            <span class="ops-mono working-target-name">{{ target.name }}</span>
            <span class="working-target-status" :class="`ops-tone-${serverStatusMeta[target.status].tone}`">{{ target.status === 'warning' ? '在线·告警' : serverStatusMeta[target.status].label }}</span>
          </span>
        </div>
        <button v-if="!targetScrollEdges.left || !targetScrollEdges.right" class="target-scroll-btn" :disabled="targetScrollEdges.right" aria-label="查看后面的工作目标" @click="scrollWorkingTargets(1)"><ChevronRight :size="14" /></button>
      </div>

      <!-- 消息流（外层 wrap 承载右侧悬浮导航/回到底部按钮，不随滚动） -->
      <div class="message-flow-wrap">
      <div ref="scrollRef" class="ops-bg-dots message-flow" @scroll.passive="updateBackToBottom">
        <div v-if="!chat.current?.messages.length" class="empty-chat">
          <div class="empty-icon">
            <MessageSquare :size="22" />
          </div>
          <div class="ops-mono empty-title">开始一段对话</div>
          <p class="empty-desc">
            用自然语言描述你要做的事，运维助手会自动生成命令、审查风险并执行。
          </p>
          <div class="empty-prompts">
            <button
              v-for="t in quickTemplates"
              :key="t.id"
              class="empty-prompt-chip"
              @click="send(t.prompt)"
            >
              <span class="ops-dot" :class="`ops-dot--${riskMeta[t.risk].tone}`" />
              {{ t.prompt }}
            </button>
          </div>
        </div>

        <!-- 子智能体执行记录分页加载（更早记录独立于主历史，游标分页） -->
        <div v-if="chat.subAgentMore?.hasMore" class="sub-more-row">
          <button
            v-if="!chat.subAgentMore.loading"
            class="sub-more-btn"
            type="button"
            @click="chat.loadMoreSubAgents()"
          >
            <History :size="12" />
            加载更早的子智能体执行记录
          </button>
          <div v-else class="sub-more-loading">
            <Loader2 :size="12" class="ops-animate-spin" />
            正在加载子智能体执行记录…
          </div>
        </div>

        <!-- 按回合渲染：一个回答（用户消息及其 agent 回答）共享一个"执行过程"折叠 -->
        <template v-for="turn in turns" :key="turn.id">
          <ChatMessage
            v-for="(entry, entryIdx) in turn.messages"
            :id="`msg-anchor-${entry.msg.id}`"
            :key="entry.key"
            :message="entry.msg"
            :server-name="targetLabel"
            :show-meta="shouldShowMeta(turn, entry.msg)"
            :process-open="turnOpen[turn.id] ?? !turnReceived[turn.id]"
            :process-complete="turnReceived[turn.id] ?? true"
            :process-header="turnHeaderMsg(turn) === entry.msg"
            :turn-answering="turnAnswering[turn.id] ?? false"
            :process-only="isProcessOnly(turn, entry.msg)"
            :process-order="entryIdx"
            :fold-id="`fold-${turn.id}`"
            :turn-pinned="turnPinned[turn.id] ?? false"
            :turn-messages="turnAgentMsgs[turn.id]"
            :turn-duration-ms="turnDuration[turn.id]"
            @confirm="chat.confirm"
            @cancel="(id: string, reason?: string) => chat.cancel(id, reason)"
            @answer-ask-user="handleAnswerAskUser"
            @confirm-tool="handleConfirmTool"
            @delete="handleRecallMessage"
            @quote="handleQuote"
            @toggle-process="toggleTurn(turn.id)"
          />
        </template>

        <!-- AI 正在回复中（RUN_STARTED 起到 RUN_FINISHED/RUN_ERROR 止，输出空窗期展示）：
             阶段文案说明"在等什么"，已等待时长让用户看到时间在走，避免只有一个不动的圈 -->
        <div v-if="showResponding" class="ops-animate-floatIn responding-row">
          <div class="responding-avatar">
            <Bot :size="15" :stroke-width="1.75" />
          </div>
          <div class="responding-content">
            <div class="responding-dots">
              <span class="responding-dot" />
              <span class="responding-dot" />
              <span class="responding-dot" />
            </div>
            <span class="ops-mono-tag responding-text">AI 正在回复中…</span>
            <span v-if="respondingPhase" class="responding-phase">{{ respondingPhase }}</span>
            <span v-if="respondingElapsedText" class="responding-elapsed">{{ respondingElapsedText }}</span>
          </div>
        </div>
      </div>

      <!-- 右侧悬浮控件：问题导航（hover 展开）+ 回到底部，不随消息流滚动 -->
      <div class="flow-floats">
        <div v-if="turnNavItems.length > 1" class="turn-nav">
          <button class="float-btn" type="button" title="问题导航">
            <MoreHorizontal :size="14" />
          </button>
          <div class="turn-nav-panel">
            <div class="turn-nav-inner">
              <button
                v-for="(item, i) in turnNavItems"
                :key="item.turnId"
                class="turn-nav-item"
                type="button"
                :title="item.question"
                @click="scrollToTurn(item.anchorId)"
              >
                <span class="ops-mono-tag ops-text-faint turn-nav-idx">{{ i + 1 }}</span>
                <span class="turn-nav-text">{{ item.short }}</span>
              </button>
            </div>
          </div>
        </div>
        <button
          v-if="anyProcessOpen"
          class="float-btn"
          type="button"
          title="收起全部执行过程"
          @click="collapseAllProcesses"
        >
          <ChevronsDownUp :size="14" />
        </button>
        <button
          v-if="showBackToBottom"
          class="float-btn"
          type="button"
          title="回到底部"
          @click="backToBottom"
        >
          <ArrowDown :size="14" />
        </button>
      </div>
      </div>

      <!-- 输入区 -->
      <div class="input-area">
        <!-- 待确认用户输入：全部提交前阻塞继续问答 -->
        <div v-if="hasPendingInput" class="confirm-pending-hint">
          <ShieldCheck :size="12" />
          <span>{{ pendingInputHint }}</span>
        </div>
        <!-- 待发送评论（消息正文选中文字的批注，随下一条消息一起发送） -->
        <div v-if="pendingAnnotations.length" class="pending-annotations">
          <div
            v-for="(annotation, idx) in pendingAnnotations"
            :key="annotation.id"
            class="ax-annotation-chip pending-annotation-chip"
            role="button"
            tabindex="0"
            :data-annotation-tooltip="annotationTooltip(annotation)"
            :title="`编辑评论 ${idx + 1}`"
            @click="editPendingAnnotation(annotation, $event)"
          >
            <MessageSquareText :size="12" />
            <span class="ax-annotation-chip-text">{{ annotation.comment }}</span>
            <button
              class="pending-annotation-remove"
              type="button"
              :title="`移除评论 ${idx + 1}`"
              @click.stop="removePendingAnnotation(annotation.id)"
            >
              <X :size="10" />
            </button>
          </div>
        </div>
        <!-- 待发送引用卡片（引用 AI 回答，随下一条消息一起发送） -->
        <div v-if="pendingQuote" class="quote-card">
          <Quote :size="13" class="quote-card-icon" />
          <div class="quote-card-body">
            <div class="ops-mono-tag ops-text-faint quote-card-title">引用回答</div>
            <div class="quote-card-text" :title="pendingQuote">{{ pendingQuote }}</div>
          </div>
          <button
            class="quote-card-remove"
            type="button"
            title="移除引用"
            @click="pendingQuote = null"
          >
            <X :size="12" />
          </button>
        </div>
        <!-- 待发送文件预览 -->
        <div v-if="pendingFiles.length" class="pending-files">
          <div
            v-for="(f, idx) in pendingFiles"
            :key="idx"
            class="pending-file-chip"
          >
            <img
              v-if="f.isImage && f.previewUrl"
              :src="f.previewUrl"
              class="pending-file-thumb"
              :alt="f.name"
            />
            <FileText v-else :size="14" class="pending-file-icon" />
            <span class="ops-mono pending-file-name" :title="f.name">{{ f.name }}</span>
            <span class="ops-mono-tag ops-text-faint pending-file-size">{{ formatFileSize(f.size) }}</span>
            <button class="pending-file-remove" type="button" @click="removePendingFile(idx)">
              <X :size="12" />
            </button>
          </div>
        </div>
        <div ref="xsenderWrapperRef" class="input-box xsender-box" @click="focusComposerFromBlank">
          <div ref="senderMountRef" class="sender-mount"></div>
          <!-- 自动排查会话：遮罩禁用输入（排查进行中不遮罩，保留停止按钮可用） -->
          <div v-if="isAutoAnalysisSession && !isResponding" class="input-disabled-mask">
            <Lock :size="13" />
            <span>本会话由告警自动排查创建，仅供查看，不支持继续提问；如需进一步分析请新建会话</span>
          </div>
          <input
            ref="fileInputRef"
            type="file"
            multiple
            :accept="ACCEPTED_TYPES"
            class="file-input-hidden"
            @change="onFileSelect"
          />
          <div class="input-actions">
            <el-tooltip content="上传附件" placement="top" :show-after="150">
              <button
                class="attach-btn"
                type="button"
                aria-label="上传附件"
                @click="triggerFileInput"
              >
                <Plus :size="17" />
              </button>
            </el-tooltip>
            <div class="input-actions-right">
              <el-select
                  v-model="selectedModelKey"
                  class="model-select"
                  :class="{ 'is-explicit': selectedModelKey !== 'auto' }"
                  size="small"
                  aria-label="对话模型"
                  :loading="modelsLoading"
                  :suffix-icon="ChevronDown"
                  popper-class="model-select-popper"
                  :title="selectedModelTitle"
                  @visible-change="handleModelDropdownVisible"
              >
                  <template #prefix>
                      <Sparkles v-if="selectedModelKey === 'auto'" :size="14" class="model-select-icon" aria-hidden="true" />
                      <Bot v-else :size="14" class="model-select-icon" aria-hidden="true" />
                  </template>
                  <el-option-group label="自动">
                      <el-option label="自动选择" value="auto">
                          <div class="model-option">
                              <span class="model-option-avatar model-option-avatar-auto"><Sparkles :size="14" /></span>
                              <span class="model-option-name">自动选择</span>
                          </div>
                      </el-option>
                  </el-option-group>
                  <el-option-group v-for="g in modelGroups" :key="g.key" :label="g.label">
                      <el-option
                          v-for="m in g.models"
                          :key="modelOptionKey(m)"
                          :value="modelOptionKey(m)"
                          :label="m.name || m.code"
                      >
                          <div class="model-option">
                              <span class="model-option-avatar" :style="{ backgroundColor: modelAvatarColor(m.vendor || m.code) }">{{ modelAvatarLetter(m) }}</span>
                              <span class="model-option-name">{{ m.name || m.code }}</span>
                              <span v-if="m.tier" class="model-option-tier" :class="`is-${m.tier}`">{{ tierShortLabel(m.tier) }}</span>
                              <span v-if="m.rate != null" class="model-option-rate">{{ formatRate(m.rate) }}</span>
                          </div>
                      </el-option>
                  </el-option-group>
                  <el-option-group v-if="unavailableSelectedModel" label="当前选择（已不可用）">
                      <el-option
                          :value="selectedModelKey"
                          :label="unavailableSelectedModel.name"
                          disabled
                      >
                          <div class="model-option">
                              <span class="model-option-avatar" :style="{ backgroundColor: modelAvatarColor(unavailableSelectedModel.vendor || unavailableSelectedModel.code) }">{{ modelAvatarLetter(unavailableSelectedModel) }}</span>
                              <span class="model-option-name">{{ unavailableSelectedModel.name }}</span>
                              <span class="model-option-tier is-unavailable">已不可用</span>
                          </div>
                      </el-option>
                  </el-option-group>
                  <el-option-group v-if="!modelGroups.length" label="暂无模型">
                      <el-option label="请先在系统配置中维护模型" value="__empty__" :disabled="true" />
                  </el-option-group>
              </el-select>
              <button
                v-if="isResponding"
                class="stop-btn"
                :disabled="stopping"
                @click="stop()"
              >
                <Square :size="13" />
                {{ stopping ? '正在停止…' : '停止' }}
              </button>
              <button
                v-if="hasPendingInput"
                class="send-btn"
                disabled
                title="请先完成所有待确认项"
              >
                <Loader2 :size="13" class="ops-animate-spin" />
                待确认
              </button>
              <!-- 回答中同样可发送：新消息由后端入队，在 ReAct 下一轮迭代插入上下文 -->
              <button
                v-else
                class="ops-btn-primary send-btn"
                :disabled="!canSend || sending"
                title="Enter 发送，Shift+Enter 换行"
                @click="send()"
              >
                <Send :size="13" />
                {{ sending ? '处理中' : '发送' }}
              </button>
            </div>
          </div>
        </div>
        <div v-if="tokenUsage" class="input-foot">
          <span class="usage-stats">
            <span
              v-if="tokenUsage.outputSpeed !== undefined"
              class="usage-stat"
              :title="`输出速度：${formatTokens(tokenUsage.outputToken ?? 0)} tokens / ${((tokenUsage.durationMs ?? 0) / 1000).toFixed(1)}s`"
            >
              <Gauge :size="12" aria-hidden="true" />
              {{ formatSpeed(tokenUsage.outputSpeed) }} tok/s
            </span>
            <span
              v-if="cacheHitPercent !== undefined"
              class="usage-stat"
              :title="`本会话累计命中缓存：${formatTokens(tokenTotals?.cachedInputToken ?? 0)} / ${formatTokens(tokenTotals?.inputToken ?? 0)} tokens`"
            >
              <Database :size="12" aria-hidden="true" />
              缓存 {{ cacheHitPercent.toFixed(0) }}%
            </span>
            <span
              v-if="contextPercent !== undefined"
              class="usage-stat"
              :title="`最近一次请求输入 ${formatTokens(tokenUsage.inputToken)} / 上下文窗口 ${formatTokens(contextWindow ?? 0)} tokens`"
            >
              <PieChart :size="12" aria-hidden="true" />
              上下文 {{ contextPercent.toFixed(1) }}%
            </span>
            <span
              v-else
              class="usage-stat"
              :title="`最近一次请求输入 ${formatTokens(tokenUsage.inputToken)} tokens`"
            >
              <PieChart :size="12" aria-hidden="true" />
              上下文 {{ formatTokens(tokenUsage.inputToken) }} tokens
            </span>
          </span>
        </div>
      </div>
    </section>
  </div>
</template>

<style scoped lang="scss">
.chat-page {
  display: flex;
  height: 100%;
}

/* ---- 待发送评论（复用全局 ax-annotation-chip 基础样式，追加布局） ---- */
.pending-annotations {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  padding: 4px 2px 0;
}

.pending-annotation-chip {
  cursor: pointer;
}

.pending-annotation-remove {
  display: grid;
  place-items: center;
  width: 14px;
  height: 14px;
  margin-left: 2px;
  border: 0;
  border-radius: 50%;
  background: transparent;
  color: var(--app-text-tertiary);
  cursor: pointer;
  flex: none;

  &:hover {
    background: var(--app-bg-fill);
    color: var(--app-text);
  }
}

/* ---- 无会话：系统核心功能说明页 ---- */
.welcome-page {
  display: flex;
  flex: 1;
  overflow-y: auto;
}

.welcome-inner {
  margin: auto;
  max-width: 860px;
  width: 100%;
  padding: 48px 32px;
  display: flex;
  flex-direction: column;
  gap: 40px;
}

.welcome-hero {
  text-align: center;
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 14px;
}

.welcome-brand {
  display: flex;
  align-items: center;
  gap: 10px;
}

.welcome-mark {
  display: flex;
  align-items: center;
  justify-content: center;
  width: 36px;
  height: 36px;
  border-radius: var(--app-radius-xs);
  background: var(--app-text);
  color: var(--app-white);
  font-size: 18px;
  font-weight: 700;
  line-height: 1;
  user-select: none;
}

.welcome-brand-text {
  font-size: 16px;
  font-weight: 600;
  color: var(--app-text-secondary);
  letter-spacing: -0.01em;
}

.welcome-title {
  margin: 4px 0 0;
  font-size: 26px;
  font-weight: 700;
  letter-spacing: -0.02em;
  color: var(--app-text);
}

.welcome-subtitle {
  margin: 0;
  max-width: 560px;
  font-size: 14px;
  line-height: 1.7;
  color: var(--app-text-secondary);
}

.welcome-cta {
  margin-top: 8px;
  display: inline-flex;
  align-items: center;
  gap: 6px;
  height: 38px;
  padding: 0 20px;
  font-size: 14px;
}

.feature-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(250px, 1fr));
  gap: 12px;
}

.feature-card {
  display: flex;
  gap: 12px;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-card);
  background: var(--app-white);
  padding: 16px;
  transition: border-color 0.2s, box-shadow 0.2s;

  &:hover {
    border-color: rgba(var(--app-accent-rgb), 0.35);
    box-shadow: 0 2px 12px rgba(0, 0, 0, 0.06);
  }
}

.feature-icon {
  display: grid;
  place-items: center;
  flex-shrink: 0;
  width: 38px;
  height: 38px;
  border-radius: var(--app-radius-xs);
  background: rgba(var(--app-accent-rgb), 0.1);
  color: var(--app-accent);
  border: 1px solid rgba(var(--app-accent-rgb), 0.2);
}

.feature-body {
  min-width: 0;
}

.feature-title {
  font-size: 13px;
  font-weight: 600;
  color: var(--app-text);
}

.feature-desc {
  margin: 4px 0 0;
  font-size: 12px;
  line-height: 1.6;
  color: var(--app-text-secondary);
}

/* ---- 对话主区 ---- */

.chat-main {
  display: flex;
  min-width: 0;
  flex: 1;
  flex-direction: column;
  overflow: hidden;
}

.chat-head {
  display: flex;
  flex-shrink: 0;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  border-bottom: 1px solid var(--app-line-dark);
  padding: 10px 16px;
}

.chat-head-left {
  display: flex;
  align-items: center;
  gap: 8px;
  flex: 1;
  min-width: 0;
  flex-wrap: wrap;

  .ops-mono-tag {
    flex-shrink: 0;
  }
}

.chat-head-right {
  display: flex;
  align-items: center;
  gap: 8px;
  flex: 0 1 300px;
  max-width: 60%;
  min-width: 0;
  margin-left: auto;

  > .server-multi-select {
    flex: 1;
    min-width: 0;
  }
}

.chat-title {
  font-size: 14px;
  font-weight: 600;
  color: var(--app-text);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  min-width: 0;
}

.working-targets {
  display: flex;
  align-items: center;
  gap: 10px;
  min-width: 0;
  flex-shrink: 0;
  padding: 0 16px;
  border-bottom: 1px solid var(--app-line-dark);
}

.working-targets-label {
  flex-shrink: 0;
  font-size: 11px;
  color: var(--app-text-tertiary);
}

.working-targets-list {
  display: flex;
  align-items: center;
  gap: 6px;
  flex: 1;
  min-width: 0;
  height: 42px;
  overflow-x: auto;
  scrollbar-width: thin;
}

.target-scroll-btn {
  display: grid;
  place-items: center;
  flex-shrink: 0;
  width: 22px;
  height: 24px;
  padding: 0;
  border: none;
  border-radius: 4px;
  background: var(--app-bg-muted);
  color: var(--app-text-secondary);
  cursor: pointer;

  &:hover:not(:disabled) { color: var(--app-accent); }
  &:disabled { opacity: 0.3; cursor: default; }
}

.working-target {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  flex-shrink: 0;
  max-width: 300px;
  padding: 4px 8px;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-xs);
  background: var(--app-bg-muted);
  font-size: 11px;
}

.working-target-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--app-text-soft);
}

.working-target-status {
  flex-shrink: 0;
  font-size: 10px;
}

.head-icon-btn {
  flex-shrink: 0;
  display: grid;
  place-items: center;
  width: 24px;
  height: 24px;
  border: none;
  border-radius: 4px;
  background: transparent;
  color: var(--app-text-tertiary);
  cursor: pointer;

  &:hover {
    background: var(--app-bg-hover);
  }
}

.message-flow {
  flex: 1;
  overflow-y: auto;
  padding: 16px;
  display: flex;
  flex-direction: column;
  gap: 20px;

  /* 消息流内放开滚动链：全局 `* { overscroll-behavior: contain }`（common.scss）会让
     markdown 渲染出的 pre/table（overflow:auto，且往往只有横向溢出）成为「滚轮黑洞」——
     鼠标悬停在表格块/代码块上时滚轮被吞，消息流完全滚不动。这里恢复浏览器默认的
     「滚到边界后交给外层」行为，contain 防穿透只保留在运维管理页表格里。 */
  :deep(*) {
    overscroll-behavior: auto;
  }
}

/* 消息流外层容器：承载右侧悬浮控件（不随滚动） */
.message-flow-wrap {
  position: relative;
  display: flex;
  flex: 1;
  min-height: 0;
  flex-direction: column;
}

/* 右侧悬浮控件：问题导航 + 回到底部 */
.flow-floats {
  position: absolute;
  right: 12px;
  bottom: 16px;
  z-index: 20;
  display: flex;
  flex-direction: column;
  align-items: flex-end;
  gap: 8px;
}

.float-btn {
  display: flex;
  width: 30px;
  height: 30px;
  align-items: center;
  justify-content: center;
  border: 1px solid var(--app-line-dark);
  border-radius: 50%;
  background: var(--app-white);
  color: var(--app-text-tertiary);
  cursor: pointer;
  box-shadow: 0 2px 8px rgb(0 0 0 / 8%);
  transition:
    color 0.2s,
    border-color 0.2s;

  &:hover {
    color: var(--app-accent);
    border-color: var(--app-accent);
  }
}

/* 问题导航：hover "···" 按钮时向左展开问题列表 */
.turn-nav {
  position: relative;
}

.turn-nav-panel {
  position: absolute;
  right: 100%;
  bottom: 0;
  display: none;
  /* 透明右内边距桥接按钮与面板的视觉间隙，保持 hover 连续 */
  padding-right: 6px;
}

.turn-nav:hover .turn-nav-panel,
.turn-nav:focus-within .turn-nav-panel {
  display: block;
}

.turn-nav-inner {
  overflow-y: auto;
  min-width: 180px;
  max-width: 300px;
  max-height: 50vh;
  padding: 4px;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-sm);
  background: var(--app-white);
  box-shadow: 0 4px 16px rgb(0 0 0 / 10%);
}

.turn-nav-item {
  display: flex;
  width: 100%;
  align-items: center;
  gap: 6px;
  border: none;
  border-radius: calc(var(--app-radius-sm) - 2px);
  background: transparent;
  padding: 6px 8px;
  text-align: left;
  cursor: pointer;
  transition: background 0.15s;

  &:hover {
    background: var(--app-bg-hover);
  }
}

.turn-nav-idx {
  flex-shrink: 0;
}

.turn-nav-text {
  overflow: hidden;
  font-size: 12px;
  color: var(--app-text-secondary);
  text-overflow: ellipsis;
  white-space: nowrap;
}

// 子智能体执行记录分页加载（更早记录）
.sub-more-row {
  display: flex;
  justify-content: center;
}

.sub-more-btn {
  display: flex;
  align-items: center;
  gap: 6px;
  border: 1px dashed var(--app-line-dark);
  border-radius: var(--app-radius-sm);
  background: var(--app-white);
  padding: 6px 14px;
  font-family: var(--app-code-font-family);
  font-size: 12px;
  color: var(--app-text-secondary);
  cursor: pointer;
  transition: all 0.2s;

  &:hover {
    border-color: var(--app-accent);
    color: var(--app-accent);
    background: rgba(var(--app-accent-rgb), 0.05);
  }
}

.sub-more-loading {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 6px 14px;
  font-size: 12px;
  color: var(--app-text-tertiary);
}

// AI 正在回复中指示器（RUN_STARTED 起到 RUN_FINISHED 止）
.responding-row {
  display: flex;
  gap: 12px;
  align-items: flex-start;
}

.responding-avatar {
  display: grid;
  place-items: center;
  width: 32px;
  height: 32px;
  flex-shrink: 0;
  border-radius: var(--app-radius-xs);
  border: 1px solid rgba(var(--app-accent-rgb), 0.25);
  background: rgba(var(--app-accent-rgb), 0.1);
  color: var(--app-accent);
}

.responding-content {
  display: flex;
  align-items: center;
  gap: 8px;
  min-height: 32px;
  padding: 0 4px;
}

.responding-dots {
  display: flex;
  align-items: center;
  gap: 4px;
}

.responding-dot {
  display: block;
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--app-accent);
  opacity: 0.4;
  animation: responding-bounce 1.2s infinite ease-in-out;

  &:nth-child(2) {
    animation-delay: 0.18s;
  }

  &:nth-child(3) {
    animation-delay: 0.36s;
  }
}

@keyframes responding-bounce {
  0%,
  80%,
  100% {
    opacity: 0.35;
    transform: scale(0.8);
  }
  40% {
    opacity: 1;
    transform: scale(1.1);
  }
}

.responding-text {
  color: var(--app-text-tertiary);
}

// 等待阶段（准备上下文 / 等模型首字 / 工具执行中）：用弱底片区分"在等什么"
.responding-phase {
  padding: 1px 6px;
  border-radius: var(--app-radius-xs);
  background: rgba(var(--app-accent-rgb), 0.06);
  font-size: 11px;
  line-height: 18px;
  color: var(--app-text-secondary);
  white-space: nowrap;
}

// 已等待时长：等宽数字，随秒数变化不抖动
.responding-elapsed {
  font-family: var(--app-code-font-family);
  font-size: 11px;
  color: var(--app-text-tertiary);
  font-variant-numeric: tabular-nums;
}

.empty-chat {
  display: flex;
  height: 100%;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  text-align: center;
  margin: auto;
}

.empty-icon {
  display: grid;
  place-items: center;
  width: 56px;
  height: 56px;
  border-radius: var(--app-radius-card);
  background: rgba(var(--app-accent-rgb), 0.1);
  color: var(--app-accent);
  border: 1px solid rgba(var(--app-accent-rgb), 0.25);
}

.empty-title {
  margin-top: 16px;
  font-size: 14px;
  font-weight: 600;
  color: var(--app-text);
}

.empty-desc {
  margin: 6px 0 0;
  max-width: 320px;
  font-size: 12px;
  color: var(--app-text-secondary);
}

.empty-prompts {
  margin-top: 16px;
  display: flex;
  flex-wrap: wrap;
  justify-content: center;
  gap: 6px;
}

.empty-prompt-chip {
  display: flex;
  align-items: center;
  gap: 6px;
  border-radius: 4px;
  border: 1px solid var(--app-line-dark);
  background: var(--app-white);
  padding: 5px 10px;
  font-family: var(--app-code-font-family);
  font-size: 12px;
  color: var(--app-text-soft);
  cursor: pointer;
  transition: border-color 0.2s, color 0.2s;

  &:hover {
    border-color: rgba(var(--app-accent-rgb), 0.4);
    color: var(--app-accent);
  }
}

.input-area {
  flex-shrink: 0;
  border-top: 1px solid var(--app-line-dark);
  padding: 12px;
}

/* 工具权限待确认提示（全部提交前阻塞继续问答） */
.confirm-pending-hint {
  display: flex;
  align-items: center;
  gap: 6px;
  margin-bottom: 8px;
  border-radius: var(--app-radius-xs);
  border: 1px solid rgba(var(--app-warning-rgb), 0.4);
  background: rgba(var(--app-warning-rgb), 0.08);
  padding: 6px 10px;
  font-size: 12px;
  color: var(--app-warning);
}

/* 待发送引用卡片（引用 AI 回答） */
.quote-card {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  margin-bottom: 8px;
  border: 1px solid rgba(var(--app-accent-rgb), 0.25);
  border-left: 3px solid rgba(var(--app-accent-rgb), 0.55);
  border-radius: var(--app-radius-xs);
  background: rgba(var(--app-accent-rgb), 0.05);
  padding: 6px 10px;
}

.quote-card-icon {
  flex-shrink: 0;
  margin-top: 2px;
  color: var(--app-accent);
}

.quote-card-body {
  min-width: 0;
  flex: 1;
}

.quote-card-title {
  font-size: 12px;
}

.quote-card-text {
  margin-top: 2px;
  overflow: hidden;
  display: -webkit-box;
  -webkit-box-orient: vertical;
  -webkit-line-clamp: 3;
  font-size: 12px;
  line-height: 1.6;
  color: var(--app-text-secondary);
  white-space: pre-wrap;
  overflow-wrap: break-word;
}

.quote-card-remove {
  display: grid;
  place-items: center;
  flex-shrink: 0;
  width: 18px;
  height: 18px;
  margin-top: 1px;
  border: none;
  border-radius: 3px;
  background: transparent;
  color: var(--app-text-tertiary);
  cursor: pointer;

  &:hover {
    background: var(--app-bg-hover);
    color: var(--app-danger);
  }
}

/* 待发送文件预览 */
.pending-files {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  margin-bottom: 8px;
}

.pending-file-chip {
  display: flex;
  align-items: center;
  gap: 6px;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-xs);
  background: var(--app-bg-muted);
  padding: 4px 8px;
  max-width: 220px;
}

.pending-file-thumb {
  width: 24px;
  height: 24px;
  border-radius: 3px;
  object-fit: cover;
  flex-shrink: 0;
}

.pending-file-icon {
  flex-shrink: 0;
  color: var(--app-text-tertiary);
}

.pending-file-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 12px;
  color: var(--app-text-soft);
}

.pending-file-size {
  flex-shrink: 0;
  font-size: 12px;
}

.pending-file-remove {
  display: grid;
  place-items: center;
  flex-shrink: 0;
  width: 16px;
  height: 16px;
  border: none;
  border-radius: 3px;
  background: transparent;
  color: var(--app-text-tertiary);
  cursor: pointer;

  &:hover {
    background: var(--app-bg-hover);
    color: var(--app-danger);
  }
}

.file-input-hidden {
  display: none;
}

/* 附件按钮：仅图标（hover 由 tooltip 提示「上传附件」），白底描边与模型选择器同款 */
.attach-btn {
  display: grid;
  place-items: center;
  width: 32px;
  height: 32px;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-xs);
  background: var(--app-white);
  color: var(--app-text-secondary);
  cursor: pointer;
  transition: border-color 0.2s, color 0.2s, background 0.2s;

  &:hover {
    border-color: rgba(var(--app-accent-rgb), 0.45);
    background: rgba(var(--app-accent-rgb), 0.06);
    color: var(--app-accent);
  }
}

.input-box {
  position: relative;
  display: flex;
  flex-direction: column;
  border-radius: var(--app-radius-sm);
  border: 1px solid var(--app-line-dark);
  background: var(--app-bg-muted);
  cursor: text;
  transition: border-color 0.2s;

  &:focus-within {
    border-color: rgba(var(--app-accent-rgb), 0.5);
  }
}

/* 自动排查会话输入遮罩：盖住编辑器与操作区（.sender-mount z-index:21、.input-actions z-index:20），拦截一切输入交互 */
.input-disabled-mask {
  position: absolute;
  inset: 0;
  z-index: 30;
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 6px;
  padding: 0 12px;
  border-radius: inherit;
  background: var(--app-bg-muted);
  color: var(--app-text-secondary);
  font-size: 12px;
  cursor: not-allowed;
  user-select: none;
}

.xsender-box {
  /* 将 x-sender 的 --chat-* 变量映射到皮肤公共变量 */
  --chat-primary: var(--app-accent);
  --chat-highlight: var(--app-accent);
  --chat-text: var(--app-text);
  --chat-text-secondary: var(--app-text-secondary);
  --chat-text-placeholder: var(--app-text-placeholder);
  --chat-box: var(--app-bg-muted);
  --chat-box-shadow: none;
  --chat-card: var(--app-white);
  --chat-highlight-card: var(--app-bg-fill);
  --chat-input: var(--app-bg-muted);
  --chat-input-border: transparent;
}

.sender-mount {
  position: relative;
  z-index: 21;
  width: 100%;
  min-height: 44px;
  padding: 10px 12px 4px;
  box-sizing: border-box;
  /* 不能 overflow 裁剪，否则 / 与 @ 弹窗（容器内绝对定位）会被裁掉；输入区滚动由 .chat-rich-text 自身承担 */
  overflow: visible;
}

:deep(.chat-area-wrap) {
  width: 100%;
}

:deep(.chat-rich-text) {
  font-family: inherit;
  font-size: 14px;
  line-height: 22px;
  color: var(--app-text);
  min-height: 24px;
  max-height: 160px;
  overflow-y: auto;
}

:deep(.chat-placeholder-wrap) {
  font-family: inherit;
  font-size: 14px;
  line-height: 22px;
  color: var(--app-text-placeholder);
  /* 占位层是绝对定位，不随 .sender-mount 的 padding 偏移，需按 mount padding（10px 12px 4px 12px）手动对齐编辑区文本起点 */
  top: 10px;
  left: 12px;
  right: 12px;
  width: auto;
}

/* / 与 @ 弹窗：去阴影，实色边线，跟随皮肤变量 */
:deep(.chat-mention-dialog-wrap),
:deep(.chat-trigger-dialog-wrap) {
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-sm);
  box-shadow: none;
}

:deep(.chat-mention-dialog-item-avatar) {
  background: rgba(var(--app-accent-rgb), 0.1);
  color: var(--app-accent);
}

:deep(.chat-mention-dialog-item.active),
:deep(.chat-trigger-dialog-item.active) {
  background: var(--app-bg-fill);
}

:deep(.chat-mention-dialog-empty .empty-label) {
  color: var(--app-text-tertiary);
}

:deep(.chat-trigger-dialog-main .chat-trigger-dialog-item[data-category-label]) {
  flex-wrap: wrap;
  padding-top: 5px;
}

:deep(.chat-trigger-dialog-wrap) {
  max-width: calc(100vw - 24px);
}

:deep(.chat-trigger-dialog-main) {
  width: min(380px, calc(100vw - 32px));
  max-width: 100%;
}

:deep(.chat-trigger-dialog-main .chat-trigger-dialog-item[data-category-label]::before) {
  content: attr(data-category-label);
  display: block;
  flex: 0 0 100%;
  padding: 0 4px 2px;
  color: var(--app-text-tertiary);
  font-size: 11px;
  font-weight: 600;
  line-height: 16px;
  user-select: none;
}

:deep(.chat-trigger-dialog-main .chat-trigger-dialog-item[data-category-label] .chat-trigger-dialog-item-name) {
  display: flex;
  align-items: baseline;
  gap: 8px;
  min-width: 0;
  width: 100%;
}

:deep(.chat-trigger-dialog-main .ops-trigger-item-label) {
  flex: 0 0 auto;
}

:deep(.chat-trigger-dialog-main .chat-trigger-dialog-item-name) {
  font-size: 13px !important;
  line-height: 20px !important;
}

:deep(.chat-rich-text::-webkit-scrollbar) {
  width: 6px;
}

:deep(.chat-rich-text::-webkit-scrollbar-thumb) {
  border-radius: 10px;
  background: rgba(var(--app-text-rgb), 0.2);
}

/* 底部操作栏：编辑区下方独立一行（附件在左，模型选择与发送在右），不再绝对定位压住输入文本 */
.input-actions {
  position: relative;
  z-index: 20;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 0 8px 8px;
}

.input-actions-right {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
}

/* 自动选择紧凑展示，指定模型时留出名称空间；与附件、发送按钮同高。 */
.model-select {
  width: 132px;
  max-width: 200px;
  flex-shrink: 1;

  &.is-explicit {
    width: 200px;
  }

  :deep(.el-select__wrapper) {
    height: 32px;
    min-height: 32px;
    gap: 6px;
    padding: 0 10px;
    border: 1px solid var(--app-line-dark);
    background: var(--app-white);
    box-shadow: none;
    border-radius: var(--app-radius-xs);
    transition: border-color 0.18s ease, background-color 0.18s ease, box-shadow 0.18s ease;

    &:hover,
    &.is-hovering {
      border-color: rgba(var(--app-accent-rgb), 0.45);
      background: rgba(var(--app-accent-rgb), 0.04);
    }

    &.is-focused {
      border-color: rgba(var(--app-accent-rgb), 0.65);
      box-shadow: 0 0 0 2px rgba(var(--app-accent-rgb), 0.1);
    }
  }

  :deep(.el-select__prefix),
  :deep(.el-select__caret) {
    color: var(--app-text-secondary);
  }

  :deep(.el-select__caret) {
    font-size: 12px;
  }

  :deep(.el-select__selected-item) {
    color: var(--app-text);
    font-size: 12px;
    font-weight: 500;
  }

  .model-select-icon {
    flex-shrink: 0;
    color: var(--app-accent);
  }
}

/* popper 与 input 同皮肤变量（scoped 下需 :global 穿透到 body 弹层）；固定宽度，避免被超长模型名撑满页面。
   注意：:global 内不支持 SCSS 嵌套（嵌套子选择器会被丢弃、样式错挂到 popper 本身），必须逐条写完整选择器 */
:global(.model-select-popper) {
  width: 340px;
  max-width: 340px;
}

/* el-select 弹层宽度默认由内容撑开，这里固定 */
:global(.model-select-popper .el-select-dropdown) {
  width: 340px;
  max-width: 340px;
  /* 弹层挂在 body 下，不经过 .message-flow 的滚动链修复：
     显式限高 + 封闭滚动链，保证选项多时滚轮只在弹层内滚动 */
  max-height: 320px;
  overscroll-behavior: contain;
}

:global(.model-select-popper .el-select-dropdown__wrap) {
  max-height: 320px;
  overscroll-behavior: contain;
}

:global(.model-select-popper.el-popper) {
  background: var(--app-white);
  border: 1px solid var(--app-line);
  border-radius: var(--app-radius-sm);
  box-shadow: 0 6px 24px rgba(var(--app-text-rgb), 0.12);
}

:global(.model-select-popper .el-select-group__title) {
  padding: 0 12px;
  font-size: 12px;
  color: var(--app-text-tertiary);
  line-height: 28px;
}

:global(.model-select-popper .el-select-dropdown__item) {
  height: auto;
  padding: 6px 12px;
  line-height: 1.6;
  color: var(--app-text);
}

:global(.model-select-popper .el-select-dropdown__item.is-hovering) {
  background: var(--app-bg-fill);
}

:global(.model-select-popper .el-select-dropdown__item.is-selected) {
  color: var(--app-accent);
}

:global(.model-select-popper .model-option) {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  padding-right: 4px;
}

:global(.model-select-popper .model-option-avatar) {
  flex-shrink: 0;
  width: 20px;
  height: 20px;
  border-radius: 6px;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  font-size: 12px;
  font-weight: 600;
  color: #fff;
  user-select: none;
}

:global(.model-select-popper .model-option-avatar-auto) {
  background: rgba(var(--app-accent-rgb), 0.1);
  color: var(--app-accent);
}

:global(.model-select-popper .model-option-name) {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

:global(.model-select-popper .model-option-rate) {
  flex-shrink: 0;
  font-family: var(--app-code-font-family);
  font-size: 12px;
  color: var(--app-text-tertiary);
}

:global(.model-select-popper .model-option-tier) {
  flex-shrink: 0;
  padding: 0 5px;
  border-radius: 4px;
  font-size: 11px;
  line-height: 16px;
  color: var(--app-text-secondary);
  background: rgba(var(--app-text-rgb), 0.06);
}

:global(.model-select-popper .model-option-tier.is-high) {
  color: var(--app-accent);
  background: rgba(var(--app-accent-rgb), 0.1);
}

:global(.model-select-popper .model-option-tier.is-middle) {
  color: #6366f1;
  background: rgba(99, 102, 241, 0.1);
}

:global(.model-select-popper .model-option-tier.is-low) {
  color: #10b981;
  background: rgba(16, 185, 129, 0.1);
}

/* 已选模型从最新列表消失（退出登录 / 供应商被删）：只读回显，提示用户重新选择 */
:global(.model-select-popper .model-option-tier.is-unavailable) {
  color: var(--app-text-tertiary);
  background: rgba(var(--app-text-rgb), 0.06);
}

.send-btn {
  height: 32px;
  padding: 0 12px;
  font-size: 12px;
}

.stop-btn {
  display: flex;
  align-items: center;
  gap: 4px;
  height: 32px;
  padding: 0 12px;
  border: 1px solid var(--app-danger);
  border-radius: var(--app-radius-xs);
  background: var(--app-danger);
  font-size: 12px;
  color: var(--app-white);
  cursor: pointer;
  transition: opacity 0.2s;

  &:hover:not(:disabled) {
    opacity: 0.88;
  }

  &:disabled {
    opacity: 0.6;
    cursor: not-allowed;
  }
}

.input-foot {
  margin-top: 4px;
  display: flex;
  align-items: center;
  padding: 0 6px;
}

.usage-stats {
  display: inline-flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 14px;
}

.usage-stat {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  font-size: 12px;
  line-height: 16px;
  font-variant-numeric: tabular-nums;
  color: var(--app-accent);

  svg {
    flex-shrink: 0;
    opacity: 0.9;
  }
}
</style>
