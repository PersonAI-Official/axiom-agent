<script setup lang="ts">
import { ref, computed, watch, onMounted, onUnmounted, onBeforeUnmount, defineAsyncComponent } from 'vue'
import {
    LayoutDashboard,
    Server,
    CalendarClock,
    Archive,
    ScrollText,
    BarChart3,
    TrendingUp,
    FileClock,
    CircleDot,
    Settings,
    Network,
    Menu,
    Plus,
    MessageSquare,
    Search,
    Star,
    Zap,
    X,
    Sparkles,
} from 'lucide-vue-next'
import apiList from '@/api/apiList'
import type opsApi from '@/api/moudels/ops'
import type serverAuthApi from '@/api/moudels/serverAuth'
import type { OpsGatewayStatus } from '@/api/moudels/ops'
import type { ServerAuthAccountInfo } from '@/api/moudels/serverAuth'
import { useOpsNavStore, type OpsPage } from '../stores/nav'
import { useOpsChatStore } from '../stores/chat'
import { useOpsServersStore, parseMetricTime } from '../stores/servers'
import { formatFullTime, formatTime, riskMeta } from '../meta'
import type { QuickTemplate } from '../types'
import KnowledgeGraphDialog from './KnowledgeGraphDialog.vue'
import ChatPage from '../pages/ChatPage.vue'

const emit = defineEmits<{
    (e: 'open-settings'): void
}>()

const opsNav = useOpsNavStore()
const chat = useOpsChatStore()
const servers = useOpsServersStore()
const isGraphVisible = ref(false)
const showMoreMenu = ref(false)
const $api = apiList as { ops: typeof opsApi; serverAuth: typeof serverAuthApi }

const gateway = ref<OpsGatewayStatus | null>(null)
const account = ref<ServerAuthAccountInfo | null>(null)

const lastSampleText = computed(() =>
    gateway.value?.lastSampleTime
        ? `最近采样 ${formatFullTime(parseMetricTime(gateway.value.lastSampleTime))}`
        : '暂无采样数据'
)

// 当前登录用户名与头像首字母
const userName = computed(() => account.value?.username || '未登录')
const userInitial = computed(() => {
    const name = account.value?.username?.trim()
    if (!name) return 'U'
    return name.charAt(0).toUpperCase()
})

// 快捷指令模板
const quickTemplates: QuickTemplate[] = [
    { id: 'q1', label: '磁盘占用', prompt: '查看磁盘占用情况', risk: 'safe' },
    { id: 'q2', label: '内存状态', prompt: '看一下内存使用情况', risk: 'safe' },
    { id: 'q3', label: '重启 Nginx', prompt: '重启 nginx 服务', risk: 'high' },
    { id: 'q4', label: '查慢日志', prompt: '检查最近的慢查询日志', risk: 'safe' },
    { id: 'q5', label: '清理日志', prompt: '清理 7 天前的日志文件', risk: 'high' },
    { id: 'q6', label: '进程 TOP', prompt: '查看 CPU 占用最高的进程', risk: 'safe' },
]

// 更多菜单项
const moreMenuItems = [
    { key: 'dashboard', label: '运维仪表盘', icon: LayoutDashboard },
    { key: 'servers', label: '服务器管理', icon: Server },
    { key: 'schedule', label: '定时任务', icon: CalendarClock },
    { key: 'backup', label: '文件备份', icon: Archive },
    { key: 'audit', label: '审计日志', icon: ScrollText },
    { key: 'trends', label: '趋势分析', icon: TrendingUp },
    { key: 'reports', label: '报表中心', icon: BarChart3 },
    { key: 'fileVersion', label: '配置版本', icon: FileClock },
    { key: 'graph', label: '图谱记忆', icon: Network },
    { key: 'skill', label: '技能管理', icon: Sparkles },
    { key: 'settings', label: '系统配置', icon: Settings },
]

// 弹窗页面组件（懒加载）
const pageComponents: Record<string, any> = {
    dashboard: defineAsyncComponent(() => import('../pages/DashboardPage.vue')),
    servers: defineAsyncComponent(() => import('../pages/ServersPage.vue')),
    schedule: defineAsyncComponent(() => import('../pages/SchedulePage.vue')),
    backup: defineAsyncComponent(() => import('../pages/BackupPage.vue')),
    audit: defineAsyncComponent(() => import('../pages/AuditPage.vue')),
    trends: defineAsyncComponent(() => import('../pages/TrendsPage.vue')),
    reports: defineAsyncComponent(() => import('../pages/ReportsPage.vue')),
    fileVersion: defineAsyncComponent(() => import('../pages/FileVersionPage.vue')),
    skill: defineAsyncComponent(() => import('../pages/SkillPage.vue')),
}

