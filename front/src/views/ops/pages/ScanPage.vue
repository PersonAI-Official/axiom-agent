<script setup lang="ts">
import { ref, computed, onMounted, watch } from 'vue'
import { useRoute } from 'vue-router'
import { ElMessage, ElMessageBox } from 'element-plus'
import {
    Plus,
    Play,
    Pencil,
    Trash2,
    EyeOff,
    Check,
    RotateCcw,
    ChevronDown,
    Loader2,
    Search,
    Database,
    Server,
    MessageSquare,
} from 'lucide-vue-next'
import PageHeader from '../components/PageHeader.vue'
import Modal from '../components/Modal.vue'
import {
    useOpsScanStore,
    rulePlatformOf,
    type ScanCategory,
    type ScanPlatformFilter,
    type ScanPlatform,
    type FindingStatus,
} from '../stores/scan'
import { useOpsServersStore } from '../stores/servers'
import { useOpsChatStore } from '../stores/chat'
import { useOpsNavStore } from '../stores/nav'
import { formatFullTime } from '../meta'
import type { OpsTone } from '../meta'

const store = useOpsScanStore()
const serversStore = useOpsServersStore()
const chatStore = useOpsChatStore()
const navStore = useOpsNavStore()
const route = useRoute()

/** 打开任务弹窗时确保服务器列表已加载（用于目标服务器多选） */
function ensureServersLoaded() {
    if (serversStore.servers.length) return
    serversStore.load().catch(() => ElMessage.error('服务器列表加载失败'))
}

onMounted(() => {
    store.init().catch(() => ElMessage.error('扫描数据加载失败'))
    serversStore.load().catch(() => {})
})

// ─── 元数据 ───
const categoryMeta: Record<ScanCategory, { label: string; tone: OpsTone }> = {
    fault: { label: '故障', tone: 'danger' },
    anomaly: { label: '异常', tone: 'warn' },
    security: { label: '安全', tone: 'accent' },
    virus: { label: '病毒', tone: 'danger' },
}
const levelMeta: Record<string, { label: string; tone: OpsTone }> = {
    info: { label: '提示', tone: 'info' },
    warning: { label: '警告', tone: 'warn' },
    critical: { label: '严重', tone: 'danger' },
}
const findingStatusMeta: Record<FindingStatus, { label: string; tone: OpsTone }> = {
    open: { label: '待处理', tone: 'warn' },
    resolved: { label: '已解决', tone: 'ok' },
    ignored: { label: '已忽略', tone: 'faint' },
}
const taskStatusMeta: Record<string, { label: string; tone: OpsTone }> = {
    success: { label: '成功', tone: 'ok' },
    failed: { label: '失败', tone: 'danger' },
    running: { label: '扫描中', tone: 'info' },
}
/** 规则适用系统标记（后端 platform 字段缺失时按 linux 兼容） */
const platformMeta: Record<ScanPlatform, { label: string; tone: OpsTone }> = {
    linux: { label: 'Linux', tone: 'accent' },
    windows: { label: 'Windows', tone: 'info' },
    any: { label: '通用', tone: 'faint' },
}

const categoryOptions: ScanCategory[] = ['fault', 'anomaly', 'security', 'virus']
/** 系统筛选项：通用规则跟随所选系统一起命中 */
const platformOptions: ScanPlatformFilter[] = ['linux', 'windows']
const findingStatusOptions: FindingStatus[] = ['open', 'resolved', 'ignored']

/** 规则启用计数：随系统筛选显示当前系统（含通用规则）的启用数 */
const ruleCountText = computed(() => {
    const list = store.rulesForPlatform
    const enabled = list.filter((r) => r.enabled).length
    const scope = store.rulePlatform ? `（${platformMeta[store.rulePlatform].label}）` : ''
    return `${enabled}/${list.length} 规则启用${scope}`
})

/** 规则预估耗时（写死的经验值，未列出的规则默认为单条只读命令，<1s） */
const RULE_COST_ESTIMATES: Record<string, string> = {
    sec_failed_logins: '~1s',
    sec_tmp_suid: '~2s',
    sec_authorized_keys_changed: '~2s',
    sec_rhosts_backdoor: '~1s',
    sec_config_plaintext_password: '~3s',
    sec_hidden_process: '~5s',
    sec_pending_security_updates: '~30s',
    sec_inactive_accounts: '~3s',
    db_sec_large_table: '~2s',
    fault_oom_killer: '~2s',
    fault_smart: '~5s',
    anomaly_tmp_pileup: '~2s',
    anomaly_proc_fd_leak: '~5s',
    anomaly_deleted_open_files: '~5s',
    virus_known_process_fp: '~1s',
    virus_suspicious_sysbin: '~3s',
    virus_hidden_name_fp: '~2s',
    virus_persistence_fp: '~3s',
    virus_memfd_fp: '~5s',
    heavy_virus_suid_new: '数分钟',
    heavy_virus_fingerprint_scan: '数分钟',
    heavy_virus_elf_suspect: '数分钟',
    heavy_large_files: '数分钟',
}

