<script setup lang="ts">
import { ref, reactive, computed, watch, nextTick, onMounted, onUpdated } from 'vue'
import { ElMessage, ElMessageBox } from 'element-plus'
import { invokeCommand } from '@/utils/invoke'
import {
    User,
    Bot,
    Terminal,
    ShieldCheck,
    Copy,
    Check,
    Download,
    Loader2,
    ChevronRight,
    ChevronDown,
    Wrench,
    Brain,
    FileText,
    HelpCircle,
    Undo2,
    Quote,
    MessageSquareText,
} from 'lucide-vue-next'
import Badge from './Badge.vue'
import MarkdownContent from './MarkdownContent.vue'
import SubAgentCard from './SubAgentCard.vue'
import RunCommandCard from './RunCommandCard.vue'
import WidgetToolCard from './WidgetToolCard.vue'
import ExecSqlCard from './ExecSqlCard.vue'
import { annotationTooltip } from '@/utils/chatAnnotations'
import { riskMeta, execMeta, formatTime, type OpsTone } from '../meta'
import type { ChatMessage, FileDownloadInfo, RiskLevel, ToolCallInfo, ToolCallStatus } from '../types'
import { hasProcessContent, isMessageAnswering, hasPinnedCards as msgHasPinnedCards, isPinnedPermission, isPinnedAskUser, isPinnedScriptConfirm, isResultCardTool, isBoardTool, pickFinalResultCards } from '../stores/chat/types'

const props = defineProps<{
  message: ChatMessage
  serverName?: string
  /**
   * 回合级"执行过程"折叠状态（一个回答共享同一个折叠：true=展开）。
   * 未提供时退化为本消息独立折叠。
   */
  processOpen?: boolean
  /** 是否渲染"执行过程"折叠头部（每个回答仅一条消息渲染，其余只渲染过程内容） */
  processHeader?: boolean
  /** 回合是否正在回答中（驱动头部 spinner 与折叠保护） */
  turnAnswering?: boolean
  /** 是否显示消息头（sender/服务器/时间）。回合内连续消息不重复显示头部，只显示第一个 */
  showMeta?: boolean
  /**
   * 是否仅作为过程内容（不显示独立气泡，文本内容放入执行过程折叠区内）。
   * 用于回合内的中间文本消息（非最终回答）：即使同条消息挂有工具调用/思考，
   * 其文本也收纳进折叠区，仅保留最终回答在外面。
   */
  processOnly?: boolean
  /**
   * 回合折叠框的 DOM id（由父级按回合生成）。折叠头消息把它标在自己的过程体上，
   * 回合内其余消息的过程内容 Teleport 进去，视觉上被同一个"执行过程"框包住。
   */
  foldId?: string
  /** 回合内是否存在固定卡（任一消息有待确认/待回答卡片）：折叠时折叠框保持显示以露出固定卡 */
  turnPinned?: boolean
  /** 回合内全部 agent 消息（由父级传入，仅折叠头消息使用）：摘要统计按回合聚合，而非只看折叠头消息自身 */
  turnMessages?: ChatMessage[]
  /** 回合耗时（ms，由父级按回合计算）：追加显示在摘要行末尾；回答进行中为实时累计值 */
  turnDurationMs?: number
  /**
   * 本消息在回合消息列表中的下标（由父级传入）：过程项 CSS order 的组序号。
   * 折叠框是 flex 容器，各消息的过程体以 display:contents 融入其中，
   * 视觉顺序由 order（= 消息下标 × 步长 + 消息内排序位次）决定，
   * 与 Teleport 挂载/追加时机无关，保证执行过程始终按时间顺序展示。
   */
  processOrder?: number
  /**
   * 回合是否已收到最终回答（由父级按回合传入，同 `ChatPage.turnReceived`）。
   * 仅用于"结果型卡片"（看板 createBoard / updateBoard）的提升判定：
   * 完成态把卡片从执行过程折叠区提升到最终答复之前；流式进行中保持原行为（仍在过程区内）。
   */
  processComplete?: boolean
}>()

const emit = defineEmits<{
  confirm: [messageId: string]
  cancel: [messageId: string, reason?: string]
  answerAskUser: [messageId: string, toolCallId: string, answer: string]
  confirmTool: [messageId: string, toolCallId: string, confirmed: boolean, cancelReason?: string]
  /** 撤回该用户问题（删除该问题及其后续所有对话，由父级确认后执行并回填输入框） */
  delete: [messageId: string]
  /** 引用该回答（内容回填为输入区引用卡片，随下一条消息一起发送） */
  quote: [content: string]
  /** 切换回合级"执行过程"折叠（由父级管理共享状态） */
  toggleProcess: []
}>()

const isUser = computed(() => props.message.role === 'user')
/** 回合内的连续消息（非首条）：隐藏头像与消息头，作为同一次回答的连续内容 */
const isContinuation = computed(() => props.showMeta === false)
const risk = computed(() => (props.message.command ? riskMeta[props.message.command.risk] : null))
const result = computed(() => props.message.result)

// remoteRunCommand/localRunCommand 工具卡片：结果卡已合并进执行卡片（RunCommandCard），
// 同一消息存在脚本工具卡时不再单独渲染结果卡/执行中提示行，避免重复展示
const scriptToolCalls = computed(
    () =>
        !!props.message.toolCalls?.some(
            (t) => t.name === 'localRunCommand' || t.name === 'remoteRunCommand'
        )
)

// 待确认：pending 且未确认、无结果（blocked/cancelled 均已填 result，只显示徽标）
const commandAwaitingConfirm = computed(
    () =>
        !!props.message.command?.messageId &&
    !!props.message.pending &&
    !props.message.confirmed &&
    !props.message.result
)

// ---- 智能体回答过程区（可折叠：思考/子智能体/命令/工具/结果等；最终回答在折叠区外始终可见） ----

/** 是否有可折叠的执行过程内容（思考/子智能体/命令/工具/结果/中间文本等） */
const hasProcess = computed(() => !isUser.value && (hasProcessContent(props.message) || props.processOnly))

/**
 * 是否正处于回答进行中（回合级优先）：文本/思考流式输出、子智能体运行、工具真正执行。
 * 等待用户操作（脚本执行确认 / askUser 提问）视为暂停，不算进行中，
 * 此时过程区折叠、确认/提问卡固定显示在外面。
 */
const isAnswering = computed(
    () => props.turnAnswering ?? isMessageAnswering(props.message)
)

/** 过程区默认收起，用户可手动展开查看 */
const processExpanded = ref(false)
// 回合级折叠状态由父级（ChatPage）共享管理；未提供时退化为本消息独立折叠
const processOpen = computed(() => props.processOpen ?? processExpanded.value)
/** 是否渲染"执行过程"折叠头部（每个回答仅一条消息渲染，其余只渲染过程内容） */
const showProcessHeader = computed(() => props.processHeader ?? true)
function toggleProcess() {
    if (props.processOpen === undefined) {
        // 独立折叠：直接切换本地状态
        processExpanded.value = !processExpanded.value
    } else {
        // 回合级折叠：交由父级切换共享状态
        emit('toggleProcess')
    }
}

/** 是否有固定卡（脚本执行确认 / askUser 提问 / 工具权限确认）需要显示在折叠区外 */
const hasPinnedCards = computed(() => msgHasPinnedCards(props.message))

/**
 * 回合内**全部**看板类工具调用（createBoard / updateBoard / deleteBoard），跨消息、按原始发生顺序。
 * 归并需要全回合视角：同一块看板可能先在某条消息里创建、又在后面的消息里修改，
 * 因此用父级传入的回合消息（`turnMessages`，缺省退化为本消息）而不是只看本消息。
 * 删除类必须算进来：某块看板本回合最后一步是删除时，其卡片不应提升。
 */
const turnBoardTools = computed(() =>
    (props.turnMessages ?? [props.message]).flatMap((m) => (m.toolCalls ?? []).filter(isBoardTool))
)

/**
 * 回合最终卡片（task-90 / task-91）：按看板 id 归并，**每块看板只留最后一张成功卡**，
 * 输出顺序＝各键首次出现顺序。**id 不可知（task-91）或调用失败（task-91 追加）的卡片不进入此集合** ——
 * 它们照旧留在执行过程折叠块内渲染（不删不隐藏），只是不再提升到最终答复之前。
 * 仅完成态归并 —— 流式进行中为空数组（卡片仍按原样在过程区内实时出现，不做实时归并）。
 */
const finalResultCards = computed(() =>
    props.processComplete === true ? pickFinalResultCards(turnBoardTools.value) : []
)

/** 最终卡片的 toolCallId 集合：过程区据此排除已被提升的那几张（保证每张卡片只渲染一次） */
const finalResultCardIds = computed(() => new Set(finalResultCards.value.map((t) => t.id)))

/** 某工具是否已被提升（是 ⇒ 过程区内不再重复渲染） */
function isFinalResultCard(tool: ToolCallInfo): boolean {
    return finalResultCardIds.value.has(tool.id)
}

/**
 * 完成态是否渲染提升区：仅**折叠头消息**渲染一次（避免同一张卡片被多条消息重复提升），
 * 且回合已收到最终回答（`processComplete`）——
 * 流式进行中不提升，卡片仍随过程实时出现在过程区内，行为与改动前一致。
 * 提升区位于执行过程折叠区之外、最终答复之前。
 */
