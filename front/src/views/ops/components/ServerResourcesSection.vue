<script setup lang="ts">
import { ref, watch } from 'vue'
import { Boxes, ChevronRight } from 'lucide-vue-next'
import resourceApi, { type ResourceListItem } from '@/api/moudels/resource'

/**
 * 服务器详情「承载资源」区块
 *
 * 回答的是"这台机器上跑了哪些中间件/应用"，点击跳到「中间件与应用」页面并自动打开详情，
 * 这样服务器与中间件两个视角互相可达，不需要用户自己记住地址去搜。
 */
const props = defineProps<{ serverId: string }>()
const emit = defineEmits<{ open: [id: string] }>()

const items = ref<ResourceListItem[]>([])
const loading = ref(false)
const errorText = ref('')

async function load() {
    if (!props.serverId) {
        items.value = []
        return
    }
    loading.value = true
    errorText.value = ''
    try {
        items.value = await resourceApi.serverResources(props.serverId)
    } catch (e) {
        errorText.value = String((e as Error)?.message ?? e)
        items.value = []
    } finally {
        loading.value = false
    }
}

watch(() => props.serverId, load, { immediate: true })

function statusDot(item: ResourceListItem) {
    if (!item.enabled) return 'ops-dot--faint'
    if (item.status === 'online') return 'ops-dot--ok'
    if (item.status === 'warning') return 'ops-dot--warn'
    if (item.status === 'offline') return 'ops-dot--danger'
    return 'ops-dot--faint'
}
</script>

<template>
  <div class="ops-card detail-card">
    <div class="ops-mono-tag detail-section-label">
      <Boxes :size="12" /> 承载资源（{{ items.length }}）
    </div>
    <div v-if="loading" class="ops-mono-tag ops-text-faint">加载中…</div>
    <div v-else-if="errorText" class="ops-mono-tag ops-tone-danger">{{ errorText }}</div>
    <div v-else-if="!items.length" class="ops-mono-tag ops-text-faint">
      这台主机还没有纳管中间件：可到「中间件与应用」页用「自动发现」导入
    </div>
    <div v-else class="resource-stack">
      <button v-for="item in items" :key="item.id" class="resource-row" @click="emit('open', item.id)">
        <span class="ops-dot" :class="statusDot(item)" />
        <span class="ops-mono resource-name">{{ item.name }}</span>
        <span class="ops-mono-tag ops-text-faint">{{ item.typeLabel }}</span>
        <span class="ops-mono resource-address">{{ item.address }}</span>
        <div class="spacer" />
        <span v-if="item.alertCount" class="ops-mono-tag ops-tone-warn">{{ item.alertCount }} 条告警</span>
        <ChevronRight :size="12" class="ops-text-faint" />
      </button>
    </div>
  </div>
</template>

<style scoped lang="scss">
.detail-section-label {
  display: flex;
  align-items: center;
  gap: 4px;
}

.resource-stack {
  display: flex;
  flex-direction: column;
  gap: 2px;
  margin-top: 6px;
}

.resource-row {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  padding: 6px 4px;
  border: none;
  border-bottom: 1px solid var(--app-line-dark);
  background: transparent;
  font-size: 12px;
  text-align: left;
  cursor: pointer;
  &:last-child { border-bottom: none; }
  &:hover { background: var(--app-bg-soft, var(--app-bg)); }
  .spacer { flex: 1; }
}

.resource-name {
  font-weight: 600;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.resource-address {
  font-size: 10px;
  color: var(--app-text-tertiary);
}
</style>