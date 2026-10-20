<script setup lang="ts">
import { ref, computed, onMounted } from 'vue'
import { ElMessage, ElMessageBox } from 'element-plus'
import apiList from '@/api/apiList'
import type opsApi from '@/api/moudels/ops'
import type { QuickAction, QuickActionResult, GroupTreeNode, OpsNotifyChannel } from '@/api/moudels/ops'
import { useOpsNavStore } from '../stores/nav'
import { useOpsConfigStore } from '../stores/config'
import { Search, Plus, MessageSquare, MoreVertical, RefreshCw, Trash2, Plug, Folder, Pencil, Download, Upload, ChevronDown, Copy, Gauge } from 'lucide-vue-next'
import PageHeader from '../components/PageHeader.vue'
import Badge from '../components/Badge.vue'
import ResourceBar from '../components/ResourceBar.vue'
import StatCard from '../components/StatCard.vue'
import Drawer from '../components/Drawer.vue'
import ServerDetailDrawer from '../components/ServerDetailDrawer.vue'
import ServerAddDialog from '../components/ServerAddDialog.vue'
import ServerImportDialog from '../components/ServerImportDialog.vue'
import ServerQuickActionDialog from '../components/ServerQuickActionDialog.vue'
import ServerMetricSourceDialog from '../components/ServerMetricSourceDialog.vue'
import ServiceProbeUrlDialog, { type ProbeUrlTarget } from '../components/ServiceProbeUrlDialog.vue'
import { downloadBinaryFile, downloadTextFile } from '@/utils/download'
import ExcelJS from 'exceljs'
import { useOpsServersStore, type AddServerInput, type EditServerInput } from '../stores/servers'
import { useOpsChatStore } from '../stores/chat'
import { formatCores, formatMbTotal, formatPhysicalMemory } from '../meta'
import type { Server, ServerDetail } from '../types'

const $api = apiList as { ops: typeof opsApi }
const opsNav = useOpsNavStore()
const opsConfig = useOpsConfigStore()
const store = useOpsServersStore()
const chat = useOpsChatStore()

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
const MENU_HEIGHT = 116 // 3 个菜单项 + 分隔线的近似高度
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

const activeDetail = ref<ServerDetail | undefined>(undefined)
const activeServer = computed(() =>
    activeId.value ? store.servers.find((s) => s.id === activeId.value) : undefined
)

const notifyChannels = ref<OpsNotifyChannel[]>([])
const selectedChannelIds = ref<string[]>([])

function parseChannelIds(json?: string): string[] {
    if (!json) return []
    try {
        return JSON.parse(json)
    } catch {
        return []
    }
}

async function loadNotifyChannels() {
    try {
        notifyChannels.value = await $api.ops.notifyChannelList()
    } catch {
        /* 通知渠道加载失败不阻塞详情 */
    }
}

async function openDetail(id: string) {
    activeId.value = id
    drawerOpen.value = true
    activeDetail.value = undefined
    quickActions.value = []
    loadQuickActions().catch(() => {
        /* 快捷操作加载失败不阻塞详情 */
    })
    loadNotifyChannels().catch(() => {
        /* 通知渠道加载失败不阻塞详情 */
    })
    selectedChannelIds.value = parseChannelIds(activeServer.value?.notifyChannelIds)
    try {
        activeDetail.value = await store.detail(id)
    } catch {
    /* 仅展示概览 */
    }
}

async function openChatWithServer(srv: Server) {
    menuId.value = null
    await chat.newSession([srv.id], '新会话')
    opsNav.go('chat')
}

async function submitAdd(payload: AddServerInput) {
    try {
        await store.add(payload)
        modalOpen.value = false
    } catch {
    /* 保存失败保持弹窗 */
    }
}

/** 编辑目标：null 表示新增模式 */
const editTarget = ref<Server | null>(null)

function openEdit(s: Server) {
    menuId.value = null
    editTarget.value = s
    modalOpen.value = true
}

async function submitEdit(payload: EditServerInput & { id: string }) {
    try {
        await store.update(payload.id, payload)
        modalOpen.value = false
    } catch {
    /* 保存失败保持弹窗 */
    }
}

