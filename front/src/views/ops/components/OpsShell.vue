<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted } from 'vue'
import {
    LayoutDashboard,
    Server,
    MessagesSquare,
    CalendarClock,
    Archive,
    ScrollText,
    CircleDot,
} from 'lucide-vue-next'
import apiList from '@/api/apiList'
import type opsApi from '@/api/moudels/ops'
import type { OpsGatewayStatus } from '@/api/moudels/ops'
import { useOpsNavStore, type OpsPage } from '../stores/nav'
import { parseMetricTime } from '../stores/servers'
import { formatFullTime } from '../meta'

const opsNav = useOpsNavStore()
const $api = apiList as { ops: typeof opsApi }

const gateway = ref<OpsGatewayStatus | null>(null)

const lastSampleText = computed(() =>
    gateway.value?.lastSampleTime
        ? `最近采样 ${formatFullTime(parseMetricTime(gateway.value.lastSampleTime))}`
        : '暂无采样数据'
)

async function refreshGateway() {
    try {
        gateway.value = await $api.ops.gatewayStatus()
    } catch {
        // 查询失败保持上一次状态
    }
}

let gatewayTimer: ReturnType<typeof setInterval> | undefined
onMounted(() => {
    refreshGateway()
    gatewayTimer = setInterval(refreshGateway, 60_000)
})
onUnmounted(() => {
    if (gatewayTimer) clearInterval(gatewayTimer)
})

const nav = [
    { key: 'dashboard' as OpsPage, label: '运维仪表盘', icon: LayoutDashboard },
    { key: 'servers' as OpsPage, label: '服务器管理', icon: Server },
    { key: 'chat' as OpsPage, label: '对话运维', icon: MessagesSquare },
    { key: 'schedule' as OpsPage, label: '定时任务', icon: CalendarClock },
    { key: 'backup' as OpsPage, label: '文件备份', icon: Archive },
    { key: 'audit' as OpsPage, label: '审计日志', icon: ScrollText },
]
</script>

<template>
  <div class="ops-root ops-shell">
    <!-- 侧边栏 -->
    <aside class="sidebar">
      <!-- 导航 -->
      <nav class="nav">
        <div class="ops-mono-tag nav-label">导航</div>
        <button
          v-for="item in nav"
          :key="item.key"
          class="nav-item"
          :class="{ 'nav-item--active': opsNav.activePage === item.key }"
          @click="opsNav.go(item.key)"
        >
          <component :is="item.icon" :size="16" :stroke-width="1.75" />
          <span>{{ item.label }}</span>
          <span v-if="opsNav.activePage === item.key" class="nav-dot ops-animate-breathe" />
        </button>
      </nav>

      <!-- 网关状态 -->
      <div class="gateway-card">
        <div class="gateway-status">
          <CircleDot :size="13" class="ops-tone-ok ops-animate-breathe" />
          <span class="ops-mono-tag ops-text-soft">
            在线 {{ gateway ? `${gateway.onlineServers}/${gateway.totalServers}` : '-/-' }} 台
          </span>
        </div>
        <div class="ops-mono gateway-addr">{{ lastSampleText }}</div>
      </div>
    </aside>

    <!-- 主内容 -->
    <main class="main ops-bg-grid">
      <div class="main-inner">
        <router-view />
      </div>
    </main>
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

.nav {
  flex: 1;
  padding: 12px;
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.nav-label {
  margin-bottom: 8px;
  padding: 0 12px;
  color: var(--app-text-tertiary);
}

.nav-item {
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

  &--active {
    background: rgba(var(--app-accent-rgb), 0.1);
    color: var(--app-accent);
    border-color: rgba(var(--app-accent-rgb), 0.25);
  }
}

.nav-dot {
  margin-left: auto;
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--app-accent);
}

.gateway-card {
  margin: 0 12px 12px;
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

.main {
  flex: 1;
  overflow-y: auto;
}

.main-inner {
  margin: 0 auto;
  max-width: 1400px;
  padding: 24px 32px;
  height: 100%;
}
</style>