function estimateRuleCost(ruleId: string): string {
    return RULE_COST_ESTIMATES[ruleId] ?? '<1s'
}

function formatInterval(secs: number): string {
    if (secs % 86400 === 0) return `每 ${secs / 86400} 天`
    if (secs % 3600 === 0) return `每 ${secs / 3600} 小时`
    if (secs % 60 === 0) return `每 ${secs / 60} 分钟`
    return `每 ${secs} 秒`
}

/** serverScope（'all' 或逗号分隔 id）→ 可读的服务器名称 */
function formatServerScope(scope: string): string {
    if (scope === 'all') return '全部服务器'
    return scope
        .split(',')
        .filter(Boolean)
        .map((id) => serversStore.servers.find((s) => s.id === id)?.name ?? id)
        .join('、')
}

/** 服务器 id → IP，找不到时回退显示 id */
function serverIp(id: string): string {
    return serversStore.servers.find((s) => s.id === id)?.ip ?? id
}

// ─── 分区切换 ───
type ScanSection = 'rules' | 'tasks' | 'findings'

/** 从路由查询参数解析分区（仪表盘隐患卡片跳转携带 section=findings） */
function initialSection(): ScanSection {
    const s = route.query.section
    return s === 'rules' || s === 'tasks' || s === 'findings' ? s : 'tasks'
}

const section = ref<ScanSection>(initialSection())
const sections: { key: ScanSection; label: string }[] = [
    { key: 'rules', label: '规则' },
    { key: 'tasks', label: '扫描任务' },
    { key: 'findings', label: '隐患列表' },
]

// 路由查询参数变化（仪表盘等入口跳转携带 section）时同步切换分区
watch(
    () => route.query.section,
    () => {
        section.value = initialSection()
    }
)

// ─── 规则启停 ───
const ruleSwitching = ref<string[]>([])
async function toggleRule(ruleId: string, enabled: boolean) {
    if (ruleSwitching.value.includes(ruleId)) return
    ruleSwitching.value = [...ruleSwitching.value, ruleId]
    try {
        await store.setRuleEnabled(ruleId, enabled)
    } catch {
        ElMessage.error('规则状态更新失败')
    } finally {
        ruleSwitching.value = ruleSwitching.value.filter((x) => x !== ruleId)
    }
}

// ─── 任务表单（新建/编辑共用） ───
const taskModalOpen = ref(false)
const editingTaskId = ref<string | null>(null)
const form = ref({
    name: '',
    /** 目标服务器 id 列表；空数组表示全部服务器（提交时映射为 serverScope 'all'） */
    serverIds: [] as string[],
    ruleIds: [] as string[],
    intervalSecs: 3600,
    enabled: true,
})

function openCreate() {
    editingTaskId.value = null
    form.value = { name: '', serverIds: [], ruleIds: [], intervalSecs: 3600, enabled: true }
    ensureServersLoaded()
    taskModalOpen.value = true
}

function openEdit(id: string) {
    const t = store.tasks.find((x) => x.id === id)
    if (!t) return
    editingTaskId.value = t.id
    form.value = {
        name: t.name,
        serverIds: t.serverScope === 'all' ? [] : t.serverScope.split(',').filter(Boolean),
        ruleIds: [...t.ruleIds],
        intervalSecs: t.intervalSecs,
        enabled: t.enabled,
    }
    ensureServersLoaded()
    taskModalOpen.value = true
}

function toggleFormRule(ruleId: string) {
    const ids = form.value.ruleIds
    form.value.ruleIds = ids.includes(ruleId)
        ? ids.filter((x) => x !== ruleId)
        : [...ids, ruleId]
}

const allRulesSelected = computed(
    () => store.rules.length > 0 && form.value.ruleIds.length === store.rules.length
)

function toggleSelectAllRules() {
    form.value.ruleIds = allRulesSelected.value ? [] : store.rules.map((r) => r.id)
}

async function submitTask() {
    if (!form.value.name.trim()) {
        ElMessage.warning('请填写任务名称')
        return
    }
    if (!form.value.ruleIds.length) {
        ElMessage.warning('请至少选择一条扫描规则')
        return
    }
    if (!form.value.intervalSecs || form.value.intervalSecs < 60) {
        ElMessage.warning('扫描间隔不能小于 60 秒')
        return
    }
    try {
        await store.saveTask({
            id: editingTaskId.value ?? undefined,
            name: form.value.name.trim(),
            serverScope: form.value.serverIds.length ? form.value.serverIds.join(',') : 'all',
            ruleIds: form.value.ruleIds,
            intervalSecs: form.value.intervalSecs,
            enabled: form.value.enabled,
        })
        taskModalOpen.value = false
        ElMessage.success(editingTaskId.value ? '任务已更新' : '任务已创建')
    } catch {
        /* 保存失败保持弹窗 */
    }
}

async function runTask(id: string) {
    try {
        await store.runTask(id)
        ElMessage.success('扫描完成')
    } catch {
        ElMessage.error('扫描执行失败')
    }
}

