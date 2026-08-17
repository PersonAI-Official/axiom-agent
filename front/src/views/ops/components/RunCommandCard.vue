<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { ElMessage, ElMessageBox } from 'element-plus'
import { Terminal, Loader2, Copy, Check, ShieldCheck, ChevronRight } from 'lucide-vue-next'
import Badge from './Badge.vue'
import { riskMeta, type OpsTone } from '../meta'
import type {
    ChatCommand,
    ChatResult,
    ExecStatus,
    RiskLevel,
    ToolCallInfo,
    ToolCallStatus,
} from '../types'
import opsApi from '@/api/moudels/ops'

const props = defineProps<{
  tool: ToolCallInfo
  /** 合并展示的 ops 确认流信息（execCommand/runCommand 的确认卡，原 message.command） */
  command?: ChatCommand
  /** 待确认（message 级，等待用户确认执行） */
  pending?: boolean
  /** 已确认（message 级，用户已确认，命令执行中） */
  confirmed?: boolean
  /** 确认流结果（取消/完成；execCommand 后台完成时携带最终输出） */
  result?: ChatResult
}>()

const emit = defineEmits<{
  confirm: [messageId: string]
  cancel: [messageId: string, reason?: string]
}>()

// ---- 轮询覆盖状态（detached_running 轮询到非 RUNNING 后置完成，不回写 store） ----
const localStatus = ref<ToolCallStatus | null>(null)
const localFinishedAt = ref<number | null>(null)
const localConsoleText = ref('')
const exitCode = ref<number | undefined>(undefined)

const effectiveStatus = computed<ToolCallStatus>(() => localStatus.value || props.tool.status)

// execCommand（远程执行）与 runCommand（本地脚本执行）共用本卡片，仅标题区分
const isRemote = computed(() => props.tool.name === 'execCommand')

// ---- 合并确认卡状态：待确认 / 已取消（取消与完成结果优先于工具 END 状态） ----
const awaitingConfirm = computed(
    () => !!props.command?.messageId && !!props.pending && !props.confirmed
)
const cancelled = computed(() => props.result?.status === 'cancelled')

const statusMeta: Record<ToolCallStatus, { label: string; tone: OpsTone }> = {
    running: { label: '运行中', tone: 'info' },
    detached_running: { label: '后台运行', tone: 'warn' },
    success: { label: '已完成', tone: 'ok' },
    failed: { label: '失败', tone: 'danger' },
}

/** 确认流结果状态元数据（execCommand 取消/完成/失败覆盖工具 END 状态展示） */
const execResultMeta: Record<ExecStatus, { label: string; tone: OpsTone }> = {
    success: { label: '已完成', tone: 'ok' },
    failed: { label: '失败', tone: 'danger' },
    blocked: { label: '已拦截', tone: 'danger' },
    cancelled: { label: '已取消', tone: 'danger' },
    pending: { label: '执行中', tone: 'info' },
}

const statusLabel = computed(() => {
    if (awaitingConfirm.value) return '待确认'
    if (props.result) return execResultMeta[props.result.status].label
    return statusMeta[effectiveStatus.value].label
})
const statusTone = computed<OpsTone>(() => {
    if (awaitingConfirm.value) return 'warn'
    if (props.result) return execResultMeta[props.result.status].tone
    return statusMeta[effectiveStatus.value].tone
})
const isRunning = computed(
    () =>
        !awaitingConfirm.value &&
        (effectiveStatus.value === 'running' || effectiveStatus.value === 'detached_running')
)
const canPoll = computed(() => Boolean(props.tool.executorId))

// 确认卡风险信息（pending payload 携带的五级风险说明/影响）
const confirmRisk = computed(() => (props.command ? riskMeta[props.command.risk] : null))

function onConfirm() {
    const id = props.command?.messageId
    if (id) emit('confirm', id)
}

