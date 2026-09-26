<script setup lang="ts">
import { ref, computed, onMounted } from 'vue'
import { ElMessage, ElMessageBox } from 'element-plus'
import apiList from '@/api/apiList'
import type opsApi from '@/api/moudels/ops'
import type datasourceApi from '@/api/moudels/datasource'
import type { GroupTreeNode } from '@/api/moudels/ops'
import { useOpsNavStore } from '../stores/nav'
import { useOpsChatStore } from '../stores/chat'
import { useOpsConfigStore, metricAllowed } from '../stores/config'
import {
    Search,
    Plus,
    Database,
    MessageSquare,
    MoreVertical,
    RefreshCw,
    Trash2,
    Plug,
    Folder,
    Pencil,
    SquareTerminal,
    Activity,
    Download,
    Upload,
    ChevronDown,
} from 'lucide-vue-next'
import PageHeader from '../components/PageHeader.vue'
import Badge from '../components/Badge.vue'
import ResourceBar from '../components/ResourceBar.vue'
import StatCard from '../components/StatCard.vue'
import DatasourceDetailDrawer from '../components/DatasourceDetailDrawer.vue'
import DatasourceAddDialog from '../components/DatasourceAddDialog.vue'
import DatasourceImportDialog from '../components/DatasourceImportDialog.vue'
import SqlConsoleDialog from '../components/SqlConsoleDialog.vue'
import { downloadBinaryFile, downloadTextFile } from '@/utils/download'
import ExcelJS from 'exceljs'
import { DB_TYPES, dbActivityLabel, dbTypeLabel } from '../datasourceTypes'
import {
    useOpsDatasourcesStore,
    hasDbMetric,
    type AddDatasourceInput,
    type Datasource,
    type DatasourceDetail,
    type EditDatasourceInput,
} from '../stores/datasources'

const $api = apiList as { ops: typeof opsApi; datasource: typeof datasourceApi }
const opsNav = useOpsNavStore()
const opsConfig = useOpsConfigStore()
const store = useOpsDatasourcesStore()
const chat = useOpsChatStore()

// 指标采集能力仅高级开放：隐藏手动采集入口（周期采集与指标查询工具同步裁剪）
const metricEnabled = computed(() => metricAllowed(opsConfig.usageLevel))

onMounted(() => {
    store.load().catch(() => {
        /* invokeCommand 已统一弹错 */
    })
    loadGroups().catch(() => {
        /* 分组树加载失败不阻塞主流程 */
    })
})

const drawerOpen = ref(false)
const activeId = ref<string | null>(null)
const modalOpen = ref(false)
const menuId = ref<string | null>(null)

// 行内操作菜单通过 Teleport 挂到 body，用 fixed 定位，避免被表格卡片 overflow:hidden 裁剪
const MENU_WIDTH = 144
const MENU_HEIGHT = 154 // 4 个菜单项 + 分隔线的近似高度
const menuPos = ref<{ left: number; top?: number; bottom?: number }>({ left: 0 })

const menuStyle = computed(() => {
    const style: Record<string, string> = { left: `${menuPos.value.left}px` }
    if (menuPos.value.top !== undefined) style.top = `${menuPos.value.top}px`
    if (menuPos.value.bottom !== undefined) style.bottom = `${menuPos.value.bottom}px`
    return style
})

function toggleMenu(id: string, e: MouseEvent) {
    if (menuId.value === id) {
        menuId.value = null
        return
    }
    const rect = (e.currentTarget as HTMLElement).getBoundingClientRect()
    const left = Math.max(8, rect.right - MENU_WIDTH)
    const spaceBelow = window.innerHeight - rect.bottom
    if (spaceBelow >= MENU_HEIGHT + 8 || rect.top < MENU_HEIGHT + 8) {
        menuPos.value = { left, top: rect.bottom + 4 }
    } else {
        menuPos.value = { left, bottom: window.innerHeight - rect.top + 4 }
    }
    menuId.value = id
}

const activeDetail = ref<DatasourceDetail | undefined>(undefined)
const activeDatasource = computed(() =>
    activeId.value ? store.datasources.find((d) => d.id === activeId.value) : undefined,
)

async function openDetail(id: string) {
    activeId.value = id
    drawerOpen.value = true
    activeDetail.value = undefined
    try {
        activeDetail.value = await store.detail(id)
    } catch {
        /* 仅展示概览 */
    }
}