const hoistResultCards = computed(
    () =>
        !isUser.value &&
        props.processComplete === true &&
        showProcessHeader.value &&
        finalResultCards.value.length > 0
)

/**
 * 回合折叠框目标（折叠头消息渲染的 #foldId 容器）当前是否存在于文档中。
 * 目标元素由同回合的兄弟组件（折叠头消息）渲染，Teleport 挂载/启用时目标必须已在文档里，
 * 否则 Teleport 子节点永远不会被挂载，后续对这些"半生"节点的 patch/卸载会触发
 * Vue 内部空引用崩溃（Cannot read properties of null (reading 'emitsOptions'/'type')）。
 * 同一帧内 keyed 列表的中间段新节点是倒序挂载的（子智能体卡片按 ts 插入消息流中部，
 * 同时占位消息被合并弹出时就会走入该分支），目标可能晚于本消息挂载；
 * 因此挂载后（及每次更新后）复检目标，目标出现后自动迁移进折叠框，目标消失时回落为原地渲染。
 */
const foldTargetReady = ref(!!props.foldId && !!document.getElementById(props.foldId))
function refreshFoldTarget() {
    foldTargetReady.value = !!props.foldId && !!document.getElementById(props.foldId)
}
// foldId 变化（回合首消息变更导致回合 id 重建）时抢在重渲染前同步复检，避免用过期的目标状态
watch(() => props.foldId, refreshFoldTarget)
onMounted(() => void nextTick(refreshFoldTarget))
onUpdated(refreshFoldTarget)

/**
 * 过程内容是否 Teleport 进回合折叠框：非折叠头消息、父级提供了 foldId 且折叠框目标已存在。
 * 过程体的渲染、折叠状态由折叠头消息统一管理，视觉上被同一个"执行过程"框包住。
 * 目标暂不存在时原地渲染（Teleport disabled），等目标出现后再迁移，避免上述挂载时序崩溃。
 */
const usesFoldTeleport = computed(
    () => !!props.foldId && !showProcessHeader.value && hasProcess.value && foldTargetReady.value
)

/** 过程体可见性：展开时显示；折叠时仅当存在固定卡（本消息，或回合内其他消息经 Teleport 挂载进来）时保持显示 */
const bodyVisible = computed(
    () =>
        processOpen.value ||
        hasPinnedCards.value ||
        !!(showProcessHeader.value && props.turnPinned)
)

/**
 * 整行是否为空：回合内被折叠完全收纳的续行消息（无折叠头、过程区与气泡均不可见）。
 * 此类行占位会留下大段空白，整行隐藏；过程内容已 Teleport 进折叠框的消息恒为空行。
 * 例外：带文件下载卡片（offerFileDownload）的消息需保留下行展示下载入口。
 */
const isRowEmpty = computed(
    () =>
        !isUser.value &&
        !showProcessHeader.value &&
        (props.processOnly || !props.message.content) &&
        (usesFoldTeleport.value || (!processOpen.value && !hasPinnedCards.value)) &&
        // 提升区渲染在折叠头消息行内（task-90 起统一由折叠头行渲染最终卡片），该行不判空
        !hoistResultCards.value &&
        !fileDownloads.value.length
)

/** 耗时格式化（与 RunCommandCard 一致：ms / s / m s） */
function formatDuration(ms: number): string {
    if (ms < 1000) return `${ms}ms`
    const s = Math.floor(ms / 1000)
    if (s < 60) return `${s}s`
    return `${Math.floor(s / 60)}m ${s % 60}s`
}

/** 过程区头部摘要（回合级聚合：思考段数/子智能体/工具/命令/结果 + 耗时） */
const processSummary = computed(() => {
    // 工具/思考等过程内容分散在回合内多条消息上（工具复用最近一条 agent 消息作宿主），
    // 仅统计折叠头消息自身会漏计，因此按父级传入的回合消息聚合；未提供时退化为本消息
    const msgs = props.turnMessages ?? [props.message]
    const parts: string[] = []
    // 思考段数 = 回合内含非空 reasoning 的 agent 消息数（即折叠区内「思考过程」卡片数）
    const reasoningCount = msgs.filter((m) => m.reasoning).length
    if (reasoningCount) parts.push(`思考 ${reasoningCount} 段`)
    if (msgs.some((m) => m.subAgent)) parts.push('子智能体')
    const n = msgs.reduce((acc, m) => acc + (m.toolCalls?.length ?? 0), 0)
    if (n) parts.push(`工具 ${n}`)
    if (msgs.some((m) => m.command)) parts.push('命令')
    if (msgs.some((m) => m.result)) parts.push('结果')
    if (props.turnDurationMs && props.turnDurationMs > 0) {
        parts.push(`耗时 ${formatDuration(props.turnDurationMs)}`)
    }
    return parts.join(' · ')
})

// ---- 过程项时间排序（执行过程区按真实时间顺序展示） ----

/**
 * 消息内各过程项（思考/中间文本/子智能体/命令/结果/工具卡片）的 CSS order 值映射。
 *
 * 折叠框（折叠头消息的 .process-body）是 flex 容器；其余消息的过程体 Teleport 进去后
 * 以 display:contents 融入同一 flex 布局，因此所有过程项（跨消息）的视觉顺序由
 * CSS order 决定，与 DOM 追加顺序（Teleport 挂载时机）无关——这修复两类乱序：
 *   1) 跨消息：Teleport 追加顺序取决于挂载时机（中间插入的消息同帧倒序挂载、
 *      折叠头迁移/目标就绪后重建会重新 append 到末尾），并非时间顺序；
 *   2) 消息内：模板固定顺序（思考→文本→工具→结果）与各项真实发生时间无关。
 *
 * order = 消息在回合内的下标 × 1000 + 消息内排序位次。
 * 消息级分组按回合下标（消息只增不改地挂在"最近一条 agent 消息"上，下标序即时间序；
 * 子智能体卡片消息回放时按 ts 插入，下标同样反映时间序）；
 * 消息内按各项开始时间戳排序（思考 reasoningStartedAt / 文本 contentStartedAt /
 * 命令 commandStartedAt / 工具 tool.ts），时间戳缺失的旧形状数据回退 msg.ts，
 * 此时各项 ts 相同、由优先级兜底为原模板顺序（思考→文本→子智能体→命令→结果→工具）。
 * 结果卡/执行中提示与其命令卡同属一次执行，跟随命令时间戳相邻展示。
 */
const processItemOrders = computed(() => {
    const m = props.message
    const items: { key: string; ts: number; prio: number }[] = []
    if (!isUser.value && m.reasoning) {
        items.push({ key: 'reasoning', ts: m.reasoningStartedAt ?? m.ts, prio: 0 })
    }
    if (props.processOnly && m.content) {
        items.push({ key: 'text', ts: m.contentStartedAt ?? m.ts, prio: 1 })
    }
    if (m.subAgent) {
        items.push({ key: 'subagent', ts: m.ts, prio: 2 })
    }
    const commandTs = m.commandStartedAt ?? m.ts
    if (m.command && !scriptToolCalls.value) {
        items.push({ key: 'command', ts: commandTs, prio: 3 })
    }
    if (m.result && !scriptToolCalls.value) {
        items.push({ key: 'result', ts: commandTs, prio: 4 })
    }
    if (m.pending && m.confirmed && !scriptToolCalls.value) {
        items.push({ key: 'pending', ts: commandTs, prio: 5 })
    }
    m.toolCalls?.forEach((t, idx) => {
        items.push({ key: `tool:${t.id}#${idx}`, ts: t.ts, prio: 10 + idx })
    })
    items.sort((a, b) => a.ts - b.ts || a.prio - b.prio)
    const base = (props.processOrder ?? 0) * 1000
    const map: Record<string, number> = {}
    items.forEach((it, rank) => {
        map[it.key] = base + rank
    })
    return map
})

/** 过程项的 CSS order 值（项不存在时返回 undefined，不输出样式） */
function itemOrder(key: string): number | undefined {
    return processItemOrders.value[key]
}

// messageId 由 ExecSqlCard（SQL 确认卡）透传；消息级命令确认卡无参时取 message.command
function onConfirm(messageId?: string) {
    const id = messageId ?? props.message.command?.messageId
    if (id) emit('confirm', id)
}

async function onCancel(messageId?: string) {
    const id = messageId ?? props.message.command?.messageId
    if (!id) return
    try {
        const result = await ElMessageBox.prompt(
            '选填：请输入取消原因（不填则默认「用户取消执行」）',
            '取消执行确认',
            {
                confirmButtonText: '确认取消',
                cancelButtonText: '不填写，直接取消',
                distinguishCancelAndClose: true,
                inputType: 'textarea',
                inputPlaceholder: '例如：参数有误、时机不对…（可不填）',
                inputValidator: () => true,
            }
        )
        const reason = (result.value ?? '').trim()
        emit('cancel', id, reason || undefined)
    } catch (action) {
        if (action === 'cancel') {
            // 用户点击「不填写，直接取消」
            emit('cancel', id, undefined)
        }
        // action === 'close'（X / ESC）：用户放弃取消，不 emit
    }
}

const copied = ref(false)
async function copyCmd() {
    if (!props.message.command) return
    try {
        await navigator.clipboard.writeText(props.message.command.text)
        copied.value = true
        setTimeout(() => (copied.value = false), 1500)
    } catch {
    /* ignore */
    }
}