/** 运行按钮文案：扫描中有进度事件时显示 已执行规则数/规则总数 */
function runButtonLabel(id: string): string {
    if (!store.runningIds.includes(id)) return '立即扫描'
    const p = store.runProgress[id]
    return p ? `扫描中 ${p.executed}/${p.total}` : '扫描中'
}

async function removeTask(id: string, name: string) {
    try {
        await ElMessageBox.confirm(`确定删除任务「${name}」吗？此操作不可恢复。`, '删除确认', {
            type: 'warning',
            confirmButtonText: '删除',
            cancelButtonText: '取消',
        })
    } catch {
        return // 用户取消
    }
    try {
        await store.removeTask(id)
    } catch {
        /* ignore */
    }
}

async function toggleTaskEnabled(id: string, enabled: boolean) {
    const t = store.tasks.find((x) => x.id === id)
    if (!t) return
    try {
        await store.toggleTask(t, enabled)
    } catch {
        ElMessage.error('任务状态更新失败')
    }
}

// ─── 隐患展开 / 状态操作 ───
const expandedIds = ref<string[]>([])
function toggleExpand(id: string) {
    expandedIds.value = expandedIds.value.includes(id)
        ? expandedIds.value.filter((x) => x !== id)
        : [...expandedIds.value, id]
}

async function setFindingStatus(id: string, status: FindingStatus) {
    try {
        await store.setFindingStatus(id, status)
    } catch {
        ElMessage.error('隐患状态更新失败')
    }
}

/** 从隐患直接开启独立对话，并附带隐患上下文和目标服务器 */
const chattingFindingIds = ref<string[]>([])
async function discussFinding(finding: (typeof store.findings)[number]) {
    if (chattingFindingIds.value.includes(finding.id)) return
    chattingFindingIds.value = [...chattingFindingIds.value, finding.id]
    try {
        await chatStore.init()
        const server = serversStore.servers.find((item) => item.id === finding.serverId)
        const serverLabel = server
            ? `${server.name}（${server.ip}）`
            : finding.serverId
        const prompt = [
            '请帮我分析下面这条危险扫描隐患，说明可能原因、影响范围、建议的排查步骤和修复方案。涉及会改变系统状态的操作时，请先说明风险并等待我确认。',
            `服务器：${serverLabel}`,
            `隐患：${finding.title}`,
            `类别：${categoryMeta[finding.category as ScanCategory]?.label ?? finding.category}`,
            `级别：${levelMeta[finding.level]?.label ?? finding.level}`,
            finding.detail ? `详情：\n${finding.detail}` : '',
            finding.evidence ? `扫描证据：\n${finding.evidence}` : '',
        ].filter(Boolean).join('\n\n')
        await chatStore.newSession([finding.serverId], `隐患分析：${finding.title}`)
        navStore.go('chat')
        await chatStore.send(prompt)
    } catch {
        ElMessage.error('发起隐患对话失败')
    } finally {
        chattingFindingIds.value = chattingFindingIds.value.filter((id) => id !== finding.id)
    }
}

/** 批量流转当前过滤范围内所有待处理隐患（一键忽略 / 一键标记已解决） */
async function batchFindingStatus(status: 'ignored' | 'resolved') {
    const label = status === 'ignored' ? '忽略' : '标记已解决'
    const scope = store.findingServerId
        ? `服务器「${serverIp(store.findingServerId)}」`
        : '全部服务器'
    try {
        await ElMessageBox.confirm(
            `将把当前筛选范围内（${scope}）所有「待处理」隐患${status === 'ignored' ? '忽略' : '标记为已解决'}，确定继续吗？`,
            `一键${label}`,
            { type: 'warning', confirmButtonText: '确定', cancelButtonText: '取消' }
        )
    } catch {
        return // 用户取消
    }
    try {
        const count = await store.batchSetFindingStatus(status)
        ElMessage.success(`已${status === 'ignored' ? '忽略' : '解决'} ${count} 条待处理隐患`)
    } catch {
        ElMessage.error(`批量${label}失败`)
    }
}
</script>