// ─── SQL 控制台 ─────────────────────────────────
const consoleOpen = ref(false)
const consoleDatasource = ref<Datasource | undefined>(undefined)

function openConsole(d: Datasource) {
    menuId.value = null
    consoleDatasource.value = d
    consoleOpen.value = true
}

async function openChatWithDatasource(datasource: Datasource) {
    menuId.value = null
    try {
        await chat.newSession([], '新会话', [datasource.id])
        opsNav.go('chat')
    } catch {
        /* invokeCommand 已统一弹错 */
    }
}

// ─── 新增 / 编辑 / 删除 ─────────────────────────────────
/** 编辑目标：null 表示新增模式 */
const editTarget = ref<Datasource | null>(null)

async function submitAdd(payload: AddDatasourceInput) {
    try {
        await store.add(payload)
        modalOpen.value = false
        ElMessage.success('数据源已保存，正在后台连接测试')
    } catch {
        /* 保存失败保持弹窗 */
    }
}

function openEdit(d: Datasource) {
    menuId.value = null
    editTarget.value = d
    modalOpen.value = true
}

async function submitEdit(payload: EditDatasourceInput & { id: string }) {
    try {
        await store.update(payload.id, payload)
        modalOpen.value = false
    } catch {
        /* 保存失败保持弹窗 */
    }
}

async function removeDatasource(d: Datasource) {
    menuId.value = null
    try {
        await ElMessageBox.confirm(
            `确定删除数据源「${d.name}」吗？将清理其连接池、指标与关联隐患，执行记录保留。`,
            '删除确认',
            { type: 'warning', confirmButtonText: '删除', cancelButtonText: '取消' },
        )
    } catch {
        return // 用户取消
    }
    try {
        await store.remove(d.id)
    } catch {
        /* ignore */
    }
}

function refreshAll() {
    store.load().catch(() => {
        /* invokeCommand 已统一弹错 */
    })
}

/** 手动触发全部数据源立即采集一次 */
async function collectNow() {
    try {
        await store.refresh()
        ElMessage.success('已触发立即采集')
    } catch {
        /* invokeCommand 已统一弹错 */
    }
}

// ─── 导入 / 导出 JSON 与 Excel ─────────────────────────
const importModalOpen = ref(false)
const importFormat = ref<'json' | 'excel'>('json')

function openImport(format: 'json' | 'excel') {
    importFormat.value = format
    importModalOpen.value = true
}

/** 导出数据源配置为 JSON（含明文凭据，可补全/直接重新导入；导出文件需妥善保管） */
async function exportDatasources() {
    try {
        const list = await $api.datasource.export()
        const payload = list.map((d) => ({
            name: d.name,
            dbType: d.dbType,
            host: d.host,
            port: d.port,
            database: d.database,
            username: d.username,
            authType: d.authType,
            credential: d.credential,
            sslMode: d.sslMode,
            driverParams: d.driverParams,
            tags: d.tags ? d.tags.split(',').filter(Boolean) : [],
            location: d.location,
        }))
        const fileName = `datasources-${new Date().toISOString().slice(0, 10)}.json`
        downloadTextFile(fileName, JSON.stringify(payload, null, 2), 'application/json')
        ElMessage.success(`已导出 ${payload.length} 个数据源配置（含明文凭据，请妥善保管导出文件）`)
    } catch {
        /* invokeCommand 已统一弹错 */
    }
}

/** 导出 Excel，字段与导入模板保持一致（凭证为明文，文件需妥善保管） */
async function exportDatasourcesExcel() {
    try {
        const list = await $api.datasource.export()
        const workbook = new ExcelJS.Workbook()
        const sheet = workbook.addWorksheet('数据库数据源')
        sheet.columns = [
            { header: '名称', key: 'name', width: 22 },
            { header: '数据库类型', key: 'dbType', width: 16 },
            { header: '地址', key: 'host', width: 30 },
            { header: '端口', key: 'port', width: 10 },
            { header: '数据库', key: 'database', width: 22 },
            { header: '用户名', key: 'username', width: 20 },
            { header: '认证方式', key: 'authType', width: 18 },
            { header: '凭证', key: 'credential', width: 40 },
            { header: 'SSL 模式', key: 'sslMode', width: 16 },
            { header: '驱动参数', key: 'driverParams', width: 36 },
            { header: '标签', key: 'tags', width: 28 },
            { header: '位置', key: 'location', width: 20 },
        ]
        list.forEach((d) => sheet.addRow({
            name: d.name,
            dbType: d.dbType,
            host: d.host,
            port: d.port,
            database: d.database,
            username: d.username,
            authType: d.authType,
            credential: d.credential ?? '',
            sslMode: d.sslMode,
            driverParams: d.driverParams,
            tags: d.tags ? d.tags.split(',').filter(Boolean).join(',') : '',
            location: d.location,
        }))
        const buffer = await workbook.xlsx.writeBuffer()
        await downloadBinaryFile(
            `datasources-${new Date().toISOString().slice(0, 10)}.xlsx`,
            buffer,
            'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet',
        )
        ElMessage.success(`已导出 ${list.length} 个数据源配置（含明文凭据，请妥善保管导出文件）`)
    } catch {
        /* invokeCommand 已统一弹错 */
    }
}

