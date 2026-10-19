<script setup lang="ts">
import { ref } from 'vue'

/**
 * JSON 树选择器：递归渲染响应结构，点击节点回填其点路径（a.b.c）。
 * 用于可观测「业务封装」的序列数组路径映射（树上点选生成路径，避免手填猜错）。
 */
const props = defineProps<{
    /** 节点键（根级为空） */
    label?: string
    /** 节点值（对象 / 数组 / 标量） */
    value: unknown
    /** 点路径（根级为空字符串，空路径代表响应根） */
    path: string
    /** 当前选中路径（高亮） */
    selected?: string
}>()

const emit = defineEmits<{ (e: 'select', path: string): void }>()

const open = ref(false)

const isGroup = (v: unknown) => v !== null && typeof v === 'object'

const childEntries = (v: unknown): [string, unknown][] => {
    if (Array.isArray(v)) return v.map((item, i) => [String(i), item])
    if (v && typeof v === 'object') return Object.entries(v as Record<string, unknown>)
    return []
}

const preview = (v: unknown) => {
    if (Array.isArray(v)) return `Array(${v.length})`
    if (v && typeof v === 'object') return `{${Object.keys(v as object).length} 项}`
    return JSON.stringify(v) ?? 'null'
}

const childPath = (key: string) => (props.path ? `${props.path}.${key}` : key)

function select() {
    emit('select', props.path)
    open.value = true
}
</script>

<template>
  <div class="jpt">
    <div
      class="jpt-row"
      :class="{ 'jpt-row--selected': selected === path, 'jpt-row--group': isGroup(value) }"
      :style="{ paddingLeft: label === undefined ? '2px' : '0' }"
      @click="select"
    >
      <span
        v-if="isGroup(value)"
        class="jpt-toggle"
        @click.stop="open = !open"
      >{{ open ? '▾' : '▸' }}</span>
      <span v-else class="jpt-toggle jpt-toggle--leaf"></span>
      <span v-if="label !== undefined && label !== ''" class="jpt-key">{{ label }}</span>
      <span class="jpt-path">{{ path === '' ? '（响应根）' : path }}</span>
      <span class="jpt-preview" :class="`jpt-preview--${typeof value}`">{{ preview(value) }}</span>
    </div>
    <div v-if="isGroup(value) && open" class="jpt-children">
      <JsonPathTree
        v-for="[key, child] in childEntries(value).slice(0, 50)"
        :key="childPath(key)"
        :label="key"
        :value="child"
        :path="childPath(key)"
        :selected="selected"
        @select="(p: string) => emit('select', p)"
      />
      <div v-if="childEntries(value).length > 50" class="jpt-more">
        仅展示前 50 项（结构映射取前几项即可）
      </div>
    </div>
  </div>
</template>

<style scoped>
.jpt {
  font-family: var(--ops-mono, ui-monospace, SFMono-Regular, Menlo, monospace);
  font-size: 12px;
  line-height: 1.7;
  user-select: none;
}
.jpt-row {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 1px 6px;
  border-radius: 4px;
  cursor: pointer;
  white-space: nowrap;
  overflow: hidden;
}
.jpt-row:hover {
  background: rgba(127, 127, 127, 0.12);
}
.jpt-row--selected {
  background: rgba(59, 130, 246, 0.16);
  outline: 1px solid rgba(59, 130, 246, 0.45);
}
.jpt-toggle {
  width: 12px;
  flex: none;
  text-align: center;
  color: var(--el-text-color-secondary, #888);
  cursor: pointer;
}
.jpt-toggle--leaf {
  cursor: default;
}
.jpt-key {
  color: var(--el-color-primary, #3b82f6);
  flex: none;
}
.jpt-path {
  color: var(--el-text-color-secondary, #888);
  flex: none;
  font-size: 11px;
}
.jpt-preview {
  color: var(--el-text-color-regular, #555);
  overflow: hidden;
  text-overflow: ellipsis;
}
.jpt-preview--string {
  color: var(--el-color-success, #16a34a);
}
.jpt-preview--number,
.jpt-preview--boolean {
  color: var(--el-color-warning, #d97706);
}
.jpt-children {
  margin-left: 14px;
  border-left: 1px solid rgba(127, 127, 127, 0.25);
  padding-left: 4px;
}
.jpt-more {
  color: var(--el-text-color-secondary, #888);
  font-size: 11px;
  padding: 1px 6px;
}
</style>
