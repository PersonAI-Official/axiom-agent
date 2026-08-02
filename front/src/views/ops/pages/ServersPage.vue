<script setup lang="ts">
import { ref, computed, onMounted } from 'vue'
import { ElMessage, ElMessageBox } from 'element-plus'
import apiList from '@/api/apiList'
import type opsApi from '@/api/moudels/ops'
import type { QuickAction, QuickActionResult, GroupTreeNode, OpsNotifyChannel } from '@/api/moudels/ops'
import { useOpsNavStore } from '../stores/nav'
import {
    Search,
    Plus,
    Server as ServerIcon,
    Eye,
    MoreVertical,
    Cpu,
    MemoryStick,
    HardDrive,
    Clock,
    RefreshCw,
    Trash2,
    Plug,
    Terminal,
    Folder,
    Activity,
    Play,
    Zap,
} from 'lucide-vue-next'
import PageHeader from '../components/PageHeader.vue'
import Badge from '../components/Badge.vue'
import ResourceBar from '../components/ResourceBar.vue'
import Drawer from '../components/Drawer.vue'
import Modal from '../components/Modal.vue'
import { useOpsServersStore } from '../stores/servers'
import { formatTime } from '../meta'
import type { Server, ServerDetail } from '../types'

const $api = apiList as { ops: typeof opsApi }
const opsNav = useOpsNavStore()
const store = useOpsServersStore()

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

