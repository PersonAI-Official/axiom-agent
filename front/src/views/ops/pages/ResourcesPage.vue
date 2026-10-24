<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { useRoute } from 'vue-router'
import {
    AlertTriangle,
    Network,
    Pencil,
    Play,
    Plus,
    RefreshCw,
    ScanSearch,
    Search,
    Trash2,
} from 'lucide-vue-next'
import PageHeader from '../components/PageHeader.vue'
import Sparkline from '../components/Sparkline.vue'
import ResourceDetailDrawer from '../components/ResourceDetailDrawer.vue'
import ResourceUpsertDialog from '../components/ResourceUpsertDialog.vue'
import ResourceDiscoverDialog from '../components/ResourceDiscoverDialog.vue'
import ResourceTopologyDialog from '../components/ResourceTopologyDialog.vue'
import resourceApi, {
    type ResourceFilter,
    type ResourceListItem,
    type ResourceProfile,
    type ResourceStatus,
    type ResourceSummary,
} from '@/api/moudels/resource'

/**
 * 中间件与应用管理（15-中间件与应用管理设计 §5）
 *
 * 页面定位：非主机、非 SQL 数据源的运维资产统一入口。
 * 列表按「问题清单」组织——每行只给 1 个诊断指标 + 微图，先回答"哪里不对"，
 * 再让人点进详情看全量指标；不做成"指标大表格"，避免每类中间件指标异构导致列无效。
 */
const route = useRoute()
const resources = ref<ResourceListItem[]>([])
const summary = ref<ResourceSummary | null>(null)
const profiles = ref<ResourceProfile[]>([])
const loading = ref(false)
const refreshing = ref(false)
const errorText = ref('')
const notice = ref('')

const keyword = ref('')
const kind = ref<'' | 'middleware' | 'app'>('')
const typeCode = ref('')
const status = ref<'' | ResourceStatus>('')
const onlyProblem = ref(false)

const detailOpen = ref(false)
const detailId = ref<string | null>(null)
const upsertOpen = ref(false)
const editing = ref<ResourceListItem | null>(null)
const discoverOpen = ref(false)
const topologyOpen = ref(false)

const apps = computed(() => resources.value.filter((item) => item.kind === 'app'))

const statusOptions: Array<{ key: '' | ResourceStatus; label: string }> = [
    { key: '', label: '全部状态' },
    { key: 'offline', label: '不可达' },
    { key: 'warning', label: '告警中' },
    { key: 'online', label: '正常' },
    { key: 'unknown', label: '待采集' },
]

const kindOptions: Array<{ key: '' | 'middleware' | 'app'; label: string }> = [
    { key: '', label: '全部资产' },
    { key: 'middleware', label: '中间件' },
    { key: 'app', label: '应用' },
]

/** 类型下拉只列当前 kind 下的类型，避免选了「应用」却出现 Redis */
const typeOptions = computed(() =>
    profiles.value.filter((profile) => !kind.value || profile.kind === kind.value)
)

function currentFilter(): ResourceFilter {
    return {
        keyword: keyword.value.trim() || undefined,
        kind: kind.value || undefined,
        typeCode: typeCode.value || undefined,
        status: status.value || undefined,
    }
}

const isProblem = (item: ResourceListItem) =>
    item.status === 'offline' || item.status === 'warning' || item.alertCount > 0

const visibleResources = computed(() =>
    onlyProblem.value ? resources.value.filter(isProblem) : resources.value
)

async function loadAll(showLoading = true) {
    if (showLoading) loading.value = true
    errorText.value = ''
    try {
        const [list, stat] = await Promise.all([
            resourceApi.list(currentFilter()),
            resourceApi.summary(),
        ])
        resources.value = list
        summary.value = stat
    } catch (e) {
        errorText.value = String((e as Error)?.message ?? e)
    } finally {
        loading.value = false
    }
}

async function refreshCollect() {
    refreshing.value = true
    notice.value = ''
    try {
        const count = await resourceApi.collectAll()
        notice.value = `已触发 ${count} 个资源的采集，稍后刷新查看结果`
        window.setTimeout(() => loadAll(false), 1500)
    } catch (e) {
        errorText.value = String((e as Error)?.message ?? e)
    } finally {
        refreshing.value = false
    }
}

function openDetail(item: ResourceListItem) {
    detailId.value = item.id
    detailOpen.value = true
}

function openCreate() {
    editing.value = null
    upsertOpen.value = true
}

function openEdit(item: ResourceListItem) {
    editing.value = item
    upsertOpen.value = true
}