<template>
  <div class="scan-page">
    <PageHeader
      eyebrow="// scan"
      title="危险扫描"
      subtitle="规则驱动的服务器定期扫描，发现隐患可跟踪处置"
    >
      <template #actions>
        <span class="ops-mono-tag ops-text-faint">
          {{ ruleCountText }}
        </span>
        <button class="ops-btn-primary header-btn" @click="openCreate">
          <Plus :size="14" />
          新建任务
        </button>
      </template>
    </PageHeader>

    <!-- 分区切换 -->
    <div class="section-tabs">
      <button
        v-for="s in sections"
        :key="s.key"
        class="filter-chip"
        :class="section === s.key ? 'filter-chip--active' : ''"
        @click="section = s.key"
      >
        {{ s.label }}
      </button>
    </div>

    <!-- ─── 规则列表 ─── -->
    <div v-if="section === 'rules'" class="section-body">
      <div class="ops-card filter-bar">
        <div class="search-box">
          <Search :size="14" class="search-icon" />
          <input
            v-model="store.ruleKeyword"
            class="ops-input ops-mono search-input"
            placeholder="搜索规则名称 / 描述…"
          />
        </div>
        <button
          class="filter-chip"
          :class="!store.ruleCategory ? 'filter-chip--active' : ''"
          @click="store.ruleCategory = null"
        >全部类别</button>
        <button
          v-for="c in categoryOptions"
          :key="c"
          class="filter-chip"
          :class="store.ruleCategory === c ? 'filter-chip--active' : ''"
          @click="store.ruleCategory = store.ruleCategory === c ? null : c"
        >
          <span class="ops-dot" :class="`ops-dot--${categoryMeta[c].tone}`" />
          {{ categoryMeta[c].label }}
        </button>
        <div class="filter-divider" />
        <button
          class="filter-chip"
          :class="!store.rulePlatform ? 'filter-chip--active' : ''"
          @click="store.rulePlatform = null"
        >全部系统</button>
        <button
          v-for="p in platformOptions"
          :key="p"
          class="filter-chip"
          :class="store.rulePlatform === p ? 'filter-chip--active' : ''"
          @click="store.rulePlatform = store.rulePlatform === p ? null : p"
        >
          <span class="ops-dot" :class="`ops-dot--${platformMeta[p].tone}`" />
          {{ platformMeta[p].label }}
        </button>
        <div class="filter-divider" />
        <button
          class="filter-chip"
          :class="store.ruleDatabase === null ? 'filter-chip--active' : ''"
          @click="store.ruleDatabase = null"
        >全部数据源</button>
        <button
          class="filter-chip"
          :class="store.ruleDatabase === false ? 'filter-chip--active' : ''"
          @click="store.ruleDatabase = store.ruleDatabase === false ? null : false"
        >
          <Server :size="12" />
          服务器
        </button>
        <button
          class="filter-chip"
          :class="store.ruleDatabase === true ? 'filter-chip--active' : ''"
          @click="store.ruleDatabase = store.ruleDatabase === true ? null : true"
        >
          <Database :size="12" />
          数据库
        </button>
      </div>

      <div class="ops-card table-card table-card--scroll">
        <table class="scan-table">
          <thead>
            <tr>
              <th class="ops-mono-tag">类别</th>
              <th class="ops-mono-tag">级别</th>
              <th class="ops-mono-tag">数据源</th>
              <th class="ops-mono-tag">系统</th>
              <th class="ops-mono-tag">规则</th>
              <th class="ops-mono-tag">说明</th>
              <th class="ops-mono-tag">预估耗时</th>
              <th class="ops-mono-tag th-right">启用</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="r in store.filteredRules" :key="r.id" class="scan-row">
              <td>
                <span class="scan-tag" :class="`scan-tag--${categoryMeta[r.category].tone}`">
                  {{ categoryMeta[r.category].label }}
                </span>
              </td>
              <td>
                <span class="scan-tag" :class="`scan-tag--${levelMeta[r.level].tone}`">
                  {{ levelMeta[r.level].label }}
                </span>
              </td>
              <td>
                <span class="scan-tag source-tag" :class="r.database ? 'scan-tag--accent' : 'scan-tag--faint'">
                  <component :is="r.database ? Database : Server" :size="12" />
                  {{ r.database ? '数据库' : '服务器' }}
                </span>
              </td>
              <td>
                <span class="scan-tag" :class="`scan-tag--${platformMeta[rulePlatformOf(r)].tone}`">
                  {{ platformMeta[rulePlatformOf(r)].label }}
                </span>
              </td>
              <td>
                <span class="rule-name">{{ r.title }}</span>
                <span v-if="r.heavy" class="heavy-tag" title="扫描开销大，默认禁用">重规则</span>
              </td>
              <td class="cell-soft desc-cell">{{ r.description }}</td>
              <td class="ops-mono cell-soft">{{ estimateRuleCost(r.id) }}</td>
              <td class="td-right">
                <el-switch
                  :model-value="r.enabled"
                  :loading="ruleSwitching.includes(r.id)"
                  @update:model-value="(v: boolean) => toggleRule(r.id, Boolean(v))"
                />
              </td>
            </tr>
          </tbody>
        </table>
        <div v-if="!store.filteredRules.length" class="empty-row">无匹配的扫描规则</div>
        <div class="table-foot">
          <span>显示 {{ store.filteredRules.length }} / {{ store.rules.length }} 条</span>
          <span class="ops-mono-tag">heavy 规则默认禁用</span>
        </div>
      </div>
    </div>

    <!-- ─── 扫描任务 ─── -->
    <template v-else-if="section === 'tasks'">
      <div class="section-body">
        <div class="ops-card table-card table-card--scroll">
          <table class="scan-table">
          <thead>
            <tr>
              <th class="ops-mono-tag">任务</th>
              <th class="ops-mono-tag">目标范围</th>
              <th class="ops-mono-tag">间隔</th>
              <th class="ops-mono-tag">规则数</th>
              <th class="ops-mono-tag">上次运行</th>
              <th class="ops-mono-tag">状态</th>
              <th class="ops-mono-tag">启用</th>
              <th class="ops-mono-tag th-right">操作</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="t in store.tasks" :key="t.id" class="scan-row">
              <td class="ops-mono task-name-cell">{{ t.name }}</td>
              <td class="ops-mono cell-soft cell-nowrap">
                {{ formatServerScope(t.serverScope) }}
              </td>
              <td class="ops-mono cell-soft cell-nowrap">{{ formatInterval(t.intervalSecs) }}</td>
              <td class="ops-mono cell-soft">{{ t.ruleIds.length }}</td>
              <td class="ops-mono cell-soft cell-nowrap">
                {{ t.lastRunAt ? formatFullTime(t.lastRunAt) : '未运行' }}
              </td>
              <td>
                <span
                  v-if="t.lastStatus"
                  class="scan-tag"
                  :class="`scan-tag--${taskStatusMeta[t.lastStatus]?.tone ?? 'faint'}`"
                >
                  {{ taskStatusMeta[t.lastStatus]?.label ?? t.lastStatus }}
                </span>
                <span v-else class="ops-mono-tag ops-text-faint">—</span>
              </td>
              <td>
                <el-switch
                  :model-value="t.enabled"
                  @update:model-value="(v: boolean) => toggleTaskEnabled(t.id, Boolean(v))"
                />
              </td>
              <td class="td-right">
                <button
                  class="run-btn"
                  :disabled="store.runningIds.includes(t.id)"
                  title="立即扫描（同步等待扫描完成）"
                  @click="runTask(t.id)"
                >
                  <Loader2 v-if="store.runningIds.includes(t.id)" :size="13" class="spin" />
                  <Play v-else :size="13" />
                  {{ runButtonLabel(t.id) }}
                </button>
                <button class="icon-btn" title="编辑" @click="openEdit(t.id)">
                  <Pencil :size="14" />
                </button>
                <button class="icon-btn icon-btn--danger" title="删除" @click="removeTask(t.id, t.name)">
                  <Trash2 :size="14" />
                </button>
              </td>
            </tr>
          </tbody>
        </table>
        <div v-if="!store.tasks.length" class="empty-row">暂无扫描任务，点击右上角「新建任务」创建</div>
        <div class="table-foot">
          <span>共 {{ store.tasks.length }} 项</span>
          <span class="ops-mono-tag">run → 立即触发一次扫描</span>
        </div>
        </div>
      </div>
    </template>

    <!-- ─── 隐患列表 ─── -->
    <template v-else>
      <div class="section-body">
        <div class="ops-card filter-bar">
        <div class="search-box">
          <Search :size="14" class="search-icon" />
          <input
            v-model="store.findingKeyword"
            class="ops-input ops-mono search-input"
            placeholder="搜索隐患名称 / 描述…"
          />
        </div>
        <div class="filter-group">
          <button
            class="filter-chip"
            :class="!store.findingStatus ? 'filter-chip--active' : ''"
            @click="store.findingStatus = null"
          >全部状态</button>
          <button
            v-for="s in findingStatusOptions"
            :key="s"
            class="filter-chip"
            :class="store.findingStatus === s ? 'filter-chip--active' : ''"
            @click="store.findingStatus = store.findingStatus === s ? null : s"
          >
            <span class="ops-dot" :class="`ops-dot--${findingStatusMeta[s].tone}`" />
            {{ findingStatusMeta[s].label }}
          </button>
        </div>
        <div class="filter-group">
          <button
            class="filter-chip"
            :class="!store.findingCategory ? 'filter-chip--active' : ''"
            @click="store.findingCategory = null"
          >全部类别</button>
          <button
            v-for="c in categoryOptions"
            :key="c"
            class="filter-chip"
            :class="store.findingCategory === c ? 'filter-chip--active' : ''"
            @click="store.findingCategory = store.findingCategory === c ? null : c"
          >
            {{ categoryMeta[c].label }}
          </button>
        </div>
        <div class="filter-group">
          <button
            class="filter-chip"
            :class="store.findingDatabase === null ? 'filter-chip--active' : ''"
            @click="store.findingDatabase = null"
          >全部类型</button>
          <button
            class="filter-chip"
            :class="store.findingDatabase === false ? 'filter-chip--active' : ''"
            @click="store.findingDatabase = store.findingDatabase === false ? null : false"
          >
            <Server :size="12" />
            服务器
          </button>
          <button
            class="filter-chip"
            :class="store.findingDatabase === true ? 'filter-chip--active' : ''"
            @click="store.findingDatabase = store.findingDatabase === true ? null : true"
          >
            <Database :size="12" />
            数据库
          </button>
        </div>
        <div class="filter-group">
          <el-select
            v-model="store.findingServerId"
            filterable
            clearable
            placeholder="全部服务器"
            style="width: 200px"
            size="small"
          >
            <el-option label="全部服务器" value="" />
            <el-option
              v-for="s in serversStore.servers"
              :key="s.id"
              :label="`${s.name}（${s.ip}）`"
              :value="s.id"
            />
          </el-select>
        </div>
        <div class="filter-group filter-group--right">
          <button class="ops-btn-ghost header-btn" @click="batchFindingStatus('ignored')">
            <EyeOff :size="14" />
            一键忽略
          </button>
          <button class="ops-btn-ghost header-btn" @click="batchFindingStatus('resolved')">
            <Check :size="14" />
            一键标记已解决
          </button>
        </div>
      </div>

      <div class="ops-card table-card table-card--scroll">
        <table class="scan-table">
          <thead>
            <tr>
              <th class="ops-mono-tag th-expand"></th>
              <th class="ops-mono-tag">隐患</th>
              <th class="ops-mono-tag">服务器</th>
              <th class="ops-mono-tag">类别</th>
              <th class="ops-mono-tag">级别</th>
              <th class="ops-mono-tag">状态</th>
              <th class="ops-mono-tag">最近出现</th>
              <th class="ops-mono-tag th-right">操作</th>
            </tr>
          </thead>
          <tbody>
            <template v-for="f in store.findings" :key="f.id">
              <tr class="scan-row finding-row" @click="toggleExpand(f.id)">
                <td class="td-expand">
                  <ChevronDown
                    :size="13"
                    class="expand-icon"
                    :class="{ 'expand-icon--open': expandedIds.includes(f.id) }"
                  />
                </td>
                <td class="finding-title-cell">{{ f.title }}</td>
                <td class="ops-mono cell-soft">{{ serverIp(f.serverId) }}</td>
                <td>
                  <span class="scan-tag" :class="`scan-tag--${categoryMeta[f.category as ScanCategory]?.tone ?? 'faint'}`">
                    {{ categoryMeta[f.category as ScanCategory]?.label ?? f.category }}
                  </span>
                </td>
                <td>
                  <span class="scan-tag" :class="`scan-tag--${levelMeta[f.level]?.tone ?? 'faint'}`">
                    {{ levelMeta[f.level]?.label ?? f.level }}
                  </span>
                </td>
                <td>
                  <span class="scan-tag" :class="`scan-tag--${findingStatusMeta[f.status].tone}`">
                    {{ findingStatusMeta[f.status].label }}
                  </span>
                </td>
                <td class="ops-mono cell-soft cell-nowrap">
                  {{ f.lastSeen ? formatFullTime(f.lastSeen) : '—' }}
                </td>
                <td class="td-right" @click.stop>
                  <el-tooltip content="一键对话" placement="top">
                    <button
                      class="icon-btn"
                      :disabled="chattingFindingIds.includes(f.id)"
                      @click="discussFinding(f)"
                    >
                      <Loader2 v-if="chattingFindingIds.includes(f.id)" :size="14" class="spin" />
                      <MessageSquare v-else :size="14" />
                    </button>
                  </el-tooltip>
                  <el-tooltip v-if="f.status === 'open'" content="忽略" placement="top">
                    <button
                      class="icon-btn"
                      @click="setFindingStatus(f.id, 'ignored')"
                    >
                      <EyeOff :size="14" />
                    </button>
                  </el-tooltip>
                  <el-tooltip v-if="f.status === 'open'" content="标记已解决" placement="top">
                    <button
                      class="icon-btn"
                      @click="setFindingStatus(f.id, 'resolved')"
                    >
                      <Check :size="14" />
                    </button>
                  </el-tooltip>
                  <el-tooltip v-else content="重新打开" placement="top">
                    <button
                      class="icon-btn"
                      @click="setFindingStatus(f.id, 'open')"
                    >
                      <RotateCcw :size="14" />
                    </button>
                  </el-tooltip>
                </td>
              </tr>
              <tr v-if="expandedIds.includes(f.id)" class="finding-detail-row">
                <td colspan="8">
                  <div class="finding-detail">
                    <div v-if="f.detail" class="detail-block">
                      <div class="ops-mono-tag detail-label">详情</div>
                      <p class="detail-text">{{ f.detail }}</p>
                    </div>
                    <div v-if="f.evidence" class="detail-block">
                      <div class="ops-mono-tag detail-label">证据</div>
                      <pre class="ops-mono evidence-pre">{{ f.evidence }}</pre>
                    </div>
                    <div class="ops-mono detail-times">
                      <span>首次出现 {{ f.firstSeen ? formatFullTime(f.firstSeen) : '—' }}</span>
                      <span v-if="f.resolvedAt">解决于 {{ formatFullTime(f.resolvedAt) }}</span>
                      <span class="ops-text-faint">{{ f.id }} · task {{ f.taskId }} · rule {{ f.ruleId }}</span>
                    </div>
                  </div>
                </td>
              </tr>
            </template>
          </tbody>
        </table>
        <div v-if="!store.findings.length" class="empty-row">
          {{ store.findingsLoading ? '加载中…' : '无匹配的隐患记录' }}
        </div>
        <div class="table-foot">
          <span>显示 {{ store.findings.length }} / {{ store.findingsTotal }} 条</span>
          <el-pagination
            v-if="store.findingsTotal > store.findingPageSize"
            layout="prev, pager, next"
            :total="store.findingsTotal"
            :page-size="store.findingPageSize"
            :current-page="store.findingPage"
            @current-change="(p: number) => (store.findingPage = p)"
          />
        </div>
        </div>
      </div>
    </template>

    <!-- 新建 / 编辑任务弹窗 -->
    <Modal
      :open="taskModalOpen"
      :title="editingTaskId ? '编辑扫描任务' : '新建扫描任务'"
      width="560px"
      @close="taskModalOpen = false"
    >
      <div class="form-stack">
        <div>
          <label class="ops-mono-tag form-label">任务名称</label>
          <input v-model="form.name" class="ops-input ops-mono form-input" placeholder="每日安全基线扫描" />
        </div>
        <div>
          <label class="ops-mono-tag form-label">目标服务器</label>
          <el-select
            v-model="form.serverIds"
            multiple
            filterable
            collapse-tags
            collapse-tags-tooltip
            placeholder="全部服务器（不选即扫描全部）"
            style="width: 100%"
          >
            <el-option
              v-for="s in serversStore.servers"
              :key="s.id"
              :label="`${s.name}（${s.ip}）`"
              :value="s.id"
            />
          </el-select>
        </div>
        <div>
          <div class="rule-picker-head">
            <label class="ops-mono-tag form-label form-label--inline">
              扫描规则（{{ form.ruleIds.length }}/{{ store.rules.length }}）
            </label>
            <button class="ops-btn-ghost rule-select-all-btn" type="button" @click="toggleSelectAllRules">
              {{ allRulesSelected ? '清空' : '全选' }}
            </button>
          </div>
          <div class="rule-picker">
            <button
              v-for="r in store.rules"
              :key="r.id"
              class="filter-chip"
              :class="form.ruleIds.includes(r.id) ? 'filter-chip--active' : ''"
              @click="toggleFormRule(r.id)"
            >
              <span class="ops-dot" :class="`ops-dot--${categoryMeta[r.category].tone}`" />
              {{ r.title }}
              <component :is="r.database ? Database : Server" :size="11" />
              <span v-if="r.heavy" class="heavy-tag">重</span>
            </button>
          </div>
        </div>
        <div>
          <label class="ops-mono-tag form-label">扫描间隔（秒，≥ 60）</label>
          <input
            v-model.number="form.intervalSecs"
            type="number"
            min="60"
            class="ops-input ops-mono form-input"
          />
        </div>
        <div class="form-switch-row">
          <label class="ops-mono-tag form-label form-label--inline">启用任务</label>
          <el-switch v-model="form.enabled" />
        </div>
        <div class="form-actions">
          <button class="ops-btn-ghost header-btn" @click="taskModalOpen = false">取消</button>
          <button class="ops-btn-primary header-btn" @click="submitTask">保存</button>
        </div>
      </div>
    </Modal>
  </div>