async function onCancel() {
    const id = props.command?.messageId
    if (!id) return
    try {
        const r = await ElMessageBox.prompt(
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
        const reason = (r.value ?? '').trim()
        emit('cancel', id, reason || undefined)
    } catch (action) {
        if (action === 'cancel') {
            // 用户点击「不填写，直接取消」
            emit('cancel', id, undefined)
        }
        // action === 'close'（X / ESC）：用户放弃取消，不 emit
    }
}

// ---- 参数解析（TOOL_CALL_START.toolArgs，可能是对象或 JSON 字符串） ----
const parsedArgs = computed(() => {
    const a = props.tool.args
    if (!a) return null
    if (typeof a === 'string') {
        try {
            return JSON.parse(a) as Record<string, unknown>
        } catch {
            return null
        }
    }
    if (typeof a === 'object') return a as Record<string, unknown>
    return null
})

// 命令文本（后端 RunCommandTool 参数名为 commandContent）
const commandText = computed(() => {
    const cmd = parsedArgs.value?.commandContent ?? parsedArgs.value?.command
    return typeof cmd === 'string' && cmd.trim() ? cmd.trim() : ''
})
const workingDir = computed(() => {
    const dir = parsedArgs.value?.workingDir
    return typeof dir === 'string' && dir.trim() ? dir.trim() : ''
})
// asyncRun=true 时命令立即转后台，秒回执行ID
const isAsyncRun = computed(() => parsedArgs.value?.asyncRun === true)
// 脚本说明（runCommand 用 scriptDesc；execCommand 用模型生成的 intent 命令意图说明）
const scriptDesc = computed(() => {
    const raw = parsedArgs.value?.scriptDesc ?? parsedArgs.value?.intent
    return typeof raw === 'string' && raw.trim() ? raw.trim() : ''
})
// 风险等级与描述（后端 low 档模型评估后随 toolArgs 下发：critical/high/medium/low/safe）
const riskLevel = computed<RiskLevel | ''>(() => {
    const level = parsedArgs.value?.riskLevel
    const v = typeof level === 'string' ? level.trim().toLowerCase() : ''
    return v in riskMeta ? (v as RiskLevel) : ''
})
const riskInfo = computed(() => (riskLevel.value ? riskMeta[riskLevel.value as RiskLevel] : null))
const riskDesc = computed(() => {
    const desc = parsedArgs.value?.riskLevelDesc
    return typeof desc === 'string' && desc.trim() ? desc.trim() : ''
})

// ---- 控制台输出：轮询结果 > 流式输出 > END result ----
// execCommand 的 END result 是受理 VO JSON（{executorId,status,message,output}），
// 提取 output/message 展示，避免把原始 JSON 暴露给用户（仅 execCommand 尝试解析）
const resultText = computed(() => {
    const r = props.tool.result
    if (!r) return ''
    if (!isRemote.value) return r
    try {
        const obj = JSON.parse(r)
        if (obj && typeof obj.output === 'string' && obj.output.trim()) return obj.output
        if (obj && typeof obj.message === 'string' && obj.message.trim()) return obj.message
    } catch {
        /* 非 JSON，原样展示 */
    }
    return r
})
// 控制台输出优先级：确认流最终结果（ops_command_finished，execCommand 同步/后台完成） >
// 取消原因 > 轮询覆盖 > 流式输出 > END result
const consoleText = computed(() => {
    if (cancelled.value) return props.result?.output || '命令未执行（用户取消）'
    const finalOutput = props.result?.output
    if (finalOutput) return finalOutput
    return localConsoleText.value || props.tool.stream || resultText.value || ''
})

// ---- 周期轮询（detached_running 且拿到执行 ID 后每 2s 拉一次） ----
const POLL_INTERVAL = 2000
let pollTimer: number | null = null
const polling = ref(false)

function setConsoleText(text: string) {
    localConsoleText.value = (text ?? '').replace(/\s+$/, '')
}

async function refreshOutput(silent = false) {
    const executorId = props.tool.executorId
    if (!executorId) {
        if (!silent) ElMessage.warning('该工具卡片缺少执行 ID，无法查询输出')
        return
    }
    try {
        const data = await opsApi.getConsoleOutput(executorId)
        if (!data || data.status === 'NOT_FOUND') {
            if (silent) {
                // 执行记录已清理（如应用重启）：停止轮询，按 TOOL_CALL_END 时的成败收尾
                stopPolling()
                localStatus.value = props.tool.status === 'failed' ? 'failed' : 'success'
                localFinishedAt.value = Date.now()
            } else {
                ElMessage.error('未找到该命令的执行记录（可能已过期）')
            }
            return
        }
        const running = data.status === 'RUNNING'
        exitCode.value = data.exitCode
        if (!running && effectiveStatus.value === 'detached_running') {
            localStatus.value = 'success'
            localFinishedAt.value = Date.now()
            stopPolling()
        }
        setConsoleText(data.output ?? '')
        if (!silent) {
            ElMessage.success(running ? '命令仍在运行中，已获取最新输出' : '命令已执行完成')
        }
    } catch {
        if (!silent) ElMessage.error('获取控制台输出失败，请稍后重试')
    }
}

async function stopCommand() {
    const executorId = props.tool.executorId
    if (!executorId) {
        ElMessage.warning('该工具卡片缺少执行 ID，无法停止命令')
        return
    }
    try {
        const data = await opsApi.stopCommand(executorId)
        if (!data?.success) {
            ElMessage.info(data?.message || '当前没有正在运行的命令')
            return
        }
        stopPolling()
        localStatus.value = 'success'
        localFinishedAt.value = Date.now()
        setConsoleText(
            (localConsoleText.value ? `${localConsoleText.value}\n` : '') + '命令已被用户手动停止'
        )
        ElMessage.success('已成功停止正在运行的命令')
    } catch {
        ElMessage.error('停止命令失败，请稍后重试')
    }
}

function startPolling() {
    stopPolling()
    if (!canPoll.value) return
    polling.value = true
    void refreshOutput(true)
    pollTimer = window.setInterval(() => {
        void refreshOutput(true)
    }, POLL_INTERVAL)
}

function stopPolling() {
    polling.value = false
    if (pollTimer !== null) {
        window.clearInterval(pollTimer)
        pollTimer = null
    }
}

// 仅在转后台（detached_running）后轮询：END 之前拿不到执行 ID
watch(
    [() => effectiveStatus.value === 'detached_running', canPoll],
    ([detached, pollable]) => {
        if (detached && pollable) startPolling()
        else stopPolling()
    },
    { immediate: true }
)

// ---- 耗时（运行中每秒刷新） ----
const nowTimestamp = ref(Date.now())
let tickTimer: number | null = null

onMounted(() => {
    tickTimer = window.setInterval(() => {
        nowTimestamp.value = Date.now()
    }, 1000)
})

onUnmounted(() => {
    stopPolling()
    if (tickTimer !== null) {
        window.clearInterval(tickTimer)
        tickTimer = null
    }
})

const durationText = computed(() => {
    const end =
        localFinishedAt.value || props.tool.finishedAt || (isRunning.value ? nowTimestamp.value : 0)
    if (!end) return ''
    const ms = Math.max(0, end - props.tool.ts)
    if (ms < 1000) return `${ms}ms`
    const s = Math.floor(ms / 1000)
    if (s < 60) return `${s}s`
    return `${Math.floor(s / 60)}m ${s % 60}s`
})

// ---- 控制台自动滚底（用户上翻查看时暂停跟随） ----
const consoleRef = ref<HTMLElement | null>(null)
const isConsoleAtBottom = ref(true)

function handleConsoleScroll() {
    const el = consoleRef.value
    if (!el) return
    isConsoleAtBottom.value = el.scrollHeight - el.scrollTop - el.clientHeight < 40
}

watch(consoleText, async () => {
    await nextTick()
    const el = consoleRef.value
    if (el && isConsoleAtBottom.value) el.scrollTop = el.scrollHeight
})

// ---- 复制命令 ----
const copied = ref(false)
async function copyCommand() {
    if (!commandText.value) return
    try {
        await navigator.clipboard.writeText(commandText.value)
        copied.value = true
        setTimeout(() => (copied.value = false), 1500)
    } catch {
    /* ignore */
    }
}
</script>

<template>
  <div class="run-cmd-card" :class="`run-cmd-card--${statusTone}`">
    <!-- 头部：图标 + 标题 + 异步/风险标签 + 状态 + 耗时 -->
    <div class="rcm-head">
      <Terminal :size="12" class="ops-tone-accent" />
      <span class="ops-mono rcm-title">{{ isRemote ? '远程命令执行' : '命令执行' }}</span>
      <span v-if="isAsyncRun" class="ops-mono-tag rcm-async-tag">异步</span>
      <Badge v-if="riskLevel" kind="risk" :value="riskLevel" />
      <span
        class="ops-dot"
        :class="[
          `ops-dot--${statusTone}`,
          { 'ops-animate-breathe': isRunning },
        ]"
      />
      <span class="ops-mono-tag" :class="`ops-tone-${statusTone}`">
        {{ statusLabel }}
      </span>
      <span class="ops-mono rcm-duration">{{ durationText }}</span>
    </div>

    <!-- 脚本说明 -->
    <div v-if="scriptDesc" class="rcm-desc">{{ scriptDesc }}</div>

    <!-- 风险等级描述 -->
    <div
      v-if="riskInfo && riskDesc"
      class="rcm-risk-desc"
      :class="`rcm-risk-desc--${riskInfo.tone}`"
    >
      <ShieldCheck :size="12" />
      <span>{{ riskDesc }}</span>
    </div>

    <!-- 待确认：合并原命令审查卡（风险说明/影响/目标 + 确认与取消按钮） -->
    <template v-if="awaitingConfirm">
      <div class="rcm-confirm-hint">
        <ShieldCheck :size="12" />
        <span>该命令需要人工确认后才会执行</span>
      </div>
      <div
        v-if="command?.explanation"
        class="rcm-risk-desc"
        :class="confirmRisk ? `rcm-risk-desc--${confirmRisk.tone}` : ''"
      >
        <ShieldCheck :size="12" />
        <span>{{ command.explanation }}</span>
      </div>
      <div v-if="command?.impact" class="rcm-impact">
        <ChevronRight :size="12" />
        <span>{{ command.impact }}</span>
      </div>
      <div v-if="command?.serverNames?.length" class="ops-mono rcm-meta">
        <span>目标：{{ command.serverNames.join('、') }}</span>
      </div>
      <div class="rcm-confirm-actions">
        <button class="confirm-btn" type="button" @click="onConfirm">确认执行</button>
        <button class="cancel-btn" type="button" @click="onCancel">取消</button>
      </div>
    </template>

    <!-- 后台运行提示 -->
    <div v-if="effectiveStatus === 'detached_running'" class="rcm-detached-hint">
      命令已转入后台运行，可刷新查看最新输出或停止执行。
    </div>

    <!-- 命令文本 -->
    <div v-if="commandText" class="rcm-section">
      <div class="rcm-section-head">
        <span class="ops-mono-tag ops-text-faint rcm-label">命令</span>
        <button class="rcm-copy-btn" type="button" @click="copyCommand">
          <component :is="copied ? Check : Copy" :size="11" />
          {{ copied ? '已复制' : '复制' }}
        </button>
      </div>
      <pre class="ops-mono rcm-pre rcm-pre--cmd">{{ commandText }}</pre>
    </div>

    <!-- 控制台输出 -->
    <div v-if="consoleText" class="rcm-section">
      <div class="rcm-section-head">
        <span class="ops-mono-tag ops-text-faint rcm-label">控制台输出</span>
        <span v-if="polling" class="ops-mono-tag ops-text-faint rcm-auto-hint">
          <Loader2 :size="10" class="ops-animate-spin" />
          自动刷新中
        </span>
      </div>
      <div ref="consoleRef" class="rcm-console" @scroll="handleConsoleScroll">
        <pre class="ops-mono rcm-pre">{{ consoleText }}</pre>
      </div>
    </div>
    <div v-else-if="isRunning" class="rcm-waiting">
      <Loader2 :size="12" class="ops-animate-spin" />
      等待输出…
    </div>

    <!-- 操作按钮（转后台拿到执行 ID 后可刷新/停止） -->
    <div v-if="isRunning && canPoll" class="rcm-actions">
      <button type="button" class="rcm-btn" @click="refreshOutput()">立即刷新</button>
      <button type="button" class="rcm-btn rcm-btn--danger" @click="stopCommand">停止命令</button>
    </div>

    <!-- 元信息 -->
    <div
      v-if="workingDir || tool.executorId || exitCode !== undefined"
      class="ops-mono rcm-meta"
    >
      <span v-if="workingDir">工作目录: {{ workingDir }}</span>
      <span v-if="tool.executorId">执行ID: {{ tool.executorId }}</span>
      <span v-if="exitCode !== undefined">exit {{ exitCode }}</span>
    </div>
  </div>