async function quickTest(item: ResourceListItem) {
    notice.value = `正在检测 ${item.name}…`
    try {
        const result = await resourceApi.test(item.id)
        notice.value = result.ok
            ? `${item.name} 检测成功：${result.samples
                .slice(0, 4)
                .map((s) => `${s.label} ${Number(s.value.toFixed(1))}${s.unit}`)
                .join(' · ')}`
            : `${item.name} 检测失败：${result.statusText}`
        await loadAll()
    } catch (e) {
        notice.value = String((e as Error)?.message ?? e)
    }
}

async function removeResource(item: ResourceListItem) {
    if (!window.confirm(`确认删除资源「${item.name}」？其指标、规则、采集日志与告警将一并清理。`)) return
    try {
        await resourceApi.remove(item.id)
        if (detailId.value === item.id) detailOpen.value = false
        await loadAll(false)
        notice.value = `已删除 ${item.name}`
    } catch (e) {
        errorText.value = String((e as Error)?.message ?? e)
    }
}

function onDeleted(id: string) {
    if (detailId.value === id) detailOpen.value = false
    loadAll(false)
}

function onSelectRelated(id: string) {
    detailId.value = id
    detailOpen.value = true
}

function statusText(item: ResourceListItem) {
    if (!item.enabled) return '已停用'
    switch (item.status) {
    case 'online':
        return '正常'
    case 'warning':
        return '告警中'
    case 'offline':
        return '不可达'
    default:
        return '待采集'
    }
}

function statusDot(item: ResourceListItem) {
    if (!item.enabled) return 'ops-dot--faint'
    switch (item.status) {
    case 'online':
        return 'ops-dot--ok'
    case 'warning':
        return 'ops-dot--warn'
    case 'offline':
        return 'ops-dot--danger'
    default:
        return 'ops-dot--faint'
    }
}

function formatMetric(value: number | null | undefined, unit: string, precision = 1) {
    if (value == null || !Number.isFinite(value)) return '—'
    return `${value.toFixed(precision)}${unit}`
}

let timer: number | undefined

onMounted(async () => {
    try {
        profiles.value = await resourceApi.profiles()
    } catch {
        profiles.value = []
    }
    await loadAll()
    // 从服务器详情「承载资源」跳过来时自动展开详情（?id=xxx）
    const queryId = typeof route.query.id === 'string' ? route.query.id : ''
    if (queryId && resources.value.some((item) => item.id === queryId)) {
        detailId.value = queryId
        detailOpen.value = true
    }
    // 采集周期 60s，页面每 60s 轻量刷新一次（不打断详情抽屉的独立请求）
    timer = window.setInterval(() => loadAll(false), 60_000)
})

onBeforeUnmount(() => {
    if (timer) window.clearInterval(timer)
})
</script>

