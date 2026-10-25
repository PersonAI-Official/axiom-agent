<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { useRoute } from 'vue-router'
import {
    Activity,
    AlertTriangle,
    Boxes,
    CircleCheck,
    Network,
    Pencil,
    Play,
    PlugZap,
    Plus,
    RefreshCw,
    ScanSearch,
    Search,
    Trash2,
    X,
} from 'lucide-vue-next'
import PageHeader from '../components/PageHeader.vue'
import StatCard from '../components/StatCard.vue'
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
/** 一次性提示（已删除/已触发采集/检测结果）自动消失，避免删完资源后横幅一直赖在页面上 */
let noticeTimer: number | undefined
function setNotice(text: string, autoClearMs = 6000) {
    notice.value = text
    if (noticeTimer) window.clearTimeout(noticeTimer)
    noticeTimer = undefined
    if (autoClearMs > 0) {
        noticeTimer = window.setTimeout(() => {
            notice.value = ''
            noticeTimer = undefined
        }, autoClearMs)
    }
}
function clearNotice() {
    if (noticeTimer) window.clearTimeout(noticeTimer)
    noticeTimer = undefined
    notice.value = ''
}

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
        setNotice(
            count > 0
                ? `已触发 ${count} 个资源的采集，稍后刷新查看结果`
                : '当前没有启用的资源需要采集：先新增资源或打开「启用采集与告警」',
        )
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
    setNotice(`正在检测 ${item.name}…`, 0)
    try {
        const result = await resourceApi.test(item.id)
        setNotice(
            result.ok
                ? `${item.name} 检测成功：${result.samples
                    .slice(0, 4)
                    .map((s) => `${s.label} ${Number(s.value.toFixed(1))}${s.unit}`)
                    .join(' · ')}`
                : `${item.name} 检测失败：${result.statusText}`,
            8000,
        )
        await loadAll()
    } catch (e) {
        setNotice(String((e as Error)?.message ?? e), 8000)
    }
}

async function removeResource(item: ResourceListItem) {
    if (!window.confirm(`确认删除资源「${item.name}」？其指标、规则、采集日志与告警将一并清理。`)) return
    try {
        await resourceApi.remove(item.id)
        if (detailId.value === item.id) detailOpen.value = false
        await loadAll(false)
        setNotice(`已删除 ${item.name}`)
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
    if (noticeTimer) window.clearTimeout(noticeTimer)
    if (timer) window.clearInterval(timer)
})
</script>