const modalTitle = computed(() => {
    const item = moreMenuItems.find((m) => m.key === opsNav.modalPage)
    return item?.label ?? ''
})

async function refreshGateway() {
    try {
        gateway.value = await $api.ops.gatewayStatus()
    } catch {
        // 查询失败保持上一次状态
    }
}

async function refreshAccount() {
    try {
        account.value = await $api.serverAuth.getAccountInfo()
    } catch {
        // 未登录或查询失败保持上一次状态
        account.value = null
    }
}

// ---- Quest 列表操作 ----
async function newSession() {
    if (!servers.servers.length) {
        await servers.load().catch(() => {})
    }
    const first = servers.servers[0]
    await chat.newSession(first ? [first.id] : [], '新会话')
}

async function quickSend(prompt: string) {
    if (chat.current?.isResponding) return
    // 点击快捷指令时始终创建新会话，再发送
    await newSession()
    await chat.send(prompt)
}

// ---- 更多菜单 ----
function handleMenuSelect(key: string) {
    showMoreMenu.value = false
    if (key === 'graph') {
        isGraphVisible.value = true
    } else if (key === 'settings') {
        emit('open-settings')
    } else {
        opsNav.go(key as OpsPage)
    }
}

// 点击外部关闭下拉菜单
function onDocClick(e: MouseEvent) {
    const target = e.target as HTMLElement
    if (!target.closest('.more-menu-wrap')) {
        showMoreMenu.value = false
    }
}

let gatewayTimer: ReturnType<typeof setInterval> | undefined
onMounted(() => {
    refreshGateway()
    refreshAccount()
    gatewayTimer = setInterval(refreshGateway, 60_000)
    document.addEventListener('click', onDocClick)
    // 预加载服务器列表，供新建会话使用
    if (!servers.servers.length) {
        servers.load().catch(() => {})
    }
    // 初次打开默认展示运维仪表盘
    opsNav.go('dashboard')
})
onUnmounted(() => {
    if (gatewayTimer) clearInterval(gatewayTimer)
    document.removeEventListener('click', onDocClick)
})

// 页面弹窗：按 ESC 关闭
function onPageKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape') opsNav.closeModal()
}

watch(
    () => opsNav.modalPage,
    (val) => {
        if (val) window.addEventListener('keydown', onPageKeydown)
        else window.removeEventListener('keydown', onPageKeydown)
    },
)

onBeforeUnmount(() => window.removeEventListener('keydown', onPageKeydown))
</script>

