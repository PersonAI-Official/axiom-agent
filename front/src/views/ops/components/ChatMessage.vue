<script setup lang="ts">
import { ref, computed } from 'vue'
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
} from 'lucide-vue-next'
import Badge from './Badge.vue'
import MarkdownContent from './MarkdownContent.vue'
import SubAgentCard from './SubAgentCard.vue'
import { riskMeta, execMeta, formatTime, type OpsTone } from '../meta'
import type { ChatMessage, ToolCallStatus } from '../types'

const props = defineProps<{
  message: ChatMessage
  serverName?: string
}>()

const emit = defineEmits<{
  confirm: [messageId: string]
  cancel: [messageId: string, reason?: string]
}>()

const isUser = computed(() => props.message.role === 'user')
const risk = computed(() => (props.message.command ? riskMeta[props.message.command.risk] : null))
const result = computed(() => props.message.result)

// 待确认：pending 且未确认、无结果（blocked/cancelled 均已填 result，只显示徽标）
const awaitingConfirm = computed(
    () =>
        !!props.message.command?.messageId &&
    !!props.message.pending &&
    !props.message.confirmed &&
    !props.message.result
)

function onConfirm() {
    const id = props.message.command?.messageId
    if (id) emit('confirm', id)
}

async function onCancel() {
    const id = props.message.command?.messageId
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

// ---- 命令卡片展开/折叠（与工具卡片合并展示） ----
const commandExpanded = ref(false)
function toggleCommand() {
    commandExpanded.value = !commandExpanded.value
}

// ---- 工具调用卡片 ----
const toolStatusMeta: Record<ToolCallStatus, { label: string; tone: OpsTone }> = {
    running: { label: '执行中', tone: 'info' },
    success: { label: '成功', tone: 'ok' },
    failed: { label: '失败', tone: 'danger' },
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

const expandedTools = ref<number[]>([])
function toggleTool(idx: number) {
    // 执行中默认展开，不允许折叠
    const tool = props.message.toolCalls?.[idx]
    if (tool?.status === 'running') return
    const i = expandedTools.value.indexOf(idx)
    if (i >= 0) expandedTools.value.splice(i, 1)
    else expandedTools.value.push(idx)
}
function isToolExpanded(idx: number) {
    // 执行中强制展开；完成后默认折叠，由用户手动展开
    const tool = props.message.toolCalls?.[idx]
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
        <div v-if="reasoningOpen" class="reasoning-body">
          <MarkdownContent
            :markdown="message.reasoning ?? ''"
            :animate="!!message.reasoningStreaming"
          />
        </div>
      </div>

      <!-- 文本内容（助手消息按 Markdown 流式渲染，用户消息纯文本） -->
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
        <!-- 命令卡片（以工具卡片形式展示，与工具执行卡片合并） -->
        <div v-if="message.command" class="tool-card" :class="{ 'tool-card--running': awaitingConfirm }">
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
            <!-- 风险说明 -->
            <div v-if="risk" class="tool-section">
              <div class="risk-line" style="font-size:12px;color:var(--app-text-secondary)">
                <ShieldCheck :size="13" :class="`ops-tone-${risk.tone}`" />
                <span>{{ risk.desc }} · {{ message.command.explanation }}</span>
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
                  <button class="confirm-btn" @click="onConfirm">确认执行</button>
                  <button class="cancel-btn" @click="onCancel">取消</button>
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
        <div
          v-for="(tool, idx) in message.toolCalls"
          :key="tool.id"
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
            <div v-if="!tool.result && tool.stream" class="tool-section">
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
      </div>

      <!-- 执行结果 -->
      <div v-if="result" class="result-card">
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

      <!-- 执行中（已确认，等待执行结果） -->
      <div v-if="message.pending && message.confirmed" class="pending-line">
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
  font-size: 11px;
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
  font-size: 11px;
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
  font-size: 10px;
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
  font-size: 11px;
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
  font-size: 11px;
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
  font-size: 11px;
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
  font-size: 11px;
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