async function removeServer(s: Server) {
    menuId.value = null
    try {
        await ElMessageBox.confirm(
            `确定删除服务器「${s.name}」吗？此操作不可恢复。`,
            '删除确认',
            { type: 'warning', confirmButtonText: '删除', cancelButtonText: '取消' },
        )
    } catch {
        return // 用户取消
    }
    try {
        await store.remove(s.id)
    } catch {
    /* ignore */
    }
}

const refreshing = ref(false)

async function copyAddress(server: Server) {
    try {
        await navigator.clipboard.writeText(server.host)
        ElMessage.success('服务器地址已复制')
    } catch {
        ElMessage.error('复制失败，请重试')
    }
}

async function refreshAll() {
    if (refreshing.value) return
    refreshing.value = true
    try {
        const results = await $api.ops.serverRefresh()
        await store.load()
        const failed = results.filter((result) => !result.ok)
        if (failed.length) {
            ElMessage.warning(`刷新完成，${failed.length} 台服务器重连或采集失败，请查看服务器状态`)
        } else {
            ElMessage.success('已重连并刷新状态')
        }
    } catch {
        /* invokeCommand 已统一弹错 */
    } finally {
        refreshing.value = false
    }
}

// ─── 导入 / 导出 JSON ─────────────────────────────────
const importModalOpen = ref(false)
const importFormat = ref<'json' | 'excel'>('json')

function openImport(format: 'json' | 'excel') {
    importFormat.value = format
    importModalOpen.value = true
}

/** 导出服务器配置为 JSON（含 SSH 凭证明文，可补全/直接重新导入） */
async function exportServers() {
    try {
        const list = await $api.ops.serverExport()
        const payload = list.map((s) => ({
            name: s.name,
            host: s.host,
            port: s.port,
            username: s.username,
            authType: s.authType === 'private_key' ? 'privateKey' : s.authType === 'plugin' ? 'plugin' : 'password',
            credential: s.credential ?? '',
            tags: s.tags ? s.tags.split(',').filter(Boolean) : [],
            location: s.location,
        }))
        const fileName = `servers-${new Date().toISOString().slice(0, 10)}.json`
        downloadTextFile(fileName, JSON.stringify(payload, null, 2), 'application/json')
        ElMessage.success(`已导出 ${payload.length} 台服务器配置（含凭证）`)
    } catch {
        /* invokeCommand 已统一弹错 */
    }
}

async function exportServersExcel() {
    try {
        const list = await $api.ops.serverExport()
        const workbook = new ExcelJS.Workbook()
        const sheet = workbook.addWorksheet('服务器')
        sheet.columns = [
            { header: '主机名', key: 'name', width: 20 },
            { header: '地址', key: 'host', width: 24 },
            { header: '端口', key: 'port', width: 10 },
            { header: '用户名', key: 'username', width: 18 },
            { header: '认证方式', key: 'authType', width: 16 },
            { header: '凭证', key: 'credential', width: 40 },
            { header: '标签', key: 'tags', width: 28 },
            { header: '位置', key: 'location', width: 20 },
        ]
        list.forEach((s) => sheet.addRow({
            name: s.name,
            host: s.host,
            port: s.port,
            username: s.username,
            authType: s.authType === 'private_key' ? 'privateKey' : s.authType === 'plugin' ? 'plugin' : 'password',
            credential: s.credential ?? '',
            tags: s.tags ? s.tags.split(',').filter(Boolean).join(',') : '',
            location: s.location,
        }))
        const buffer = await workbook.xlsx.writeBuffer()
        await downloadBinaryFile(
            `servers-${new Date().toISOString().slice(0, 10)}.xlsx`,
            buffer,
            'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet',
        )
        ElMessage.success(`已导出 ${list.length} 台服务器配置（含凭证）`)
    } catch {
        /* invokeCommand 已统一弹错 */
    }
}

