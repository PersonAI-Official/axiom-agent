<script setup lang="ts">
import { ref, reactive, computed, watch, nextTick } from 'vue'
import { ElMessageBox } from 'element-plus'
import {
    User,
    Bot,
    Terminal,
    ShieldCheck,
    Copy,
    Check,
    Loader2,
    ChevronRight,
    ChevronDown,
    Wrench,
    Brain,
    FileText,
    HelpCircle,
} from 'lucide-vue-next'
import Badge from './Badge.vue'
import MarkdownContent from './MarkdownContent.vue'
import SubAgentCard from './SubAgentCard.vue'
import RunCommandCard from './RunCommandCard.vue'
import { riskMeta, execMeta, formatTime, type OpsTone } from '../meta'
import type { ChatMessage, RiskLevel, ToolCallInfo, ToolCallStatus } from '../types'

const props = defineProps<{
  message: ChatMessage
  serverName?: string
}>()

const emit = defineEmits<{
  confirm: [messageId: string]
  cancel: [messageId: string, reason?: string]
  answerAskUser: [messageId: string, toolCallId: string, answer: string]
  confirmTool: [messageId: string, toolCallId: string, confirmed: boolean, cancelReason?: string]
}>()

const isUser = computed(() => props.message.role === 'user')
const risk = computed(() => (props.message.command ? riskMeta[props.message.command.risk] : null))
const result = computed(() => props.message.result)

// execCommand/runCommand 工具卡片：确认卡/结果卡已合并进执行卡片（RunCommandCard），
// 同一消息存在脚本工具卡时不再单独渲染确认卡/结果卡/执行中提示行，避免重复展示
const scriptToolCalls = computed(
    () =>
        !!props.message.toolCalls?.some(
            (t) => t.name === 'runCommand' || t.name === 'execCommand'
        )
)

// 待确认：pending 且未确认、无结果（blocked/cancelled 均已填 result，只显示徽标）
const awaitingConfirm = computed(
    () =>
        !!props.message.command?.messageId &&
    !!props.message.pending &&
    !props.message.confirmed &&
    !props.message.result
)

// messageId 由 RunCommandCard（脚本工具确认卡）透传；独立命令卡无参时取 message.command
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

// ---- 命令卡片展开/折叠（与工具卡片合并展示） ----
// 确认执行卡片默认展开，便于用户直接看到命令内容与确认按钮
const commandExpanded = ref(true)
function toggleCommand() {
    commandExpanded.value = !commandExpanded.value
}

// ---- 工具调用卡片 ----
const toolStatusMeta: Record<ToolCallStatus, { label: string; tone: OpsTone }> = {
    running: { label: '执行中', tone: 'info' },
    success: { label: '成功', tone: 'ok' },
    failed: { label: '失败', tone: 'danger' },
    // runCommand 超时/asyncRun 转后台（由 RunCommandCard 展示，此处仅为类型兜底）
    detached_running: { label: '后台运行', tone: 'warn' },
}