// ---- 气泡原文复制（用户消息与 AI 最终回答） ----
const copiedContent = ref(false)
async function copyContent() {
    if (!props.message.content) return
    try {
        await navigator.clipboard.writeText(props.message.content)
        copiedContent.value = true
        setTimeout(() => (copiedContent.value = false), 1500)
    } catch {
    /* ignore */
    }
}

// ---- 用户消息图片点击全屏预览（el-image-viewer） ----
const previewVisible = ref(false)
const previewUrl = ref('')
function previewImage(url: string) {
    previewUrl.value = url
    previewVisible.value = true
}

// ---- offerFileDownload 下载卡片（文件信息展示在最终回答下方，点击保存到本地） ----
/**
 * 本回合内成功的 offerFileDownload 文件信息（按 path 去重）。
 * 仅渲染在本回合最终回答（回合内最后一条有内容的 agent 消息）下方：
 * 工具调用通常与最终回答同宿主消息，回合内其他消息携带时也统一汇聚到最终回答处。
 */
const fileDownloads = computed<FileDownloadInfo[]>(() => {
    if (isUser.value) return []
    const msgs = props.turnMessages ?? [props.message]
    const lastContent = [...msgs].reverse().find((m) => m.content)
    if (lastContent !== props.message) return []
    const seen = new Set<string>()
    const list: FileDownloadInfo[] = []
    for (const m of msgs) {
        for (const t of m.toolCalls ?? []) {
            const f = t.fileDownload
            if (!f || t.status !== 'success' || seen.has(f.path)) continue
            seen.add(f.path)
            list.push(f)
        }
    }
    return list
})

/** 字节数格式化（B/KB/MB/GB 进位，百以上与字节取整，其余一位小数） */
function formatBytes(size: number): string {
    if (!Number.isFinite(size) || size <= 0) return '0 B'
    const units = ['B', 'KB', 'MB', 'GB', 'TB']
    let v = size
    let i = 0
    while (v >= 1024 && i < units.length - 1) {
        v /= 1024
        i++
    }
    return `${i === 0 || v >= 100 ? Math.round(v) : v.toFixed(1)} ${units[i]}`
}

/** 下载中标记（防重复点击；save_file_to 弹原生保存对话框后由后端复制文件） */
const downloadingFile = ref(false)
async function downloadFile(info: FileDownloadInfo) {
    if (downloadingFile.value) return
    downloadingFile.value = true
    try {
        // 返回 false 表示用户取消了保存对话框，不作提示
        const saved = await invokeCommand<boolean>('save_file_to', { sourcePath: info.path })
        if (saved) ElMessage.success(`文件已保存：${info.name}`)
    } catch {
        // 失败提示由 invokeCommand 统一弹出
    } finally {
        downloadingFile.value = false
    }
}

// ---- 命令卡片展开/折叠（与工具卡片合并展示） ----
// 命令内容默认收起，用户可展开查看参数与确认操作
const commandExpanded = ref(false)
function toggleCommand() {
    commandExpanded.value = !commandExpanded.value
}

// ---- 工具调用卡片 ----
const toolStatusMeta: Record<ToolCallStatus, { label: string; tone: OpsTone }> = {
    running: { label: '执行中', tone: 'info' },
    success: { label: '成功', tone: 'ok' },
    failed: { label: '失败', tone: 'danger' },
    // localRunCommand 超时/asyncRun 转后台（由 RunCommandCard 展示，此处仅为类型兜底）
    detached_running: { label: '后台运行', tone: 'warn' },
}

// ---- 思考过程面板（REASONING_* 事件聚合） ----
/** 思考过程默认收起，用户可手动展开 */
const reasoningExpanded = ref(false)
const showReasoning = computed(() => !isUser.value && !!props.message.reasoning)
const reasoningOpen = computed(() => reasoningExpanded.value)
function toggleReasoning() {
    reasoningExpanded.value = !reasoningExpanded.value
}

// 思考内容区域：流式输出时始终将滚动条保持在底部
const reasoningBodyEl = ref<HTMLElement | null>(null)
function scrollReasoningToBottom() {
    const el = reasoningBodyEl.value
    if (el) el.scrollTop = el.scrollHeight
}
watch(
    () => props.message.reasoning,
    () => {
        if (props.message.reasoningStreaming) {
            nextTick(scrollReasoningToBottom)
        }
    }
)

const expandedTools = ref<number[]>([])
function toggleTool(idx: number) {
    const tool = props.message.toolCalls?.[idx]
    if (!tool) return
    const i = expandedTools.value.indexOf(idx)
    if (i >= 0) expandedTools.value.splice(i, 1)
    else expandedTools.value.push(idx)
}
function isToolExpanded(idx: number) {
    return expandedTools.value.includes(idx)
}

const copiedTool = ref<number>(-1)
async function copyToolResult(idx: number, text: string) {
    if (!text) return
    try {
        await navigator.clipboard.writeText(text)
        copiedTool.value = idx
        setTimeout(() => (copiedTool.value = -1), 1500)
    } catch {
    /* ignore */
    }
}

// ---- askUser 问答卡片（提问来自 TOOL_CALL_END.result 解析，提交经 answer-ask-user 冒泡到 store） ----
interface AskUserDraft {
    /** 已选选项（single 至多一项，multi 可多项） */
    selected: string[]
    /** 自由输入文本 */
    text: string
}
const askDrafts = reactive<Record<string, AskUserDraft>>({})
function askDraftOf(toolCallId: string): AskUserDraft {
    if (!askDrafts[toolCallId]) askDrafts[toolCallId] = { selected: [], text: '' }
    return askDrafts[toolCallId]
}
function toggleAskOption(tool: ToolCallInfo, opt: string) {
    const draft = askDraftOf(tool.id)
    if (tool.askUser?.selectMode === 'multi') {
        const i = draft.selected.indexOf(opt)
        if (i >= 0) draft.selected.splice(i, 1)
        else draft.selected.push(opt)
    } else {
        // 单选：点击选中，再次点击已选项取消选择
        draft.selected = draft.selected[0] === opt ? [] : [opt]
    }
}
function canSubmitAsk(toolCallId: string): boolean {
    const draft = askDrafts[toolCallId]
    return !!draft && (draft.selected.length > 0 || !!draft.text.trim())
}
function onAskInput(toolCallId: string, e: Event) {
    askDraftOf(toolCallId).text = (e.target as HTMLTextAreaElement).value
}
function submitAskUser(tool: ToolCallInfo) {
    const draft = askDraftOf(tool.id)
    const text = draft.text.trim()
    const parts = [...draft.selected]
    if (text) parts.push(text)
    if (!parts.length) return
    emit('answerAskUser', props.message.id, tool.id, parts.join('；'))
}

// ---- 工具权限确认卡片（TOOL_PERMISSION_REQUEST 事件建卡，决策经 confirm-tool 冒泡到 store） ----
/** 权限参数对象（TOOL_PERMISSION_REQUEST.args 可能是对象或 JSON 字符串） */
function permArgsObj(tool: ToolCallInfo): Record<string, unknown> | null {
    const args = tool.permission?.args
    if (!args) return null
    if (typeof args === 'string') {
        try {
            return JSON.parse(args) as Record<string, unknown>
        } catch {
            return null
        }
    }
    if (typeof args === 'object') return args as Record<string, unknown>
    return null
}
/** 取权限参数中的字符串字段（localRunCommand：commandContent/scriptDesc/riskLevelDesc；remoteRunCommand：command/intent/riskImpact；execSql：sql/intent/database） */
function permArg(tool: ToolCallInfo, key: string): string {
    const v = permArgsObj(tool)?.[key]
    return typeof v === 'string' ? v : ''
}
/** 危险等级（后端随权限参数下发：critical/high/medium/low/safe） */
function permRiskLevel(tool: ToolCallInfo): RiskLevel | null {
    const v = permArg(tool, 'riskLevel').trim().toLowerCase()
    return v in riskMeta ? (v as RiskLevel) : null
}
function permRiskInfo(tool: ToolCallInfo) {
    const level = permRiskLevel(tool)
    return level ? riskMeta[level] : null
}
/** 脚本说明（localRunCommand 用 scriptDesc；remoteRunCommand 用模型生成的 intent 命令意图说明） */
function permDesc(tool: ToolCallInfo): string {
    return permArg(tool, 'scriptDesc') || permArg(tool, 'intent')
}
/** 命令文本（localRunCommand 用 commandContent；remoteRunCommand 用 command；execSql 用 sql） */
function permCommand(tool: ToolCallInfo): string {
    return permArg(tool, 'commandContent') || permArg(tool, 'command') || permArg(tool, 'sql')
}
/** 内容字段标签（execSql 展示 SQL；其余工具展示命令） */
function permContentLabel(tool: ToolCallInfo): string {
    return tool.permission?.toolName === 'execSql' ? 'SQL' : '命令'
}
/** 目标库名（execSql 权限卡展示用；缺省库时为空不展示） */
function permDatabase(tool: ToolCallInfo): string {
    return tool.permission?.toolName === 'execSql' ? permArg(tool, 'database') : ''
}