</template>

<style scoped lang="scss">
.scan-page {
  display: flex;
  flex-direction: column;
  height: 100%;
}

.section-body {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;

  .filter-bar {
    flex-shrink: 0;
  }

  .table-card--scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    margin-bottom: 0;
  }
}

.header-btn {
  height: 36px;
  padding: 0 12px;
  font-size: 12px;
  display: inline-flex;
  align-items: center;
  gap: 6px;
}

.section-tabs {
  margin-bottom: 16px;
  display: flex;
  gap: 6px;

  .filter-chip {
    padding: 8px 14px;
    font-size: 13px;
  }
}

.search-box {
  position: relative;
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

.filter-bar {
  margin-bottom: 16px;
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 12px;
  padding: 12px;
}

.filter-group {
  display: flex;
  align-items: center;
  gap: 6px;

  &--right {
    margin-left: auto;
  }
}

.filter-group--right .header-btn {
  white-space: nowrap;
}

.filter-divider {
  width: 1px;
  height: 18px;
  background: var(--app-line-dark);
}

.filter-chip {
  display: flex;
  align-items: center;
  gap: 6px;
  border-radius: var(--app-radius-xs);
  border: 1px solid var(--app-line-dark);
  background: transparent;
  padding: 6px 10px;
  font-family: var(--app-code-font-family);
  font-size: 12px;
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

.scan-table {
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
    vertical-align: middle;
  }

  tbody tr:last-child td {
    border-bottom: none;
  }
}

.th-right {
  text-align: right !important;
}

.th-expand {
  width: 28px;
}

.td-right {
  text-align: right;
  white-space: nowrap;
}

.td-expand {
  padding-right: 0 !important;
  color: var(--app-text-tertiary);
}

.scan-row {
  transition: background 0.2s;

  &:hover {
    background: var(--app-bg-hover);
  }
}

.finding-row {
  cursor: pointer;
}

.finding-detail-row td {
  border-bottom: 1px solid var(--app-line);
  background: var(--app-bg-muted);
  padding: 12px 16px 16px 44px;
}

.expand-icon {
  transition: transform 0.2s;

  &--open {
    transform: rotate(180deg);
  }
}

.scan-tag {
  display: inline-flex;
  align-items: center;
  border-radius: var(--app-radius-xs);
  border: 1px solid;
  padding: 2px 6px;
  font-family: var(--app-code-font-family);
  font-size: 12px;
  white-space: nowrap;

  &--accent {
    color: var(--app-accent);
    background: rgba(var(--app-accent-rgb), 0.1);
    border-color: rgba(var(--app-accent-rgb), 0.3);
  }
  &--info {
    color: var(--app-info);
    background: rgba(var(--app-info-rgb), 0.1);
    border-color: rgba(var(--app-info-rgb), 0.3);
  }
  &--warn {
    color: var(--app-warning);
    background: rgba(var(--app-warning-rgb), 0.1);
    border-color: rgba(var(--app-warning-rgb), 0.4);
  }
  &--danger {
    color: var(--app-danger);
    background: rgba(var(--app-danger-rgb), 0.1);
    border-color: rgba(var(--app-danger-rgb), 0.4);
  }
  &--ok {
    color: var(--app-success);
    background: rgba(var(--app-success-rgb), 0.1);
    border-color: rgba(var(--app-success-rgb), 0.3);
  }
  &--faint {
    color: var(--app-text-tertiary);
    background: var(--app-bg-muted);
    border-color: var(--app-line-dark);
  }
}

.source-tag {
  gap: 4px;
}

.rule-name {
  font-size: 13px;
  color: var(--app-text);
}

.heavy-tag {
  margin-left: 6px;
  border-radius: 3px;
  border: 1px solid rgba(var(--app-warning-rgb), 0.4);
  background: rgba(var(--app-warning-rgb), 0.1);
  padding: 0 4px;
  font-size: 12px;
  color: var(--app-warning);
  vertical-align: 1px;
}

.cell-soft {
  font-size: 12px;
  color: var(--app-text-soft);
}

.cell-nowrap {
  white-space: nowrap;
}

.desc-cell {
  max-width: 320px;
}

.task-name-cell {
  font-size: 13px;
  color: var(--app-text);
  white-space: nowrap;
}

.finding-title-cell {
  max-width: 320px;
  font-size: 13px;
  color: var(--app-text);
}

.icon-btn {
  display: inline-grid;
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
    color: var(--app-accent);
  }

  &--danger:hover {
    color: var(--app-danger);
  }
}