// ---- 思考过程面板（REASONING_* 事件聚合） ----
/** 用户手动展开标记；流式输出中强制展开，结束后自动折叠，用户可手动展开 */
const reasoningExpanded = ref(false)
const showReasoning = computed(() => !isUser.value && !!props.message.reasoning)
const reasoningOpen = computed(
    () => !!props.message.reasoningStreaming || reasoningExpanded.value
)
function toggleReasoning() {
    // 流式输出中不允许折叠，避免内容抖动
    if (props.message.reasoningStreaming) return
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
// searchContext 检索结果默认展开（含完成后），记录用户手动折叠的索引
const collapsedSearchTools = ref<number[]>([])
function toggleTool(idx: number) {
    const tool = props.message.toolCalls?.[idx]
    if (!tool) return
    // searchContext：无流式日志，运行中也允许折叠
    if (tool.name === 'searchContext') {
        const i = collapsedSearchTools.value.indexOf(idx)
        if (i >= 0) collapsedSearchTools.value.splice(i, 1)
        else collapsedSearchTools.value.push(idx)
        return
    }
    // 执行中默认展开，不允许折叠
    if (tool.status === 'running') return
    const i = expandedTools.value.indexOf(idx)
    if (i >= 0) expandedTools.value.splice(i, 1)
    else expandedTools.value.push(idx)
}
function isToolExpanded(idx: number) {
    const tool = props.message.toolCalls?.[idx]
    // searchContext 默认展开，便于直接看到入参/检索结果
    if (tool?.name === 'searchContext') return !collapsedSearchTools.value.includes(idx)
    // 执行中强制展开；完成后默认折叠，由用户手动展开
    if (tool?.status === 'running') return true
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
        // 单选：点击即选中填入
        draft.selected = [opt]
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
/** 取权限参数中的字符串字段（runCommand：commandContent/scriptDesc/riskLevelDesc；execCommand：command/intent/riskImpact） */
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
/** 脚本说明（runCommand 用 scriptDesc；execCommand 用模型生成的 intent 命令意图说明） */
function permDesc(tool: ToolCallInfo): string {
    return permArg(tool, 'scriptDesc') || permArg(tool, 'intent')
}
/** 命令文本（runCommand 用 commandContent；execCommand 用 command） */
function permCommand(tool: ToolCallInfo): string {
    return permArg(tool, 'commandContent') || permArg(tool, 'command')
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
  <div class="ops-animate-floatIn msg-row" :class="{ 'msg-row--user': isUser }">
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
      </div>

      <!-- 思考过程（AGUI REASONING_* 事件聚合，可折叠） -->
      <div v-if="showReasoning" class="reasoning-card" :class="{ 'reasoning-card--streaming': message.reasoningStreaming }">
        <button class="reasoning-head" type="button" @click="toggleReasoning">
          <component
            :is="reasoningOpen ? ChevronDown : ChevronRight"
            :size="12"
            class="reasoning-chev"
          />
          <Brain :size="12" class="ops-tone-info" />
          <span class="ops-mono-tag reasoning-label">思考过程</span>
          <Loader2
            v-if="message.reasoningStreaming"
            :size="11"
            class="ops-animate-spin reasoning-spin"
          />
        </button>
        <div v-if="reasoningOpen" ref="reasoningBodyEl" class="reasoning-body">
          <MarkdownContent
            :markdown="message.reasoning ?? ''"
            :animate="!!message.reasoningStreaming"
          />
        </div>
      </div>

      <!-- 文本内容（助手消息按 Markdown 流式渲染，用户消息纯文本） -->
      <div class="bubble-wrap" :class="isUser ? 'bubble-wrap--user' : 'bubble-wrap--agent'">
        <div
          v-if="message.content || isUser"
          class="bubble"
          :class="isUser ? 'bubble--user' : 'bubble--agent'"
        >
          <MarkdownContent
            v-if="!isUser"
            :markdown="message.content"
            :animate="!!message.streaming"
          />
          <template v-else>{{ message.content }}</template>
        </div>
        <button
          v-if="message.content"
          class="copy-btn bubble-copy-btn"
          type="button"
          :title="copiedContent ? '已复制' : '复制原文'"
          :aria-label="copiedContent ? '已复制' : '复制原文'"
          @click="copyContent"
        >
          <component :is="copiedContent ? Check : Copy" :size="11" />
        </button>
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
          />
          <div v-else class="attachment-file">
            <FileText :size="14" class="attachment-file-icon" />
            <span class="ops-mono attachment-file-name" :title="att.name">{{ att.name }}</span>
          </div>
        </template>
      </div>

      <!-- 子智能体执行卡片（思考/执行/执行结果/最终回答按序展示，支持多级委派嵌套） -->
      <SubAgentCard v-if="message.subAgent" :execution="message.subAgent" />

      <!-- 工具调用卡 + 命令审查卡（合并展示，防止内容重复） -->
      <div v-if="message.toolCalls?.length || message.command" class="tool-calls">
        <!-- 命令卡片（以工具卡片形式展示，与工具执行卡片合并；脚本工具卡已并入 RunCommandCard 时不重复渲染） -->
        <div
          v-if="message.command && !scriptToolCalls"
          class="tool-card"
          :class="{ 'tool-card--running': awaitingConfirm }"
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
                <template v-if="awaitingConfirm">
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
        <!-- 工具调用卡片 -->
        <template v-for="(tool, idx) in message.toolCalls" :key="tool.id">
        <!-- 工具权限确认卡片：待确认展示参数+确认/拒绝；已拒绝展示原因；已确认未提交展示"等待同批"；已确认已提交回落到工具执行卡片 -->
        <div
          v-if="tool.permission && (tool.permission.decision !== 'confirmed' || !tool.permission.submitted)"
          class="tool-card ask-card"
          :class="{ 'tool-card--running': tool.permission.decision !== 'cancelled' }"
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
            <!-- 脚本说明（runCommand: scriptDesc；execCommand: intent） -->
            <div v-if="permDesc(tool)" class="tool-section">
              <div class="ops-mono-tag ops-text-faint tool-section-label">脚本说明</div>
              <div class="ask-question">{{ permDesc(tool) }}</div>
            </div>
            <!-- 命令文本（runCommand: commandContent；execCommand: command） -->
            <div v-if="permCommand(tool)" class="tool-section">
              <div class="ops-mono-tag ops-text-faint tool-section-label">命令</div>
              <pre class="ops-mono tool-pre tool-pre--args">{{ permCommand(tool) }}</pre>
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
            <!-- 无命令字段的工具回退展示格式化参数 JSON -->
            <div v-if="!permCommand(tool) && tool.permission.argsText" class="tool-section">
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
        <!-- askUser 提问卡片：未答展示选项+输入+提交，已答展示只读回显 -->
        <div
          v-else-if="tool.askUser"
          class="tool-card ask-card"
          :class="{ 'tool-card--running': !tool.askUser.answered }"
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
                  v-for="opt in tool.askUser.options"
                  :key="opt"
                  type="button"
                  class="ask-option"
                  :class="{ 'ask-option--selected': askDraftOf(tool.id).selected.includes(opt) }"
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
        <!-- runCommand / execCommand 专用执行卡片（合并确认卡：确认信息挂在工具条目上，待确认/风险说明/确认与取消按钮；风险标签/控制台输出/后台轮询与停止） -->
        <RunCommandCard
          v-else-if="tool.name === 'runCommand' || tool.name === 'execCommand'"
          :tool="tool"
          @confirm="onConfirm"
          @cancel="onCancel"
        />
        <!-- 通用工具调用卡片 -->
        <div
          v-else
          class="tool-card"
          :class="`tool-card--${tool.status}`"
        >
          <button class="tool-head" type="button" @click="toggleTool(idx)">
            <component
              :is="isToolExpanded(idx) ? ChevronDown : ChevronRight"
              :size="12"
              class="tool-chev"
            />
            <Wrench :size="12" class="ops-tone-accent" />
            <span class="ops-mono tool-name">{{ tool.name }}</span>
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
      </div>

      <!-- 执行结果（脚本工具卡的确认流结果已由 RunCommandCard 展示，不重复渲染） -->
      <div v-if="result && !scriptToolCalls" class="result-card">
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
      <div v-if="message.pending && message.confirmed && !scriptToolCalls" class="pending-line">
        <Loader2 :size="13" class="ops-animate-spin" />
        正在执行命令…
      </div>
    </div>
  </div>
</template>

<style scoped lang="scss">
.msg-row {
  display: flex;
  gap: 12px;

  &--user {
    flex-direction: row-reverse;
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

  // AI 回复：左下角
  &--agent .bubble-copy-btn {
    right: auto;
    left: 8px;
  }
}

.bubble-copy-btn {
  position: absolute;
  bottom: 8px;
  z-index: 2;
  display: grid;
  place-items: center;
  width: 24px;
  height: 24px;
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

// 思考过程面板（REASONING_* 事件聚合）
.reasoning-card {
  margin-bottom: 8px;
  overflow: hidden;
  border-radius: var(--app-radius-sm);
  border: 1px solid var(--app-line-dark);
  border-left: 3px solid rgba(var(--app-info-rgb), 0.55);
  background: rgba(var(--app-info-rgb), 0.04);

  &--streaming {
    border-left-color: var(--app-info);
  }
}

.reasoning-head {
  display: flex;
  width: 100%;
  align-items: center;
  gap: 6px;
  border: none;
  background: transparent;
  padding: 7px 10px;
  text-align: left;
  cursor: pointer;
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
  flex: 1;
  font-size: 12px;
  font-weight: 600;
  color: var(--app-info);
}

.reasoning-spin {
  flex-shrink: 0;
  color: var(--app-info);
}

.reasoning-body {
  border-top: 1px solid var(--app-line);
  padding: 8px 12px 10px;
  max-height: 320px;
  overflow-y: auto;
  font-size: 13px;
  line-height: 1.6;
  color: var(--app-text-tertiary);
}

.tool-calls {
  margin-top: 8px;
  display: flex;
  flex-direction: column;
  gap: 6px;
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