/** 内容预览最大长度（8KB），超出截断并追加提示 */
const PERM_CONTENT_PREVIEW_MAX = 8 * 1024
/**
 * gate 工具写入/变更内容预览（TOOL_PERMISSION_REQUEST.args 注入的工具原始参数）：
 * 按工具名取关键字段（写文件 content / 替换 edits / 正则替换 pattern+replacement），
 * 取不到返回 null 跳过；命令类字段（command/commandContent/sql）已由 permCommand 展示，不在此重复
 */
function permContentPreview(tool: ToolCallInfo): { label: string; text: string } | null {
    const obj = permArgsObj(tool)
    if (!obj) return null
    const asText = (v: unknown): string => {
        if (typeof v === 'string') return v
        if (v === undefined || v === null) return ''
        try {
            return JSON.stringify(v, null, 2)
        } catch {
            return ''
        }
    }
    let label = '内容'
    let text = ''
    switch (tool.permission?.toolName) {
    case 'remoteWriteFile':
    case 'remoteCreateFile':
    case 'localSetFileContent':
    case 'localCreateFile':
        text = asText(obj.content)
        break
    case 'remoteEditFileByReplace':
    case 'localEditFileByReplace':
        label = '变更内容'
        text = asText(obj.edits)
        break
    case 'remoteRegexReplaceFile':
    case 'localRegexReplace': {
        const pattern = asText(obj.pattern)
        const replacement = asText(obj.replacement)
        if (pattern || replacement) {
            label = '替换规则'
            text = `匹配：${pattern}\n替换为：${replacement}`
        }
        break
    }
    default:
        return null
    }
    if (!text) return null
    if (text.length > PERM_CONTENT_PREVIEW_MAX) {
        text = `${text.slice(0, PERM_CONTENT_PREVIEW_MAX)}\n…（内容过长已截断）`
    }
    return { label, text }
}

/** 权限卡片状态文案：待确认 / 已拒绝 / 已确认（同批其他工具未决策，等待统一提交） */
function permDecisionLabel(tool: ToolCallInfo): string {
    const d = tool.permission?.decision
    if (d === 'cancelled') return '已拒绝'
    if (d === 'confirmed') return '已确认（等待同批）'
    return '待确认'
}
function permDecisionTone(tool: ToolCallInfo): string {
    const d = tool.permission?.decision
    if (d === 'cancelled') return 'ops-dot--danger'
    if (d === 'confirmed') return 'ops-dot--ok'
    return 'ops-dot--warn'
}
function permDecisionToneText(tool: ToolCallInfo): string {
    const d = tool.permission?.decision
    if (d === 'cancelled') return 'ops-tone-danger'
    if (d === 'confirmed') return 'ops-tone-ok'
    return 'ops-tone-warn'
}
function onConfirmTool(tool: ToolCallInfo) {
    emit('confirmTool', props.message.id, tool.id, true)
}
async function onRejectTool(tool: ToolCallInfo) {
    // 复用命令取消的交互：选填取消原因，透传给 AI
    try {
        const result = await ElMessageBox.prompt(
            '选填：请输入拒绝原因（不填则默认「用户取消执行」）',
            '拒绝执行确认',
            {
                confirmButtonText: '确认拒绝',
                cancelButtonText: '不填写，直接拒绝',
                distinguishCancelAndClose: true,
                inputType: 'textarea',
                inputPlaceholder: '例如：命令有误、时机不对…（可不填）',
                inputValidator: () => true,
            }
        )
        const reason = (result.value ?? '').trim()
        emit('confirmTool', props.message.id, tool.id, false, reason || undefined)
    } catch (action) {
        if (action === 'cancel') {
            // 用户点击「不填写，直接拒绝」
            emit('confirmTool', props.message.id, tool.id, false)
        }
        // action === 'close'（X / ESC）：用户放弃拒绝，不 emit
    }
}
</script>

