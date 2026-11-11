<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted } from 'vue'
import { Search, Check, X, ChevronDown, Server as ServerIcon, CheckCheck, Layers, RefreshCw } from 'lucide-vue-next'
import { serverStatusMeta } from '../meta'
import type { Server } from '../types'
import type { Datasource } from '../stores/datasources'

const props = defineProps<{
  modelValue: string[]
  datasourceIds: string[]
  servers: Server[]
  datasources: Datasource[]
  refreshing?: boolean
}>()
const emit = defineEmits<{
  change: [serverIds: string[], datasourceIds: string[]]
  refresh: []
  open: []
}>()

const open = ref(false)
const kw = ref('')
const rootRef = ref<HTMLElement | null>(null)

const selectedServers = computed(() =>
  props.modelValue
      .map((id) => props.servers.find((s) => s.id === id))
      .filter(Boolean) as Server[]
)

const selectedDatasources = computed(() =>
  props.datasourceIds
      .map((id) => props.datasources.find((d) => d.id === id))
      .filter(Boolean) as Datasource[]
)

const selectedCount = computed(() => selectedServers.value.length + selectedDatasources.value.length)
const selectedNames = computed(() => [...selectedServers.value, ...selectedDatasources.value].map((item) => item.name).join('\n'))

const summary = computed(() => {
    const total = selectedCount.value
    if (total === 0) return '选择目标资源'
    const first = selectedServers.value[0]?.name ?? selectedDatasources.value[0]?.name ?? ''
    if (total === 1) return first
    return '目标资源'
})

const filteredServers = computed(() => {
    const k = kw.value.trim().toLowerCase()
    return props.servers.filter(
        (s) => !k || s.name.toLowerCase().includes(k) || s.ip.includes(k) || s.distro.toLowerCase().includes(k)
    ).sort((a, b) => Number(a.status === 'offline') - Number(b.status === 'offline'))
})

const filteredDatasources = computed(() => {
    const k = kw.value.trim().toLowerCase()
    return props.datasources.filter(
        (d) =>
            !k ||
            d.name.toLowerCase().includes(k) ||
            d.host.toLowerCase().includes(k) ||
            d.dbType.toLowerCase().includes(k) ||
            d.database.toLowerCase().includes(k)
    )
})

/** 展开下拉：通知父组件拉取最新资源列表（组件自身不持有数据源，必须由持有 store 的页面刷新） */
function toggleOpen() {
    open.value = !open.value
    if (open.value) {
        // 每次展开都拿到最新列表，避免上次的搜索词把新列表过滤成「无匹配资源」
        kw.value = ''
        emit('open')
    }
}

function toggle(id: string) {
    const set = new Set(props.modelValue)
    if (set.has(id)) set.delete(id)
    else set.add(id)
    emit('change', [...set], props.datasourceIds)
}

function toggleDs(id: string) {
    const set = new Set(props.datasourceIds)
    if (set.has(id)) set.delete(id)
    else set.add(id)
    emit('change', props.modelValue, [...set])
}

function remove(id: string) {
    emit('change', props.modelValue.filter((x) => x !== id), props.datasourceIds)
}

function removeDs(id: string) {
    emit('change', props.modelValue, props.datasourceIds.filter((x) => x !== id))
}

function selectAll() {
    emit('change', filteredServers.value.map((s) => s.id), filteredDatasources.value.map((d) => d.id))
}

function clear() {
    emit('change', [], [])
}

function onDocClick(e: MouseEvent) {
    if (rootRef.value && !rootRef.value.contains(e.target as Node)) open.value = false
}
onMounted(() => document.addEventListener('click', onDocClick))
onUnmounted(() => document.removeEventListener('click', onDocClick))
</script>