<template>
  <div class="ops-root ops-shell">
    <!-- 侧边栏 -->
    <aside class="sidebar">
      <!-- 品牌 -->
      <div class="sidebar-brand">
        <span class="brand-mark">A</span>
        <h1 class="brand-title">Axiom Agent</h1>
      </div>

      <!-- Quest 列表 -->
      <nav class="nav">
        <div class="quest-head">
          <span class="ops-mono-tag nav-label">Quest 列表</span>
          <div class="quest-head-actions">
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
              <span
                class="session-star-btn"
                :class="{ 'session-star-btn--active': s.isFavorite }"
                :title="s.isFavorite ? '取消收藏' : '收藏'"
                @click.stop="chat.setFavorite(s.id, !s.isFavorite)"
              >
                <Star :size="11" />
              </span>
              <Archive v-if="s.archived" :size="11" class="session-archive-icon" />
            </div>
            <span class="ops-mono-tag session-time">{{ formatTime(s.updatedAt) }}</span>
          </button>
          <div v-if="!chat.visibleSessions.length" class="ops-mono-tag session-empty">
            {{ chat.keyword ? '无匹配会话' : '暂无会话' }}
          </div>
        </div>

        <!-- 快捷指令 -->
        <div class="quick-section">
          <div class="ops-mono-tag quick-label">
            <Zap :size="12" class="ops-tone-warn" /> 快捷指令
          </div>
          <div class="quick-list">
            <button
              v-for="t in quickTemplates"
              :key="t.id"
              class="quick-chip"
              @click="quickSend(t.prompt)"
            >
              <span class="ops-dot" :class="`ops-dot--${riskMeta[t.risk].tone}`" />
              {{ t.label }}
            </button>
          </div>
        </div>
      </nav>

      <!-- 底部：当前用户 + 网关状态 + 更多菜单 -->
      <div class="sidebar-foot">
        <div class="user-card">
          <span class="user-avatar">{{ userInitial }}</span>
          <div class="user-meta">
            <span class="ops-mono user-name">{{ userName }}</span>
            <span class="ops-mono-tag user-status">
              <CircleDot :size="11" class="ops-tone-ok ops-animate-breathe" />
              已登录
            </span>
          </div>
        </div>
        <div class="gateway-card">
          <div class="gateway-status">
            <CircleDot :size="13" class="ops-tone-ok ops-animate-breathe" />
            <span class="ops-mono-tag ops-text-soft">
              在线 {{ gateway ? `${gateway.onlineServers}/${gateway.totalServers}` : '-/-' }} 台
            </span>
          </div>
          <div class="ops-mono gateway-addr">{{ lastSampleText }}</div>
        </div>
        <div class="more-menu-wrap">
          <button class="settings-btn" @click.stop="showMoreMenu = !showMoreMenu">
            <Menu :size="16" :stroke-width="1.75" />
            <span>更多菜单</span>
          </button>
          <Transition name="ops-fade">
            <div v-if="showMoreMenu" class="more-dropdown">
              <button
                v-for="item in moreMenuItems"
                :key="item.key"
                class="dropdown-item"
                @click="handleMenuSelect(item.key)"
              >
                <component :is="item.icon" :size="15" :stroke-width="1.75" />
                <span>{{ item.label }}</span>
              </button>
            </div>
          </Transition>
        </div>
      </div>
    </aside>

    <!-- 主内容：对话运维 -->
    <main class="main ops-bg-grid">
      <div class="main-inner">
        <ChatPage />
      </div>
    </main>

    <!-- 图谱记忆弹窗 -->
    <KnowledgeGraphDialog :open="isGraphVisible" @close="isGraphVisible = false" />

    <!-- 页面弹窗（80% 宽高） -->
    <Teleport to="body">
      <Transition name="ops-fade">
        <div v-if="opsNav.modalPage" class="ops-root page-modal-mask" @click.self="opsNav.closeModal()">
          <div class="ops-card page-modal">
            <header class="page-modal-header">
              <span class="ops-mono page-modal-title">{{ modalTitle }}</span>
              <button class="close-btn" @click="opsNav.closeModal()">
                <X :size="16" />
              </button>
            </header>
            <div class="page-modal-body">
              <component :is="pageComponents[opsNav.modalPage]" v-if="opsNav.modalPage" />
            </div>
          </div>
        </div>
      </Transition>
    </Teleport>
  </div>
</template>

<style scoped lang="scss">
.ops-shell {
  display: flex;
  flex: 1;
  min-height: 0;
  height: 100%;
  overflow: hidden;
}

.sidebar {
  display: flex;
  width: 240px;
  flex-shrink: 0;
  flex-direction: column;
  border-right: 1px solid var(--app-line-dark);
  background: var(--app-white);
}

.sidebar-brand {
  display: flex;
  align-items: center;
  gap: 10px;
  height: 56px;
  padding: 0 16px;
  border-bottom: 1px solid var(--app-line-dark);
  flex-shrink: 0;
}

.brand-mark {
  display: flex;
  align-items: center;
  justify-content: center;
  width: 26px;
  height: 26px;
  border-radius: var(--app-radius-xs);
  background: var(--app-text);
  color: var(--app-white);
  font-size: 13px;
  font-weight: 700;
  line-height: 1;
  flex-shrink: 0;
  user-select: none;
}

.brand-title {
  font-size: 15px;
  font-weight: 600;
  letter-spacing: -0.01em;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  margin: 0;
}

.nav {
  flex: 1;
  min-height: 0;
  padding: 12px;
  display: flex;
  flex-direction: column;
  gap: 8px;
  overflow: hidden;
}

.quest-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 0 4px;
  flex-shrink: 0;
}

.nav-label {
  color: var(--app-text-tertiary);
}