async function submitImport(items: AddServerInput[]) {
    try {
        const count = await store.importMany(items)
        importModalOpen.value = false
        if (count > 0) {
            ElMessage.success(`成功导入 ${count} 台服务器，正在后台连接测试`)
        } else {
            ElMessage.warning('没有可导入的记录')
        }
    } catch {
        /* 导入失败保持弹窗，invokeCommand 已统一弹错 */
    }
}

async function reconnect(s: Server) {
    menuId.value = null
    try {
        const result = await store.testConnection(s.id)
        if (!result.ok) {
            ElMessage.warning(result.error || '连接测试失败')
        } else {
            ElMessage.success(`连接成功 · ${result.latencyMs}ms`)
        }
    } catch {
    /* invokeCommand 已统一弹错 */
    }
}

// ─── 服务器分组树导航 ─────────────────────────────────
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

async function createGroup() {
    let name = ''
    try {
        const result = await ElMessageBox.prompt('请输入分组名称', '新建分组', {
            confirmButtonText: '创建',
            cancelButtonText: '取消',
            inputPlaceholder: '例如：生产-Web',
            inputValidator: (value) => (value && value.trim() ? true : '请输入分组名称'),
        })
        name = result.value.trim()
    } catch {
        return
    }
    try {
        await $api.ops.groupSave({ name })
        await loadGroups()
        ElMessage.success('分组已创建')
    } catch {
    /* invokeCommand 已统一弹错 */
    }
}

async function deleteGroup(g: GroupTreeNode) {
    try {
        await ElMessageBox.confirm(
            `确定删除分组「${g.name}」吗？该分组下的服务器不会被删除。`,
            '删除确认',
            { confirmButtonText: '删除', cancelButtonText: '取消', type: 'warning' }
        )
    } catch {
        return
    }
    try {
        await $api.ops.groupDelete(g.id)
        await loadGroups()
        if (store.activeGroupId === g.id) store.activeGroupId = null
        ElMessage.success('分组已删除')
    } catch {
    /* invokeCommand 已统一弹错 */
    }
}

function selectGroup(gid: string | null) {
    store.activeGroupId = gid
}

// 列表筛选选项从当前服务器资产中动态生成
const MAX_ROW_TAGS = 2

const statusOptions = [
    { value: 'online', label: '在线' },
    { value: 'warning', label: '告警' },
    { value: 'offline', label: '离线' },
] as const

const locationOptions = computed(() => [
    ...store.locations.map((location) => ({ value: location, label: location })),
    ...(store.servers.some((server) => !server.location) ? [{ value: '__unset__', label: '未设置' }] : []),
])

function selectTag(tag: string) {
    if (!store.selectedTags.includes(tag)) store.selectedTags = [...store.selectedTags, tag]
}

function rowVisibleTags(srv: Server) {
    return srv.tags.slice(0, MAX_ROW_TAGS)
}

function rowOverflowTags(srv: Server) {
    return srv.tags.slice(MAX_ROW_TAGS)
}



// ─── 快捷操作面板 ─────────────────────────────────
const quickActions = ref<QuickAction[]>([])
const quickRunning = ref(false)
const quickActionModalOpen = ref(false)
const quickActionDialogRef = ref<InstanceType<typeof ServerQuickActionDialog> | null>(null)

/** 结果抽屉（单次执行 / 诊断结果共用） */
const resultOpen = ref(false)
const resultTitle = ref('')
const resultSingle = ref<QuickActionResult | null>(null)
const resultList = ref<QuickActionResult[]>([])

async function loadQuickActions() {
    const list = await $api.ops.quickActionList()
    quickActions.value = (list ?? []).slice().sort((a, b) => a.sortOrder - b.sortOrder)
}

async function runQuickAction(a: QuickAction) {
    if (!activeId.value) return
    quickRunning.value = true
    resultTitle.value = a.name
    resultSingle.value = null
    resultList.value = []
    resultOpen.value = true
    try {
        resultSingle.value = await $api.ops.quickActionRun(a.id, activeId.value)
    } catch (e) {
        resultSingle.value = {
            actionId: a.id,
            actionName: a.name,
            serverId: activeId.value,
            stdout: '',
            stderr: '',
            exitCode: -1,
            durationMs: 0,
            ok: false,
            error: e instanceof Error ? e.message : String(e),
        }
    } finally {
        quickRunning.value = false
    }
}