<template>
  <div class="ops-animate-floatIn msg-row" :class="{ 'msg-row--user': isUser, 'msg-row--cont': isContinuation, 'msg-row--empty': isRowEmpty }">
    <!-- 头像 -->
    <div class="avatar" :class="isUser ? 'avatar--user' : 'avatar--agent'">
      <component :is="isUser ? User : Bot" :size="15" :stroke-width="1.75" />
    </div>

    <!-- 内容 -->
    <div class="msg-content">
      <div class="msg-meta" :class="{ 'msg-meta--user': isUser }">
        <span class="ops-mono sender" :class="isUser ? 'ops-text-soft' : 'ops-tone-accent'">
          {{ isUser ? '你' : '运维助手' }}
        </span>
        <span v-if="!isUser && serverName" class="ops-mono-tag ops-text-faint">on {{ serverName }}</span>
        <span class="ops-mono-tag ops-text-faint">{{ formatTime(message.ts) }}</span>
        <span v-if="isUser && message.queued" class="ops-mono-tag ops-text-faint">排队中，当前步骤完成后处理</span>
      </div>

      <!-- ===== 智能体回答过程区（可折叠：思考/子智能体/命令/工具/结果等；最终回答在折叠区外始终可见） =====
           默认收起；折叠后仅保留固定卡（脚本执行确认 / askUser 提问）显示在外面。
           一个回答（回合）内的所有消息共享同一个折叠状态，仅一条消息渲染"执行过程"折叠头部。 -->
      <div
        v-if="!isUser && hasProcess"
        class="process-collapse"
        :class="{
          'process-collapse--collapsed': !processOpen,
          'process-collapse--bare': !showProcessHeader,
        }"
      >
        <button v-if="showProcessHeader" class="process-head" type="button" @click="toggleProcess">
          <Wrench :size="12" class="ops-tone-accent" />
          <span class="ops-mono process-label">执行过程</span>
          <span v-if="processSummary" class="ops-mono-tag ops-text-faint process-summary">
            {{ processSummary }}
          </span>
          <Loader2 v-if="isAnswering" :size="11" class="ops-animate-spin process-spin" />
          <span class="ops-mono-tag process-toggle-hint">
            {{ processOpen ? '折叠' : '展开' }}
          </span>
          <component
            :is="processOpen ? ChevronDown : ChevronRight"
            :size="12"
            class="process-chev"
          />
        </button>

        <!-- 过程体：非折叠头消息 Teleport 进回合折叠框（foldId 指向头部消息的过程体），
             视觉上被同一个"执行过程"框包住，折叠/展开由头部消息统一管理；
             折叠头消息与无 foldId 的兜底场景下 Teleport disabled，原地渲染。
             key 随挂载模式变化：模式切换时强制卸载重建 Teleport，而不是在存活实例上
             切换 disabled/to。流式输出期间折叠头会在消息间迁移（目标元素被删除/重建），
             若复用同一 Teleport 实例，Vue 会对已失效的目标做 patch/move，
             卸载时触发 Cannot read properties of null (reading 'parentNode')。
             usesFoldTeleport 另要求 foldTargetReady（目标元素已存在于文档，见其上注释）：
             目标尚未挂载时先原地渲染，目标出现后重建 Teleport 再迁移进去，
             避免 Teleport 挂载时找不到目标导致子节点永不挂载（后续 patch/卸载触发
             Cannot read properties of null (reading 'emitsOptions'/'type')） -->
        <Teleport
          :key="usesFoldTeleport ? `fold-${foldId}` : 'local'"
          :to="`#${foldId}`"
          :disabled="!usesFoldTeleport"
        >
        <div
          v-show="usesFoldTeleport || bodyVisible"
          :id="showProcessHeader ? foldId : undefined"
          class="process-body"
          :class="{ 'process-body--nested': usesFoldTeleport }"
        >
          <!-- 思考过程（AGUI REASONING_* 事件聚合，可折叠） -->
          <div
            v-if="showReasoning"
            class="reasoning-card process-item"
            :style="{ order: itemOrder('reasoning') }"
          >
            <button class="reasoning-head" type="button" @click="toggleReasoning">
              <Brain :size="12" class="ops-tone-info" />
              <span class="ops-mono-tag reasoning-label">思考过程</span>
              <Loader2
                v-if="message.reasoningStreaming"
                :size="11"
                class="ops-animate-spin reasoning-spin"
              />
              <component
                :is="reasoningOpen ? ChevronDown : ChevronRight"
                :size="12"
                class="reasoning-chev"
              />
            </button>
            <div v-if="reasoningOpen" ref="reasoningBodyEl" class="reasoning-body">
              <MarkdownContent
                :markdown="message.reasoning ?? ''"
                :animate="!!message.reasoningStreaming"
              />
            </div>
          </div>

          <!-- 中间过程文本（ReAct 循环中的 AI 生成文本，非最终回答，收纳进折叠区，按时间序排列） -->
          <div
            v-if="processOnly && message.content"
            class="process-text process-item"
            :style="{ order: itemOrder('text') }"
          >
            <MarkdownContent :markdown="message.content" :animate="!!message.streaming" />
          </div>

          <!-- 子智能体执行卡片（思考/执行/执行结果/最终回答按序展示，支持多级委派嵌套） -->
          <div v-if="message.subAgent" class="process-item" :style="{ order: itemOrder('subagent') }">
            <SubAgentCard :execution="message.subAgent" />
          </div>

      <!-- 命令卡片（以工具卡片形式展示，与工具执行卡片合并；脚本工具卡已并入 RunCommandCard 时不重复渲染；待确认时固定显示在折叠区外） -->
      <div
        v-if="message.command && !scriptToolCalls"
        class="tool-card process-item"
        :style="{ order: itemOrder('command') }"
        :class="{
          'tool-card--running': commandAwaitingConfirm,
          'process-item--pinned': commandAwaitingConfirm,
        }"
      >
          <button class="tool-head" type="button" @click="toggleCommand">
            <component
              :is="commandExpanded ? ChevronDown : ChevronRight"
              :size="12"
              class="tool-chev"
            />
            <Terminal :size="12" class="ops-tone-accent" />
            <span class="ops-mono tool-name">{{ message.command.intent }}</span>
            <Badge kind="risk" :value="message.command.risk" />
          </button>
          <div v-if="commandExpanded" class="tool-body">
            <!-- 脚本说明（模型生成，向用户通俗说明本次要执行什么） -->
            <div v-if="message.command.intent" class="tool-section">
              <div class="ops-mono-tag ops-text-faint tool-section-label">脚本说明</div>
              <div class="ask-question">{{ message.command.intent }}</div>
            </div>
            <!-- 命令文本 -->
            <div class="tool-section">
              <div class="ops-mono-tag ops-text-faint tool-section-label">命令</div>
              <pre class="ops-mono tool-pre tool-pre--args">{{ message.command.text }}</pre>
            </div>
            <!-- 目标服务器 -->
            <div v-if="message.command.serverNames?.length" class="tool-section">
              <div class="ops-mono-tag ops-text-faint tool-section-label">目标</div>
              <span class="ops-mono-tag">{{ message.command.serverNames.join('、') }}</span>
            </div>
            <!-- 危险等级 -->
            <div v-if="risk" class="tool-section">
              <div class="ops-mono-tag ops-text-faint tool-section-label">危险等级</div>
              <div class="risk-line" style="font-size:12px;color:var(--app-text-secondary)">
                <ShieldCheck :size="13" :class="`ops-tone-${risk.tone}`" />
                <span>
                  <Badge kind="risk" :value="message.command.risk" /> · {{ risk.desc }}
                </span>
              </div>
              <div
                v-if="message.command.explanation"
                class="risk-line"
                style="margin-top:4px;font-size:12px;color:var(--app-text-secondary)"
              >
                <ChevronRight :size="13" />
                <span>{{ message.command.explanation }}</span>
              </div>
              <div v-if="message.command.impact" class="impact-line" style="margin-top:4px;font-size:12px;color:var(--app-warning)">
                <ChevronRight :size="13" />
                <span>{{ message.command.impact }}</span>
              </div>
            </div>
            <!-- 确认/取消 + 复制 -->
            <div class="tool-section">
              <div class="tool-section-head" style="justify-content:flex-end;gap:8px">
                <template v-if="commandAwaitingConfirm">
                  <button class="confirm-btn" @click="() => onConfirm()">确认执行</button>
                  <button class="cancel-btn" @click="() => onCancel()">取消</button>
                </template>
                <button class="copy-btn" @click="copyCmd">
                  <component :is="copied ? Check : Copy" :size="11" />
                  {{ copied ? '已复制' : '复制命令' }}
                </button>
              </div>
            </div>
          </div>
        </div>
        <!-- 工具调用卡片（待用户操作的确认/askUser 卡固定显示在折叠区外，其余在折叠区内） -->
        <!-- key 追加序号后缀：异常数据（回放/重发）可能出现重复 toolCallId，避免重复 key 触发 Vue 卸载崩溃 -->
        <template v-for="(tool, idx) in message.toolCalls" :key="`${tool.id}#${idx}`">
        <!-- 工具权限确认卡片：待确认展示参数+确认/拒绝；已拒绝展示原因；已确认未提交展示"等待同批"；已确认已提交回落到工具执行卡片；待确认/等待同批时固定显示在折叠区外 -->
        <div
          v-if="tool.permission && (tool.permission.decision !== 'confirmed' || !tool.permission.submitted)"
          class="tool-card ask-card process-item"
          :style="{ order: itemOrder(`tool:${tool.id}#${idx}`) }"
          :class="{
            'tool-card--running': tool.permission.decision !== 'cancelled',
            'process-item--pinned': isPinnedPermission(tool),
          }"
        >
          <div class="tool-head ask-head">
            <ShieldCheck :size="12" class="ops-tone-accent" />
            <span class="ops-mono tool-name">权限确认：{{ tool.permission.toolName }}</span>
            <Badge v-if="permRiskLevel(tool)" kind="risk" :value="permRiskLevel(tool)!" />
            <span
              class="ops-dot"
              :class="[
                permDecisionTone(tool),
                { 'ops-animate-breathe': tool.permission.decision === 'pending' },
              ]"
            />
            <span class="ops-mono-tag" :class="permDecisionToneText(tool)">{{ permDecisionLabel(tool) }}</span>
          </div>
          <div class="tool-body">
            <!-- 脚本说明（localRunCommand: scriptDesc；remoteRunCommand: intent） -->
            <div v-if="permDesc(tool)" class="tool-section">
              <div class="ops-mono-tag ops-text-faint tool-section-label">脚本说明</div>
              <div class="ask-question">{{ permDesc(tool) }}</div>
            </div>
            <!-- 命令文本（localRunCommand: commandContent；remoteRunCommand: command；execSql: sql） -->
            <div v-if="permCommand(tool)" class="tool-section">
              <div class="ops-mono-tag ops-text-faint tool-section-label">{{ permContentLabel(tool) }}</div>
              <pre class="ops-mono tool-pre tool-pre--args">{{ permCommand(tool) }}</pre>
            </div>
            <!-- 目标库（execSql） -->
            <div v-if="permDatabase(tool)" class="tool-section">
              <div class="ops-mono-tag ops-text-faint tool-section-label">目标库</div>
              <span class="ops-mono-tag">{{ permDatabase(tool) }}</span>
            </div>
            <!-- 危险等级与评估说明（后端随权限参数下发 riskLevel/riskLevelDesc/riskImpact） -->
            <div v-if="permRiskInfo(tool)" class="tool-section">
              <div class="ops-mono-tag ops-text-faint tool-section-label">危险等级</div>
              <div class="risk-line" style="font-size:12px;color:var(--app-text-secondary)">
                <ShieldCheck :size="13" :class="`ops-tone-${permRiskInfo(tool)!.tone}`" />
                <span>
                  <Badge kind="risk" :value="permRiskLevel(tool)!" /> · {{ permRiskInfo(tool)!.desc }}
                </span>
              </div>
              <div
                v-if="permArg(tool, 'riskLevelDesc')"
                class="risk-line"
                style="margin-top:4px;font-size:12px;color:var(--app-text-secondary)"
              >
                <ChevronRight :size="13" />
                <span>{{ permArg(tool, 'riskLevelDesc') }}</span>
              </div>
              <div
                v-if="permArg(tool, 'riskImpact')"
                class="impact-line"
                style="margin-top:4px;font-size:12px;color:var(--app-warning)"
              >
                <ChevronRight :size="13" />
                <span>{{ permArg(tool, 'riskImpact') }}</span>
              </div>
            </div>
            <!-- 写入/变更内容预览（gate 工具确认前审核：content/edits/pattern+replacement，超长截断 8KB） -->
            <div v-if="permContentPreview(tool)" class="tool-section">
              <div class="ops-mono-tag ops-text-faint tool-section-label">{{ permContentPreview(tool)!.label }}</div>
              <pre class="ops-mono tool-pre tool-pre--args confirm-content-pre">{{ permContentPreview(tool)!.text }}</pre>
            </div>
            <!-- 无命令/内容字段的工具回退展示格式化参数 JSON -->
            <div v-if="!permCommand(tool) && !permContentPreview(tool) && tool.permission.argsText" class="tool-section">
              <div class="ops-mono-tag ops-text-faint tool-section-label">参数</div>
              <pre class="ops-mono tool-pre tool-pre--args">{{ tool.permission.argsText }}</pre>
            </div>
            <div
              v-if="tool.permission.decision === 'pending'"
              class="tool-section-head"
              style="justify-content:flex-end;gap:8px"
            >
              <button class="confirm-btn" @click="onConfirmTool(tool)">确认执行</button>
              <button class="cancel-btn" @click="onRejectTool(tool)">拒绝</button>
            </div>
            <div v-else-if="tool.permission.decision === 'cancelled'" class="tool-section">
              <div class="ops-mono-tag ops-text-faint tool-section-label">拒绝原因</div>
              <div class="ask-answer">{{ tool.permission.cancelReason || '用户取消执行' }}</div>
            </div>
            <div v-else class="tool-section-head" style="justify-content:flex-end;gap:6px">
              <Loader2 :size="12" class="ops-animate-spin ops-tone-ok" />
              <span class="ops-mono-tag ops-tone-ok">已确认，等待同批其他工具确认</span>
            </div>
          </div>
        </div>
        <!-- askUser 提问卡片：未答展示选项+输入+提交，已答展示只读回显；未回答时固定显示在折叠区外 -->
        <div
          v-else-if="tool.askUser"
          class="tool-card ask-card process-item"
          :style="{ order: itemOrder(`tool:${tool.id}#${idx}`) }"
          :class="{
            'tool-card--running': !tool.askUser.answered,
            'process-item--pinned': isPinnedAskUser(tool),
          }"
        >
          <div class="tool-head ask-head">
            <HelpCircle :size="12" class="ops-tone-accent" />
            <span class="ops-mono tool-name">向你提问</span>
            <span
              class="ops-dot"
              :class="[
                tool.askUser.answered ? 'ops-dot--ok' : 'ops-dot--info',
                { 'ops-animate-breathe': !tool.askUser.answered },
              ]"
            />
            <span
              class="ops-mono-tag"
              :class="tool.askUser.answered ? 'ops-tone-ok' : 'ops-tone-info'"
            >{{ tool.askUser.answered ? '已回答' : '待回答' }}</span>
          </div>
          <div class="tool-body">
            <div class="tool-section">
              <div class="ask-question">{{ tool.askUser.question }}</div>
              <div v-if="tool.askUser.reason" class="ops-mono-tag ops-text-faint ask-reason">
                {{ tool.askUser.reason }}
              </div>
            </div>
            <template v-if="!tool.askUser.answered">
              <div v-if="tool.askUser.options.length" class="ask-options">
                <button
                  v-for="(opt, optIdx) in tool.askUser.options"
                  :key="`${opt}#${optIdx}`"
                  type="button"
                  class="ask-option"
                  :class="[
                    tool.askUser.selectMode === 'multi' ? 'ask-option--multi' : 'ask-option--single',
                    { 'ask-option--selected': askDraftOf(tool.id).selected.includes(opt) },
                  ]"
                  @click="toggleAskOption(tool, opt)"
                >{{ opt }}</button>
              </div>
              <textarea
                class="ask-input"
                rows="2"
                :value="askDraftOf(tool.id).text"
                :placeholder="tool.askUser.selectMode === 'multi'
                  ? '可点选多个选项，并补充自定义回答…'
                  : '点选上方选项，或输入自定义回答…'"
                @input="onAskInput(tool.id, $event)"
              />
              <div class="tool-section-head" style="justify-content:flex-end;gap:8px">
                <button
                  class="confirm-btn"
                  :disabled="!canSubmitAsk(tool.id)"
                  @click="submitAskUser(tool)"
                >提交回答</button>
              </div>
            </template>
            <div v-else class="tool-section">
              <div class="ops-mono-tag ops-text-faint tool-section-label">你的回答</div>
              <div class="ask-answer">{{ tool.askUser.answerText }}</div>
            </div>
          </div>
        </div>
        <!-- localRunCommand / remoteRunCommand 专用执行卡片（风险标签/控制台输出/后台轮询与停止） -->
        <div
          v-else-if="tool.name === 'localRunCommand' || tool.name === 'remoteRunCommand'"
          class="process-item"
          :style="{ order: itemOrder(`tool:${tool.id}#${idx}`) }"
          :class="{ 'process-item--pinned': isPinnedScriptConfirm(tool) }"
        >
          <RunCommandCard :tool="tool" />
        </div>
        <!-- execSql 专用执行卡片（合并 SQL 确认卡与结构化结果：SQL/风险/确认取消/结果集表格；待确认时固定显示在折叠区外） -->
        <div
          v-else-if="tool.name === 'execSql'"
          class="process-item"
          :style="{ order: itemOrder(`tool:${tool.id}#${idx}`) }"
          :class="{ 'process-item--pinned': isPinnedScriptConfirm(tool) }"
        >
          <ExecSqlCard
            :tool="tool"
            @confirm="onConfirm"
            @cancel="onCancel"
          />
        </div>
        <!-- createBoard / updateBoard 专用组件卡片：实时预览渲染效果与保存结果，避免 HTML 参数刷屏。
             完成态下**只有被提升的那张**（该看板的最终成功卡，见下方 result-cards 块）在此排除，
             保证每张卡片只渲染一次；**被取代的 / id 不可知的 / 失败的卡片照旧在这里渲染**
             （留在过程折叠块内，展开可见，不丢信息）。
             流式进行中不排除任何卡片，行为与改动前一致。 -->
        <template v-else-if="isResultCardTool(tool)">
          <div
            v-if="!isFinalResultCard(tool)"
            class="process-item"
            :style="{ order: itemOrder(`tool:${tool.id}#${idx}`) }"
          >
            <WidgetToolCard :tool="tool" />
          </div>
        </template>
        <!-- 通用工具调用卡片 -->
        <div
          v-else
          class="tool-card process-item"
          :style="{ order: itemOrder(`tool:${tool.id}#${idx}`) }"
          :class="[
            `tool-card--${tool.status}`,
            { 'process-item--pinned': isPinnedScriptConfirm(tool) },
          ]"
        >
          <button class="tool-head" type="button" @click="toggleTool(idx)">
            <component
              :is="isToolExpanded(idx) ? ChevronDown : ChevronRight"
              :size="12"
              class="tool-chev"
            />
            <Wrench :size="12" class="ops-tone-accent" />
            <span class="ops-mono tool-name">{{ tool.name }}</span>
            <Badge v-if="tool.command?.risk" kind="risk" :value="tool.command.risk" />
            <span
              class="ops-dot"
              :class="[
                `ops-dot--${toolStatusMeta[tool.status].tone}`,
                { 'ops-animate-breathe': tool.status === 'running' },
              ]"
            />
            <span
              class="ops-mono-tag"
              :class="`ops-tone-${toolStatusMeta[tool.status].tone}`"
            >{{ toolStatusMeta[tool.status].label }}</span>
          </button>
          <div v-if="isToolExpanded(idx)" class="tool-body">
            <div v-if="tool.argsText" class="tool-section">
              <div class="ops-mono-tag ops-text-faint tool-section-label">参数</div>
              <pre class="ops-mono tool-pre tool-pre--args">{{ tool.argsText }}</pre>
            </div>
            <div v-if="tool.result" class="tool-section">
              <div class="tool-section-head">
                <span class="ops-mono-tag ops-text-faint tool-section-label">结果</span>
                <button
                  class="copy-btn tool-copy-btn"
                  type="button"
                  @click="copyToolResult(idx, tool.result ?? '')"
                >
                  <component :is="copiedTool === idx ? Check : Copy" :size="11" />
                  {{ copiedTool === idx ? '已复制' : '复制' }}
                </button>
              </div>
              <pre class="ops-mono tool-pre">{{ tool.result }}</pre>
            </div>
            <!-- 流式输出（END 之前展示；searchContext 结果为纯文本上下文，不显示流式日志） -->
            <div v-if="!tool.result && tool.stream && tool.name !== 'searchContext'" class="tool-section">
              <div class="ops-mono-tag ops-text-faint tool-section-label">输出</div>
              <pre class="ops-mono tool-pre tool-stream">{{ tool.stream }}</pre>
            </div>
            <div
              v-if="tool.status === 'running' && !tool.stream && !tool.result"
              class="tool-running"
            >
              <Loader2 :size="12" class="ops-animate-spin" />
              正在执行…
            </div>
          </div>
        </div>
        </template>

          <!-- 执行结果（脚本工具卡的确认流结果已由 RunCommandCard 展示，不重复渲染） -->
          <div v-if="result && !scriptToolCalls" class="result-card process-item" :style="{ order: itemOrder('result') }">
            <div class="result-head">
              <div class="result-head-left">
                <span class="ops-dot" :class="[`ops-dot--${execMeta[result.status].tone}`, { 'ops-animate-breathe': result.status === 'pending' }]" />
                <span class="ops-mono-tag" :class="`ops-tone-${execMeta[result.status].tone}`">{{ execMeta[result.status].label }}</span>
              </div>
              <div class="ops-mono result-meta">
                <span v-if="result.exitCode !== undefined">exit {{ result.exitCode }}</span>
                <span v-if="result.duration !== undefined">{{ result.duration }}ms</span>
              </div>
            </div>
            <pre class="ops-mono result-output">{{ result.output }}</pre>
          </div>

          <!-- 执行中（已确认，等待执行结果；脚本工具卡的状态已由 RunCommandCard 展示） -->
          <div v-if="message.pending && message.confirmed && !scriptToolCalls" class="pending-line process-item" :style="{ order: itemOrder('pending') }">
            <Loader2 :size="13" class="ops-animate-spin" />
            正在执行命令…
          </div>
        </div>
        </Teleport>
      </div>

      <!-- 结果型卡片提升区（task-87 / task-90）：回合收到最终回答后，
           每块看板**只把最后一张**卡片提升到这里 —— 位于最终答复**之前**、折叠区**之外**，
           不随过程折叠隐藏，卡片上的「去看板查看」等按钮始终可点。
           顺序＝各看板首次出现的顺序；被取代的卡片不在此处出现（仍在过程折叠块内照旧可看）。
           仅折叠头消息渲染一次，且每张卡在过程区已被同一 id 排除 ⇒ 只渲染一次。 -->
      <div v-if="hoistResultCards" class="result-cards">
        <div
          v-for="(tool, idx) in finalResultCards"
          :key="`result-card-${tool.id}#${idx}`"
          class="process-item result-cards-item"
        >
          <WidgetToolCard :tool="tool" />
        </div>
      </div>

      <!-- 文本内容（助手消息按 Markdown 流式渲染，用户消息纯文本）——最终回答始终在折叠区外；
           processOnly 的中间文本已收纳进执行过程区，此处不重复显示 -->
      <div
        v-if="!processOnly"
        class="bubble-wrap"
        :class="isUser ? 'bubble-wrap--user' : 'bubble-wrap--agent'"
      >
        <div
          v-if="message.content || isUser"
          class="bubble"
          :class="isUser ? 'bubble--user' : 'bubble--agent'"
          :data-annotation-source="message.streaming ? undefined : 'true'"
          :data-streaming="message.streaming ? 'true' : undefined"
          :data-message-id="message.id"
        >
          <MarkdownContent
            v-if="!isUser"
            :markdown="message.content"
            :animate="!!message.streaming"
          />
          <template v-else>{{ message.content }}</template>
        </div>
        <!-- 随消息发送的评论（对历史消息选中文字的批注）：chip 可 hover 预览、点击跳转高亮原消息 -->
        <div
          v-if="isUser && message.annotations?.length"
          class="bubble-annotations"
        >
          <span
            v-for="(annotation, idx) in message.annotations"
            :key="annotation.id"
            class="ax-annotation-chip"
            role="button"
            tabindex="0"
            :data-annotation-source-id="annotation.messageId"
            :data-annotation-tooltip="annotationTooltip(annotation)"
            :title="`评论 ${idx + 1}`"
          >
            <MessageSquareText :size="12" />
            <span class="ax-annotation-chip-text">{{ annotation.comment }}</span>
          </span>
        </div>
        <button
          v-if="isUser && message.conversationId"
          class="copy-btn bubble-copy-btn bubble-delete-btn"
          type="button"
          title="撤回该问题及之后所有对话"
          aria-label="撤回该问题及之后所有对话"
          @click="emit('delete', message.id)"
        >
          <Undo2 :size="14" />
        </button>
        <button
          v-if="message.content"
          class="copy-btn bubble-copy-btn"
          type="button"
          :title="copiedContent ? '已复制' : '复制原文'"
          :aria-label="copiedContent ? '已复制' : '复制原文'"
          @click="copyContent"
        >
          <component :is="copiedContent ? Check : Copy" :size="14" />
        </button>
        <!-- 引用按钮：仅 AI 最终回答，点击后内容回填为输入区引用卡片 -->
        <button
          v-if="!isUser && message.content"
          class="copy-btn bubble-copy-btn bubble-quote-btn"
          type="button"
          title="引用该回答"
          aria-label="引用该回答"
          @click="emit('quote', message.content)"
        >
          <Quote :size="14" />
        </button>
      </div>

      <!-- 文件下载卡片（offerFileDownload 工具结果）：最终回答下方展示，点击弹出保存对话框复制文件 -->
      <div v-if="fileDownloads.length" class="file-downloads">
        <div
          v-for="(f, i) in fileDownloads"
          :key="`${f.path}#${i}`"
          class="file-download-card"
        >
          <FileText :size="16" class="file-download-icon" />
          <div class="file-download-info">
            <div class="ops-mono file-download-name" :title="f.name">{{ f.name }}</div>
            <div class="ops-mono-tag ops-text-faint file-download-meta" :title="f.path">
              {{ [f.extension ? f.extension.toUpperCase() : '', formatBytes(f.size)].filter(Boolean).join(' · ') }}
              <span v-if="f.path"> · {{ f.path }}</span>
            </div>
          </div>
          <button
            class="confirm-btn file-download-btn"
            type="button"
            :disabled="downloadingFile"
            @click="downloadFile(f)"
          >
            <Download :size="12" />
            下载
          </button>
        </div>
      </div>

      <!-- 用户消息附件（图片/文件） -->
      <div v-if="isUser && message.attachments?.length" class="attachments">
        <template v-for="(att, idx) in message.attachments" :key="idx">
          <img
            v-if="att.isImage && att.url"
            :src="att.url"
            class="attachment-image"
            :alt="att.name"
            loading="lazy"
            @click="previewImage(att.url)"
          />
          <div v-else class="attachment-file">
            <FileText :size="14" class="attachment-file-icon" />
            <span class="ops-mono attachment-file-name" :title="att.name">{{ att.name }}</span>
          </div>
        </template>
      </div>
    </div>

    <!-- 图片点击全屏预览 -->
    <el-image-viewer
      v-if="previewVisible"
      :url-list="[previewUrl]"
      :initial-index="0"
      hide-on-click-modal
      teleported
      @close="previewVisible = false"
    />
  </div>