.run-btn {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 28px;
  margin-right: 4px;
  border: 1px solid rgba(var(--app-accent-rgb), 0.35);
  border-radius: var(--app-radius-xs);
  background: rgba(var(--app-accent-rgb), 0.06);
  padding: 0 8px;
  font-family: var(--app-code-font-family);
  font-size: 12px;
  color: var(--app-accent);
  cursor: pointer;

  &:hover:not(:disabled) {
    background: rgba(var(--app-accent-rgb), 0.12);
  }

  &:disabled {
    cursor: default;
    opacity: 0.7;
  }
}

.spin {
  animation: scan-spin 0.9s linear infinite;
}

@keyframes scan-spin {
  to {
    transform: rotate(360deg);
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
  gap: 12px;
  border-top: 1px solid var(--app-line-dark);
  padding: 12px 16px;
  font-size: 12px;
  color: var(--app-text-secondary);
}

.finding-detail {
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.detail-block {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.detail-label {
  color: var(--app-text-tertiary);
}

.detail-text {
  margin: 0;
  font-size: 13px;
  line-height: 1.6;
  color: var(--app-text);
}

.evidence-pre {
  margin: 0;
  overflow-x: auto;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-xs);
  background: var(--app-white);
  padding: 10px 12px;
  font-size: 12px;
  line-height: 1.6;
  color: var(--app-accent);
  white-space: pre-wrap;
  word-break: break-all;
}

.detail-times {
  display: flex;
  flex-wrap: wrap;
  gap: 16px;
  font-size: 12px;
  color: var(--app-text-secondary);
}

.form-stack {
  display: flex;
  flex-direction: column;
  gap: 16px;
}

.form-label {
  margin-bottom: 6px;
  display: block;
  color: var(--app-text-secondary);
}

.form-label--inline {
  margin-bottom: 0;
}

.form-input {
  font-size: 14px;
}

.form-switch-row {
  display: flex;
  align-items: center;
  gap: 12px;
}

.rule-picker {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

.rule-picker-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  margin-bottom: 6px;
}

.rule-select-all-btn {
  padding: 2px 10px;
  font-size: 12px;
  cursor: pointer;
}

.form-actions {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  border-top: 1px solid var(--app-line-dark);
  padding-top: 16px;
}
</style>
