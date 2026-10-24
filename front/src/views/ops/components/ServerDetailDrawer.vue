<script setup lang="ts">
import { ElMessage } from 'element-plus'
import apiList from '@/api/apiList'
import type opsApi from '@/api/moudels/ops'
import type { QuickAction, OpsNotifyChannel } from '@/api/moudels/ops'
import { useOpsNavStore } from '../stores/nav'
import {
    Cpu,
    MemoryStick,
    HardDrive,
    Clock,
    Trash2,
    Plug,
    Terminal,
    Activity,
    Play,
    Plus,
    Zap,
    Search,
    Link,
} from 'lucide-vue-next'
import Badge from '../components/Badge.vue'
import ResourceBar from '../components/ResourceBar.vue'
import Drawer from '../components/Drawer.vue'
import ServerResourcesSection from '../components/ServerResourcesSection.vue'
import { formatTime, formatCores, formatMbTotal, formatPhysicalMemory } from '../meta'
import { computed, ref } from 'vue'
import { useRouter } from 'vue-router'
import type { Server, ServerDetail } from '../types'

const $api = apiList as { ops: typeof opsApi }
const opsNav = useOpsNavStore()
const router = useRouter()

/** 跳转到「中间件与应用」并自动展开该资源详情 */
function openResource(id: string) {
    router.push({ name: 'ops-resources', query: { id } })
}

const props = defineProps<{
    server: Server | undefined
    detail: ServerDetail | undefined
    notifyChannels: OpsNotifyChannel[]
    selectedChannelIds: string[]
    quickActions: QuickAction[]
    quickRunning: boolean
}>()

const emit = defineEmits<{
    'update:selectedChannelIds': [value: string[]]
    'updateNotifyChannels': []
    'close': []
    'openQuickActionAdd': []
    'runQuickAction': [action: QuickAction]
    'runDiagnose': []
    'removeQuickAction': [action: QuickAction]
    'reconnect': [server: Server]
    'openChat': []
    'bindUrl': [target: { id: string; name: string; installType: string; probeUrl?: string }]
}>()

const serviceKeyword = ref('')
const containerKeyword = ref('')

const filteredServices = computed(() => {
    const list = props.detail?.services ?? []
    const kw = serviceKeyword.value.trim().toLowerCase()
    if (!kw) return list
    return list.filter((svc) => svc.name.toLowerCase().includes(kw))
})

const filteredContainers = computed(() => {
    const list = props.detail?.containers ?? []
    const kw = containerKeyword.value.trim().toLowerCase()
    if (!kw) return list
    return list.filter(
        (c) =>
            c.name.toLowerCase().includes(kw) ||
            c.runtime.toLowerCase().includes(kw),
    )
})

function onChannelChange(val: string[]) {
    emit('update:selectedChannelIds', val)
    updateNotifyChannels(val)
}

async function updateNotifyChannels(channelIds: string[]) {
    if (!props.server) return
    try {
        await $api.ops.serverUpdateNotifyChannels(
            props.server.id,
            channelIds,
        )
        ElMessage.success('通知渠道已更新')
    } catch {
        ElMessage.error('更新通知渠道失败')
    }
}
</script>