</template>

<style scoped lang="scss">
.msg-row {
  display: flex;
  gap: 12px;

  &--user {
    flex-direction: row-reverse;
  }

  // 回合内连续消息（同一次回答的后续部分）：隐藏头像与消息头，内容保持对齐
  &--cont {
    .avatar {
      visibility: hidden;
    }

    .msg-meta {
      display: none;
    }
  }

  // 回合内被折叠完全收纳的续行消息：整行隐藏，避免留下空白占位
  &--empty {
    display: none;
  }
}

.avatar {
  display: grid;
  place-items: center;
  width: 32px;
  height: 32px;
  flex-shrink: 0;
  border-radius: var(--app-radius-xs);
  border: 1px solid;

  &--user {
    background: var(--app-bg-muted);
    color: var(--app-text-soft);
    border-color: var(--app-line-dark);
  }

  &--agent {
    background: rgba(var(--app-accent-rgb), 0.1);
    color: var(--app-accent);
    border-color: rgba(var(--app-accent-rgb), 0.25);
  }
}

.msg-content {
  min-width: 0;
  max-width: 78%;
  flex: 1;
}

.msg-meta {
  margin-bottom: 4px;
  display: flex;
  align-items: center;
  gap: 8px;

  &--user {
    flex-direction: row-reverse;
  }
}