<template>
  <div class="resources-page">
    <PageHeader
      eyebrow="// middleware & app"
      title="中间件与应用"
      subtitle="中间件与业务应用的统一运维入口：采集、告警与依赖关系"
    >
      <template #actions>
        <button class="ops-btn-ghost header-btn" :disabled="refreshing" @click="refreshCollect">
          <RefreshCw :size="14" :class="{ 'ops-animate-spin': refreshing }" />
          {{ refreshing ? '采集中…' : '立即刷新' }}
        </button>
        <button class="ops-btn-ghost header-btn" @click="topologyOpen = true">
          <Network :size="14" />
          依赖拓扑
        </button>
        <button class="ops-btn-ghost header-btn" @click="discoverOpen = true">
          <ScanSearch :size="14" />
          自动发现
        </button>
        <button class="ops-btn-primary header-btn" @click="openCreate">
          <Plus :size="14" />
          新增资源
        </button>
      </template>
    </PageHeader>

    <!-- 状态卡 -->
    <div class="stat-grid">
      <StatCard
        label="纳管资产"
        :value="summary?.total ?? 0"
        unit="个"
        :icon="Boxes"
        tone="accent"
        :foot="`中间件 ${summary?.middlewareTotal ?? 0} · 应用 ${summary?.appTotal ?? 0} · 待采集 ${summary?.unknown ?? 0}`"
      />
      <StatCard label="正常" :value="summary?.online ?? 0" unit="个" :icon="CircleCheck" tone="ok" />
      <StatCard
        label="告警中"
        :value="summary?.warning ?? 0"
        unit="个"
        :icon="AlertTriangle"
        :tone="(summary?.warning ?? 0) > 0 ? 'warn' : 'ok'"
      />
      <StatCard
        label="不可达"
        :value="summary?.offline ?? 0"
        unit="个"
        :icon="PlugZap"
        :tone="(summary?.offline ?? 0) > 0 ? 'danger' : 'ok'"
      />
    </div>

    <!-- 筛选 -->
    <div class="ops-card filter-bar">
      <div class="search-box">
        <Search :size="14" class="search-icon" />
        <input
          v-model="keyword"
          class="ops-input ops-mono search-input"
          placeholder="搜索名称 / 地址"
          @keyup.enter="loadAll(false)"
        />
      </div>
      <el-select v-model="kind" class="filter-select" placeholder="资产类型" @change="typeCode = ''; loadAll(false)">
        <el-option v-for="opt in kindOptions" :key="opt.key" :label="opt.label" :value="opt.key" />
      </el-select>
      <el-select v-model="typeCode" class="filter-select" placeholder="具体类型" clearable @change="loadAll(false)">
        <el-option v-for="opt in typeOptions" :key="opt.typeCode" :label="opt.label" :value="opt.typeCode" />
      </el-select>
      <el-select v-model="status" class="filter-select" placeholder="状态" @change="loadAll(false)">
        <el-option v-for="opt in statusOptions" :key="opt.key" :label="opt.label" :value="opt.key" />
      </el-select>
      <label class="filter-check ops-mono-tag">
        <input v-model="onlyProblem" type="checkbox" />
        <span>只看有问题的</span>
      </label>
      <button class="ops-btn-ghost header-btn" :disabled="loading" @click="loadAll()">
        <RefreshCw :size="14" :class="{ 'ops-animate-spin': loading }" />
        刷新
      </button>
    </div>

    <div v-if="notice" class="page-notice">
      <Activity :size="13" class="notice-icon" />
      <span class="notice-text">{{ notice }}</span>
      <button class="notice-close" title="关闭提示" @click="clearNotice">
        <X :size="12" />
      </button>
    </div>
    <div v-if="errorText" class="page-notice err">
      <AlertTriangle :size="13" class="notice-icon" />
      <span class="notice-text">{{ errorText }}</span>
      <button class="notice-close" title="关闭提示" @click="errorText = ''">
        <X :size="12" />
      </button>
    </div>

    <!-- 问题清单 -->
    <div class="ops-card table-card">
      <table class="asset-table">
        <thead>
          <tr>
            <th class="ops-mono-tag">状态</th>
            <th class="ops-mono-tag">名称 / 类型</th>
            <th class="ops-mono-tag">地址</th>
            <th class="ops-mono-tag">诊断指标</th>
            <th class="ops-mono-tag">趋势（1h）</th>
            <th class="ops-mono-tag">告警</th>
            <th class="ops-mono-tag">承载主机</th>
            <th class="ops-mono-tag th-right">操作</th>
          </tr>
        </thead>
        <tbody>
          <tr
            v-for="item in visibleResources"
            :key="item.id"
            class="asset-row"
            :class="{ 'is-problem': isProblem(item), 'is-disabled': !item.enabled }"
            @click="openDetail(item)"
          >
            <td>
              <span class="status-cell">
                <span class="ops-dot" :class="statusDot(item)" />
                <span class="status-text">{{ statusText(item) }}</span>
                <span v-if="item.dataPlane !== 'collect'" class="plane-badge ops-mono-tag">{{ item.dataPlaneLabel }}</span>
              </span>
            </td>
            <td>
              <div class="name-cell">
                <span class="name">{{ item.name }}</span>
                <span class="sub ops-mono-tag">
                  {{ item.typeLabel }}
                  <template v-if="item.kind === 'app'"> · {{ item.memberCount }} 个实例</template>
                  <template v-else-if="item.kind === 'middleware' && item.appName"> · 归属 {{ item.appName }}</template>
                </span>
              </div>
            </td>
            <td class="ops-mono addr">{{ item.address || '—' }}</td>
            <td>
              <div v-if="item.diagnosticLabel" class="metric-cell">
                <span class="metric-label ops-mono-tag">{{ item.diagnosticLabel }}</span>
                <span
                  class="metric-value ops-mono"
                  :class="{
                    'ops-tone-danger': item.status === 'offline',
                    'ops-tone-warn': item.status === 'warning',
                  }"
                >
                  {{ formatMetric(item.diagnosticValue, item.diagnosticUnit) }}
                </span>
              </div>
              <span v-else class="ops-mono-tag ops-text-faint">仅探活</span>
            </td>
            <td>
              <Sparkline v-if="item.trend.length > 1" :data="item.trend" :height="24" :fill="false" />
              <span v-else class="ops-mono-tag ops-text-faint">—</span>
            </td>
            <td>
              <span v-if="item.alertCount" class="alert-badge" :class="{ critical: item.status === 'offline' }">
                <AlertTriangle :size="11" />{{ item.alertCount }}
              </span>
              <span v-else class="ops-mono-tag ops-text-faint">—</span>
            </td>
            <td class="ops-mono-tag host">{{ item.serverName || '—' }}</td>
            <td class="th-right">
              <div class="row-actions" @click.stop>
                <button class="icon-btn" title="立即检测" @click="quickTest(item)"><Play :size="14" /></button>
                <button class="icon-btn" title="编辑" @click="openEdit(item)"><Pencil :size="14" /></button>
                <button class="icon-btn danger" title="删除" @click="removeResource(item)"><Trash2 :size="14" /></button>
              </div>
            </td>
          </tr>
        </tbody>
      </table>

      <div v-if="loading && !resources.length" class="empty-row">加载中…</div>
      <div v-else-if="!visibleResources.length" class="empty-row">
        <template v-if="onlyProblem">当前没有异常资产，全部采集正常</template>
        <template v-else>
          还没有纳管任何中间件：点「自动发现」从已采集主机的服务基线里导入，或手动「新增资源」
        </template>
      </div>

      <div class="table-foot">
        <span>共 {{ visibleResources.length }} 个资产</span>
        <span class="ops-mono-tag">click row -&gt; 详情</span>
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
.stat-grid {
  margin-bottom: 16px;
  display: grid;
  grid-template-columns: repeat(2, 1fr);
  gap: 16px;

  @media (min-width: 1024px) {
    grid-template-columns: repeat(4, 1fr);
  }
}