async function submitImport(items: AddDatasourceInput[]) {
    try {
        const count = await store.importMany(items)
        importModalOpen.value = false
        if (count > 0) {
            ElMessage.success(`成功导入 ${count} 个数据源，正在后台连接测试`)
        } else {
            ElMessage.warning('没有可导入的记录')
        }
    } catch {
        /* 导入失败保持弹窗，invokeCommand 已统一弹错 */
    }
}

async function testConnection(d: Datasource) {
    menuId.value = null
    try {
        const result = await store.testConnection(d.id)
        if (!result.ok) {
            ElMessage.warning(result.error || '连接测试失败')
        } else {
            ElMessage.success(`连接成功 · ${result.latencyMs}ms${result.version ? ` · ${result.version}` : ''}`)
        }
    } catch {
        /* invokeCommand 已统一弹错 */
    }
}

// ─── 分组侧栏（复用 ops_group_tree，只读导航；分组管理在服务器页维护）───
const groupTree = ref<GroupTreeNode[]>([])

/** 扁平化分组树（带缩进层级），便于用简单列表渲染 */
const flatGroups = computed(() => {
    const result: { node: GroupTreeNode; depth: number }[] = []
    function walk(nodes: GroupTreeNode[], depth: number) {
        nodes.forEach((n) => {
            result.push({ node: n, depth })
            if (n.children?.length) walk(n.children, depth + 1)
        })
    }
    walk(groupTree.value, 0)
    return result
})

async function loadGroups() {
    groupTree.value = await $api.ops.groupTree()
}

function selectGroup(gid: string | null) {
    store.activeGroupId = gid
}

/** 地址展示：sqlite 为文件路径，其余 host:port */
function addrText(d: Datasource): string {
    return d.dbType === 'sqlite' ? d.host : `${d.host}:${d.port}`
}
</script>