<template>
  <Drawer :open="!!server" :title="server?.name ?? '详情'" width="440px" @close="emit('close')">
    <div v-if="server" class="detail-stack">
      <!-- 概览 -->
      <div class="ops-card detail-card">
        <div class="detail-card-head">
          <Badge kind="status" :value="server.status" />
          <span class="ops-mono-tag ops-text-faint">{{ server.id }}</span>
        </div>
        <div class="ops-mono detail-grid">
          <div>
            <div class="detail-label">IP</div>
            <div class="detail-value">{{ server.ip }}:{{ server.port }}</div>
          </div>
          <div>
            <div class="detail-label">用户</div>
            <div class="detail-value">{{ server.username }}</div>
          </div>
          <div>
            <div class="detail-label">系统</div>
            <div class="detail-value">{{ server.distro }}</div>
          </div>
          <div>
            <div class="detail-label">位置</div>
            <div class="detail-value">{{ server.location }}</div>
          </div>
        </div>
      </div>

      <!-- 通知渠道 -->
      <div class="ops-card detail-card">
        <div class="ops-mono-tag detail-section-label">通知渠道</div>
        <el-select
          :model-value="selectedChannelIds"
          multiple
          collapse-tags
          collapse-tags-tooltip
          placeholder="留空继承全局配置"
          style="width: 100%"
          @change="onChannelChange"
        >
          <el-option
            v-for="ch in notifyChannels.filter((c) => c.enabled)"
            :key="ch.id"
            :label="`${ch.name}（${ch.channelType}）`"
            :value="ch.id"
          />
        </el-select>
        <div class="ops-text-faint" style="margin-top: 6px; font-size: 12px">
          为该服务器单独配置告警通知渠道，留空则使用全局默认路由。
        </div>
      </div>

      <!-- 资源 -->
      <div class="ops-card detail-card">
        <div class="ops-mono-tag detail-section-label">资源水位</div>
        <div class="resource-stack">
          <div>
            <div class="resource-label">
              <Cpu :size="13" /> CPU
              <span class="resource-total ops-mono-tag">{{ formatCores(server.cpuCores) }}</span>
            </div>
            <ResourceBar :value="server.cpu" />
          </div>
          <div>
            <div class="resource-label">
              <MemoryStick :size="13" /> 内存
              <span class="resource-total ops-mono-tag" :title="server.physicalMemoryMb && server.physicalMemoryMb > 0 ? '物理内存容量' : server.memoryTotalMb > 0 ? '系统探测内存总量' : '容量未采集'">{{ formatPhysicalMemory(server.physicalMemoryMb, server.memoryTotalMb) }}</span>
            </div>
            <ResourceBar :value="server.memory" />
          </div>
          <div>
            <div class="resource-label">
              <HardDrive :size="13" /> 磁盘
              <span v-if="!server.disks?.length" class="resource-total ops-mono-tag">{{ formatMbTotal(server.diskTotalMb) }}</span>
            </div>
            <ResourceBar v-for="disk in server.disks" :key="disk.mount" :value="Math.round(disk.usage)" :label="disk.mount === '/' ? '根分区' : disk.mount" :meta="formatMbTotal(disk.totalMb)" :title="`${disk.mount} · ${disk.device}`" />
            <ResourceBar v-if="!server.disks?.length" :value="server.disk" title="根分区 /（历史采样）" />
          </div>
        </div>
      </div>

      <!-- 服务 -->
      <div v-if="detail" class="ops-card detail-card">
        <div class="ops-mono-tag detail-section-label">服务状态</div>
        <el-input
          v-model="serviceKeyword"
          size="small"
          clearable
          placeholder="检索服务名称"
          class="detail-search"
        >
          <template #prefix>
            <Search :size="13" />
          </template>
        </el-input>
        <div class="service-stack service-list">
          <div v-for="svc in filteredServices" :key="svc.id" class="service-row">
            <span class="ops-mono service-name">
              {{ svc.name }}
              <el-tooltip v-if="svc.probeUrl" :content="svc.probeUrl" placement="top">
                <Link :size="11" class="probe-link-icon" />
              </el-tooltip>
            </span>
            <div class="service-right">
              <span class="ops-mono service-uptime">{{ svc.uptime }}</span>
              <button
                class="icon-btn bind-url-btn"
                :title="svc.probeUrl ? '修改探测 URL' : '绑定探测 URL'"
                @click="emit('bindUrl', { id: svc.id, name: svc.name, installType: 'direct', probeUrl: svc.probeUrl })"
              >
                <Link :size="12" />
              </button>
              <span class="ops-dot" :class="svc.status === 'running' ? 'ops-dot--ok ops-animate-breathe' : 'ops-dot--danger'" />
            </div>
          </div>
          <div v-if="!detail.services.length" class="ops-mono-tag ops-text-faint">暂无采集数据（等待下一轮采集）</div>
          <div v-else-if="!filteredServices.length" class="ops-mono-tag ops-text-faint">无匹配的服务</div>
        </div>
      </div>

      <!-- 承载资源（中间件 / 应用，15-设计 §5） -->
      <ServerResourcesSection v-if="server" :server-id="server.id" @open="openResource" />

      <!-- 容器 -->
      <div v-if="detail && detail.containers.length" class="ops-card detail-card">
        <div class="ops-mono-tag detail-section-label">容器</div>
        <el-input
          v-model="containerKeyword"
          size="small"
          clearable
          placeholder="检索容器名称 / 运行时"
          class="detail-search"
        >
          <template #prefix>
            <Search :size="13" />
          </template>
        </el-input>
        <div class="service-stack service-list">
          <div v-for="c in filteredContainers" :key="c.id" class="service-row">
            <span class="ops-mono service-name">
              {{ c.name }}
              <el-tooltip v-if="c.probeUrl" :content="c.probeUrl" placement="top">
                <Link :size="11" class="probe-link-icon" />
              </el-tooltip>
            </span>
            <div class="service-right">
              <span class="ops-mono-tag ops-text-faint">{{ c.runtime }}</span>
              <span class="ops-mono service-uptime">{{ c.statusText }}</span>
              <button
                class="icon-btn bind-url-btn"
                :title="c.probeUrl ? '修改探测 URL' : '绑定探测 URL'"
                @click="emit('bindUrl', { id: c.id, name: c.name, installType: c.runtime, probeUrl: c.probeUrl })"
              >
                <Link :size="12" />
              </button>
              <span class="ops-dot" :class="c.status === 'running' ? 'ops-dot--ok ops-animate-breathe' : 'ops-dot--danger'" />
            </div>
          </div>
          <div v-if="!filteredContainers.length" class="ops-mono-tag ops-text-faint">无匹配的容器</div>
        </div>
      </div>

      <!-- 最近操作 -->
      <div v-if="detail" class="ops-card detail-card">
        <div class="ops-mono-tag detail-section-label">最近操作</div>
        <div class="ops-stack">
          <div v-for="(op, i) in detail.recentOps" :key="i" class="op-row">
            <Clock :size="12" class="op-icon" />
            <div class="op-body">
              <div class="ops-mono op-action">{{ op.action }}</div>
              <div class="ops-mono-tag op-meta">{{ op.user }} · {{ formatTime(op.ts) }}</div>
            </div>
          </div>
        </div>
      </div>

      <!-- 快捷操作 -->
      <div class="ops-card detail-card">
        <div class="quick-action-head">
          <span class="ops-mono-tag"><Zap :size="13" /> 快捷操作</span>
          <button class="icon-btn" title="新增快捷操作" @click="emit('openQuickActionAdd')">
            <Plus :size="14" />
          </button>
        </div>
        <button class="ops-btn-ghost quick-diagnose-btn" :disabled="quickRunning" @click="emit('runDiagnose')">
          <Activity :size="13" /> 一键诊断
        </button>
        <div v-if="quickActions.length" class="quick-action-grid">
          <div v-for="a in quickActions" :key="a.id" class="quick-action-item">
            <button class="quick-action-run" :disabled="quickRunning" @click="emit('runQuickAction', a)">
              <Play :size="12" />
              <span class="ops-mono">{{ a.name }}</span>
              <el-tag v-if="a.builtin" size="small" type="info" effect="plain">内置</el-tag>
            </button>
            <button v-if="!a.builtin" class="icon-btn quick-action-del" title="删除" @click="emit('removeQuickAction', a)">
              <Trash2 :size="12" />
            </button>
          </div>
        </div>
        <div v-else class="quick-action-empty">暂无快捷操作</div>
      </div>

      <!-- 操作 -->
      <div class="detail-actions">
        <button class="ops-btn-primary detail-primary-btn" @click="emit('openChat')">
          <Terminal :size="13" /> 对话运维
        </button>
        <button class="ops-btn-ghost header-btn" @click="emit('reconnect', server)">
          <Plug :size="13" /> 重连
        </button>
      </div>
    </div>
  </Drawer>
