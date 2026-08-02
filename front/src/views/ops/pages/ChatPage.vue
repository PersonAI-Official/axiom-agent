<script setup lang="ts">
import { ref, computed, nextTick, watch, onMounted } from 'vue'
import {
    Send,
    Plus,
    MessageSquare,
    Zap,
    CornerDownLeft,
    Search,
    Archive,
    Square,
} from 'lucide-vue-next'
import ChatMessage from '../components/ChatMessage.vue'
import ServerMultiSelect from '../components/ServerMultiSelect.vue'
import { useOpsChatStore } from '../stores/chat'
import { useOpsServersStore } from '../stores/servers'
import { formatTime, riskMeta } from '../meta'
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
const scrollRef = ref<HTMLElement | null>(null)

const isResponding = computed(() => !!chat.current?.isResponding)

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

async function newSession() {
    const first = servers.servers[0]
    await chat.newSession(first ? [first.id] : [], '新会话')
}

async function scrollToBottom() {
    await nextTick()
    if (scrollRef.value) scrollRef.value.scrollTop = scrollRef.value.scrollHeight
}

watch(
    () => chat.current?.messages.length,
    () => scrollToBottom()
)

onMounted(() => {
    void chat.init()
})
</script>

<template>
  <div class="chat-page">
    <!-- 上下文侧栏 -->
    <aside class="chat-aside">
      <!-- 会话历史 -->
      <div class="ops-card session-card">
        <div class="session-head">
          <span class="ops-mono-tag ops-text-muted">会话历史</span>
          <div class="session-head-actions">
            <button
              class="head-icon-btn"
              :class="{ 'head-icon-btn--active': chat.showArchived }"
              :title="chat.showArchived ? '隐藏已归档' : '显示已归档'"
              @click="chat.showArchived = !chat.showArchived"
            >
              <Archive :size="13" />
            </button>
            <button class="head-icon-btn head-icon-btn--accent" title="新建会话" @click="newSession">
              <Plus :size="13" />
            </button>
          </div>
        </div>
        <div class="session-search">
          <div class="session-search-inner">
            <Search :size="12" class="session-search-icon" />
            <input
              v-model="chat.keyword"
              class="ops-input ops-mono session-search-input"
              placeholder="搜索会话…"
            />
          </div>
        </div>
        <div class="session-list">
          <button
            v-for="s in chat.visibleSessions"
            :key="s.id"
            class="session-item"
            :class="{
              'session-item--active': s.id === chat.currentId,
              'session-item--archived': s.archived,
            }"
            :title="s.archived ? '双击恢复会话' : '双击归档会话'"
            @click="chat.select(s.id)"
            @dblclick="chat.toggleArchive(s.id)"
          >
            <div class="session-title-row">
              <MessageSquare :size="11" class="ops-text-faint" />
              <span class="ops-mono session-title">{{ s.title }}</span>
              <Archive v-if="s.archived" :size="11" class="session-archive-icon" />
            </div>
            <span class="ops-mono-tag session-time">{{ formatTime(s.updatedAt) }}</span>
          </button>
          <div v-if="!chat.visibleSessions.length" class="ops-mono-tag session-empty">
            {{ chat.keyword ? '无匹配会话' : '暂无会话' }}
          </div>
        </div>
      </div>

      <!-- 快捷指令 -->
      <div class="ops-card quick-card">
        <div class="ops-mono-tag quick-label">
          <Zap :size="12" class="ops-tone-warn" /> 快捷指令
        </div>
        <div class="quick-list">
          <button
            v-for="t in quickTemplates"
            :key="t.id"
            class="quick-chip"
            @click="send(t.prompt)"
          >
            <span class="ops-dot" :class="`ops-dot--${riskMeta[t.risk].tone}`" />
            {{ t.label }}
          </button>
        </div>
      </div>
    </aside>

    <!-- 对话主区 -->
    <section class="ops-card chat-main">
      <!-- 对话头 -->
      <div class="chat-head">
        <div class="chat-head-left">
          <span class="ops-mono chat-title">{{ chat.current?.title ?? '新会话' }}</span>
          <span class="ops-mono-tag ops-text-faint">{{ chat.current?.messages.length ?? 0 }} 条消息</span>
        </div>
        <ServerMultiSelect v-model="selectedServerIds" :servers="servers.servers" />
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
  gap: 16px;
  height: 100%;
}

.chat-aside {
  display: none;
  width: 256px;
  flex-shrink: 0;
  flex-direction: column;
  gap: 16px;

  @media (min-width: 1024px) {
    display: flex;
  }
}

.session-card {
  display: flex;
  flex: 1;
  flex-direction: column;
  overflow: hidden;
}

.session-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  border-bottom: 1px solid var(--app-line-dark);
  padding: 8px 12px;
}

.session-head-actions {
  display: flex;
  align-items: center;
  gap: 4px;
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

  &--accent {
    color: var(--app-accent);
  }

  &--active {
    color: var(--app-accent);
    background: rgba(var(--app-accent-rgb), 0.1);
  }
}

.session-search {
  padding: 8px 8px 0;
}

.session-search-inner {
  position: relative;
}

.session-search-icon {
  position: absolute;
  left: 10px;
  top: 50%;
  transform: translateY(-50%);
  color: var(--app-text-tertiary);
  pointer-events: none;
}

.session-search-input {
  height: 28px;
  padding: 0 10px 0 28px;
  font-size: 12px;
  box-sizing: border-box;
}

.session-empty {
  padding: 16px 0;
  text-align: center;
  color: var(--app-text-tertiary);
}

.session-list {
  flex: 1;
  overflow-y: auto;
  padding: 8px;
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.session-item {
  display: flex;
  width: 100%;
  flex-direction: column;
  gap: 4px;
  border: 1px solid transparent;
  border-radius: var(--app-radius-xs);
  background: transparent;
  padding: 8px 10px;
  text-align: left;
  cursor: pointer;
  transition: background 0.2s;

  &:hover {
    background: var(--app-bg-hover);
  }

  &--active {
    background: rgba(var(--app-accent-rgb), 0.1);
    border-color: rgba(var(--app-accent-rgb), 0.25);

    .session-title {
      color: var(--app-accent);
    }
  }

  &--archived {
    opacity: 0.55;
  }
}

.session-archive-icon {
  flex-shrink: 0;
  color: var(--app-text-tertiary);
}

.session-title-row {
  display: flex;
  align-items: center;
  gap: 6px;
}

.session-title {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 12px;
  color: var(--app-text-soft);
}

.session-time {
  padding-left: 17px;
  color: var(--app-text-tertiary);
}

.quick-card {
  padding: 12px;
}

.quick-label {
  margin-bottom: 8px;
  display: flex;
  align-items: center;
  gap: 6px;
  color: var(--app-text-secondary);
}

.quick-list {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

.quick-chip {
  display: flex;
  align-items: center;
  gap: 6px;
  border-radius: 4px;
  border: 1px solid var(--app-line-dark);
  background: var(--app-bg-muted);
  padding: 4px 8px;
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

.chat-title {
  font-size: 14px;
  font-weight: 600;
  color: var(--app-text);
}

.message-flow {
  flex: 1;
  overflow-y: auto;
  padding: 16px;
  display: flex;
  flex-direction: column;
  gap: 20px;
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
