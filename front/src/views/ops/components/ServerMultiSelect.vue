<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted } from 'vue'
import { Search, Check, X, ChevronDown, Server as ServerIcon, CheckCheck, Layers } from 'lucide-vue-next'
import { serverStatusMeta } from '../meta'
import type { Server } from '../types'

const props = defineProps<{
  modelValue: string[]
  servers: Server[]
}>()
const emit = defineEmits<{ 'update:modelValue': [string[]] }>()

const open = ref(false)
const kw = ref('')
const rootRef = ref<HTMLElement | null>(null)

const selectedServers = computed(() =>
  props.modelValue
      .map((id) => props.servers.find((s) => s.id === id))
      .filter(Boolean) as Server[]
)

const summary = computed(() => {
    const n = selectedServers.value.length
    if (n === 0) return '选择目标服务器'
    if (n === 1) return selectedServers.value[0].name
    return `${selectedServers.value[0].name} 等 ${n} 台`
})

const filtered = computed(() => {
    const k = kw.value.trim().toLowerCase()
    return props.servers.filter(
        (s) => !k || s.name.toLowerCase().includes(k) || s.ip.includes(k) || s.distro.toLowerCase().includes(k)
    )
})

function toggle(id: string) {
    const set = new Set(props.modelValue)
    if (set.has(id)) set.delete(id)
    else set.add(id)
    emit('update:modelValue', [...set])
}

function remove(id: string) {
    emit('update:modelValue', props.modelValue.filter((x) => x !== id))
}

function selectAll() {
    emit('update:modelValue', filtered.value.map((s) => s.id))
}

function clear() {
    emit('update:modelValue', [])
}

function onDocClick(e: MouseEvent) {
    if (rootRef.value && !rootRef.value.contains(e.target as Node)) open.value = false
}
onMounted(() => document.addEventListener('click', onDocClick))
onUnmounted(() => document.removeEventListener('click', onDocClick))
</script>

<template>
  <div ref="rootRef" class="server-multi-select">
    <!-- 触发按钮 -->
    <button class="trigger" :class="{ 'trigger--open': open }" @click="open = !open">
      <ServerIcon :size="13" :class="selectedServers.length ? 'ops-tone-accent' : 'ops-text-faint'" />
      <span class="ops-mono trigger-text">{{ summary }}</span>
      <span v-if="selectedServers.length" class="count-badge">{{ selectedServers.length }}</span>
      <ChevronDown :size="13" class="chevron ops-text-faint" :class="{ 'chevron--open': open }" />
    </button>

    <!-- 已选芯片 -->
    <div v-if="selectedServers.length" class="chips">
      <span v-for="s in selectedServers" :key="s.id" class="chip">
        <span class="ops-dot" :class="`ops-dot--${serverStatusMeta[s.status].tone}`" />
        <span class="ops-mono chip-name">{{ s.name }}</span>
        <button class="chip-remove" @click="remove(s.id)">
          <X :size="11" />
        </button>
      </span>
    </div>

    <!-- 下拉面板 -->
    <Transition name="ops-dropdown">
      <div v-if="open" class="ops-card dropdown">
        <div class="dropdown-head">
          <div class="dropdown-head-left">
            <Layers :size="13" class="ops-tone-accent" />
            <span class="ops-mono-tag ops-text-soft">目标服务器</span>
          </div>
          <div class="dropdown-head-actions">
            <button class="ops-mono-tag action-btn action-btn--info" @click="selectAll">全选</button>
            <span class="ops-text-faint">·</span>
            <button class="ops-mono-tag action-btn" @click="clear">清空</button>
          </div>
        </div>
        <div class="dropdown-search">
          <div class="search-box">
            <Search :size="13" class="search-icon" />
            <input v-model="kw" class="ops-input search-input" placeholder="搜索主机 / IP / 系统" />
          </div>
        </div>
        <div class="dropdown-list">
          <label v-for="s in filtered" :key="s.id" class="server-item">
            <span class="checkbox" :class="{ 'checkbox--checked': modelValue.includes(s.id) }">
              <Check v-if="modelValue.includes(s.id)" :size="11" class="ops-tone-accent" />
            </span>
            <span class="ops-dot" :class="`ops-dot--${serverStatusMeta[s.status].tone}`" />
            <div class="server-info">
              <div class="ops-mono server-name">{{ s.name }}</div>
              <div class="ops-mono-tag ops-text-faint">{{ s.ip }}</div>
            </div>
            <span class="ops-mono-tag ops-text-faint">{{ s.distro.split(' ')[0] }}</span>
            <input type="checkbox" class="sr-only" :checked="modelValue.includes(s.id)" @change="toggle(s.id)" />
          </label>
          <div v-if="!filtered.length" class="empty">无匹配服务器</div>
        </div>
        <div class="dropdown-foot">
          <span class="ops-mono-tag ops-text-muted">已选 {{ selectedServers.length }} 台</span>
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
}

.trigger {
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

  &:hover {
    border-color: var(--app-gray-5);
  }

  &--open {
    border-color: rgba(var(--app-accent-rgb), 0.5);
  }
}

.trigger-text {
  color: var(--app-text-soft);
}

.count-badge {
  display: grid;
  place-items: center;
  height: 16px;
  min-width: 16px;
  border-radius: 999px;
  background: rgba(var(--app-accent-rgb), 0.15);
  padding: 0 4px;
  font-family: var(--app-code-font-family);
  font-size: 10px;
  color: var(--app-accent);
}

.chevron {
  transition: transform 0.2s;

  &--open {
    transform: rotate(180deg);
  }
}

.chips {
  margin-top: 8px;
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

.chip {
  display: flex;
  align-items: center;
  gap: 6px;
  border-radius: var(--app-radius-xs);
  border: 1px solid var(--app-line-dark);
  background: var(--app-bg-muted);
  padding: 2px 6px;
}

.chip-name {
  font-size: 11px;
  color: var(--app-text-soft);
}

.chip-remove {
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
  width: 288px;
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

.search-input {
  padding: 6px 8px 6px 30px;
  font-size: 12px;
}

.dropdown-list {
  max-height: 256px;
  overflow-y: auto;
  padding: 4px 0;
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