/* ---------- 筛选条 ---------- */

.filter-bar {
  margin-bottom: 12px;
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 12px;
  padding: 12px;
}

.search-box {
  position: relative;
  flex: 1 1 220px;
  min-width: 200px;
}

.search-icon {
  position: absolute;
  left: 12px;
  top: 50%;
  transform: translateY(-50%);
  color: var(--app-text-tertiary);
  pointer-events: none;
}

.search-box .search-input {
  padding-left: 36px;
  font-size: 14px;
}

.filter-select {
  flex: 0 0 150px;
  width: 150px;
}

.filter-check {
  display: inline-flex;
  flex-shrink: 0;
  align-items: center;
  gap: 6px;
  font-size: 12px;
  color: var(--app-text-secondary);
  cursor: pointer;

  input {
    width: 14px;
    height: 14px;
    accent-color: var(--app-accent);
  }
}

/* ---------- 提示 ---------- */

.page-notice {
  margin-bottom: 12px;
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 8px 12px;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-sm);
  background: var(--app-bg-muted);
  font-size: 12px;
  color: var(--app-text-secondary);

  .notice-icon {
    flex-shrink: 0;
    color: var(--app-accent);
  }

  .notice-text {
    min-width: 0;
    flex: 1;
  }

  .notice-close {
    flex-shrink: 0;
    display: grid;
    place-items: center;
    width: 18px;
    height: 18px;
    padding: 0;
    border: none;
    border-radius: 4px;
    background: transparent;
    color: var(--app-text-muted);
    cursor: pointer;

    &:hover {
      color: var(--app-text-primary);
      background: var(--app-bg-hover);
    }
  }

  &.err {
    color: var(--app-danger);
    .notice-icon { color: var(--app-danger); }
  }
}

/* ---------- 表格 ---------- */

.table-card {
  overflow: hidden;
}

.asset-table {
  width: 100%;
  font-size: 14px;
  border-collapse: collapse;

  th {
    border-bottom: 1px solid var(--app-line-dark);
    padding: 12px 16px;
    text-align: left;
    font-weight: 500;
    color: var(--app-text-secondary);
    white-space: nowrap;
  }

  td {
    padding: 10px 16px;
    border-bottom: 1px solid var(--app-line);
    vertical-align: middle;
  }

  tbody tr:last-child td {
    border-bottom: none;
  }
}

.th-right {
  text-align: right;
}

.asset-row {
  cursor: pointer;

  &:hover td {
    background: var(--app-bg-hover);
  }

  &.is-problem td:first-child {
    box-shadow: inset 2px 0 0 var(--app-danger);
  }

  &.is-disabled {
    opacity: 0.55;
  }
}

.status-cell {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  white-space: nowrap;

  .status-text {
    font-size: 13px;
  }

  .plane-badge {
    font-size: 10px;
    padding: 1px 6px;
    border: 1px solid var(--app-line-dark);
    border-radius: 999px;
    color: var(--app-text-tertiary);
  }
}

.name-cell {
  display: flex;
  flex-direction: column;
  gap: 3px;
  min-width: 0;

  .name {
    font-weight: 600;
    color: var(--app-text);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .sub {
    font-size: 11px;
    color: var(--app-text-tertiary);
  }
}

.addr {
  font-size: 12px;
  color: var(--app-text-secondary);
  white-space: nowrap;
}

.metric-cell {
  display: flex;
  flex-direction: column;
  gap: 3px;
  white-space: nowrap;

  .metric-label {
    font-size: 10px;
    color: var(--app-text-tertiary);
  }

  .metric-value {
    font-size: 14px;
    font-weight: 600;
  }
}

.alert-badge {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  padding: 1px 8px;
  border-radius: 999px;
  border: 1px solid var(--app-warning);
  color: var(--app-warning);
  font-size: 12px;

  &.critical {
    border-color: var(--app-danger);
    color: var(--app-danger);
  }
}

.host {
  font-size: 12px;
  color: var(--app-text-tertiary);
  white-space: nowrap;
}

.row-actions {
  display: inline-flex;
  align-items: center;
  gap: 2px;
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

  &.danger:hover {
    color: var(--app-danger);
  }
}

.empty-row {
  padding: 48px 16px;
  text-align: center;
  font-size: 14px;
  color: var(--app-text-secondary);
}

.table-foot {
  display: flex;
  align-items: center;
  justify-content: space-between;
  border-top: 1px solid var(--app-line-dark);
  padding: 12px 16px;
  font-size: 12px;
  color: var(--app-text-secondary);
}
</style>
