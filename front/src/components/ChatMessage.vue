<script setup lang="ts">
import { ref, computed } from "vue"
import {
  User,
  Bot,
  Terminal,
  ShieldCheck,
  Copy,
  Check,
  Loader2,
  ChevronRight,
} from "lucide-vue-next"
import Badge from "@/components/Badge.vue"
import { riskMeta, execMeta, formatTime } from "@/composables/useMeta"
import type { ChatMessage } from "@/types"

const props = defineProps<{
  message: ChatMessage
  serverName?: string
}>()

const isUser = computed(() => props.message.role === "user")
const risk = computed(() => (props.message.command ? riskMeta[props.message.command.risk] : null))
const result = computed(() => props.message.result)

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
  <div class="flex animate-floatIn gap-3" :class="isUser ? 'flex-row-reverse' : ''">
    <!-- 头像 -->
    <div
      class="grid h-8 w-8 shrink-0 place-items-center rounded-md ring-1"
      :class="isUser
        ? 'bg-base-600 text-ink-soft ring-base-400'
        : 'bg-teal/10 text-teal ring-teal/25'"
    >
      <component :is="isUser ? User : Bot" :size="15" :stroke-width="1.75" />
    </div>

    <!-- 内容 -->
    <div class="min-w-0 max-w-[78%] flex-1">
      <div class="mb-1 flex items-center gap-2" :class="isUser ? 'flex-row-reverse' : ''">
        <span class="font-mono text-xs font-semibold" :class="isUser ? 'text-ink-soft' : 'text-teal'">
          {{ isUser ? '你' : 'AXIOM' }}
        </span>
        <span v-if="!isUser && serverName" class="mono-tag text-ink-faint">on {{ serverName }}</span>
        <span class="mono-tag text-ink-faint">{{ formatTime(message.ts) }}</span>
      </div>

      <!-- 文本内容 -->
      <div
        class="rounded-lg px-3.5 py-2.5 text-sm leading-relaxed"
        :class="isUser
          ? 'bg-base-600 text-ink'
          : 'bg-base-700 text-ink-soft border border-base-400'"
      >
        {{ message.content }}
      </div>

      <!-- 命令审查卡 -->
      <div v-if="message.command" class="mt-2 overflow-hidden rounded-lg border border-base-400 bg-base-700">
        <!-- 命令头 -->
        <div class="flex items-center justify-between border-b border-base-400 bg-base-900/50 px-3 py-2">
          <div class="flex items-center gap-2">
            <Terminal :size="13" class="text-teal" />
            <span class="mono-tag text-ink-muted">{{ message.command.intent }}</span>
          </div>
          <Badge kind="risk" :value="message.command.risk" />
        </div>
        <!-- 命令正文 -->
        <div class="px-3 py-2.5">
          <pre class="cursor-block overflow-x-auto font-mono text-[13px] leading-relaxed text-teal-soft">{{ message.command.text }}</pre>
        </div>
        <!-- 风险说明 -->
        <div v-if="risk" class="border-t border-base-400/60 px-3 py-2">
          <div class="flex items-start gap-2 text-xs text-ink-muted">
            <ShieldCheck :size="13" class="mt-0.5 shrink-0" :class="risk.text" />
            <span>{{ risk.desc }} · {{ message.command.explanation }}</span>
          </div>
          <div v-if="message.command.impact" class="mt-1.5 flex items-start gap-2 text-xs text-amber/90">
            <ChevronRight :size="13" class="mt-0.5 shrink-0" />
            <span>{{ message.command.impact }}</span>
          </div>
        </div>
        <!-- 复制按钮 -->
        <div class="flex items-center justify-end border-t border-base-400/60 px-3 py-1.5">
          <button class="flex items-center gap-1 rounded px-2 py-1 font-mono text-[11px] text-ink-muted hover:bg-base-500 hover:text-ink" @click="copyCmd">
            <component :is="copied ? Check : Copy" :size="11" />
            {{ copied ? '已复制' : '复制命令' }}
          </button>
        </div>
      </div>

      <!-- 执行结果 -->
      <div v-if="result" class="mt-2 overflow-hidden rounded-lg border border-base-400 bg-base-900">
        <div class="flex items-center justify-between border-b border-base-400 px-3 py-2">
          <div class="flex items-center gap-2">
            <span class="h-1.5 w-1.5 rounded-full" :class="[execMeta[result.status].dot, result.status === 'pending' && 'animate-breathe']" />
            <span class="mono-tag" :class="execMeta[result.status].text">{{ execMeta[result.status].label }}</span>
          </div>
          <div class="flex items-center gap-3 font-mono text-[11px] text-ink-faint">
            <span>exit {{ result.exitCode }}</span>
            <span>{{ result.duration }}ms</span>
          </div>
        </div>
        <pre class="overflow-x-auto px-3 py-2.5 font-mono text-[13px] leading-relaxed text-ink-soft">{{ result.output }}</pre>
      </div>

      <!-- 执行中 -->
      <div v-if="message.pending" class="mt-2 flex items-center gap-2 rounded-lg border border-info/30 bg-info/5 px-3 py-2 text-xs text-info">
        <Loader2 :size="13" class="animate-spin" />
        正在执行命令…
      </div>
    </div>
  </div>
</template>
