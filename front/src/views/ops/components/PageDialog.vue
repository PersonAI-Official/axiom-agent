<script setup lang="ts">
import { computed, watch, onBeforeUnmount, defineAsyncComponent, type Component } from 'vue'
import { X } from 'lucide-vue-next'
import type { OpsPage } from '../stores/nav'

// 除「对话运维」外的功能页：点击「更多」菜单后以全屏弹窗展示
export type DialogPage = Exclude<OpsPage, 'chat'>

const props = defineProps<{ open: boolean; page: DialogPage | null }>()
const emit = defineEmits<{ close: [] }>()

function onKeydown(e: KeyboardEvent) {
  if (e.key === 'Escape') emit('close')
}

watch(
  () => props.open,
  (val) => {
    if (val) window.addEventListener('keydown', onKeydown)
    else window.removeEventListener('keydown', onKeydown)
  },
)

onBeforeUnmount(() => window.removeEventListener('keydown', onKeydown))

// 仅注册能通过「更多」菜单以弹窗打开的页面；未注册的 OpsPage（如 scan/alerts 等）不会出现在该菜单中
const pageMeta: Partial<Record<DialogPage, { title: string; component: Component }>> = {
    dashboard: {
        title: '运维仪表盘',
        component: defineAsyncComponent(() => import('../pages/DashboardPage.vue')),
    },
    servers: {
        title: '服务器管理',
        component: defineAsyncComponent(() => import('../pages/ServersPage.vue')),
    },
    datasources: {
        title: '数据源管理',
        component: defineAsyncComponent(() => import('../pages/DatasourcesPage.vue')),
    },
    trends: {
        title: '趋势分析',
        component: defineAsyncComponent(() => import('../pages/TrendsPage.vue')),
    },
    schedule: {
        title: '自动化',
        component: defineAsyncComponent(() => import('../pages/SchedulePage.vue')),
    },
    backup: {
        title: '文件备份',
        component: defineAsyncComponent(() => import('../pages/BackupPage.vue')),
    },
    reports: {
        title: '报表中心',
        component: defineAsyncComponent(() => import('../pages/ReportsPage.vue')),
    },
    audit: {
        title: '审计日志',
        component: defineAsyncComponent(() => import('../pages/AuditPage.vue')),
    },
}

const current = computed(() => (props.page ? pageMeta[props.page] : null))
</script>

<template>
  <Teleport to="body">
    <Transition name="ops-fade">
      <div v-if="open && current" class="ops-root page-mask" @click.self="emit('close')">
        <div class="page-dialog">
          <!-- 头部 -->
          <header class="page-header">
            <span class="ops-mono page-title">{{ current.title }}</span>
            <button class="page-close-btn" @click="emit('close')">
              <X :size="16" />
            </button>
          </header>

          <!-- 页面内容：每次打开重新挂载，保证数据刷新 -->
          <div class="page-body">
            <div class="page-inner">
              <component :is="current.component" />
            </div>
          </div>
        </div>
      </div>
    </Transition>
  </Teleport>
</template>

<style scoped lang="scss">
.page-mask {
  position: fixed;
  inset: 0;
  z-index: 2000;
  display: flex;
  align-items: center;
  justify-content: center;
  background: rgba(0, 0, 0, 0.45);
}

.page-dialog {
  display: flex;
  flex-direction: column;
  width: 80%;
  height: 80%;
  overflow: hidden;
  border-radius: var(--app-radius-card);
  border: 1px solid var(--app-line-dark);
  background: var(--app-bg);
  box-shadow: 0 12px 48px rgba(0, 0, 0, 0.18);
}

.page-header {
  display: flex;
  flex-shrink: 0;
  align-items: center;
  justify-content: space-between;
  height: 52px;
  padding: 0 20px;
  border-bottom: 1px solid var(--app-line-dark);
  background: var(--app-white);
}

.page-title {
  font-size: 15px;
  font-weight: 600;
  color: var(--app-text);
}

.page-close-btn {
  display: grid;
  place-items: center;
  width: 30px;
  height: 30px;
  border: none;
  border-radius: var(--app-radius-xs);
  background: transparent;
  color: var(--app-text-tertiary);
  cursor: pointer;
  transition: background 0.2s, color 0.2s;

  &:hover {
    background: var(--app-bg-hover);
    color: var(--app-text);
  }
}

.page-body {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
}

.page-inner {
  margin: 0 auto;
  max-width: 1400px;
  padding: 24px 32px;
  height: 100%;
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