<template>
  <div @click="menuId = null">
    <PageHeader
      eyebrow="// datasources"
      title="数据源管理"
      subtitle="管理数据库连接资产、连接状态与运行水位"
    >
      <template #actions>
        <button class="ops-btn-ghost header-btn" @click="refreshAll">
          <RefreshCw :size="14" />
          刷新状态
        </button>
        <button v-if="metricEnabled" class="ops-btn-ghost header-btn" @click="collectNow">
          <Activity :size="14" />
          立即采集
        </button>
        <el-dropdown trigger="click" @command="(format: string) => format === 'excel' ? exportDatasourcesExcel() : exportDatasources()">
          <button class="ops-btn-ghost header-btn"><Download :size="14" /> 导出 <ChevronDown :size="13" /></button>
          <template #dropdown>
            <el-dropdown-menu>
              <el-dropdown-item command="json">导出 JSON</el-dropdown-item>
              <el-dropdown-item command="excel">导出 Excel</el-dropdown-item>
            </el-dropdown-menu>
          </template>
        </el-dropdown>
        <el-dropdown trigger="click" @command="(format: 'json' | 'excel') => openImport(format)">
          <button class="ops-btn-ghost header-btn"><Upload :size="14" /> 导入 <ChevronDown :size="13" /></button>
          <template #dropdown>
            <el-dropdown-menu>
              <el-dropdown-item command="json">导入 JSON</el-dropdown-item>
              <el-dropdown-item command="excel">导入 Excel</el-dropdown-item>
            </el-dropdown-menu>
          </template>
        </el-dropdown>
        <button class="ops-btn-primary header-btn" @click="editTarget = null; modalOpen = true">
          <Plus :size="14" />
          新增数据源
        </button>
      </template>
    </PageHeader>

    <!-- 状态卡 -->
    <div class="stat-grid">
      <StatCard label="数据源总数" :value="store.stats.total" unit="个" :icon="Database" tone="accent" />
      <StatCard label="在线" :value="store.stats.online" unit="个" :icon="Database" tone="ok" />
      <StatCard label="告警" :value="store.stats.warning" unit="个" :icon="Database" :tone="store.stats.warning > 0 ? 'warn' : 'ok'" />
      <StatCard label="离线" :value="store.stats.offline" unit="个" :icon="Database" :tone="store.stats.offline > 0 ? 'danger' : 'accent'" />
    </div>

    <!-- 分组 + 列表布局 -->
    <div class="ds-layout">
      <!-- 分组侧栏（只读） -->
      <aside class="ops-card group-sidebar">
        <div class="group-sidebar-head">
          <span class="ops-mono-tag">分组导航</span>
        </div>
        <div class="group-list">
          <button
            class="group-item"
            :class="!store.activeGroupId ? 'group-item--active' : ''"
            @click.stop="selectGroup(null)"
          >
            <Folder :size="13" />
            <span class="group-item-name">全部分组</span>
            <span class="group-count">{{ store.datasources.length }}</span>
          </button>
          <button
            v-for="item in flatGroups"
            :key="item.node.id"
            class="group-item"
            :class="store.activeGroupId === item.node.id ? 'group-item--active' : ''"
            :style="{ paddingLeft: 12 + item.depth * 16 + 'px' }"
            @click.stop="selectGroup(item.node.id)"
          >
            <Folder :size="13" />
            <span class="group-item-name">{{ item.node.name }}</span>
          </button>
          <button
            class="group-item"
            :class="store.activeGroupId === '__ungrouped__' ? 'group-item--active' : ''"
            @click.stop="selectGroup('__ungrouped__')"
          >
            <Folder :size="13" />
            <span class="group-item-name">未分组</span>
          </button>
        </div>
      </aside>

      <!-- 列表主区 -->
      <div class="ds-main">
        <!-- 过滤栏 -->
        <div class="ops-card filter-bar">
          <div class="search-box">
            <Search :size="14" class="search-icon" />
            <input
              v-model="store.keyword"
              class="ops-input ops-mono search-input"
              placeholder="搜索名称 / 地址 / 库名 / 类型…"
            />
          </div>
          <el-select v-model="store.selectedTags" class="filter-select" multiple filterable clearable collapse-tags collapse-tags-tooltip placeholder="标签（全部）" aria-label="按标签筛选">
            <el-option v-for="tag in store.tags" :key="tag" :label="tag" :value="tag" />
          </el-select>
          <el-select v-model="store.selectedStatuses" class="filter-select" multiple clearable collapse-tags collapse-tags-tooltip placeholder="状态（全部）" aria-label="按状态筛选">
            <el-option label="在线" value="online" />
            <el-option label="告警" value="warning" />
            <el-option label="离线" value="offline" />
          </el-select>
          <el-select v-model="store.selectedTypes" class="filter-select" multiple filterable clearable collapse-tags collapse-tags-tooltip placeholder="类型（全部）" aria-label="按数据库类型筛选">
            <el-option v-for="type in DB_TYPES" :key="type.value" :label="type.label" :value="type.value" />
          </el-select>
          <el-select v-model="store.selectedLocations" class="filter-select" multiple filterable clearable collapse-tags collapse-tags-tooltip placeholder="地区（全部）" aria-label="按地区筛选">
            <el-option label="未设置地区" value="__unset__" />
            <el-option v-for="location in store.locations" :key="location" :label="location" :value="location" />
          </el-select>
        </div>

        <!-- 数据源表格 -->
        <div class="ops-card table-card">
          <table class="asset-table">
            <thead>
              <tr>
                <th class="ops-mono-tag">数据源</th>
                <th class="ops-mono-tag">类型</th>
                <th class="ops-mono-tag">地址 / 库</th>
                <th class="ops-mono-tag">状态</th>
                <th class="ops-mono-tag">连接水位</th>
                <th class="ops-mono-tag">QPS / 慢查询</th>
                <th class="ops-mono-tag">标签</th>
                <th class="ops-mono-tag th-right">操作</th>
              </tr>
            </thead>
            <tbody>
              <tr
                v-for="ds in store.filtered"
                :key="ds.id"
                class="asset-row"
                @click="openDetail(ds.id)"
              >
                <td>
                  <div class="host-cell">
                    <div class="host-icon">
                      <Database :size="13" />
                    </div>
                    <span class="ops-mono host-name">{{ ds.name }}</span>
                  </div>
                </td>
                <td class="ops-mono type-cell">{{ dbTypeLabel(ds.dbType) }}</td>
                <td class="ops-mono addr-cell">
                  {{ addrText(ds) }}
                  <span v-if="ds.database" class="addr-db">/ {{ ds.database }}</span>
                </td>
                <td><Badge kind="status" :value="ds.status" /></td>
                <td>
                  <div class="resource-cell">
                    <ResourceBar v-if="hasDbMetric(ds, 'conn_used_pct')" :value="ds.connUsedPct" compact label="连接" />
                    <span v-else class="ops-mono-tag">连接 —</span>
                    <span class="ops-mono-tag threads-hint">{{ dbActivityLabel(ds.dbType) }} {{ hasDbMetric(ds, 'threads_running') ? ds.threadsRunning : '—' }}</span>
                  </div>
                </td>
                <td class="ops-mono qps-cell">{{ hasDbMetric(ds, 'qps') ? ds.qps : '—' }} / {{ hasDbMetric(ds, 'slow_queries') ? ds.slowQueries : '—' }}</td>
                <td>
                  <div class="tags-cell">
                    <span v-for="t in ds.tags" :key="t" class="ops-mono tag">{{ t }}</span>
                  </div>
                </td>
                <td class="td-right" @click.stop>
                  <div class="row-actions">
                    <button class="icon-btn icon-btn--accent" title="快捷对话" aria-label="快捷对话" @click="openChatWithDatasource(ds)">
                      <MessageSquare :size="14" />
                    </button>
                    <button class="icon-btn icon-btn--accent" title="SQL 控制台" @click="openConsole(ds)">
                      <SquareTerminal :size="14" />
                    </button>
                    <button class="icon-btn" @click="toggleMenu(ds.id, $event)">
                      <MoreVertical :size="14" />
                    </button>
                    <Teleport to="body">
                      <div
                        v-if="menuId === ds.id"
                        class="ops-card context-menu"
                        :style="menuStyle"
                      >
                        <button class="menu-item" @click="openEdit(ds)">
                          <Pencil :size="13" /> 编辑
                        </button>
                        <button class="menu-item" @click="testConnection(ds)">
                          <Plug :size="13" /> 连接测试
                        </button>
                        <button v-if="metricEnabled" class="menu-item" @click="menuId = null; store.refresh(ds.id).catch(() => {})">
                          <Activity :size="13" /> 立即采集
                        </button>
                        <div class="menu-divider" />
                        <button class="menu-item menu-item--danger" @click="removeDatasource(ds)">
                          <Trash2 :size="13" /> 删除
                        </button>
                      </div>
                    </Teleport>
                  </div>
                </td>
              </tr>
            </tbody>
          </table>
          <div v-if="!store.filtered.length" class="empty-row">
            未匹配到数据源
          </div>
          <div class="table-foot">
            <span>共 {{ store.filtered.length }} 个数据源</span>
            <span class="ops-mono-tag">click row -> 详情</span>
          </div>
        </div>
      </div>
    </div>

    <!-- 详情抽屉 -->
    <DatasourceDetailDrawer
      :datasource="drawerOpen ? activeDatasource : undefined"
      :detail="activeDetail"
      @close="drawerOpen = false"
      @reconnect="testConnection"
      @open-console="openConsole"
      @open-chat="opsNav.go('chat')"
    />

    <!-- 新增/编辑弹窗 -->
    <DatasourceAddDialog
      v-model="modalOpen"
      :datasource="editTarget ?? undefined"
      @submit="submitAdd"
      @submit-edit="submitEdit"
    />

    <!-- 批量导入弹窗 -->
    <DatasourceImportDialog v-model="importModalOpen" :format="importFormat" @import="submitImport" />

    <!-- SQL 控制台 -->
    <SqlConsoleDialog v-model="consoleOpen" :datasource="consoleDatasource" />
  </div>