<template>
  <div class="resources-page">
    <PageHeader
      title="中间件与应用"
      eyebrow="MIDDLEWARE & APP"
      subtitle="Redis / Kafka / RabbitMQ / RocketMQ / Elasticsearch / Tomcat / ZooKeeper / etcd / MinIO / HAProxy / MongoDB 与业务应用的统一运维入口"
    >
      <template #actions>
        <button class="ops-btn-ghost" :disabled="refreshing" @click="refreshCollect">
          <RefreshCw :size="13" /><span>{{ refreshing ? '采集中…' : '立即刷新' }}</span>
        </button>
        <button class="ops-btn-ghost" @click="topologyOpen = true">
          <Network :size="13" /><span>依赖拓扑</span>
        </button>
        <button class="ops-btn-ghost" @click="discoverOpen = true">
          <ScanSearch :size="13" /><span>自动发现</span>
        </button>
        <button class="ops-btn-primary" @click="openCreate">
          <Plus :size="13" /><span>新增</span>
        </button>
      </template>
    </PageHeader>

    <!-- 状态条：先用一句话回答"整体有没有问题" -->
    <div class="summary-strip">
      <div class="summary-item">
        <span class="ops-mono-tag label">资产总数</span>
        <span class="ops-mono value">{{ summary?.total ?? 0 }}</span>
      </div>
      <div class="summary-item">
        <span class="ops-mono-tag label">中间件 / 应用</span>
        <span class="ops-mono value">{{ summary?.middlewareTotal ?? 0 }} / {{ summary?.appTotal ?? 0 }}</span>
      </div>
      <div class="summary-item tone-ok">
        <span class="ops-mono-tag label">正常</span>
        <span class="ops-mono value">{{ summary?.online ?? 0 }}</span>
      </div>
      <div class="summary-item tone-warn">
        <span class="ops-mono-tag label">告警中</span>
        <span class="ops-mono value">{{ summary?.warning ?? 0 }}</span>
      </div>
      <div class="summary-item tone-danger">
        <span class="ops-mono-tag label">不可达</span>
        <span class="ops-mono value">{{ summary?.offline ?? 0 }}</span>
      </div>
      <div class="summary-item">
        <span class="ops-mono-tag label">待采集</span>
        <span class="ops-mono value">{{ summary?.unknown ?? 0 }}</span>
      </div>
    </div>

    <!-- 筛选 -->
    <div class="filters">
      <div class="search-box">
        <Search :size="13" class="ops-text-faint" />
        <input
          v-model="keyword"
          class="ops-input search-input"
          placeholder="搜索名称 / 地址"
          @keyup.enter="loadAll(false)"
        />
      </div>
      <el-select v-model="kind" size="small" class="filter-select" placeholder="资产类型" @change="typeCode = ''; loadAll(false)">
        <el-option v-for="opt in kindOptions" :key="opt.key" :label="opt.label" :value="opt.key" />
      </el-select>
      <el-select v-model="typeCode" size="small" class="filter-select" placeholder="具体类型" clearable @change="loadAll(false)">
        <el-option v-for="opt in typeOptions" :key="opt.typeCode" :label="opt.label" :value="opt.typeCode" />
      </el-select>
      <el-select v-model="status" size="small" class="filter-select" placeholder="状态" @change="loadAll(false)">
        <el-option v-for="opt in statusOptions" :key="opt.key" :label="opt.label" :value="opt.key" />
      </el-select>
      <label class="checkbox ops-mono-tag">
        <input v-model="onlyProblem" type="checkbox" />
        <span>只看有问题的</span>
      </label>
      <div class="spacer" />
      <button class="ops-btn-ghost" :disabled="loading" @click="loadAll()">
        <RefreshCw :size="13" /><span>刷新</span>
      </button>
    </div>

    <div v-if="notice" class="notice ops-mono">{{ notice }}</div>
    <div v-if="errorText" class="notice err ops-mono">{{ errorText }}</div>

    <!-- 问题清单 -->
    <div class="list ops-card">
      <div class="list-head row-grid ops-mono-tag">
        <span>状态</span>
        <span>名称 / 类型</span>
        <span>地址</span>
        <span>诊断指标</span>
        <span>趋势</span>
        <span>告警</span>
        <span>承载主机</span>
        <span>操作</span>
      </div>

      <div v-if="loading && !resources.length" class="empty ops-mono-tag">加载中…</div>
      <div v-else-if="!visibleResources.length" class="empty ops-mono-tag">
        <template v-if="onlyProblem">当前没有异常资产，全部采集正常</template>
        <template v-else>
          还没有纳管任何中间件：点「自动发现」从已采集主机的服务基线里导入，或手动「新增」
        </template>
      </div>

      <div
        v-for="item in visibleResources"
        :key="item.id"
        class="row row-grid"
        :class="{ 'row--problem': isProblem(item), 'row--disabled': !item.enabled }"
        @click="openDetail(item)"
      >
        <span class="cell-status">
          <span class="ops-dot" :class="statusDot(item)" />
          <span class="ops-mono-tag status-text">{{ statusText(item) }}</span>
          <span v-if="item.dataPlane !== 'collect'" class="ops-mono-tag plane-badge">{{ item.dataPlaneLabel }}</span>
        </span>

        <span class="cell-name">
          <span class="name">{{ item.name }}</span>
          <span class="ops-mono-tag sub">
            {{ item.typeLabel }}
            <template v-if="item.kind === 'app'"> · {{ item.memberCount }} 个实例</template>
            <template v-else-if="item.kind === 'middleware' && item.appName"> · 归属 {{ item.appName }}</template>
          </span>
        </span>

        <span class="ops-mono address">{{ item.address || '—' }}</span>

        <span class="cell-metric">
          <template v-if="item.diagnosticLabel">
            <span class="ops-mono-tag metric-label">{{ item.diagnosticLabel }}</span>
            <span
              class="ops-mono metric-value"
              :class="{
                'ops-tone-danger': item.status === 'offline',
                'ops-tone-warn': item.status === 'warning',
              }"
            >
              {{ formatMetric(item.diagnosticValue, item.diagnosticUnit) }}
            </span>
          </template>
          <span v-else class="ops-mono-tag ops-text-faint">仅探活</span>
        </span>

        <span class="cell-trend">
          <Sparkline v-if="item.trend.length > 1" :data="item.trend" :height="22" />
          <span v-else class="ops-mono-tag ops-text-faint">—</span>
        </span>

        <span class="cell-alert">
          <span v-if="item.alertCount" class="alert-badge" :class="{ critical: item.status === 'offline' }">
            <AlertTriangle :size="11" />{{ item.alertCount }}
          </span>
          <span v-else class="ops-mono-tag ops-text-faint">—</span>
        </span>

        <span class="ops-mono-tag host">{{ item.serverName || '—' }}</span>

        <span class="cell-actions" @click.stop>
          <button class="icon-btn" title="立即检测" @click="quickTest(item)"><Play :size="13" /></button>
          <button class="icon-btn" title="编辑" @click="openEdit(item)"><Pencil :size="13" /></button>
          <button class="icon-btn danger" title="删除" @click="removeResource(item)"><Trash2 :size="13" /></button>
        </span>
      </div>
    </div>

    <ResourceDetailDrawer
      :open="detailOpen"
      :resource-id="detailId"
      :all-resources="resources"
      @close="detailOpen = false"
      @edit="openEdit"
      @deleted="onDeleted"
      @select="onSelectRelated"
    />

    <ResourceUpsertDialog
      :open="upsertOpen"
      :profiles="profiles"
      :editing="editing"
      :apps="apps"
      @close="upsertOpen = false"
      @saved="loadAll(false)"
    />

    <ResourceDiscoverDialog :open="discoverOpen" @close="discoverOpen = false" @imported="loadAll(false)" />

    <ResourceTopologyDialog :open="topologyOpen" :all-resources="resources" @close="topologyOpen = false" />
  </div>