.quest-head-actions {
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
  flex-shrink: 0;
  padding: 0 4px;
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

.session-search-inner .session-search-input {
  height: 28px;
  padding: 0 10px 0 28px;
  font-size: 12px;
  line-height: 28px;
  box-sizing: border-box;
  width: 100%;
}

.session-list {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: 4px;
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.session-empty {
  padding: 16px 0;
  text-align: center;
  color: var(--app-text-tertiary);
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

.session-star-btn {
  display: grid;
  place-items: center;
  width: 18px;
  height: 18px;
  border-radius: 3px;
  color: var(--app-text-tertiary);
  cursor: pointer;
  flex-shrink: 0;
  margin-left: auto;

  &:hover {
    background: var(--app-bg-hover);
    color: var(--app-accent);
  }

  &--active {
    color: #f5a623;
  }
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

.quick-section {
  flex-shrink: 0;
  padding: 8px 4px 0;
  border-top: 1px solid var(--app-line-dark);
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

.sidebar-foot {
  flex-shrink: 0;
  padding: 12px;
  display: flex;
  flex-direction: column;
  gap: 8px;
  border-top: 1px solid var(--app-line-dark);
}

.user-card {
  display: flex;
  align-items: center;
  gap: 10px;
  border-radius: var(--app-radius-xs);
  border: 1px solid var(--app-line-dark);
  background: var(--app-bg-muted);
  padding: 8px 10px;
}

.user-avatar {
  display: flex;
  align-items: center;
  justify-content: center;
  width: 30px;
  height: 30px;
  flex-shrink: 0;
  border-radius: 50%;
  background: rgba(var(--app-accent-rgb), 0.12);
  border: 1px solid rgba(var(--app-accent-rgb), 0.3);
  color: var(--app-accent);
  font-size: 13px;
  font-weight: 700;
  line-height: 1;
  user-select: none;
}

.user-meta {
  display: flex;
  min-width: 0;
  flex-direction: column;
  gap: 2px;
}

.user-name {
  font-size: 13px;
  font-weight: 600;
  color: var(--app-text);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.user-status {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  color: var(--app-text-tertiary);
}

.gateway-card {
  border-radius: var(--app-radius-xs);
  border: 1px solid var(--app-line-dark);
  background: var(--app-bg-muted);
  padding: 12px;
}

.gateway-status {
  display: flex;
  align-items: center;
  gap: 8px;
}

.gateway-addr {
  margin-top: 6px;
  font-size: 11px;
  color: var(--app-text-tertiary);
}

.more-menu-wrap {
  position: relative;
}

.settings-btn {
  display: flex;
  width: 100%;
  align-items: center;
  gap: 12px;
  border: 1px solid transparent;
  border-radius: var(--app-radius-xs);
  background: transparent;
  padding: 8px 12px;
  font-size: 14px;
  color: var(--app-text-soft);
  cursor: pointer;
  transition: background 0.2s, color 0.2s;

  &:hover {
    background: var(--app-bg-hover);
    color: var(--app-text);
  }
}

.more-dropdown {
  position: absolute;
  bottom: calc(100% + 4px);
  left: 0;
  right: 0;
  display: flex;
  flex-direction: column;
  gap: 2px;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-sm);
  background: var(--app-white);
  box-shadow: 0 4px 16px rgba(0, 0, 0, 0.12);
  padding: 6px;
  z-index: 100;
}

.dropdown-item {
  display: flex;
  width: 100%;
  align-items: center;
  gap: 10px;
  border: none;
  border-radius: var(--app-radius-xs);
  background: transparent;
  padding: 8px 10px;
  font-size: 13px;
  color: var(--app-text-soft);
  cursor: pointer;
  transition: background 0.15s, color 0.15s;

  &:hover {
    background: var(--app-bg-hover);
    color: var(--app-text);
  }
}

.main {
  flex: 1;
  overflow: hidden;
}

.main-inner {
  margin: 0 auto;
  max-width: 1400px;
  padding: 16px 24px;
  height: 100%;
  box-sizing: border-box;
}

/* 页面弹窗 */
.page-modal-mask {
  position: fixed;
  inset: 0;
  z-index: 2000;
  display: grid;
  place-items: center;
  background: var(--app-mask);
}

.page-modal {
  display: flex;
  flex-direction: column;
  width: 80vw;
  height: 80vh;
  overflow: hidden;
}

.page-modal-header {
  display: flex;
  flex-shrink: 0;
  align-items: center;
  justify-content: space-between;
  height: 48px;
  border-bottom: 1px solid var(--app-line-dark);
  padding: 0 20px;
}

.page-modal-title {
  font-size: 14px;
  font-weight: 600;
  color: var(--app-text);
}

.close-btn {
  display: grid;
  place-items: center;
  width: 28px;
  height: 28px;
  border: none;
  border-radius: var(--app-radius-xs);
  background: transparent;
  color: var(--app-text-secondary);
  cursor: pointer;

  &:hover {
    background: var(--app-bg-hover);
    color: var(--app-text);
  }
}

.page-modal-body {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: 20px;
}

.ops-fade-enter-active,
.ops-fade-leave-active {
  transition: opacity 0.2s ease;
}
.ops-fade-enter-from,
.ops-fade-leave-to {
  opacity: 0;
}
</style>
