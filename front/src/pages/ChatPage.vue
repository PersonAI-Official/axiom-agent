<script setup lang="ts">
import { ref, computed, nextTick, watch } from "vue"
import {
  Send,
  Plus,
  Server as ServerIcon,
  MessageSquare,
  Zap,
  CornerDownLeft,
} from "lucide-vue-next"
import ChatMessage from "@/components/ChatMessage.vue"
import Badge from "@/components/Badge.vue"
import { useChatStore } from "@/stores/chat"
import { useServersStore } from "@/stores/servers"
import { mockQuickTemplates } from "@/mock"
import { formatTime } from "@/composables/useMeta"
import type { RiskLevel } from "@/types"

const chat = useChatStore()
const servers = useServersStore()

const input = ref("")
const sending = ref(false)
const scrollRef = ref<HTMLElement | null>(null)

const currentServer = computed(() =>
  chat.current ? servers.servers.find((s) => s.id === chat.current.serverId) : undefined
)

const riskDot: Record<RiskLevel, string> = {
  readonly: "bg-info",
  low: "bg-teal",
  high: "bg-amber",
  forbidden: "bg-danger",
}

async function send(text?: string) {
  const content = (text ?? input.value).trim()
  if (!content || sending.value) return
  input.value = ""
  sending.value = true
  await chat.send(content)
  sending.value = false
  await scrollToBottom()
}

function newSession() {
  const first = servers.servers[0]
  if (first) chat.newSession(first.id, first.name)
}

async function scrollToBottom() {
  await nextTick()
  if (scrollRef.value) scrollRef.value.scrollTop = scrollRef.value.scrollHeight
}

watch(
  () => chat.current?.messages.length,
  () => scrollToBottom()
)
</script>