.sender {
  font-size: 12px;
  font-weight: 600;
}

.bubble-wrap {
  position: relative;
  margin-top: 4px;

  &:hover .bubble-copy-btn {
    opacity: 1;
  }

  // 用户消息：右下角
  &--user .bubble-copy-btn {
    right: 8px;
    left: auto;
  }

  // 用户消息删除按钮：复制按钮左侧
  &--user .bubble-delete-btn {
    right: 42px;
  }

  // AI 回复：右下角
  &--agent .bubble-copy-btn {
    right: 8px;
    left: auto;
  }

  // AI 回复引用按钮：复制按钮左侧
  &--agent .bubble-quote-btn {
    right: 42px;
    left: auto;
  }
}

/* 用户消息随发评论 chips（hover 预览与点击跳转由 chatAnnotations 全局委托处理） */
.bubble-annotations {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  margin-top: 6px;
}

.bubble-copy-btn {
  position: absolute;
  bottom: 8px;
  z-index: 2;
  display: grid;
  place-items: center;
  width: 26px;
  height: 26px;
  padding: 0;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-xs);
  background: var(--app-bg-muted);
  opacity: 0;
  transition: opacity 0.2s;

  &:hover {
    background: var(--app-bg-hover);
    color: var(--app-text);
  }
}

.bubble {
  border-radius: var(--app-radius-sm);
  padding: 10px 14px;
  font-size: 14px;
  line-height: 1.6;

  &--user {
    background: rgba(var(--app-accent-rgb), 0.12);
    color: var(--app-text);
    border: 1px solid rgba(var(--app-accent-rgb), 0.2);
    /* 用户消息为纯文本，保留输入中的换行并自动折行 */
    white-space: pre-wrap;
    overflow-wrap: break-word;
  }

  &--agent {
    background: var(--app-white);
    color: var(--app-text-soft);
    border: 1px solid var(--app-line-dark);
  }
}

/* 用户消息附件 */
.attachments {
  margin-top: 8px;
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
}

.attachment-image {
  max-width: 200px;
  max-height: 200px;
  border-radius: var(--app-radius-xs);
  border: 1px solid var(--app-line-dark);
  object-fit: contain;
  cursor: pointer;
  transition: opacity 0.2s;

  &:hover {
    opacity: 0.88;
  }
}

.attachment-file {
  display: flex;
  align-items: center;
  gap: 6px;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-xs);
  background: var(--app-bg-muted);
  padding: 5px 10px;
  max-width: 220px;
}

.attachment-file-icon {
  flex-shrink: 0;
  color: var(--app-text-tertiary);
}

.attachment-file-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 12px;
  color: var(--app-text-soft);
}