async function updateNotifyChannels() {
    if (!activeServer.value) return
    try {
        await $api.ops.serverUpdateNotifyChannels(
            activeServer.value.id,
            selectedChannelIds.value,
        )
        ElMessage.success('通知渠道已更新')
    } catch {
        ElMessage.error('更新通知渠道失败')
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

const form = ref({
    name: '',
    host: '',
    ip: '',
    port: 22,
    username: 'ops',
    authType: 'password' as 'password' | 'privateKey',
    password: '',
    privateKey: '',
    tags: '生产',
    location: '北京-A',
})

async function submitAdd() {
    const credential = form.value.authType === 'password' ? form.value.password : form.value.privateKey
    if (!credential.trim()) {
        ElMessage.warning(form.value.authType === 'password' ? '请填写 SSH 登录密码' : '请填写私钥内容')
        return
    }
    try {
        await store.add({
            name: form.value.name || 'new-host',
            host: form.value.host || form.value.ip,
            port: form.value.port,
            username: form.value.username,
            authType: form.value.authType,
            credential,
            tags: form.value.tags.split(/[,，]/).map((t) => t.trim()).filter(Boolean),
            location: form.value.location,
        })
        modalOpen.value = false
    } catch {
    /* 保存失败保持弹窗 */
    }
}

async function removeServer(s: Server) {
    menuId.value = null
    try {
        await store.remove(s.id)
    } catch {
    /* ignore */
    }
}

function refreshAll() {
    store.load().catch(() => {
        /* invokeCommand 已统一弹错 */
    })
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

/** 环境标签 el-tag type 映射：prod 红 / staging 黄 / dev 绿 / unknown 灰 */
function envTagType(env: string): 'danger' | 'warning' | 'success' | 'info' {
    switch (env) {
    case 'prod':
        return 'danger'
    case 'staging':
        return 'warning'
    case 'dev':
        return 'success'
    default:
        return 'info'
    }
}

// ─── 快捷操作面板 ─────────────────────────────────
const quickActions = ref<QuickAction[]>([])
const quickRunning = ref(false)
const quickActionModalOpen = ref(false)
const quickActionForm = ref({ name: '', command: '' })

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

async function saveQuickAction() {
    const name = quickActionForm.value.name.trim()
    const command = quickActionForm.value.command.trim()
    if (!name) {
        ElMessage.warning('请填写操作名称')
        return
    }
    if (!command) {
        ElMessage.warning('请填写命令模板')
        return
    }
    try {
        await $api.ops.quickActionSave({ name, command })
        quickActionModalOpen.value = false
        quickActionForm.value = { name: '', command: '' }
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
</script>

<template>
  <div @click="menuId = null">
    <PageHeader
      eyebrow="// assets"
      title="服务器管理"
      subtitle="管理集群主机资产、连接状态与资源水位"
    >
      <template #actions>
        <button class="ops-btn-ghost header-btn" @click="refreshAll">
          <RefreshCw :size="14" />
          刷新状态
        </button>
        <button class="ops-btn-primary header-btn" @click="modalOpen = true">
          <Plus :size="14" />
          新增服务器
        </button>
      </template>
    </PageHeader>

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
      <div class="tag-filters">
        <button
          class="filter-chip"
          :class="!store.activeTag ? 'filter-chip--active' : ''"
          @click="store.activeTag = null"
        >
          全部
        </button>
        <button
          v-for="t in store.tags"
          :key="t"
          class="filter-chip"
          :class="store.activeTag === t ? 'filter-chip--active' : ''"
          @click="store.activeTag = t"
        >
          {{ t }}
        </button>
      </div>
    </div>

    <!-- 资产表格 -->
    <div class="ops-card table-card">
      <table class="asset-table">
        <thead>
          <tr>
            <th class="ops-mono-tag">主机</th>
            <th class="ops-mono-tag">地址</th>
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
                <div class="host-icon">
                  <ServerIcon :size="13" />
                </div>
                <span class="ops-mono host-name">{{ srv.name }}</span>
                <el-tag :type="envTagType(srv.env)" size="small" effect="dark">{{ srv.env }}</el-tag>
              </div>
            </td>
            <td class="ops-mono addr-cell">{{ srv.ip }}:{{ srv.port }}</td>
            <td><Badge kind="status" :value="srv.status" /></td>
            <td class="distro-cell">{{ srv.distro }}</td>
            <td>
              <div class="resource-cell">
                <ResourceBar :value="srv.cpu" compact label="C" />
                <ResourceBar :value="srv.memory" compact label="M" />
                <ResourceBar :value="srv.disk" compact label="D" />
              </div>
            </td>
            <td>
              <div class="tags-cell">
                <span v-for="t in srv.tags" :key="t" class="ops-mono tag">{{ t }}</span>
              </div>
            </td>
            <td class="ops-mono uptime-cell">{{ srv.uptime }}</td>
            <td class="td-right" @click.stop>
              <div class="row-actions">
                <button class="icon-btn icon-btn--accent" title="详情" @click="openDetail(srv.id)">
                  <Eye :size="14" />
                </button>
                <button class="icon-btn" @click="menuId = menuId === srv.id ? null : srv.id">
                  <MoreVertical :size="14" />
                </button>
                <div v-if="menuId === srv.id" class="ops-card context-menu">
                  <button class="menu-item" @click="reconnect(srv)">
                    <Plug :size="13" /> 连接测试
                  </button>
                  <button class="menu-item" @click="opsNav.go('chat')">
                    <Terminal :size="13" /> 对话运维
                  </button>
                  <div class="menu-divider" />
                  <button class="menu-item menu-item--danger" @click="removeServer(srv)">
                    <Trash2 :size="13" /> 删除
                  </button>
                </div>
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
    <Drawer :open="drawerOpen" :title="activeServer?.name ?? '详情'" width="440px" @close="drawerOpen = false">
      <div v-if="activeServer" class="detail-stack">
        <!-- 概览 -->
        <div class="ops-card detail-card">
          <div class="detail-card-head">
            <Badge kind="status" :value="activeServer.status" />
            <span class="ops-mono-tag ops-text-faint">{{ activeServer.id }}</span>
          </div>
          <div class="ops-mono detail-grid">
            <div>
              <div class="detail-label">IP</div>
              <div class="detail-value">{{ activeServer.ip }}:{{ activeServer.port }}</div>
            </div>
            <div>
              <div class="detail-label">用户</div>
              <div class="detail-value">{{ activeServer.username }}</div>
            </div>
            <div>
              <div class="detail-label">系统</div>
              <div class="detail-value">{{ activeServer.distro }}</div>
            </div>
            <div>
              <div class="detail-label">位置</div>
              <div class="detail-value">{{ activeServer.location }}</div>
            </div>
          </div>
        </div>

        <!-- 通知渠道 -->
        <div class="ops-card detail-card">
          <div class="ops-mono-tag detail-section-label">通知渠道</div>
          <el-select
            v-model="selectedChannelIds"
            multiple
            collapse-tags
            collapse-tags-tooltip
            placeholder="留空继承全局配置"
            style="width: 100%"
            @change="updateNotifyChannels"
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
              <div class="resource-label"><Cpu :size="13" /> CPU</div>
              <ResourceBar :value="activeServer.cpu" />
            </div>
            <div>
              <div class="resource-label"><MemoryStick :size="13" /> 内存</div>
              <ResourceBar :value="activeServer.memory" />
            </div>
            <div>
              <div class="resource-label"><HardDrive :size="13" /> 磁盘</div>
              <ResourceBar :value="activeServer.disk" />
            </div>
          </div>
        </div>

        <!-- 服务 -->
        <div v-if="activeDetail" class="ops-card detail-card">
          <div class="ops-mono-tag detail-section-label">服务状态</div>
          <div class="service-stack">
            <div v-for="svc in activeDetail.services" :key="svc.name" class="service-row">
              <span class="ops-mono service-name">{{ svc.name }}</span>
              <div class="service-right">
                <span class="ops-mono service-uptime">{{ svc.uptime }}</span>
                <span class="ops-dot" :class="svc.status === 'running' ? 'ops-dot--ok ops-animate-breathe' : 'ops-dot--danger'" />
              </div>
            </div>
          </div>
        </div>

        <!-- 最近操作 -->
        <div v-if="activeDetail" class="ops-card detail-card">
          <div class="ops-mono-tag detail-section-label">最近操作</div>
          <div class="ops-stack">
            <div v-for="(op, i) in activeDetail.recentOps" :key="i" class="op-row">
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
            <button class="icon-btn" title="新增快捷操作" @click="quickActionModalOpen = true">
              <Plus :size="14" />
            </button>
          </div>
          <button class="ops-btn-ghost quick-diagnose-btn" :disabled="quickRunning" @click="runDiagnose">
            <Activity :size="13" /> 一键诊断
          </button>
          <div v-if="quickActions.length" class="quick-action-grid">
            <div v-for="a in quickActions" :key="a.id" class="quick-action-item">
              <button class="quick-action-run" :disabled="quickRunning" @click="runQuickAction(a)">
                <Play :size="12" />
                <span class="ops-mono">{{ a.name }}</span>
                <el-tag v-if="a.builtin" size="small" type="info" effect="plain">内置</el-tag>
              </button>
              <button v-if="!a.builtin" class="icon-btn quick-action-del" title="删除" @click="removeQuickAction(a)">
                <Trash2 :size="12" />
              </button>
            </div>
          </div>
          <div v-else class="quick-action-empty">暂无快捷操作</div>
        </div>

        <!-- 操作 -->
        <div class="detail-actions">
          <button class="ops-btn-primary detail-primary-btn" @click="opsNav.go('chat')">
            <Terminal :size="13" /> 对话运维
          </button>
          <button class="ops-btn-ghost header-btn" @click="reconnect(activeServer)">
            <Plug :size="13" /> 重连
          </button>
        </div>
      </div>
    </Drawer>

    <!-- 新增弹窗 -->
    <Modal :open="modalOpen" title="新增服务器" width="520px" @close="modalOpen = false">
      <div class="form-stack">
        <div class="form-grid-2">
          <div>
            <label class="ops-mono-tag form-label">主机名</label>
            <input v-model="form.name" class="ops-input ops-mono form-input" placeholder="prod-web-01" />
          </div>
          <div>
            <label class="ops-mono-tag form-label">IP 地址</label>
            <input v-model="form.ip" class="ops-input ops-mono form-input" placeholder="10.20.0.1" />
          </div>
        </div>
        <div class="form-grid-3">
          <div>
            <label class="ops-mono-tag form-label">端口</label>
            <input v-model.number="form.port" type="number" class="ops-input ops-mono form-input" />
          </div>
          <div>
            <label class="ops-mono-tag form-label">用户</label>
            <input v-model="form.username" class="ops-input ops-mono form-input" />
          </div>
          <div>
            <label class="ops-mono-tag form-label">位置</label>
            <input v-model="form.location" class="ops-input ops-mono form-input" />
          </div>
        </div>
        <div class="form-grid-2">
          <div>
            <label class="ops-mono-tag form-label">认证方式</label>
            <select v-model="form.authType" class="ops-input ops-mono form-input form-select">
              <option value="password">密码</option>
              <option value="privateKey">私钥</option>
            </select>
          </div>
          <div v-if="form.authType === 'password'">
            <label class="ops-mono-tag form-label">密码</label>
            <input
              v-model="form.password"
              type="password"
              class="ops-input ops-mono form-input"
              placeholder="SSH 登录密码"
            />
          </div>
        </div>
        <div v-if="form.authType === 'privateKey'">
          <label class="ops-mono-tag form-label">私钥内容</label>
          <textarea
            v-model="form.privateKey"
            class="ops-input ops-mono form-input form-textarea"
            placeholder="-----BEGIN OPENSSH PRIVATE KEY-----"
          />
        </div>
        <div>
          <label class="ops-mono-tag form-label">标签（逗号分隔）</label>
          <input v-model="form.tags" class="ops-input ops-mono form-input" placeholder="生产,web,nginx" />
        </div>
        <div class="form-tip">
          <Plug :size="13" class="tip-icon" />
          提交后将自动进行 SSH 连接测试，并自动识别操作系统与架构；密码/私钥仅存密钥表，不回显。
        </div>
        <div class="form-actions">
          <button class="ops-btn-ghost header-btn" @click="modalOpen = false">取消</button>
          <button class="ops-btn-primary header-btn" @click="submitAdd">连接测试并保存</button>
        </div>
      </div>
    </Modal>

    <!-- 新增快捷操作弹窗 -->
    <Modal :open="quickActionModalOpen" title="新增快捷操作" width="480px" @close="quickActionModalOpen = false">
      <div class="form-stack">
        <div>
          <label class="ops-mono-tag form-label">操作名称</label>
          <input v-model="quickActionForm.name" class="ops-input ops-mono form-input" placeholder="例如：查看磁盘占用" />
        </div>
        <div>
          <label class="ops-mono-tag form-label">命令模板</label>
          <textarea
            v-model="quickActionForm.command"
            class="ops-input ops-mono form-input form-textarea"
            placeholder="df -h /  支持 ${host} ${server_id} ${server_name} 变量"
          />
        </div>
        <div class="form-tip">
          <Zap :size="13" class="tip-icon" />
          命令支持变量替换：${host}、${server_id}、${server_name}。自定义操作可随时编辑/删除。
        </div>
        <div class="form-actions">
          <button class="ops-btn-ghost header-btn" @click="quickActionModalOpen = false">取消</button>
          <button class="ops-btn-primary header-btn" @click="saveQuickAction">保存</button>
        </div>
      </div>
    </Modal>

    <!-- 快捷操作执行结果抽屉 -->
    <Drawer :open="resultOpen" :title="resultTitle" width="480px" @close="resultOpen = false">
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
.header-btn {
  height: 36px;
  padding: 0 12px;
  font-size: 12px;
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

.tag-filters {
  display: flex;
  align-items: center;
  gap: 6px;
}

.filter-chip {
  border-radius: var(--app-radius-xs);
  border: 1px solid var(--app-line-dark);
  background: transparent;
  padding: 6px 10px;
  font-family: var(--app-code-font-family);
  font-size: 11px;
  color: var(--app-text-secondary);
  cursor: pointer;
  transition: color 0.2s, border-color 0.2s, background 0.2s;

  &:hover {
    color: var(--app-text);
  }

  &--active {
    border-color: rgba(var(--app-accent-rgb), 0.4);
    background: rgba(var(--app-accent-rgb), 0.1);
    color: var(--app-accent);
  }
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

.addr-cell {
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
  gap: 4px;
}

.tag {
  border-radius: 4px;
  border: 1px solid var(--app-line-dark);
  background: var(--app-bg-muted);
  padding: 2px 6px;
  font-size: 10px;
  color: var(--app-text-secondary);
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
  position: absolute;
  right: 0;
  top: 36px;
  z-index: 10;
  width: 144px;
  overflow: hidden;
  padding: 4px 0;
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

.service-stack {
  display: flex;
  flex-direction: column;
  gap: 8px;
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
  font-size: 11px;
  color: var(--app-text-tertiary);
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

.form-stack {
  display: flex;
  flex-direction: column;
  gap: 16px;
}

.form-grid-2 {
  display: grid;
  grid-template-columns: repeat(2, 1fr);
  gap: 12px;
}

.form-grid-3 {
  display: grid;
  grid-template-columns: repeat(3, 1fr);
  gap: 12px;
}

.form-label {
  margin-bottom: 6px;
  display: block;
  color: var(--app-text-secondary);
}

.form-input {
  font-size: 14px;
}

.form-select {
  width: 100%;
  appearance: none;
}

.form-textarea {
  width: 100%;
  min-height: 96px;
  padding: 8px 12px;
  resize: vertical;
}

.form-tip {
  border-radius: var(--app-radius-xs);
  border: 1px solid rgba(var(--app-info-rgb), 0.3);
  background: rgba(var(--app-info-rgb), 0.06);
  padding: 8px 12px;
  font-size: 12px;
  color: var(--app-info);
}

.tip-icon {
  margin-right: 6px;
  vertical-align: -2px;
}

.form-actions {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  border-top: 1px solid var(--app-line-dark);
  padding-top: 16px;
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
  font-size: 10px;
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
