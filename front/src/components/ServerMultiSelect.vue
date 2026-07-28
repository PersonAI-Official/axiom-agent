<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted } from "vue"
import { Search, Check, X, ChevronDown, Server as ServerIcon, CheckCheck, Layers } from "lucide-vue-next"
import { serverStatusMeta } from "@/composables/useMeta"
import type { Server } from "@/types"

const props = defineProps<{
  modelValue: string[]
  servers: Server[]
}>()
const emit = defineEmits<{ "update:modelValue": [string[]] }>()

const open = ref(false)
const kw = ref("")
const rootRef = ref<HTMLElement | null>(null)

const selectedServers = computed(() =>
  props.modelValue
    .map((id) => props.servers.find((s) => s.id === id))
    .filter(Boolean) as Server[]
)

const summary = computed(() => {
  const n = selectedServers.value.length
  if (n === 0) return "选择目标服务器"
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
  emit("update:modelValue", [...set])
}

function remove(id: string) {
  emit("update:modelValue", props.modelValue.filter((x) => x !== id))
}

function selectAll() {
  emit("update:modelValue", filtered.value.map((s) => s.id))
}

function clear() {
  emit("update:modelValue", [])
}

function onDocClick(e: MouseEvent) {
  if (rootRef.value && !rootRef.value.contains(e.target as Node)) open.value = false
}
onMounted(() => document.addEventListener("click", onDocClick))
onUnmounted(() => document.removeEventListener("click", onDocClick))
</script>

<template>
  <div ref="rootRef" class="relative">
    <!-- 触发按钮 -->
    <button
      class="flex items-center gap-2 rounded-md border bg-base-600 px-2.5 py-1.5 text-xs transition-colors"
      :class="open ? 'border-teal/50' : 'border-base-400 hover:border-base-300'"
      @click="open = !open"
    >
      <ServerIcon :size="13" :class="selectedServers.length ? 'text-teal' : 'text-ink-faint'" />
      <span class="font-mono text-ink-soft">{{ summary }}</span>
      <span
        v-if="selectedServers.length"
        class="grid h-4 min-w-4 place-items-center rounded-full bg-teal/15 px-1 font-mono text-[10px] text-teal"
      >{{ selectedServers.length }}</span>
      <ChevronDown :size="13" class="text-ink-faint" :class="open && 'rotate-180 transition-transform'" />
    </button>

    <!-- 已选芯片 -->
    <div v-if="selectedServers.length" class="mt-2 flex flex-wrap gap-1.5">
      <span
        v-for="s in selectedServers"
        :key="s.id"
        class="group flex items-center gap-1.5 rounded border border-base-400 bg-base-600 px-1.5 py-0.5"
      >
        <span class="h-1.5 w-1.5 rounded-full" :class="serverStatusMeta[s.status].dot" />
        <span class="font-mono text-[11px] text-ink-soft">{{ s.name }}</span>
        <button class="text-ink-faint hover:text-danger" @click="remove(s.id)">
          <X :size="11" />
        </button>
      </span>
    </div>

    <!-- 下拉面板 -->
    <Transition name="dropdown">
      <div
        v-if="open"
        class="absolute right-0 top-full z-30 mt-1.5 w-72 overflow-hidden rounded-md border border-base-300 bg-base-700 shadow-card"
      >
        <!-- 头 -->
        <div class="flex items-center justify-between border-b border-base-400 px-3 py-2">
          <div class="flex items-center gap-1.5">
            <Layers :size="13" class="text-teal" />
            <span class="mono-tag text-ink-soft">目标服务器</span>
          </div>
          <div class="flex items-center gap-2">
            <button class="mono-tag text-info hover:text-info-soft" @click="selectAll">全选</button>
            <span class="text-ink-faint">·</span>
            <button class="mono-tag text-ink-muted hover:text-ink" @click="clear">清空</button>
          </div>
        </div>
        <!-- 搜索 -->
        <div class="border-b border-base-400 p-2">
          <div class="relative">
            <Search :size="13" class="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-ink-faint" />
            <input v-model="kw" class="input-field !py-1.5 pl-8 text-xs" placeholder="搜索主机 / IP / 系统" />
          </div>
        </div>
        <!-- 列表 -->
        <div class="max-h-64 overflow-y-auto py-1">
          <label
            v-for="s in filtered"
            :key="s.id"
            class="flex cursor-pointer items-center gap-2.5 px-3 py-1.5 transition-colors hover:bg-base-600"
          >
            <span
              class="grid h-4 w-4 shrink-0 place-items-center rounded border transition-colors"
              :class="modelValue.includes(s.id) ? 'border-teal bg-teal/20' : 'border-base-300 bg-base-900'"
            >
              <Check v-if="modelValue.includes(s.id)" :size="11" class="text-teal" />
            </span>
            <span class="h-1.5 w-1.5 rounded-full" :class="serverStatusMeta[s.status].dot" />
            <div class="min-w-0 flex-1">
              <div class="truncate font-mono text-xs text-ink">{{ s.name }}</div>
              <div class="mono-tag text-ink-faint">{{ s.ip }}</div>
            </div>
            <span class="mono-tag text-ink-faint">{{ s.distro.split(' ')[0] }}</span>
            <input type="checkbox" class="sr-only" :checked="modelValue.includes(s.id)" @change="toggle(s.id)" />
          </label>
          <div v-if="!filtered.length" class="px-3 py-6 text-center text-xs text-ink-muted">无匹配服务器</div>
        </div>
        <!-- 底 -->
        <div class="flex items-center justify-between border-t border-base-400 px-3 py-2">
          <span class="mono-tag text-ink-muted">已选 {{ selectedServers.length }} 台</span>
          <button class="flex items-center gap-1 mono-tag text-teal hover:text-teal-soft" @click="open = false">
            <CheckCheck :size="12" /> 确定
          </button>
        </div>
      </div>
    </Transition>
  </div>
</template>

<style scoped>
.dropdown-enter-active,
.dropdown-leave-active {
  transition: opacity 0.15s ease, transform 0.15s ease;
}
.dropdown-enter-from,
.dropdown-leave-to {
  opacity: 0;
  transform: translateY(-4px);
}
</style>