</template>

<style scoped lang="scss">
.run-cmd-card {
  overflow: hidden;
  border-radius: var(--app-radius-sm);
  border: 1px solid var(--app-line-dark);
  border-left: 3px solid var(--app-text-tertiary);
  background: var(--app-white);
  padding: 10px 12px;
  display: flex;
  flex-direction: column;
  gap: 8px;

  &--info {
    border-left-color: var(--app-accent);
  }

  &--warn {
    border-left-color: var(--app-warning);
  }

  &--ok {
    border-left-color: var(--app-success, var(--app-accent));
  }

  &--danger {
    border-left-color: var(--app-danger);
  }
}

.rcm-head {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
}

.rcm-title {
  font-size: 12px;
  font-weight: 600;
  color: var(--app-accent);
}

.rcm-async-tag {
  border-radius: var(--app-radius-xs);
  background: rgba(var(--app-accent-rgb), 0.1);
  padding: 2px 6px;
  color: var(--app-accent);
}

.rcm-duration {
  margin-left: auto;
  font-size: 12px;
  color: var(--app-text-tertiary);
}

.rcm-desc {
  font-size: 12px;
  line-height: 1.6;
  color: var(--app-text-secondary);
}

.rcm-risk-desc {
  display: flex;
  align-items: flex-start;
  gap: 6px;
  border-radius: var(--app-radius-xs);
  border: 1px solid var(--app-line);
  background: var(--app-bg-muted);
  padding: 6px 10px;
  font-size: 12px;
  line-height: 1.6;
  color: var(--app-text-secondary);

  &--danger {
    border-color: rgba(var(--app-danger-rgb), 0.35);
    background: rgba(var(--app-danger-rgb), 0.06);
    color: var(--app-danger);
  }

  &--warn {
    border-color: rgba(var(--app-warning-rgb), 0.35);
    background: rgba(var(--app-warning-rgb), 0.06);
    color: var(--app-warning);
  }

  &--ok {
    border-color: rgba(var(--app-success-rgb), 0.3);
    background: rgba(var(--app-success-rgb), 0.06);
    color: var(--app-success);
  }
}