// offerFileDownload 下载卡片（最终回答下方）
.file-downloads {
  margin-top: 8px;
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.file-download-card {
  display: flex;
  align-items: center;
  gap: 10px;
  overflow: hidden;
  border: 1px solid var(--app-line-dark);
  border-left: 3px solid rgba(var(--app-accent-rgb), 0.55);
  border-radius: var(--app-radius-sm);
  background: var(--app-white);
  padding: 8px 12px;
}

.file-download-icon {
  flex-shrink: 0;
  color: var(--app-accent);
}

.file-download-info {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.file-download-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 13px;
  font-weight: 600;
  color: var(--app-text);
}

.file-download-meta {
  max-width: 100%;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 11px;
}

.file-download-btn {
  flex-shrink: 0;
  display: flex;
  align-items: center;
  gap: 4px;
}

// 思考过程面板（REASONING_* 事件聚合）：无边框轻量风格，仅图标+标签+灰色内容
.reasoning-card {
  margin-bottom: 4px;
}

.reasoning-head {
  display: flex;
  width: 100%;
  align-items: center;
  gap: 6px;
  border: none;
  background: transparent;
  padding: 4px 2px;
  text-align: left;
  cursor: pointer;
  border-radius: var(--app-radius-xs);
  transition: background 0.2s;

  &:hover {
    background: var(--app-bg-hover);
  }
}

.reasoning-chev {
  flex-shrink: 0;
  color: var(--app-text-tertiary);
}

.reasoning-label {
  font-size: 12px;
  font-weight: 500;
  color: var(--app-text-tertiary);
}

.reasoning-spin {
  flex-shrink: 0;
  color: var(--app-info);
}

.reasoning-body {
  padding: 2px 2px 4px 20px;
  max-height: 320px;
  overflow-y: auto;
  font-size: 13px;
  line-height: 1.6;
  color: var(--app-text-tertiary);
}

// 结果型卡片提升区（看板 createBoard / updateBoard）：位于执行过程折叠区之外、最终答复之前，
// 回合完成后卡片不再随过程折叠隐藏。
.result-cards {
  display: flex;
  flex-direction: column;
  gap: 8px;
  margin-bottom: 8px;
}

// 智能体回答过程区（可折叠：思考/子智能体/命令/工具/结果等；最终回答在折叠区外始终可见）
// 无边框轻量风格：仅图标+标签的折叠头，内容直接铺在下方
.process-collapse {
  margin-bottom: 8px;
}

/* 非折叠头部消息（回合内其余过程内容）：仅保留内容，无额外盒模型 */
.process-collapse--bare {
  margin-bottom: 0;

  .process-body {
    padding: 0 0 8px;
  }
}

.process-head {
  display: flex;
  width: 100%;
  align-items: center;
  gap: 6px;
  border: none;
  background: transparent;
  padding: 4px 2px;
  text-align: left;
  cursor: pointer;
  border-radius: var(--app-radius-xs);
  transition: background 0.2s;

  &:hover {
    background: var(--app-bg-hover);
  }
}

.process-label {
  font-size: 12px;
  font-weight: 500;
  color: var(--app-text-secondary);
}

.process-summary {
  font-size: 12px;
}

.process-spin {
  flex-shrink: 0;
  color: var(--app-accent);
}

.process-toggle-hint {
  flex-shrink: 0;
  font-size: 12px;
  color: var(--app-text-tertiary);
}

.process-chev {
  flex-shrink: 0;
  color: var(--app-text-tertiary);
}

.process-body {
  padding: 2px 2px 4px 20px;
  display: flex;
  flex-direction: column;
  gap: 8px;

  // 折叠区内各卡片自身的上下 margin 让位于 flex gap
  .reasoning-card,
  .result-card,
  .pending-line {
    margin: 0;
  }
}

/* Teleport 进回合折叠框的过程体：不产生自身盒模型，内容直接融入宿主 process-body 的 flex 布局 */
.process-body--nested {
  display: contents;
}

/* 中间过程文本：字体稍小字号、次要色，与工具调用卡片等过程内容风格一致 */
.process-text {
  font-size: 13px;
  line-height: 1.7;
  color: var(--app-text-secondary);

  :deep(p) {
    margin: 0 0 6px;
  }

  :deep(p:last-child) {
    margin-bottom: 0;
  }
}

/* 折叠时隐藏执行过程中的常规内容，仅固定卡（脚本执行确认 / askUser 提问）留在外面可见 */
.process-collapse--collapsed .process-item:not(.process-item--pinned) {
  display: none;
}

.tool-card {
  overflow: hidden;
  border-radius: var(--app-radius-sm);
  border: 1px solid var(--app-line-dark);
  border-left: 3px solid var(--app-text-tertiary);
  background: var(--app-white);

  &--running {
    border-left-color: var(--app-accent);
  }

  &--success {
    border-left-color: var(--app-success, var(--app-accent));
  }

  &--failed {
    border-left-color: var(--app-danger);
  }
}

.tool-head {
  display: flex;
  width: 100%;
  align-items: center;
  gap: 6px;
  border: none;
  background: var(--app-bg-muted);
  padding: 7px 10px;
  text-align: left;
  cursor: pointer;
  transition: background 0.2s;

  &:hover {
    background: var(--app-bg-hover);
  }
}

.tool-chev {
  flex-shrink: 0;
  color: var(--app-text-tertiary);
}

.tool-name {
  flex: 1;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 12px;
  font-weight: 600;
  color: var(--app-accent);
}

.tool-body {
  border-top: 1px solid var(--app-line);
  padding: 10px 12px;
  display: flex;
  flex-direction: column;
  gap: 10px;
}

/* 确认块内的内容预览：限高滚动，避免超长内容撑爆卡片 */
.confirm-content-pre {
  max-height: 260px;
  overflow-y: auto;
  margin-top: 6px;
}

.tool-section {
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.tool-section-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
}

.tool-section-label {
  font-size: 12px;
}

.tool-pre {
  overflow-x: auto;
  margin: 0;
  border-radius: var(--app-radius-xs);
  background: var(--app-bg-muted);
  padding: 8px 10px;
  font-size: 12px;
  line-height: 1.55;
  color: var(--app-text-soft);
  white-space: pre-wrap;
  word-break: break-all;

  &--args {
    color: var(--app-text-secondary);
  }
}

.tool-stream {
  color: var(--app-text-tertiary);
}

.tool-running {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 12px;
  color: var(--app-text-tertiary);
}

.tool-copy-btn {
  padding: 2px 6px;
}

// askUser 问答卡片
.ask-head {
  cursor: default;
}

.ask-question {
  font-size: 13px;
  line-height: 1.6;
  color: var(--app-text);
  white-space: pre-wrap;
  word-break: break-word;
}

.ask-reason {
  margin-top: 2px;
}

.ask-options {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

.ask-option {
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-xs);
  background: var(--app-bg-muted);
  padding: 4px 10px;
  font-size: 12px;
  color: var(--app-text-soft);
  cursor: pointer;
  transition: background 0.2s, border-color 0.2s, color 0.2s;

  &:hover {
    background: var(--app-bg-hover);
    color: var(--app-text);
  }

  /* 单选：圆角胶囊（radio 风格） */
  &--single {
    border-radius: 999px;
  }

  /* 多选：方角（checkbox 风格） */
  &--multi {
    border-radius: 2px;
  }

  &--selected {
    border-color: var(--app-accent);
    background: rgba(var(--app-accent-rgb), 0.1);
    color: var(--app-accent);
  }
}

.ask-input {
  width: 100%;
  resize: vertical;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-xs);
  background: var(--app-bg-muted);
  padding: 6px 10px;
  font-size: 12px;
  line-height: 1.55;
  color: var(--app-text);
  outline: none;

  &:focus {
    border-color: var(--app-accent);
  }
}

.ask-answer {
  font-size: 13px;
  line-height: 1.6;
  color: var(--app-text-soft);
  white-space: pre-wrap;
  word-break: break-word;
}

.confirm-btn:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}

.risk-line {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  font-size: 12px;
  color: var(--app-text-secondary);
}

.impact-line {
  margin-top: 6px;
  display: flex;
  align-items: flex-start;
  gap: 8px;
  font-size: 12px;
  color: var(--app-warning);
}

.confirm-btn {
  border: 1px solid var(--app-accent);
  border-radius: var(--app-radius-xs);
  background: var(--app-accent);
  padding: 4px 12px;
  font-family: var(--app-code-font-family);
  font-size: 12px;
  color: var(--app-white);
  cursor: pointer;

  &:hover {
    opacity: 0.88;
  }
}

.cancel-btn {
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-xs);
  background: transparent;
  padding: 4px 12px;
  font-family: var(--app-code-font-family);
  font-size: 12px;
  color: var(--app-text-secondary);
  cursor: pointer;

  &:hover {
    background: var(--app-bg-hover);
    color: var(--app-text);
  }
}

.copy-btn {
  display: flex;
  align-items: center;
  gap: 4px;
  border: none;
  border-radius: var(--app-radius-xs);
  background: transparent;
  padding: 4px 8px;
  font-family: var(--app-code-font-family);
  font-size: 12px;
  color: var(--app-text-secondary);
  cursor: pointer;

  &:hover {
    background: var(--app-bg-hover);
    color: var(--app-text);
  }
}

.result-card {
  margin-top: 8px;
  overflow: hidden;
  border-radius: var(--app-radius-sm);
  border: 1px solid var(--app-line-dark);
  background: var(--app-bg-muted);
}

.result-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  border-bottom: 1px solid var(--app-line-dark);
  padding: 8px 12px;
}

.result-head-left {
  display: flex;
  align-items: center;
  gap: 8px;
}

.result-meta {
  display: flex;
  align-items: center;
  gap: 12px;
  font-size: 12px;
  color: var(--app-text-tertiary);
}

.result-output {
  overflow-x: auto;
  padding: 10px 12px;
  font-size: 13px;
  line-height: 1.6;
  color: var(--app-text-soft);
  margin: 0;
}

.pending-line {
  margin-top: 8px;
  display: flex;
  align-items: center;
  gap: 8px;
  border-radius: var(--app-radius-sm);
  border: 1px solid rgba(var(--app-info-rgb), 0.3);
  background: rgba(var(--app-info-rgb), 0.06);
  padding: 8px 12px;
  font-size: 12px;
  color: var(--app-info);
}
</style>