</template>

<style scoped lang="scss">
.header-btn {
  height: 36px;
  padding: 0 12px;
  font-size: 12px;
}

.stat-grid {
  margin-bottom: 16px;
  display: grid;
  grid-template-columns: repeat(2, 1fr);
  gap: 16px;

  @media (min-width: 1024px) {
    grid-template-columns: repeat(4, 1fr);
  }
}

.filter-bar {
  margin-bottom: 16px;
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 12px;
  padding: 12px;
}

.search-box {
  position: relative;
  min-width: 240px;
  flex: 1;
}

.search-icon {
  position: absolute;
  left: 12px;
  top: 50%;
  transform: translateY(-50%);
  color: var(--app-text-tertiary);
  pointer-events: none;
}

.search-input {
  padding-left: 36px;
  font-size: 14px;
}

.filter-select {
  width: 180px;
  flex-shrink: 0;
}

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
  }

  td {
    padding: 12px 16px;
    border-bottom: 1px solid var(--app-line);
  }

  tbody tr:last-child td {
    border-bottom: none;
  }
}

.th-right {
  text-align: right !important;
}

.td-right {
  text-align: right;
}

.asset-row {
  cursor: pointer;
  transition: background 0.2s;

  &:hover {
    background: var(--app-bg-hover);
  }
}