async function runDiagnose() {
    if (!activeId.value) return
    quickRunning.value = true
    resultTitle.value = '一键诊断'
    resultSingle.value = null
    resultList.value = []
    resultOpen.value = true
    try {
        resultList.value = await $api.ops.quickDiagnose(activeId.value)
    } catch (e) {
        resultList.value = [{
            actionId: '',
            actionName: '诊断失败',
            serverId: activeId.value,
            stdout: '',
            stderr: e instanceof Error ? e.message : String(e),
            exitCode: -1,
            durationMs: 0,
            ok: false,
            error: e instanceof Error ? e.message : String(e),
        }]
    } finally {
        quickRunning.value = false
    }
}

async function saveQuickAction(payload: { name: string; command: string }) {
    try {
        await $api.ops.quickActionSave(payload)
        quickActionModalOpen.value = false
        quickActionDialogRef.value?.reset()
        await loadQuickActions()
        ElMessage.success('快捷操作已添加')
    } catch {
        /* invokeCommand 已统一弹错 */
    }
}

async function removeQuickAction(a: QuickAction) {
    try {
        await ElMessageBox.confirm(`确定删除快捷操作「${a.name}」吗？`, '删除确认', {
            confirmButtonText: '删除',
            cancelButtonText: '取消',
            type: 'warning',
        })
    } catch {
        return
    }
    try {
        await $api.ops.quickActionDelete(a.id)
        await loadQuickActions()
        ElMessage.success('快捷操作已删除')
    } catch {
        /* invokeCommand 已统一弹错 */
    }
}

// ─── 服务/容器探测 URL 绑定 ─────────────────────────────────
const probeUrlModalOpen = ref(false)
const probeUrlTarget = ref<ProbeUrlTarget | null>(null)

function openProbeUrlDialog(target: ProbeUrlTarget) {
    probeUrlTarget.value = target
    probeUrlModalOpen.value = true
}

async function saveProbeUrl(url: string | null) {
    if (!probeUrlTarget.value) return
    try {
        await $api.ops.serviceSetProbeUrl(probeUrlTarget.value.id, url)
        probeUrlModalOpen.value = false
        ElMessage.success(url ? '已绑定探测 URL' : '已解绑探测 URL')
        if (activeId.value) {
            activeDetail.value = await store.detail(activeId.value)
        }
    } catch {
        /* invokeCommand 已统一弹错 */
    }
}

// ─── 服务器指标源设置（高级功能，评审 M9） ─────────────────────────────────
const metricSourceDialogOpen = ref(false)
const metricSourceTarget = ref<Server | null>(null)

function openMetricSource(srv: Server) {
    metricSourceTarget.value = srv
    metricSourceDialogOpen.value = true
}

async function saveMetricSource(source: 'ssh' | 'prometheus' | 'mixed', instance: string) {
    const target = metricSourceTarget.value
    if (!target) return
    try {
        await $api.ops.serverMetricSourceUpdate(target.id, source, instance)
        metricSourceDialogOpen.value = false
        ElMessage.success('指标源已更新，下一轮采集生效')
        await store.load().catch(() => {})
    } catch {
        /* invokeCommand 已统一弹错 */
    }
}
</script>