<template>
  <div ref="rootRef" class="server-multi-select" @keydown.esc="open = false">
    <!-- 触发按钮 -->
    <button class="trigger" :class="{ 'trigger--open': open }" :aria-label="selectedCount ? `选择目标资源，已选 ${selectedCount} 项` : '选择目标资源'" :aria-expanded="open" :title="selectedNames || summary" @click="toggleOpen">
      <ServerIcon :size="13" :class="selectedCount ? 'ops-tone-accent' : 'ops-text-faint'" />
      <span class="ops-mono trigger-text">{{ summary }}</span>
      <span v-if="selectedCount" class="count-badge">{{ selectedCount }}</span>
      <ChevronDown :size="13" class="chevron ops-text-faint" :class="{ 'chevron--open': open }" />
    </button>

    <!-- 下拉面板 -->
    <Transition name="ops-dropdown">
      <div v-if="open" class="ops-card dropdown">
        <div class="dropdown-head">
          <div class="dropdown-head-left">
            <Layers :size="13" class="ops-tone-accent" />
            <span class="ops-mono-tag ops-text-soft">目标资源</span>
          </div>
          <div class="dropdown-head-actions">
            <button class="ops-mono-tag action-btn action-btn--info" @click="selectAll">全选</button>
            <span class="ops-text-faint">·</span>
            <button class="ops-mono-tag action-btn" @click="clear">清空</button>
            <span class="ops-text-faint">·</span>
            <button
              class="ops-mono-tag action-btn"
              :disabled="refreshing"
              title="刷新目标资源列表"
              @click="emit('refresh')"
            >
              <RefreshCw :size="11" :class="{ 'refresh-spin': refreshing }" /> 刷新
            </button>
          </div>
        </div>
        <details v-if="selectedCount" class="selected-section">
          <summary class="ops-mono-tag">已选 {{ selectedCount }} 项<span class="ops-text-faint">查看 / 移除</span></summary>
          <div class="chips">
            <span v-for="s in selectedServers" :key="s.id" class="chip">
              <span class="ops-dot" :class="`ops-dot--${serverStatusMeta[s.status].tone}`" />
              <span class="ops-mono chip-name" :title="s.name">{{ s.name }}</span>
              <span class="resource-status" :class="`resource-status--${s.status}`">{{ s.status === 'warning' ? '在线·告警' : serverStatusMeta[s.status].label }}</span>
              <button class="chip-remove" :aria-label="`移除服务器 ${s.name}`" @click="remove(s.id)"><X :size="12" /></button>
            </span>
            <span v-for="d in selectedDatasources" :key="d.id" class="chip">
              <span class="ops-dot" :class="`ops-dot--${serverStatusMeta[d.status].tone}`" />
              <span class="ops-mono chip-name" :title="d.name">{{ d.name }}</span>
              <span class="resource-status" :class="`resource-status--${d.status}`">{{ d.status === 'warning' ? '在线·告警' : serverStatusMeta[d.status].label }}</span>
              <button class="chip-remove" :aria-label="`移除数据源 ${d.name}`" @click="removeDs(d.id)"><X :size="12" /></button>
            </span>
          </div>
        </details>
        <div class="dropdown-search">
          <div class="search-box">
            <Search :size="13" class="search-icon" />
            <input v-model="kw" class="ops-input search-input" placeholder="搜索名称 / IP / 类型" />
          </div>
        </div>
        <div class="dropdown-list">
          <div class="group-label ops-mono-tag ops-text-faint">服务器</div>
          <label v-for="s in filteredServers" :key="s.id" class="server-item" :class="{ 'is-offline': s.status === 'offline' }">
            <span class="checkbox" :class="{ 'checkbox--checked': modelValue.includes(s.id) }">
              <Check v-if="modelValue.includes(s.id)" :size="11" class="ops-tone-accent" />
            </span>
            <span class="ops-dot" :class="`ops-dot--${serverStatusMeta[s.status].tone}`" />
            <div class="server-info">
              <div class="ops-mono server-name" :title="s.name">{{ s.name }}</div>
              <div class="ops-mono-tag ops-text-faint resource-address">{{ s.ip }}<span v-if="s.distro"> · {{ s.distro.split(' ')[0] }}</span></div>
            </div>
            <span class="resource-status" :class="`resource-status--${s.status}`">{{ s.status === 'warning' ? '在线·告警' : serverStatusMeta[s.status].label }}</span>
            <input type="checkbox" class="sr-only" :checked="modelValue.includes(s.id)" @change="toggle(s.id)" />
          </label>
          <div class="group-label ops-mono-tag ops-text-faint">数据源</div>
          <label v-for="d in filteredDatasources" :key="d.id" class="server-item" :class="{ 'is-offline': d.status === 'offline' }">
            <span class="checkbox" :class="{ 'checkbox--checked': datasourceIds.includes(d.id) }">
              <Check v-if="datasourceIds.includes(d.id)" :size="11" class="ops-tone-accent" />
            </span>
            <span class="ops-dot" :class="`ops-dot--${serverStatusMeta[d.status].tone}`" />
            <div class="server-info">
              <div class="ops-mono server-name" :title="d.name">{{ d.name }}</div>
              <div class="ops-mono-tag ops-text-faint resource-address">{{ d.host }}:{{ d.port }} · {{ d.dbType }}</div>
            </div>
            <span class="resource-status" :class="`resource-status--${d.status}`">{{ d.status === 'warning' ? '在线·告警' : serverStatusMeta[d.status].label }}</span>
            <input type="checkbox" class="sr-only" :checked="datasourceIds.includes(d.id)" @change="toggleDs(d.id)" />
          </label>
          <div v-if="!filteredServers.length && !filteredDatasources.length" class="empty">
            {{ refreshing ? '正在获取最新资源…' : '无匹配资源' }}
          </div>
        </div>
        <div class="dropdown-foot">
          <span class="ops-mono-tag ops-text-muted">已选 {{ selectedCount }} 项</span>
          <button class="ops-mono-tag action-btn action-btn--accent" @click="open = false">
            <CheckCheck :size="12" /> 确定
          </button>
        </div>
      </div>
    </Transition>
  </div>