.host-cell {
  display: flex;
  align-items: center;
  gap: 10px;
}

.host-icon {
  display: grid;
  place-items: center;
  width: 28px;
  height: 28px;
  border-radius: var(--app-radius-xs);
  background: var(--app-bg-muted);
  color: var(--app-text-soft);
  border: 1px solid var(--app-line-dark);
}

.host-name {
  color: var(--app-text);
}

.type-cell {
  font-size: 12px;
  color: var(--app-text-soft);
}

.addr-cell {
  font-size: 12px;
  color: var(--app-text-soft);
  max-width: 220px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.addr-db {
  color: var(--app-text-tertiary);
}

.resource-cell {
  display: flex;
  width: 150px;
  flex-direction: column;
  gap: 4px;
}

.threads-hint {
  color: var(--app-text-tertiary);
}

.qps-cell {
  font-size: 12px;
  color: var(--app-text-soft);
  font-variant-numeric: tabular-nums;
}

.tags-cell {
  display: flex;
  flex-wrap: wrap;
  gap: 4px;
}

.tag {
  border-radius: 4px;
  border: 1px solid var(--app-line-dark);
  background: var(--app-bg-muted);
  padding: 2px 6px;
  font-size: 12px;
  color: var(--app-text-secondary);
}

.row-actions {
  position: relative;
  display: flex;
  align-items: center;
  justify-content: flex-end;
  gap: 4px;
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

  &--accent:hover {
    color: var(--app-accent);
  }
}

.context-menu {
  position: fixed;
  z-index: 2000;
  width: 144px;
  overflow: hidden;
  padding: 4px 0;
  /* teleport 到 body 后不在 .ops-root 内，卡片样式需自带 */
  background: var(--app-white);
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-card);
  box-shadow: 0 8px 24px rgba(var(--app-black-rgb), 0.12);
}

.menu-item {
  display: flex;
  width: 100%;
  align-items: center;
  gap: 8px;
  border: none;
  background: transparent;
  padding: 6px 12px;
  font-size: 12px;
  color: var(--app-text-soft);
  cursor: pointer;

  &:hover {
    background: var(--app-bg-hover);
    color: var(--app-text);
  }

  &--danger {
    color: var(--app-danger);

    &:hover {
      background: rgba(var(--app-danger-rgb), 0.1);
      color: var(--app-danger);
    }
  }
}

.menu-divider {
  margin: 4px 0;
  height: 1px;
  background: var(--app-line-dark);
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

/* ---------- 分组侧栏布局 ---------- */

.ds-layout {
  display: flex;
  gap: 16px;
  align-items: flex-start;
}

.group-sidebar {
  width: 200px;
  flex-shrink: 0;
  padding: 12px;
}

.group-sidebar-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  margin-bottom: 8px;
}

.group-list {
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.group-item {
  display: flex;
  align-items: center;
  gap: 6px;
  border: none;
  border-radius: var(--app-radius-xs);
  background: transparent;
  padding: 6px 8px;
  font-size: 12px;
  color: var(--app-text-soft);
  cursor: pointer;
  transition: background 0.2s, color 0.2s;
  text-align: left;
  width: 100%;

  &:hover {
    background: var(--app-bg-hover);
    color: var(--app-text);
  }

  &--active {
    background: rgba(var(--app-accent-rgb), 0.1);
    color: var(--app-accent);
  }
}

.group-item-name {
  flex: 1;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.group-count {
  font-family: var(--app-code-font-family);
  font-size: 12px;
  color: var(--app-text-tertiary);
}

.ds-main {
  flex: 1;
  min-width: 0;
}
</style>