</template>

<style scoped lang="scss">
.resources-page {
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.summary-strip {
  display: flex;
  align-items: center;
  gap: 24px;
  padding: 12px 16px;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-card);
  background: var(--app-white);
}

.summary-item {
  display: flex;
  flex-direction: column;
  gap: 2px;
  .label { font-size: 10px; color: var(--app-text-tertiary); }
  .value { font-size: 18px; font-weight: 600; }
  &.tone-ok .value { color: var(--app-success); }
  &.tone-warn .value { color: var(--app-warning); }
  &.tone-danger .value { color: var(--app-danger); }
}

.filters {
  display: flex;
  align-items: center;
  gap: 8px;
  .spacer { flex: 1; }
}

.search-box {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 0 8px;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-sm);
  background: var(--app-white);
  .search-input {
    border: none;
    background: transparent;
    width: 180px;
    outline: none;
  }
}

.filter-select { width: 120px; }

.checkbox {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: 11px;
  color: var(--app-text-secondary);
}

.notice {
  font-size: 11px;
  color: var(--app-text-secondary);
  &.err { color: var(--app-danger); }
}

.list {
  overflow: hidden;
}

.row-grid {
  display: grid;
  grid-template-columns: 112px minmax(180px, 1.6fr) 150px 150px 90px 60px 110px 96px;
  gap: 10px;
  align-items: center;
  padding: 9px 14px;
}

.list-head {
  background: var(--app-bg-soft, var(--app-bg));
  color: var(--app-text-tertiary);
  font-size: 10px;
  border-bottom: 1px solid var(--app-line-dark);
}

.row {
  border-bottom: 1px solid var(--app-line-dark);
  cursor: pointer;
  font-size: 12px;
  &:last-child { border-bottom: none; }
  &:hover { background: var(--app-bg-soft, var(--app-bg)); }
  &--problem {
    border-left: 2px solid var(--app-danger);
    padding-left: 12px;
  }
  &--disabled { opacity: 0.55; }
}

.cell-status {
  display: flex;
  align-items: center;
  gap: 6px;
  .status-text { font-size: 10px; }
  .plane-badge {
    font-size: 9px;
    border: 1px solid var(--app-line-dark);
    border-radius: 999px;
    padding: 0 5px;
    color: var(--app-text-tertiary);
  }
}

.cell-name {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
  .name {
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .sub { font-size: 10px; color: var(--app-text-tertiary); }
}

.address {
  font-size: 11px;
  color: var(--app-text-secondary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.cell-metric {
  display: flex;
  flex-direction: column;
  gap: 1px;
  .metric-label { font-size: 10px; color: var(--app-text-tertiary); }
  .metric-value { font-size: 13px; font-weight: 600; }
}

.cell-trend { display: flex; align-items: center; }

.alert-badge {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  font-size: 11px;
  padding: 1px 6px;
  border-radius: 999px;
  color: var(--app-warning);
  border: 1px solid var(--app-warning);
  &.critical {
    color: var(--app-danger);
    border-color: var(--app-danger);
  }
}

.host { color: var(--app-text-tertiary); font-size: 10px; }

.cell-actions {
  display: flex;
  align-items: center;
  gap: 4px;
}

.icon-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 24px;
  height: 24px;
  border-radius: 4px;
  border: 1px solid transparent;
  background: transparent;
  color: var(--app-text-secondary);
  cursor: pointer;
  &:hover { border-color: var(--app-line-dark); color: var(--app-text); }
  &.danger:hover { color: var(--app-danger); border-color: var(--app-danger); }
}

.empty {
  padding: 48px 16px;
  text-align: center;
  color: var(--app-text-tertiary);
  line-height: 1.8;
}
</style>