<template>
  <div @click="menuId = null">
    <PageHeader
      eyebrow="// assets"
      title="服务器管理"
      subtitle="管理集群主机资产、连接状态与资源水位"
    >
      <template #actions>
        <button class="ops-btn-ghost header-btn" :disabled="refreshing" @click="refreshAll">
          <RefreshCw :size="14" :class="{ 'ops-animate-spin': refreshing }" />
          {{ refreshing ? '刷新中…' : '刷新状态' }}
        </button>
        <el-dropdown trigger="click" @command="(format: string) => format === 'excel' ? exportServersExcel() : exportServers()">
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
          新增服务器
        </button>
      </template>
    </PageHeader>

    <!-- 状态卡 -->
    <div class="stat-grid">
      <StatCard label="服务器总数" :value="store.stats.total" unit="台" :icon="ServerIcon" tone="accent" />
      <StatCard label="在线" :value="store.stats.online" unit="台" :icon="ServerIcon" tone="ok" />
      <StatCard label="告警" :value="store.stats.warning" unit="台" :icon="ServerIcon" :tone="store.stats.warning > 0 ? 'warn' : 'ok'" />
      <StatCard label="离线" :value="store.stats.offline" unit="台" :icon="ServerIcon" :tone="store.stats.offline > 0 ? 'danger' : 'accent'" />
    </div>

    <!-- 分组 + 列表布局 -->
    <div class="server-layout">
      <!-- 分组树侧栏 -->
      <aside class="ops-card group-sidebar">
        <div class="group-sidebar-head">
          <span class="ops-mono-tag">分组导航</span>
          <button class="icon-btn" title="新建分组" @click.stop="createGroup">
            <Plus :size="14" />
          </button>
        </div>
        <div class="group-list">
          <button
            class="group-item"
            :class="!store.activeGroupId ? 'group-item--active' : ''"
            @click.stop="selectGroup(null)"
          >
            <Folder :size="13" />
            <span class="group-item-name">全部分组</span>
            <span class="group-count">{{ store.servers.length }}</span>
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
            <span class="group-delete" title="删除分组" @click.stop="deleteGroup(item.node)">
              <Trash2 :size="12" />
            </span>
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
      <div class="server-main">
    <!-- 过滤栏 -->
    <div class="ops-card filter-bar">
      <div class="search-box">
        <Search :size="14" class="search-icon" />
        <input
          v-model="store.keyword"
          class="ops-input ops-mono search-input"
          placeholder="搜索主机名 / IP / 系统…"
        />
      </div>
      <el-select
        v-model="store.selectedTags"
        class="filter-select"
        multiple
        filterable
        clearable
        collapse-tags
        collapse-tags-tooltip
        placeholder="标签（全部）"
        aria-label="按标签筛选"
      >
        <el-option v-for="tag in store.tags" :key="tag" :label="tag" :value="tag" />
      </el-select>
      <el-select
        v-model="store.selectedStatuses"
        class="filter-select"
        multiple
        collapse-tags
        collapse-tags-tooltip
        placeholder="状态（全部）"
        aria-label="按状态筛选"
      >
        <el-option v-for="status in statusOptions" :key="status.value" :label="status.label" :value="status.value" />
      </el-select>
      <el-select
        v-model="store.selectedLocations"
        class="filter-select"
        multiple
        filterable
        clearable
        collapse-tags
        collapse-tags-tooltip
        placeholder="地区（全部）"
        aria-label="按地区筛选"
      >
        <el-option v-for="location in locationOptions" :key="location.value" :label="location.label" :value="location.value" />
      </el-select>
    </div>

    <!-- 资产表格 -->
    <div class="ops-card table-card">
      <table class="asset-table">
        <thead>
          <tr>
            <th class="ops-mono-tag">主机</th>
            <th class="ops-mono-tag">状态</th>
            <th class="ops-mono-tag">系统</th>
            <th class="ops-mono-tag">资源</th>
            <th class="ops-mono-tag">标签</th>
            <th class="ops-mono-tag">运行时长</th>
            <th class="ops-mono-tag th-right">操作</th>
          </tr>
        </thead>
        <tbody>
          <tr
            v-for="srv in store.filtered"
            :key="srv.id"
            class="asset-row"
            @click="openDetail(srv.id)"
          >
            <td>
              <div class="host-cell">
                <span class="ops-mono host-name">{{ srv.name }}</span>
                <div class="ops-mono addr-cell">
                  <span>{{ srv.ip }}:{{ srv.port }}</span>
                  <button class="address-copy-btn" type="button" title="复制服务器地址" aria-label="复制服务器地址" @click.stop="copyAddress(srv)">
                    <Copy :size="13" />
                  </button>
                </div>
              </div>
            </td>
            <td><Badge kind="status" :value="srv.status" /></td>
            <td class="distro-cell">{{ srv.distro }}</td>
            <td>
              <div class="resource-cell">
                <ResourceBar :value="srv.cpu" compact :meta="formatCores(srv.cpuCores)" title="CPU 使用率 / 核心数" />
                <ResourceBar :value="srv.memory" compact :meta="formatPhysicalMemory(srv.physicalMemoryMb, srv.memoryTotalMb)" :title="srv.physicalMemoryMb && srv.physicalMemoryMb > 0 ? '内存使用率 / 物理内存容量' : srv.memoryTotalMb > 0 ? '内存使用率 / 系统探测内存总量' : '内存使用率 / 容量未采集'" />
                <ResourceBar v-for="disk in srv.disks" :key="disk.mount" :value="Math.round(disk.usage)" compact :meta="formatMbTotal(disk.totalMb)" :title="`${disk.mount === '/' ? '根分区' : disk.mount} · ${disk.device}`" />
                <ResourceBar v-if="!srv.disks?.length" :value="srv.disk" compact :meta="formatMbTotal(srv.diskTotalMb)" title="根分区 /（历史采样）" />
              </div>
            </td>
            <td>
              <div class="tags-cell">
                <span v-for="t in rowVisibleTags(srv)" :key="t" class="ops-mono tag">{{ t }}</span>
                <el-dropdown
                  v-if="rowOverflowTags(srv).length"
                  trigger="click"
                  popper-class="ops-tag-overflow-popper"
                  @command="selectTag"
                >
                  <button
                    class="ops-mono tag tag--more"
                    :title="rowOverflowTags(srv).join('、')"
                    @click.stop
                  >
                    +{{ rowOverflowTags(srv).length }}
                    <ChevronDown :size="11" />
                  </button>
                  <template #dropdown>
                    <el-dropdown-menu>
                      <el-dropdown-item
                        v-for="t in srv.tags"
                        :key="t"
                        :command="t"
                        :class="store.selectedTags.includes(t) ? 'tag-item--active' : ''"
                      >
                        {{ t }}
                      </el-dropdown-item>
                    </el-dropdown-menu>
                  </template>
                </el-dropdown>
              </div>
            </td>
            <td class="ops-mono uptime-cell">{{ srv.uptime }}</td>
            <td class="td-right" @click.stop>
              <div class="row-actions">
                <button class="icon-btn icon-btn--accent" title="快捷对话" @click="openChatWithServer(srv)">
                  <MessageSquare :size="14" />
                </button>
                <button class="icon-btn" @click="toggleMenu(srv.id, $event)">
                  <MoreVertical :size="14" />
                </button>
                <Teleport to="body">
                  <div
                    v-if="menuId === srv.id"
                    class="ops-card context-menu"
                    :style="menuStyle"
                  >
                    <button class="menu-item" @click="openEdit(srv)">
                      <Pencil :size="13" /> 编辑
                    </button>
                    <button class="menu-item" @click="reconnect(srv)">
                      <Plug :size="13" /> 连接测试
                    </button>
                    <button
                      v-if="opsConfig.usageLevel === 'advanced'"
                      class="menu-item"
                      @click="openMetricSource(srv)"
                    >
                      <Gauge :size="13" /> 指标源设置
                    </button>
                    <div class="menu-divider" />
                    <button class="menu-item menu-item--danger" @click="removeServer(srv)">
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
        未匹配到服务器
      </div>
      <div class="table-foot">
        <span>共 {{ store.filtered.length }} 台主机</span>
        <span class="ops-mono-tag">click row -> 详情</span>
      </div>
    </div>
      </div>
    </div>

    <!-- 详情抽屉 -->
    <ServerDetailDrawer
      :server="drawerOpen ? activeServer : undefined"
      :detail="activeDetail"
      :notify-channels="notifyChannels"
      v-model:selected-channel-ids="selectedChannelIds"
      :quick-actions="quickActions"
      :quick-running="quickRunning"
      @close="drawerOpen = false"
      @open-quick-action-add="quickActionModalOpen = true"
      @run-quick-action="runQuickAction"
      @run-diagnose="runDiagnose"
      @remove-quick-action="removeQuickAction"
      @reconnect="reconnect"
      @open-chat="opsNav.go('chat')"
      @bind-url="openProbeUrlDialog"
    />

    <!-- 新增/编辑弹窗 -->
    <ServerAddDialog
      v-model="modalOpen"
      :server="editTarget ?? undefined"
      @submit="submitAdd"
      @submit-edit="submitEdit"
    />

    <!-- 批量导入弹窗 -->
    <ServerImportDialog v-model="importModalOpen" :format="importFormat" @import="submitImport" />

    <!-- 新增快捷操作弹窗 -->
    <ServerQuickActionDialog ref="quickActionDialogRef" v-model="quickActionModalOpen" @save="saveQuickAction" />

    <!-- 指标源设置弹窗（高级） -->
    <ServerMetricSourceDialog
      v-model="metricSourceDialogOpen"
      :target="metricSourceTarget"
      @save="saveMetricSource"
    />

    <!-- 绑定探测 URL 弹窗 -->
    <ServiceProbeUrlDialog v-model="probeUrlModalOpen" :target="probeUrlTarget" @save="saveProbeUrl" />

    <!-- 快捷操作执行结果抽屉 -->
    <Drawer :open="resultOpen" :title="resultTitle" width="640px" @close="resultOpen = false">
      <div class="result-stack">
        <!-- 加载中 -->
        <div v-if="quickRunning" class="result-loading">
          <RefreshCw :size="16" class="ops-animate-spin" /> 执行中…
        </div>

        <!-- 单次执行结果 -->
        <template v-else-if="resultSingle">
          <div class="result-meta">
            <el-tag :type="resultSingle.ok ? 'success' : 'danger'" size="small" effect="dark">
              {{ resultSingle.ok ? '成功' : '失败' }}
            </el-tag>
            <span class="ops-mono-tag">退出码 {{ resultSingle.exitCode }}</span>
            <span class="ops-mono-tag">{{ resultSingle.durationMs }}ms</span>
          </div>
          <div v-if="resultSingle.error" class="result-error">{{ resultSingle.error }}</div>
          <div v-if="resultSingle.stdout" class="result-section">
            <div class="ops-mono-tag result-section-label">stdout</div>
            <pre class="result-pre">{{ resultSingle.stdout }}</pre>
          </div>
          <div v-if="resultSingle.stderr" class="result-section">
            <div class="ops-mono-tag result-section-label">stderr</div>
            <pre class="result-pre result-pre--err">{{ resultSingle.stderr }}</pre>
          </div>
          <div v-if="!resultSingle.stdout && !resultSingle.stderr && !resultSingle.error" class="result-empty">
            (无输出)
          </div>
        </template>

        <!-- 诊断结果（多项） -->
        <template v-else-if="resultList.length">
          <div v-for="r in resultList" :key="r.actionId || r.actionName" class="result-diag-item">
            <div class="result-diag-head">
              <el-tag :type="r.ok ? 'success' : 'danger'" size="small" effect="dark">
                {{ r.ok ? '✓' : '✗' }}
              </el-tag>
              <span class="ops-mono result-diag-name">{{ r.actionName }}</span>
              <span class="ops-mono-tag">{{ r.durationMs }}ms</span>
            </div>
            <pre v-if="r.stdout" class="result-pre result-pre--compact">{{ r.stdout }}</pre>
            <pre v-if="r.stderr" class="result-pre result-pre--err result-pre--compact">{{ r.stderr }}</pre>
            <div v-if="r.error" class="result-error">{{ r.error }}</div>
          </div>
        </template>
      </div>
    </Drawer>
  </div>