</template>

<style scoped lang="scss">
.header-btn {
  height: 36px;
  padding: 0 12px;
  font-size: 12px;
}

.detail-stack {
  display: flex;
  flex-direction: column;
  gap: 20px;
}

.detail-card {
  padding: 16px;
}

.detail-card-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
}

.detail-grid {
  margin-top: 12px;
  display: grid;
  grid-template-columns: repeat(2, 1fr);
  gap: 12px;
  font-size: 12px;
}

.detail-label {
  color: var(--app-text-tertiary);
}

.detail-value {
  color: var(--app-text);
}

.detail-section-label {
  margin-bottom: 12px;
  color: var(--app-text-secondary);
}

.resource-stack {
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.resource-label {
  margin-bottom: 4px;
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 12px;
  color: var(--app-text-soft);
}

.resource-total {
  margin-left: auto;
  color: var(--app-text-tertiary);
  font-variant-numeric: tabular-nums;
}

.service-stack {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.service-list {
  max-height: 240px;
  overflow-y: auto;
}

.detail-search {
  margin-bottom: 10px;
}

.service-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  border-radius: var(--app-radius-xs);
  background: var(--app-bg-muted);
  padding: 8px 12px;
}

.service-name {
  font-size: 12px;
  color: var(--app-text);
}

.service-right {
  display: flex;
  align-items: center;
  gap: 8px;
}

.service-uptime {
  font-size: 12px;
  color: var(--app-text-tertiary);
}

.probe-link-icon {
  margin-left: 4px;
  vertical-align: -1px;
  color: var(--app-accent);
}

.bind-url-btn {
  width: 22px;
  height: 22px;
  flex-shrink: 0;
}

.ops-stack {
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.op-row {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  font-size: 12px;
}

.op-icon {
  margin-top: 2px;
  color: var(--app-text-tertiary);
}

.op-body {
  min-width: 0;
  flex: 1;
}

.op-action {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--app-text-soft);
}

.op-meta {
  color: var(--app-text-tertiary);
}

.detail-actions {
  display: flex;
  gap: 8px;
}

.detail-primary-btn {
  height: 36px;
  flex: 1;
  font-size: 12px;
}

/* ---------- 快捷操作面板 ---------- */

.quick-action-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  margin-bottom: 12px;
}

.quick-diagnose-btn {
  width: 100%;
  height: 32px;
  margin-bottom: 12px;
  font-size: 12px;
}

.quick-action-grid {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.quick-action-item {
  display: flex;
  align-items: center;
  gap: 4px;
}

.quick-action-run {
  display: flex;
  flex: 1;
  align-items: center;
  gap: 6px;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-xs);
  background: var(--app-bg-muted);
  padding: 6px 10px;
  font-size: 12px;
  color: var(--app-text-soft);
  cursor: pointer;
  transition: background 0.2s, color 0.2s, border-color 0.2s;

  &:hover:not(:disabled) {
    background: var(--app-bg-hover);
    color: var(--app-text);
    border-color: rgba(var(--app-accent-rgb), 0.3);
  }

  &:disabled {
    opacity: 0.5;
    cursor: not-allowed;
  }
}

.quick-action-del {
  flex-shrink: 0;
}

.quick-action-empty {
  font-size: 12px;
  color: var(--app-text-tertiary);
  text-align: center;
  padding: 12px 0;
}

.icon-btn {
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
</style>