</template>

<style scoped lang="scss">
.server-multi-select {
  position: relative;
  width: 268px;
  max-width: 100%;
  min-width: 0;
}

.trigger {
  width: 100%;
  min-width: 0;
  height: 34px;
  display: flex;
  align-items: center;
  gap: 8px;
  border-radius: var(--app-radius-xs);
  border: 1px solid var(--app-line-dark);
  background: var(--app-bg-muted);
  padding: 6px 10px;
  font-size: 12px;
  cursor: pointer;
  transition: border-color 0.2s;

  > svg { flex-shrink: 0; }

  &:hover {
    border-color: var(--app-gray-5);
  }

  &--open {
    border-color: rgba(var(--app-accent-rgb), 0.5);
  }
}

.trigger-text {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  text-align: left;
  color: var(--app-text-soft);
}

.count-badge {
  flex-shrink: 0;
  display: grid;
  place-items: center;
  height: 16px;
  min-width: 16px;
  border-radius: 999px;
  background: rgba(var(--app-accent-rgb), 0.15);
  padding: 0 4px;
  font-family: var(--app-code-font-family);
  font-size: 12px;
  color: var(--app-accent);
}

.chevron {
  transition: transform 0.2s;

  &--open {
    transform: rotate(180deg);
  }
}

.selected-section {
  border-bottom: 1px solid var(--app-line-dark);

  summary {
    cursor: pointer;
    padding: 10px 12px;
    color: var(--app-text-soft);

    > span { float: right; }
  }
}

.chips {
  display: flex;
  flex-direction: column;
  gap: 6px;
  max-height: 120px;
  overflow-y: auto;
  padding: 0 12px 10px;
}

.chip {
  min-width: 0;
  flex-shrink: 0;
  display: flex;
  align-items: center;
  gap: 6px;
  border-radius: var(--app-radius-xs);
  border: 1px solid var(--app-line-dark);
  background: var(--app-bg-muted);
  padding: 5px 8px;
}

.chip-name {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 12px;
  color: var(--app-text-soft);
}

.chip-remove {
  flex-shrink: 0;
  width: 20px;
  height: 20px;
  display: grid;
  place-items: center;
  border: none;
  background: transparent;
  color: var(--app-text-tertiary);
  cursor: pointer;
  padding: 0;

  &:hover {
    color: var(--app-danger);
  }
}