</template>

<style scoped lang="scss">
.address-copy-btn {
  display: inline-flex;
  align-items: center;
  margin-left: 6px;
  padding: 4px;
  border: 0;
  border-radius: 4px;
  background: transparent;
  color: var(--app-text-tertiary);
  cursor: pointer;
  vertical-align: middle;

  &:hover { color: var(--app-accent); background: var(--app-bg-muted); }
  &:focus-visible { outline: 2px solid var(--app-accent); outline-offset: 2px; }
}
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

.search-box .search-input {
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
  flex-direction: column;
  align-items: flex-start;
  gap: 4px;
}

.host-name {
  color: var(--app-text);
}

.addr-cell {
  display: flex;
  align-items: center;
  font-size: 12px;
  color: var(--app-text-soft);
}

.distro-cell {
  font-size: 12px;
  color: var(--app-text-soft);
}

.resource-cell {
  display: flex;
  width: 176px;
  flex-direction: column;
  gap: 4px;
}

.tags-cell {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 4px;
}

.tag {
  border-radius: 4px;
  border: 1px solid var(--app-line-dark);
  background: var(--app-bg-muted);
  padding: 2px 6px;
  font-size: 12px;
  color: var(--app-text-secondary);
  white-space: nowrap;

  &--more {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    cursor: pointer;

    &:hover {
      color: var(--app-accent);
      border-color: rgba(var(--app-accent-rgb), 0.4);
    }
  }
}

