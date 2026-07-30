<script setup lang="ts">
import { ref, computed } from 'vue'
import {
    User,
    Bot,
    Terminal,
    ShieldCheck,
    Copy,
    Check,
    Loader2,
    ChevronRight,
} from 'lucide-vue-next'
import Badge from './Badge.vue'
import MarkdownContent from './MarkdownContent.vue'
import { riskMeta, execMeta, formatTime } from '../meta'
import type { ChatMessage } from '../types'

const props = defineProps<{
  message: ChatMessage
  serverName?: string
}>()

const emit = defineEmits<{
  confirm: [messageId: string]
  cancel: [messageId: string]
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

function onCancel() {
    const id = props.message.command?.messageId
    if (id) emit('cancel', id)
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

      <!-- 文本内容（助手消息按 Markdown 流式渲染，用户消息纯文本） -->
      <div class="bubble" :class="isUser ? 'bubble--user' : 'bubble--agent'">
        <MarkdownContent
          v-if="!isUser"
          :markdown="message.content"
          :animate="!!message.streaming"
        />
        <template v-else>{{ message.content }}</template>
      </div>

      <!-- 命令审查卡 -->
      <div v-if="message.command" class="cmd-card">
        <div class="cmd-head">
          <div class="cmd-head-left">
            <Terminal :size="13" class="ops-tone-accent" />
            <span class="ops-mono-tag ops-text-muted">{{ message.command.intent }}</span>
          </div>
          <Badge kind="risk" :value="message.command.risk" />
        </div>
        <div class="cmd-body">
          <pre class="ops-mono ops-cursor-block cmd-text">{{ message.command.text }}</pre>
          <div v-if="message.command.serverNames?.length" class="ops-mono-tag cmd-servers">
            目标：{{ message.command.serverNames.join('、') }}
          </div>
        </div>
        <div v-if="risk" class="cmd-risk">
          <div class="risk-line">
            <ShieldCheck :size="13" class="risk-icon" :class="`ops-tone-${risk.tone}`" />
            <span>{{ risk.desc }} · {{ message.command.explanation }}</span>
          </div>
          <div v-if="message.command.impact" class="impact-line">
            <ChevronRight :size="13" class="risk-icon" />
            <span>{{ message.command.impact }}</span>
          </div>
        </div>
        <div class="cmd-actions">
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
    background: var(--app-bg-muted);
    color: var(--app-text);
  }

  &--agent {
    background: var(--app-white);
    color: var(--app-text-soft);
    border: 1px solid var(--app-line-dark);
  }
}

.cmd-card {
  margin-top: 8px;
  overflow: hidden;
  border-radius: var(--app-radius-sm);
  border: 1px solid var(--app-line-dark);
  background: var(--app-white);
}

.cmd-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  border-bottom: 1px solid var(--app-line-dark);
  background: var(--app-bg-muted);
  padding: 8px 12px;
}

.cmd-head-left {
  display: flex;
  align-items: center;
  gap: 8px;
}

.cmd-body {
  padding: 10px 12px;
}

.cmd-text {
  overflow-x: auto;
  font-size: 13px;
  line-height: 1.6;
  color: var(--app-accent);
  margin: 0;
  white-space: pre-wrap;
  word-break: break-all;
}

.cmd-risk {
  border-top: 1px solid var(--app-line);
  padding: 8px 12px;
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

.risk-icon {
  margin-top: 2px;
  flex-shrink: 0;
}

.cmd-actions {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  gap: 8px;
  border-top: 1px solid var(--app-line);
  padding: 6px 12px;
}

.cmd-servers {
  margin-top: 6px;
  color: var(--app-text-tertiary);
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