.dropdown {
  position: absolute;
  right: 0;
  top: 100%;
  z-index: 30;
  margin-top: 6px;
  width: min(360px, calc(100vw - 32px));
  max-height: calc(100vh - 140px);
  display: flex;
  flex-direction: column;
  overflow: hidden;
}

.dropdown-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  border-bottom: 1px solid var(--app-line-dark);
  padding: 8px 12px;
}

.dropdown-head-left {
  display: flex;
  align-items: center;
  gap: 6px;
}

.dropdown-head-actions {
  display: flex;
  align-items: center;
  gap: 8px;
}

.action-btn {
  display: flex;
  align-items: center;
  gap: 4px;
  border: none;
  background: transparent;
  color: var(--app-text-secondary);
  cursor: pointer;
  padding: 0;

  &:hover {
    color: var(--app-text);
  }

  &--info { color: var(--app-info); }
  &--accent { color: var(--app-accent); }

  &:disabled {
    cursor: not-allowed;
    opacity: 0.6;
  }
}

.refresh-spin {
  animation: refresh-spin 0.8s linear infinite;
}

@keyframes refresh-spin {
  to {
    transform: rotate(360deg);
  }
}

.dropdown-search {
  border-bottom: 1px solid var(--app-line-dark);
  padding: 8px;
}

.search-box {
  position: relative;
}

.search-icon {
  position: absolute;
  left: 10px;
  top: 50%;
  transform: translateY(-50%);
  color: var(--app-text-tertiary);
  pointer-events: none;
}

.search-box .search-input {
  padding: 6px 8px 6px 30px;
  font-size: 12px;
}

.dropdown-list {
  min-height: 0;
  max-height: 256px;
  overflow-y: auto;
  padding: 4px 0;
}

.group-label {
  padding: 6px 12px 2px;
}

.server-item {
  display: flex;
  cursor: pointer;
  align-items: center;
  gap: 10px;
  padding: 6px 12px;
  transition: background 0.2s;

  &:hover {
    background: var(--app-bg-hover);
  }
}

.checkbox {
  display: grid;
  place-items: center;
  width: 16px;
  height: 16px;
  flex-shrink: 0;
  border-radius: 4px;
  border: 1px solid var(--app-gray-5);
  background: var(--app-white);
  transition: background 0.2s, border-color 0.2s;

  &--checked {
    border-color: var(--app-accent);
    background: rgba(var(--app-accent-rgb), 0.2);
  }
}

.server-info {
  min-width: 0;
  flex: 1;
}

.resource-address {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.resource-status {
  flex-shrink: 0;
  padding: 2px 6px;
  border-radius: 4px;
  font-size: 11px;
  white-space: nowrap;

  &--online {
    color: var(--app-success);
    background: rgba(var(--app-success-rgb), 0.1);
  }

  &--warning {
    color: var(--app-warning);
    background: rgba(var(--app-warning-rgb), 0.1);
  }

  &--offline {
    color: var(--app-text-tertiary);
    background: var(--app-bg-fill);
  }
}

.is-offline .server-name {
  color: var(--app-text-secondary);
}

.server-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 12px;
  color: var(--app-text);
}

.empty {
  padding: 24px 12px;
  text-align: center;
  font-size: 12px;
  color: var(--app-text-secondary);
}

.dropdown-foot {
  flex-shrink: 0;
  display: flex;
  align-items: center;
  justify-content: space-between;
  border-top: 1px solid var(--app-line-dark);
  padding: 8px 12px;
}

.sr-only {
  position: absolute;
  width: 1px;
  height: 1px;
  overflow: hidden;
  clip: rect(0 0 0 0);
}

.ops-dropdown-enter-active,
.ops-dropdown-leave-active {
  transition: opacity 0.15s ease, transform 0.15s ease;
}
.ops-dropdown-enter-from,
.ops-dropdown-leave-to {
  opacity: 0;
  transform: translateY(-4px);
}
</style>