.uptime-cell {
  font-size: 12px;
  color: var(--app-text-soft);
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

.server-layout {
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

.group-delete {
  display: grid;
  place-items: center;
  width: 20px;
  height: 20px;
  border: none;
  border-radius: var(--app-radius-xs);
  background: transparent;
  color: var(--app-text-tertiary);
  cursor: pointer;
  opacity: 0;
  transition: opacity 0.2s, color 0.2s;

  &:hover {
    color: var(--app-danger);
  }

  .group-item:hover & {
    opacity: 1;
  }
}

.server-main {
  flex: 1;
  min-width: 0;
}

/* ---------- 执行结果抽屉 ---------- */

.result-stack {
  display: flex;
  flex-direction: column;
  gap: 16px;
}

.result-loading {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 13px;
  color: var(--app-text-secondary);
}

.result-meta {
  display: flex;
  align-items: center;
  gap: 12px;
}

.result-error {
  border-radius: var(--app-radius-xs);
  border: 1px solid rgba(var(--app-danger-rgb), 0.3);
  background: rgba(var(--app-danger-rgb), 0.06);
  padding: 8px 12px;
  font-size: 12px;
  color: var(--app-danger);
  word-break: break-all;
}

.result-section {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.result-section-label {
  color: var(--app-text-tertiary);
}

.result-pre {
  margin: 0;
  border-radius: var(--app-radius-xs);
  border: 1px solid var(--app-line-dark);
  background: var(--app-bg-muted);
  padding: 10px 12px;
  font-family: var(--app-code-font-family);
  font-size: 12px;
  line-height: 1.5;
  color: var(--app-text-soft);
  white-space: pre-wrap;
  word-break: break-all;
  max-height: 320px;
  overflow-y: auto;

  &--err {
    border-color: rgba(var(--app-danger-rgb), 0.2);
    color: var(--app-danger);
  }

  &--compact {
    max-height: 160px;
    margin-top: 6px;
  }
}

.result-empty {
  font-size: 13px;
  color: var(--app-text-tertiary);
  text-align: center;
  padding: 24px 0;
}

.result-diag-item {
  border-bottom: 1px solid var(--app-line);
  padding-bottom: 12px;

  &:last-child {
    border-bottom: none;
    padding-bottom: 0;
  }
}

.result-diag-head {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-bottom: 4px;
}

.result-diag-name {
  flex: 1;
  font-size: 12px;
  color: var(--app-text);
}
</style>

<style lang="scss">
/* 标签溢出下拉（el-dropdown popper 挂载在 body 下，需全局样式） */
.ops-tag-overflow-popper .el-dropdown-menu__item {
  font-family: var(--app-code-font-family);

  &.tag-item--active {
    color: var(--app-accent);
    background: rgba(var(--app-accent-rgb), 0.1);
  }
}
</style>