.rcm-detached-hint {
  border-radius: var(--app-radius-xs);
  border: 1px solid rgba(var(--app-warning-rgb), 0.3);
  background: rgba(var(--app-warning-rgb), 0.06);
  padding: 6px 10px;
  font-size: 12px;
  color: var(--app-warning);
}

.rcm-confirm-hint {
  display: flex;
  align-items: center;
  gap: 6px;
  border-radius: var(--app-radius-xs);
  border: 1px solid rgba(var(--app-warning-rgb), 0.35);
  background: rgba(var(--app-warning-rgb), 0.08);
  padding: 6px 10px;
  font-size: 12px;
  color: var(--app-warning);
}

.rcm-impact {
  display: flex;
  align-items: flex-start;
  gap: 6px;
  border-radius: var(--app-radius-xs);
  border: 1px solid rgba(var(--app-danger-rgb), 0.3);
  background: rgba(var(--app-danger-rgb), 0.06);
  padding: 6px 10px;
  font-size: 12px;
  line-height: 1.6;
  color: var(--app-warning);
}

.rcm-confirm-actions {
  display: flex;
  gap: 8px;
  justify-content: flex-end;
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

.rcm-section {
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.rcm-section-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
}

.rcm-label {
  font-size: 12px;
}

.rcm-auto-hint {
  display: inline-flex;
  align-items: center;
  gap: 4px;
}

.rcm-pre {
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

  &--cmd {
    border: 1px solid var(--app-line-dark);
    color: var(--app-text);
  }
}

.rcm-console {
  max-height: 320px;
  overflow-y: auto;
  border-radius: var(--app-radius-xs);
  border: 1px solid var(--app-line-dark);
  background: var(--app-bg-muted);

  &::-webkit-scrollbar {
    width: 6px;
  }

  &::-webkit-scrollbar-thumb {
    border-radius: var(--app-radius-xs);
    background: rgba(var(--app-text-rgb), 0.18);
  }

  &::-webkit-scrollbar-track {
    background: transparent;
  }
}

.rcm-waiting {
  display: flex;
  align-items: center;
  gap: 6px;
  border-radius: var(--app-radius-xs);
  border: 1px solid var(--app-line);
  background: var(--app-bg-muted);
  padding: 12px;
  justify-content: center;
  font-size: 12px;
  color: var(--app-text-tertiary);
}

.rcm-actions {
  display: flex;
  gap: 8px;
}

.rcm-btn {
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-xs);
  background: var(--app-white);
  padding: 4px 12px;
  font-family: var(--app-code-font-family);
  font-size: 12px;
  color: var(--app-text-secondary);
  cursor: pointer;
  transition: background 0.2s, color 0.2s;

  &:hover {
    background: var(--app-bg-hover);
    color: var(--app-text);
  }

  &--danger {
    border-color: var(--app-danger);
    background: var(--app-danger);
    color: var(--app-white);

    &:hover {
      opacity: 0.88;
      color: var(--app-white);
    }
  }
}

.rcm-copy-btn {
  display: flex;
  align-items: center;
  gap: 4px;
  border: none;
  border-radius: var(--app-radius-xs);
  background: transparent;
  padding: 2px 6px;
  font-family: var(--app-code-font-family);
  font-size: 12px;
  color: var(--app-text-secondary);
  cursor: pointer;

  &:hover {
    background: var(--app-bg-hover);
    color: var(--app-text);
  }
}

.rcm-meta {
  display: flex;
  gap: 12px;
  flex-wrap: wrap;
  font-size: 12px;
  color: var(--app-text-tertiary);
  word-break: break-all;
}
</style>