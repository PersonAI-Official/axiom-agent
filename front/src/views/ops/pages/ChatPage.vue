<script setup lang="ts">
import { ref, computed, nextTick, watch, onMounted } from 'vue'
import {
    Send,
    MessageSquare,
    CornerDownLeft,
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
} from 'lucide-vue-next'
import ChatMessage from '../components/ChatMessage.vue'
import ServerMultiSelect from '../components/ServerMultiSelect.vue'
import { useOpsChatStore } from '../stores/chat'
import { useOpsServersStore } from '../stores/servers'
import type { QuickTemplate } from '../types'

const quickTemplates: QuickTemplate[] = [
    { id: 'q1', label: '磁盘占用', prompt: '查看磁盘占用情况', risk: 'safe' },
    { id: 'q2', label: '内存状态', prompt: '看一下内存使用情况', risk: 'safe' },
    { id: 'q3', label: '重启 Nginx', prompt: '重启 nginx 服务', risk: 'high' },
    { id: 'q4', label: '查慢日志', prompt: '检查最近的慢查询日志', risk: 'safe' },
    { id: 'q5', label: '清理日志', prompt: '清理 7 天前的日志文件', risk: 'high' },
    { id: 'q6', label: '进程 TOP', prompt: '查看 CPU 占用最高的进程', risk: 'safe' },
]

const chat = useOpsChatStore()
const servers = useOpsServersStore()

const input = ref('')
const sending = ref(false)
const stopping = ref(false)
const exporting = ref(false)
const scrollRef = ref<HTMLElement | null>(null)

const isResponding = computed(() => !!chat.current?.isResponding)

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
        title: '定时任务',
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
        desc: '支持会话搜索、收藏、导出与归档，快速复用历史运维上下文。',
    },
]

async function createSession() {
    if (!servers.servers.length) {
        await servers.load().catch(() => {})
    }
    const first = servers.servers[0]
    await chat.newSession(first ? [first.id] : [], '新会话')
}

// 目标服务器多选（绑定到当前会话，持久化到后端）
const selectedServerIds = computed<string[]>({
    get: () => chat.current?.serverIds ?? [],
    set: (v) => {
        void chat.bindServers(v)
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

async function send(text?: string) {
    const content = (text ?? input.value).trim()
    if (!content || sending.value) return
    input.value = ''
    sending.value = true
    try {
        await chat.send(content)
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

async function exportCurrentSession() {
    const session = chat.current
    if (!session || exporting.value) return
    exporting.value = true
    try {
        const md = await chat.exportSession(session.id)
        const blob = new Blob([md], { type: 'text/markdown;charset=utf-8' })
        const url = URL.createObjectURL(blob)
        const a = document.createElement('a')
        a.href = url
        a.download = `${session.title || '会话'}.md`
        document.body.appendChild(a)
        a.click()
        document.body.removeChild(a)
        URL.revokeObjectURL(url)
    } finally {
        exporting.value = false
    }
}

async function scrollToBottom() {
    await nextTick()
    if (scrollRef.value) scrollRef.value.scrollTop = scrollRef.value.scrollHeight
}

watch(
    () => chat.current?.messages.length,
    () => scrollToBottom()
)

// AI 回复指示器出现/消失时滚动到底部，避免遮挡最新消息
watch(showResponding, () => scrollToBottom())

onMounted(() => {
    void chat.init()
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
          <span class="ops-mono chat-title">{{ chat.current?.title ?? '新会话' }}</span>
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
          <ServerMultiSelect v-model="selectedServerIds" :servers="servers.servers" />
        </div>
      </div>

      <!-- 消息流 -->
      <div ref="scrollRef" class="ops-bg-dots message-flow">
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
              v-for="t in quickTemplates.slice(0, 3)"
              :key="t.id"
              class="empty-prompt-chip"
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
          @confirm="chat.confirm"
          @cancel="(id: string, reason?: string) => chat.cancel(id, reason)"
        />

        <!-- AI 正在回复中（RUN_STARTED 起到 RUN_FINISHED/RUN_ERROR 止，输出空窗期展示） -->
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
          </div>
        </div>
      </div>

      <!-- 输入区 -->
      <div class="input-area">
        <div class="input-box">
          <textarea
            v-model="input"
            rows="2"
            class="chat-textarea"
            placeholder="描述你要执行的操作，如「重启 nginx」「看一下磁盘占用」…"
            @keydown.enter.exact.prevent="send()"
          />
          <div class="input-actions">
            <span v-if="!isResponding" class="ops-mono send-hint">
              <CornerDownLeft :size="11" /> 发送
            </span>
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
              v-else
              class="ops-btn-primary send-btn"
              :disabled="!input.trim() || sending"
              @click="send()"
            >
              <Send :size="13" />
              {{ sending ? '处理中' : '发送' }}
            </button>
          </div>
        </div>
        <div class="input-foot">
          <span class="ops-mono-tag ops-text-faint">高风险命令将要求二次确认</span>
          <span class="ops-mono-tag ops-text-faint">powered by person-ai</span>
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
  flex-wrap: wrap;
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
}

.chat-head-right {
  display: flex;
  align-items: center;
  gap: 8px;
}

.chat-title {
  font-size: 14px;
  font-weight: 600;
  color: var(--app-text);
}

.head-icon-btn {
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
  border-radius: 4px;
  border: 1px solid var(--app-line-dark);
  background: var(--app-white);
  padding: 5px 10px;
  font-family: var(--app-code-font-family);
  font-size: 11px;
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

.input-box {
  position: relative;
  border-radius: var(--app-radius-sm);
  border: 1px solid var(--app-line-dark);
  background: var(--app-bg-muted);
  transition: border-color 0.2s;

  &:focus-within {
    border-color: rgba(var(--app-accent-rgb), 0.5);
  }
}

.chat-textarea {
  display: block;
  width: 100%;
  resize: none;
  border: none;
  background: transparent;
  padding: 10px 100px 10px 12px;
  font-size: 14px;
  color: var(--app-text);
  outline: none;
  font-family: inherit;
  box-sizing: border-box;

  &::placeholder {
    color: var(--app-text-placeholder);
  }
}

.input-actions {
  position: absolute;
  bottom: 8px;
  right: 8px;
  display: flex;
  align-items: center;
  gap: 8px;
}

.send-hint {
  display: none;
  align-items: center;
  gap: 4px;
  font-size: 10px;
  color: var(--app-text-tertiary);

  @media (min-width: 640px) {
    display: flex;
  }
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
  margin-top: 6px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 0 4px;
}
</style>
