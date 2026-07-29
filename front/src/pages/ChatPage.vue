<script setup lang="ts">
import { ref, computed, nextTick, watch } from "vue"
import {
  Send,
  Plus,
  MessageSquare,
  Zap,
  CornerDownLeft,
} from "lucide-vue-next"
import ChatMessage from "@/components/ChatMessage.vue"
import ServerMultiSelect from "@/components/ServerMultiSelect.vue"
import { useChatStore } from "@/stores/chat"
import { useServersStore } from "@/stores/servers"
import { formatTime } from "@/composables/useMeta"
import type { QuickTemplate, RiskLevel } from "@/types"

// 快捷指令模板（原 mock 数据内联为页面常量）
const quickTemplates: QuickTemplate[] = [
  { id: "q1", label: "磁盘占用", prompt: "查看磁盘占用情况", risk: "readonly" },
  { id: "q2", label: "内存状态", prompt: "看一下内存使用情况", risk: "readonly" },
  { id: "q3", label: "重启 Nginx", prompt: "重启 nginx 服务", risk: "high" },
  { id: "q4", label: "查慢日志", prompt: "检查最近的慢查询日志", risk: "readonly" },
  { id: "q5", label: "清理日志", prompt: "清理 7 天前的日志文件", risk: "high" },
  { id: "q6", label: "进程 TOP", prompt: "查看 CPU 占用最高的进程", risk: "readonly" },
]

const chat = useChatStore()
const servers = useServersStore()

const input = ref("")
const sending = ref(false)
const scrollRef = ref<HTMLElement | null>(null)

// 目标服务器多选（绑定到当前会话）
const selectedServerIds = computed<string[]>({
  get: () => chat.current?.serverIds ?? [],
  set: (v) => {
    if (chat.current) chat.current.serverIds = v
  },
})

const selectedServers = computed(() =>
  selectedServerIds.value
    .map((id) => servers.servers.find((s) => s.id === id))
    .filter(Boolean) as { id: string; name: string }[]
)

// 消息上展示的目标标签
const targetLabel = computed(() => {
  const n = selectedServers.value.length
  if (n === 0) return undefined
  if (n === 1) return selectedServers.value[0].name
  return `${selectedServers.value[0].name} +${n - 1}`
})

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
  chat.newSession(first ? [first.id] : [], "新会话")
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
            v-for="t in quickTemplates"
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
      <div class="flex h-auto shrink-0 flex-wrap items-center justify-between gap-2 border-b border-base-400 px-4 py-2.5">
        <div class="flex items-center gap-2">
          <span class="font-mono text-sm font-semibold text-ink">{{ chat.current?.title ?? '新会话' }}</span>
          <span class="mono-tag text-ink-faint">{{ chat.current?.messages.length ?? 0 }} 条消息</span>
        </div>
        <!-- 目标服务器多选 -->
        <ServerMultiSelect v-model="selectedServerIds" :servers="servers.servers" />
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
              v-for="t in quickTemplates.slice(0, 3)"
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
          :server-name="targetLabel"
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