<template>
  <div class="flex h-[calc(100vh-4rem)] gap-4">
    <!-- 上下文侧栏 -->
    <aside class="hidden w-64 shrink-0 flex-col gap-4 lg:flex">
      <!-- 当前服务器 -->
      <div class="card p-3">
        <div class="mono-tag mb-2 text-ink-muted">目标服务器</div>
        <div class="flex items-center gap-2.5 rounded-md bg-base-600/50 px-2.5 py-2">
          <div class="grid h-7 w-7 place-items-center rounded-md bg-teal/10 text-teal ring-1 ring-teal/25">
            <ServerIcon :size="14" />
          </div>
          <div class="min-w-0 flex-1">
            <div class="truncate font-mono text-xs text-ink">{{ currentServer?.name ?? '未选择' }}</div>
            <div class="mono-tag text-ink-faint">{{ currentServer?.ip ?? '—' }}</div>
          </div>
          <Badge v-if="currentServer" kind="status" :value="currentServer.status" />
        </div>
      </div>

      <!-- 会话历史 -->
      <div class="card flex flex-1 flex-col overflow-hidden">
        <div class="flex items-center justify-between border-b border-base-400 px-3 py-2">
          <span class="mono-tag text-ink-muted">会话历史</span>
          <button class="grid h-6 w-6 place-items-center rounded text-teal hover:bg-base-500" @click="newSession">
            <Plus :size="13" />
          </button>
        </div>
        <div class="flex-1 space-y-1 overflow-y-auto p-2">
          <button
            v-for="s in chat.sessions"
            :key="s.id"
            class="flex w-full flex-col gap-1 rounded-md px-2.5 py-2 text-left transition-colors"
            :class="s.id === chat.currentId ? 'bg-teal/10 ring-1 ring-inset ring-teal/25' : 'hover:bg-base-600'"
            @click="chat.select(s.id)"
          >
            <div class="flex items-center gap-1.5">
              <MessageSquare :size="11" class="text-ink-faint" />
              <span class="truncate font-mono text-xs" :class="s.id === chat.currentId ? 'text-teal' : 'text-ink-soft'">{{ s.title }}</span>
            </div>
            <span class="mono-tag pl-3.5 text-ink-faint">{{ formatTime(s.updatedAt) }}</span>
          </button>
        </div>
      </div>

      <!-- 快捷指令 -->
      <div class="card p-3">
        <div class="mono-tag mb-2 flex items-center gap-1.5 text-ink-muted">
          <Zap :size="12" class="text-amber" /> 快捷指令
        </div>
        <div class="flex flex-wrap gap-1.5">
          <button
            v-for="t in mockQuickTemplates"
            :key="t.id"
            class="flex items-center gap-1.5 rounded border border-base-400 bg-base-600 px-2 py-1 font-mono text-[11px] text-ink-soft transition-colors hover:border-teal/40 hover:text-teal"
            @click="send(t.prompt)"
          >
            <span class="h-1.5 w-1.5 rounded-full" :class="riskDot[t.risk]" />
            {{ t.label }}
          </button>
        </div>
      </div>
    </aside>

    <!-- 对话主区 -->
    <section class="card flex min-w-0 flex-1 flex-col overflow-hidden">
      <!-- 对话头 -->
      <div class="flex h-12 shrink-0 items-center justify-between border-b border-base-400 px-4">
        <div class="flex items-center gap-2">
          <span class="font-mono text-sm font-semibold text-ink">{{ chat.current?.title ?? '新会话' }}</span>
          <span v-if="currentServer" class="mono-tag text-ink-faint">· {{ currentServer.name }}</span>
        </div>
        <span class="mono-tag text-ink-faint">{{ chat.current?.messages.length ?? 0 }} 条消息</span>
      </div>

      <!-- 消息流 -->
      <div ref="scrollRef" class="flex-1 space-y-5 overflow-y-auto bg-dots p-4">
        <div v-if="!chat.current?.messages.length" class="flex h-full flex-col items-center justify-center text-center">
          <div class="grid h-14 w-14 place-items-center rounded-xl bg-teal/10 text-teal ring-1 ring-teal/25">
            <MessageSquare :size="22" />
          </div>
          <div class="mt-4 font-mono text-sm font-semibold text-ink">开始一段对话</div>
          <p class="mt-1.5 max-w-xs text-xs text-ink-muted">
            用自然语言描述你要做的事，AXIOM 会自动生成命令、审查风险并执行。
          </p>
          <div class="mt-4 flex flex-wrap justify-center gap-1.5">
            <button
              v-for="t in mockQuickTemplates.slice(0, 3)"
              :key="t.id"
              class="rounded border border-base-400 bg-base-700 px-2.5 py-1 font-mono text-[11px] text-ink-soft hover:border-teal/40 hover:text-teal"
              @click="send(t.prompt)"
            >
              {{ t.prompt }}
            </button>
          </div>
        </div>

        <ChatMessage
          v-for="m in chat.current?.messages"
          :key="m.id"
          :message="m"
          :server-name="currentServer?.name"
        />
      </div>

      <!-- 输入区 -->
      <div class="shrink-0 border-t border-base-400 p-3">
        <div class="relative rounded-lg border border-base-400 bg-base-900/60 focus-within:border-teal/50">
          <textarea
            v-model="input"
            rows="2"
            class="block w-full resize-none bg-transparent px-3 py-2.5 pr-24 text-sm text-ink placeholder:text-ink-faint focus:outline-none"
            placeholder="描述你要执行的操作，如「重启 nginx」「看一下磁盘占用」…"
            @keydown.enter.exact.prevent="send()"
          />
          <div class="absolute bottom-2 right-2 flex items-center gap-2">
            <span class="hidden items-center gap-1 font-mono text-[10px] text-ink-faint sm:flex">
              <CornerDownLeft :size="11" /> 发送
            </span>
            <button
              class="btn-teal h-8 px-3 text-xs"
              :disabled="!input.trim() || sending"
              @click="send()"
            >
              <Send :size="13" />
              {{ sending ? '处理中' : '发送' }}
            </button>
          </div>
        </div>
        <div class="mt-1.5 flex items-center justify-between px-1">
          <span class="mono-tag text-ink-faint">高风险命令将要求二次确认</span>
          <span class="mono-tag text-ink-faint">powered by gateway</span>
        </div>
      </div>
    </section>
  </div>
</template>
